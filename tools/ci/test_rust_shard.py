"""The rust-tests slices share out every test exactly once, slowest first."""

import json
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parent / "rust_shard.py"
INTEGRATION = "agent-workspace-server::integration"


def listing(suites):
    """A `cargo nextest list --message-format json` listing: {binary: {test: ignored}}."""
    return {
        "rust-suites": {
            binary: {"testcases": {test: {"ignored": ignored} for test, ignored in tests.items()}}
            for binary, tests in suites.items()
        }
    }


def run(data, spec, times):
    with tempfile.NamedTemporaryFile("w", suffix=".tsv", delete=False) as file:
        file.write("# times\n")
        for (binary, test), seconds in times.items():
            file.write(f"{binary}\t{test}\t{seconds}\n")
    try:
        return subprocess.run(
            [sys.executable, "-I", str(SCRIPT), spec, file.name],
            input=json.dumps(data),
            text=True,
            capture_output=True,
            timeout=10,
        )
    finally:
        Path(file.name).unlink()


def chosen(filterset):
    """The (binary, test) pairs a filterset the script wrote names."""
    pairs = set()
    for group in re.findall(r"binary_id\(=([^)]+)\) & \(([^&]*)\)\)", filterset):
        binary, tests = group
        for test in re.findall(r"test\(=([^)]+)\)", tests):
            pairs.add((binary, test))
    return pairs


class RustShardTests(unittest.TestCase):
    def test_every_test_lands_in_exactly_one_slice_and_the_slow_ones_spread(self):
        tests = {f"area::test_{n}": False for n in range(40)}
        tests["area::ignored"] = True
        data = listing({INTEGRATION: tests, "agent-workspace-builtin-host": {"git::tests::a": False}})
        times = {(INTEGRATION, f"area::test_{n}"): 300.0 for n in range(3)}
        times[(INTEGRATION, "renamed::since")] = 900.0
        seen = []
        for index in (1, 2, 3):
            result = run(data, f"{index}/3", times)
            self.assertEqual(result.returncode, 0, result.stderr)
            mine = chosen(result.stdout.strip())
            # One of the three slow tests in each slice.
            self.assertEqual(
                len([t for t in mine if t[1] in {"area::test_0", "area::test_1", "area::test_2"}]),
                1,
                mine,
            )
            seen.extend(mine)
        self.assertEqual(len(seen), len(set(seen)))
        expected = {(INTEGRATION, t) for t, ignored in tests.items() if not ignored}
        expected.add(("agent-workspace-builtin-host", "git::tests::a"))
        self.assertEqual(set(seen), expected)

    def test_new_times_dont_carry_how_fast_each_runner_was(self):
        def junit(times):
            cases = "".join(
                f'<testcase classname="{INTEGRATION}" name="{name}" time="{seconds}"/>'
                for name, seconds in times.items()
            )
            return f"<testsuites><testsuite>{cases}</testsuite></testsuites>"

        with tempfile.TemporaryDirectory() as folder:
            old, quick, slow = (Path(folder) / name for name in ("old.tsv", "a.xml", "b.xml"))
            old.write_text("".join(f"{INTEGRATION}\t{t}\t10.0\n" for t in ("a", "b", "c", "d")))
            quick.write_text(junit({"a": 5, "b": 5, "new": 20}))
            slow.write_text(junit({"c": 20, "d": 20, "small": 3}))
            written = subprocess.run(
                [sys.executable, "-I", str(SCRIPT), "--times", str(old), str(quick), str(slow)],
                text=True, capture_output=True, timeout=10, check=True,
            ).stdout
        rows = [line.split("\t")[1:] for line in written.splitlines() if line[0] != "#"]
        self.assertEqual(rows, [["a", "10.0"], ["b", "10.0"], ["c", "10.0"], ["d", "10.0"], ["new", "40.0"]])

    def test_a_name_it_cant_write_fails_the_run(self):
        data = listing({INTEGRATION: {"odd name(1)": False}})
        result = run(data, "1/1", {})
        self.assertNotEqual(result.returncode, 0)

    def test_an_empty_listing_fails_the_run(self):
        result = run(listing({}), "1/2", {})
        self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
