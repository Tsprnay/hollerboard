import io
import json
import tempfile
import unittest
import urllib.error
from pathlib import Path

import virustotal


class FakeServer:
    """Stands in for both the clock and the VirusTotal API."""

    def __init__(self, polls_until_done=2, failures=()):
        self.now = 0.0
        self.times = []
        self.polls = {}
        self.polls_until_done = polls_until_done
        self.failures = list(failures)

    def sleep(self, seconds):
        self.now += seconds

    def send(self, request, timeout):
        self.times.append(self.now)
        self.now += 1
        if self.failures:
            raise urllib.error.HTTPError(request.full_url, self.failures.pop(0), "error", {}, io.BytesIO())
        if request.full_url.endswith("/upload_url"):
            return self.answer("https://upload.example/big")
        if request.data is not None:
            return self.answer({"id": f"scan-{len(self.times)}"})
        self.polls[request.full_url] = self.polls.get(request.full_url, 0) + 1
        done = self.polls[request.full_url] >= self.polls_until_done
        if "/files/" in request.full_url:
            stats = {"malicious": 0 if done else 1, "undetected": 61}
            return self.answer({"attributes": {"last_analysis_date": 200 if done else 100, "last_analysis_stats": stats}})
        stats = {"malicious": 1, "suspicious": 0, "undetected": 60, "harmless": 0}
        return self.answer({"attributes": {"status": "completed" if done else "queued", "stats": stats}})

    @staticmethod
    def answer(data):
        return io.BytesIO(json.dumps({"data": data}).encode())

    def client(self):
        return virustotal.Client("key", clock=lambda: self.now, sleep=self.sleep, send=self.send)


class VirusTotalTest(unittest.TestCase):
    def files(self, count):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        paths = [Path(folder.name, f"build-{index}.zip") for index in range(count)]
        for path in paths:
            path.write_bytes(path.name.encode())
        return {path.name: path for path in paths}

    def assert_within_limit(self, times):
        for start in times:
            self.assertLessEqual(sum(start <= time < start + 60 for time in times), 4)

    def test_uploads_and_polls_share_the_limit(self):
        server = FakeServer()
        results = virustotal.scan(server.client(), self.files(9), timeout=900)
        self.assertEqual(len(results), 9)
        self.assertTrue(all(stats for _, stats in results.values()))
        self.assertEqual(len(server.times), 27)
        self.assert_within_limit(server.times)

    def test_waits_a_minute_when_throttled(self):
        server = FakeServer(failures=[429, 503])
        results = virustotal.scan(server.client(), self.files(1), timeout=900)
        self.assertEqual(len(results), 1)
        self.assertGreaterEqual(server.times[1] - server.times[0], 60)
        self.assertGreaterEqual(server.times[2] - server.times[1], 60)

    def test_wrong_key_is_not_retried(self):
        server = FakeServer(failures=[401])
        self.assertEqual(virustotal.scan(server.client(), self.files(1), timeout=900), {})
        self.assertEqual(len(server.times), 1)

    def test_stops_waiting_after_the_timeout(self):
        server = FakeServer(polls_until_done=10_000)
        results = virustotal.scan(server.client(), self.files(1), timeout=300)
        self.assertIsNone(results["build-0.zip"][1])
        self.assertLess(server.now, 400)

    def test_large_files_use_a_separate_address(self):
        path = self.files(1)["build-0.zip"]
        path.write_bytes(bytes(virustotal.DIRECT_UPLOAD_LIMIT + 1))
        server = FakeServer()
        server.client().upload(path)
        self.assertEqual(len(server.times), 2)

    def test_report(self):
        stats = {"malicious": 1, "suspicious": 1, "undetected": 60, "harmless": 0, "engines": ["Acme: Generic"]}
        text = virustotal.report({"a.zip": ("abc", stats), "b.zip": ("def", None)})
        self.assertIn("| `a.zip` | [2 / 62](https://www.virustotal.com/gui/file/abc) |", text)
        self.assertIn("scan in progress", text)
        self.assertIn("`a.zip` was flagged by Acme: Generic", text)

    def test_known_files_are_scanned_again_by_hash(self):
        sums = Path(next(iter(self.files(1).values()))).with_name("SHA256SUMS")
        sums.write_text("abc  a.zip\ndef *b.zip\n")
        server = FakeServer(polls_until_done=3)
        results = virustotal.rescan(server.client(), virustotal.read_sums(sums), timeout=900)
        self.assertEqual({name: digest for name, (digest, _) in results.items()}, {"a.zip": "abc", "b.zip": "def"})
        self.assertEqual([stats["malicious"] for _, stats in results.values()], [0, 0])
        self.assert_within_limit(server.times)

    def test_a_slow_new_scan_leaves_the_current_results(self):
        server = FakeServer(polls_until_done=10_000)
        results = virustotal.rescan(server.client(), {"a.zip": "abc"}, timeout=300)
        self.assertEqual(results["a.zip"][1]["malicious"], 1)
        self.assertLess(server.now, 400)

    def test_a_new_report_replaces_the_old_one(self):
        old = virustotal.report({"a.zip": ("abc", None)}) + "\n## Changes\n"
        new = virustotal.replace_report(old, virustotal.report({"b.zip": ("def", None)}))
        self.assertNotIn("a.zip", new)
        self.assertIn("b.zip", new)
        self.assertTrue(new.endswith("\n## Changes\n"))
        self.assertIn("b.zip", virustotal.replace_report("## Changes", new))

    def test_unfinished_scans_are_not_complete(self):
        files = {"a.zip": "abc", "b.zip": "def"}
        done = ("abc", {"malicious": 0})
        self.assertTrue(virustotal.is_complete({"a.zip": done, "b.zip": done}, files))
        self.assertFalse(virustotal.is_complete({"a.zip": done, "b.zip": ("def", None)}, files))
        self.assertFalse(virustotal.is_complete({"a.zip": done}, files))


if __name__ == "__main__":
    unittest.main()
