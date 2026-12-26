"""Uploads files to VirusTotal and writes a Markdown report.

The public API allows 4 requests per minute, and polling counts as well as
uploading, so every request goes through the same limiter.
"""

import argparse
import hashlib
import json
import os
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

API = "https://www.virustotal.com/api/v3"
DIRECT_UPLOAD_LIMIT = 32 * 1024 * 1024
RETRIES = 5


class Client:
    def __init__(self, key, interval=16.0, clock=time.monotonic, sleep=time.sleep, send=urllib.request.urlopen):
        self.key = key
        self.interval = interval
        self.clock = clock
        self.sleep = sleep
        self.send = send
        self.next_slot = clock()

    def request(self, url, data=None, content_type=None):
        for attempt in range(1, RETRIES + 1):
            self.sleep(max(0.0, self.next_slot - self.clock()))
            self.next_slot = self.clock() + self.interval
            headers = {"x-apikey": self.key, "accept": "application/json"}
            if content_type:
                headers["content-type"] = content_type
            try:
                with self.send(urllib.request.Request(url, data=data, headers=headers), timeout=300) as response:
                    return json.load(response)
            except urllib.error.HTTPError as error:
                if error.code != 429 and error.code < 500 or attempt == RETRIES:
                    raise
                print(f"HTTP {error.code}, waiting a minute", flush=True)
            except (urllib.error.URLError, TimeoutError) as error:
                if attempt == RETRIES:
                    raise
                print(f"{error}, waiting a minute", flush=True)
            self.next_slot = self.clock() + 60

    def upload(self, path):
        content = path.read_bytes()
        url = f"{API}/files"
        if len(content) > DIRECT_UPLOAD_LIMIT:
            url = self.request(f"{API}/files/upload_url")["data"]
        boundary = uuid.uuid4().hex
        body = (
            f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="{path.name}"\r\n'
            "Content-Type: application/octet-stream\r\n\r\n"
        ).encode() + content + f"\r\n--{boundary}--\r\n".encode()
        answer = self.request(url, body, f"multipart/form-data; boundary={boundary}")
        return answer["data"]["id"], hashlib.sha256(content).hexdigest()

    def analysis(self, identifier):
        attributes = self.request(f"{API}/analyses/{identifier}")["data"]["attributes"]
        return attributes["stats"] if attributes["status"] == "completed" else None


def scan(client, files, timeout):
    pending, results = {}, {}
    for path in files:
        print(f"uploading {path.name}", flush=True)
        try:
            pending[path.name], digest = client.upload(path)
            results[path.name] = (digest, None)
        except (urllib.error.URLError, TimeoutError) as error:
            print(f"::warning::VirusTotal upload of {path.name} failed: {error}", flush=True)

    deadline = client.clock() + timeout
    while pending and client.clock() < deadline:
        for name, identifier in list(pending.items()):
            try:
                stats = client.analysis(identifier)
            except (urllib.error.URLError, TimeoutError) as error:
                print(f"::warning::VirusTotal result for {name} failed: {error}", flush=True)
                del pending[name]
                continue
            if stats:
                results[name] = (results[name][0], stats)
                del pending[name]
                print(f"{name}: {stats}", flush=True)
    return results


def report(results):
    lines = ["| File | VirusTotal |", "| --- | --- |"]
    for name, (digest, stats) in sorted(results.items()):
        verdict = "scan in progress"
        if stats:
            flagged = stats.get("malicious", 0) + stats.get("suspicious", 0)
            total = flagged + stats.get("undetected", 0) + stats.get("harmless", 0)
            verdict = f"{flagged} / {total}"
        lines.append(f"| `{name}` | [{verdict}](https://www.virustotal.com/gui/file/{digest}) |")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--timeout", type=float, default=900, help="seconds to wait for results")
    options = parser.parse_args()

    key = os.environ.get("VT_API_KEY")
    if not key:
        sys.exit("VT_API_KEY is not set")
    files = sorted(path for path in options.folder.rglob("*") if path.is_file())
    if not files:
        sys.exit(f"no files in {options.folder}")

    results = scan(Client(key), files, options.timeout)
    options.output.write_text(report(results), encoding="utf-8")
    if not results:
        sys.exit("nothing was uploaded")


if __name__ == "__main__":
    main()
