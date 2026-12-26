"""Uploads files to VirusTotal, or scans known ones again, and writes a Markdown report.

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
BEGIN, END = "<!-- virustotal -->", "<!-- /virustotal -->"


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

    def rescan(self, digest):
        self.request(f"{API}/files/{digest}/analyse", data=b"")

    def known(self, digest):
        """The date and the results that the page of a file shows right now."""
        attributes = self.request(f"{API}/files/{digest}")["data"]["attributes"]
        found = summary(attributes["last_analysis_stats"], attributes.get("last_analysis_results", {}))
        return attributes["last_analysis_date"], found

    def analysis(self, identifier):
        attributes = self.request(f"{API}/analyses/{identifier}")["data"]["attributes"]
        if attributes["status"] != "completed":
            return None
        return summary(attributes["stats"], attributes.get("results", {}))


def summary(stats, results):
    flagged = [
        f"{engine}: {result.get('result')}"
        for engine, result in sorted(results.items())
        if result.get("category") in ("malicious", "suspicious")
    ]
    return stats | {"engines": flagged}


def rescan(client, digests, timeout):
    """Asks for new scans of known files. Those that take too long keep their current results."""
    dates, results = {}, {}
    for name, digest in digests.items():
        try:
            dates[name], stats = client.known(digest)
            results[name] = (digest, stats)
            client.rescan(digest)
        except (urllib.error.URLError, TimeoutError) as error:
            print(f"::warning::VirusTotal did not accept {name}: {error}", flush=True)
            dates.pop(name, None)

    deadline = client.clock() + timeout
    while dates and client.clock() < deadline:
        for name, before in list(dates.items()):
            try:
                date, stats = client.known(digests[name])
            except (urllib.error.URLError, TimeoutError) as error:
                print(f"::warning::VirusTotal result for {name} failed: {error}", flush=True)
                del dates[name]
                continue
            results[name] = (digests[name], stats)
            if date > before:
                del dates[name]
                print(f"{name}: {stats}", flush=True)
    for name in dates:
        print(f"{name}: no new scan yet, current results are {results[name][1]}", flush=True)
    return results


def scan(client, files, timeout):
    pending, results = {}, {}
    for name, path in files.items():
        print(f"submitting {name}", flush=True)
        try:
            pending[name], digest = client.upload(path)
            results[name] = (digest, None)
        except (urllib.error.URLError, TimeoutError) as error:
            print(f"::warning::VirusTotal did not accept {name}: {error}", flush=True)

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
    lines = [BEGIN, "", "| File | VirusTotal |", "| --- | --- |"]
    for name, (digest, stats) in sorted(results.items()):
        verdict = "scan in progress"
        if stats:
            flagged = stats.get("malicious", 0) + stats.get("suspicious", 0)
            total = flagged + stats.get("undetected", 0) + stats.get("harmless", 0)
            verdict = f"{flagged} / {total}"
        lines.append(f"| `{name}` | [{verdict}](https://www.virustotal.com/gui/file/{digest}) |")
    for name, (_, stats) in sorted(results.items()):
        if stats and stats.get("engines"):
            lines += ["", f"`{name}` was flagged by " + ", ".join(stats["engines"])]
    return "\n".join([*lines, "", END]) + "\n"


def is_complete(results, files):
    return all(results.get(name, (None, None))[1] for name in files)


def replace_report(notes, text):
    """Swaps the report inside release notes, or adds it at the top."""
    start, end = notes.find(BEGIN), notes.find(END)
    if start < 0 or end < start:
        return f"{text}\n{notes}"
    return notes[:start] + text.rstrip("\n") + notes[end + len(END) :]


def read_sums(path):
    lines = (line.split(maxsplit=1) for line in path.read_text(encoding="utf-8").splitlines() if line.strip())
    return {name.lstrip("*"): digest for digest, name in lines}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="folder to upload, or a SHA256SUMS file to scan again")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--notes", type=Path, help="release notes to put the report into")
    parser.add_argument("--timeout", type=float, default=900, help="seconds to wait for results")
    options = parser.parse_args()

    key = os.environ.get("VT_API_KEY")
    if not key:
        sys.exit("VT_API_KEY is not set")
    if options.source.is_dir():
        files, run = {path.name: path for path in sorted(options.source.rglob("*")) if path.is_file()}, scan
    else:
        files, run = read_sums(options.source), rescan
    if not files:
        sys.exit(f"no files in {options.source}")

    results = run(Client(key), files, options.timeout)
    if not results:
        sys.exit("nothing was scanned")
    text = report(results)
    if options.notes:
        if not is_complete(results, files):
            sys.exit("some files were not scanned, keeping the old report")
        text = replace_report(options.notes.read_text(encoding="utf-8"), text)
    options.output.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
