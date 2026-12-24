"""Choose one rust-tests slice's tests, balanced by how long they take.

Usage:
  rust_shard.py K/N TIMES < listing.json      prints a nextest filterset
  rust_shard.py --times TIMES JUNIT... > NEW  writes TIMES again from CI's junit

listing.json is what `cargo nextest list --message-format json` writes, and
TIMES is tools/ci/rust-test-times.tsv: binary, test and seconds, for the
tests that take a while.

nextest's own `--partition slice:K/N` deals the tests out in name order, so
which slice gets the ten-minute ones is luck: one slice took 2,170 test
seconds and another 920 (2026-12-01), and the run waited on the slowest.
This deals the slowest tests first, each to the slice with the least so far
(tests not in TIMES count as a typical test of their binary), so the slices
finish together. Every test lands in exactly one slice, whatever TIMES says;
a stale TIMES only balances less well.

One runner can be twice as fast as the next, and each junit is one runner's.
So --times first divides a junit's times by how fast its runner was: the
middle of its tests' times over what TIMES says of the same tests.
"""

import json
import statistics
import sys
import xml.etree.ElementTree as ElementTree

# A test TIMES doesn't list: about the median of its kind.
UNLISTED_INTEGRATION = 6.0
UNLISTED_OTHER = 0.05
# TIMES keeps tests at or over this, the ones that decide the balance.
KEEP_FROM = 2.0


def weights(path):
    found = {}
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            if not line.strip() or line.startswith("#"):
                continue
            binary, test, seconds = line.rstrip("\n").split("\t")
            found[(binary, test)] = float(seconds)
    return found


def listed(listing):
    tests = []
    for binary, suite in sorted(listing["rust-suites"].items()):
        for test, case in sorted(suite["testcases"].items()):
            if case.get("ignored"):
                continue
            tests.append((binary, test))
    return tests


def quoted(text):
    # nextest filtersets: `=` matches exactly; `(`, `)` and `,` end a
    # matcher unless escaped. Test names and binary ids never hold them, so
    # refuse rather than guess.
    if any(character in text for character in "(),\\ "):
        sys.exit(f"rust_shard: can't put {text!r} in a filterset")
    return text


def choose(index, count, tests, times):
    def weight(test):
        default = UNLISTED_INTEGRATION if test[0].endswith("::integration") else UNLISTED_OTHER
        return times.get(test, default)

    loads = [0.0] * count
    slices = [[] for _ in range(count)]
    for test in sorted(tests, key=lambda test: (-weight(test), test)):
        lightest = min(range(count), key=lambda slice: (loads[slice], slice))
        loads[lightest] += weight(test)
        slices[lightest].append(test)
    return slices[index - 1], loads


def filterset(mine):
    by_binary = {}
    for binary, test in mine:
        by_binary.setdefault(binary, []).append(test)
    return " | ".join(
        f"(binary_id(={quoted(binary)}) & ("
        + " | ".join(f"test(={quoted(test)})" for test in sorted(tests))
        + "))"
        for binary, tests in sorted(by_binary.items())
    )


def refresh(times, paths):
    rows = []
    for path in paths:
        ran = {
            (case.get("classname"), case.get("name")): float(case.get("time", "0"))
            for case in ElementTree.parse(path).iter("testcase")
        }
        pace = statistics.median(
            [seconds / times[test] for test, seconds in ran.items() if times.get(test)] or [1.0]
        )
        for test, seconds in ran.items():
            if seconds / pace >= KEEP_FROM:
                rows.append((*test, seconds / pace))
    print("# Rust tests that take a while, as CI timed them; tools/ci/rust_shard.py")
    print("# balances the rust-tests slices with these. Refresh from a run's")
    print("# ci-reports-rust-* artifacts: rust_shard.py --times")
    print("# tools/ci/rust-test-times.tsv */junit.xml")
    for binary, test, seconds in sorted(rows):
        print(f"{binary}\t{test}\t{seconds:.1f}")


def main():
    if len(sys.argv) > 3 and sys.argv[1] == "--times":
        refresh(weights(sys.argv[2]), sys.argv[3:])
        return
    try:
        index, count = (int(part) for part in sys.argv[1].split("/"))
        if not 1 <= index <= count or len(sys.argv) != 3:
            raise ValueError
    except (IndexError, ValueError):
        sys.exit("usage: rust_shard.py K/N TIMES < listing.json")
    tests = listed(json.load(sys.stdin))
    if not tests:
        sys.exit("rust_shard: nextest listed no tests")
    mine, loads = choose(index, count, tests, weights(sys.argv[2]))
    if not mine:
        sys.exit(f"rust_shard: slice {index}/{count} has no tests")
    print(
        f"rust_shard: slice {index}/{count} runs {len(mine)} of {len(tests)} tests, "
        f"about {loads[index - 1]:.0f} of {sum(loads):.0f} test seconds",
        file=sys.stderr,
    )
    print(filterset(mine))


if __name__ == "__main__":
    main()
