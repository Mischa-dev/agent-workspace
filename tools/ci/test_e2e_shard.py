"""The browser smoke shards share out every test exactly once."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parent / "e2e_shard.py"


def listing(*files):
    """A `playwright test --list --reporter=json` listing: (file, describes, titles)."""
    suites = []
    for file, describes, titles in files:
        specs = [{"title": t, "file": file, "tests": [{"projectName": "chromium"}]} for t in titles]
        suite = {"title": file, "file": file, "specs": [] if describes else specs, "suites": []}
        for describe in describes:
            suite["suites"].append({"title": describe, "specs": specs, "suites": []})
        suites.append(suite)
    return {"suites": suites}


def shard(data, spec, times=()):
    with tempfile.NamedTemporaryFile("w", suffix=".tsv", encoding="utf-8") as file:
        file.write("# times\n" + "".join(f"{test}\t{seconds}\n" for test, seconds in times))
        file.flush()
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), spec, file.name],
            input=json.dumps(data),
            text=True,
            capture_output=True,
            timeout=10,
        )


class E2eShardTests(unittest.TestCase):
    def test_every_test_lands_in_exactly_one_shard(self):
        data = listing(
            ("slow.spec.ts", ["desktop, light", "phone, dark"], ["sweep one", "sweep two"]),
            ("quick.spec.ts", [], ["a", "b", "c"]),
        )
        lines = []
        for k in (1, 2, 3):
            result = shard(data, f"{k}/3")
            self.assertEqual(result.returncode, 0, result.stderr)
            mine = [l for l in result.stdout.splitlines() if not l.startswith("#")]
            self.assertTrue(mine)
            lines += mine
        self.assertEqual(len(lines), 7)
        self.assertEqual(len(set(lines)), 7)
        self.assertIn("[chromium] › slow.spec.ts › phone, dark › sweep two", lines)
        self.assertIn("[chromium] › quick.spec.ts › b", lines)

    def test_the_slow_ones_go_to_different_shards(self):
        data = listing(("slow.spec.ts", [], ["one", "two"]), ("quick.spec.ts", [], ["a", "b", "c", "d"]))
        times = [(f"[chromium] › slow.spec.ts › {title}", 60) for title in ("one", "two")]
        times += [("[chromium] › gone.spec.ts › no longer here", 900)]
        for k in (1, 2):
            lines = shard(data, f"{k}/2", times).stdout.splitlines()
            self.assertEqual(sum("slow.spec.ts" in line for line in lines), 1, lines)
            self.assertEqual(sum("quick.spec.ts" in line for line in lines), 2, lines)

    def test_times_come_from_the_results_a_run_leaves(self):
        data = listing(("slow.spec.ts", ["phone"], ["sweep"]), ("quick.spec.ts", [], ["a"]))
        data["suites"][0]["suites"][0]["specs"][0]["tests"][0]["results"] = [{"duration": 61_234}]
        data["suites"][1]["specs"][0]["tests"][0]["results"] = [{"duration": 900}]
        with tempfile.NamedTemporaryFile("w", suffix=".json") as file:
            json.dump(data, file)
            file.flush()
            written = subprocess.run(
                [sys.executable, "-I", str(SCRIPT), "--times", file.name],
                text=True, capture_output=True, timeout=10, check=True,
            ).stdout
        rows = [line for line in written.splitlines() if not line.startswith("#")]
        self.assertEqual(rows, ["[chromium] › slow.spec.ts › phone › sweep\t61.2"])

    def test_a_title_the_list_cannot_carry_fails(self):
        for title in ("a › b", "a > b", " padded", ""):
            with self.subTest(title=title):
                result = shard(listing(("x.spec.ts", [], [title])), "1/1")
                self.assertNotEqual(result.returncode, 0)

    def test_bad_shard_or_empty_listing_fails(self):
        for spec in ("0/3", "4/3", "1of3", ""):
            with self.subTest(spec=spec):
                self.assertNotEqual(shard(listing(("x.spec.ts", [], ["a"])), spec).returncode, 0)
        self.assertNotEqual(shard({"suites": []}, "1/1").returncode, 0)


if __name__ == "__main__":
    unittest.main()
