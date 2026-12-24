"""Choose one shard's browser smoke tests, balanced by how long they take.

Usage:
  e2e_shard.py K/N TIMES < listing.json       prints a Playwright test list
  e2e_shard.py --times RESULTS... > TIMES     writes TIMES from CI's results

listing.json is what `playwright test --list --reporter=json` writes,
RESULTS are the results.json files a run leaves (the ci-reports-e2e-*
artifacts), and TIMES is tools/ci/e2e-test-times.tsv: a test as the list
names it, and its seconds, for the tests that take a while.

Playwright's own --shard splits the tests into N runs of neighbours, and the
slow ones (the accessibility and phone sweeps, a minute each) sit together at
the front, so one shard took five times as long as another; dealing them out
in turn still left one shard half as long again as another. This deals the
slowest tests first, each to the shard with the least so far, as
rust_shard.py does for the Rust tests. Every test lands in exactly one shard,
whatever TIMES says; a title the list format can't carry fails the run rather
than dropping its test.
"""

import json
import sys

# A test TIMES doesn't list: about the median.
UNLISTED = 4.0
# TIMES keeps tests at or over this, the ones that decide the balance.
KEEP_FROM = 5.0


def tests(suite, titles):
    """Every (line of a test list, seconds it took if it ran), in order."""
    for spec in suite.get("specs", []):
        for test in spec["tests"]:
            tokens = (test["projectName"], spec["file"], *titles, spec["title"])
            for token in tokens:
                if "›" in token or ">" in token or token != token.strip() or not token:
                    sys.exit(f"e2e_shard: can't put {token!r} in a test list ({spec['file']})")
            seconds = sum(result.get("duration", 0) for result in test.get("results", [])) / 1000
            yield " › ".join([f"[{tokens[0]}]", *tokens[1:]]), seconds
    for child in suite.get("suites", []):
        yield from tests(child, [*titles, child["title"]])


def every_test(listing):
    return [test for file in listing["suites"] for test in tests(file, [])]


def weights(path):
    found = {}
    with open(path, encoding="utf-8") as lines:
        for line in lines:
            if line.strip() and not line.startswith("#"):
                test, seconds = line.rstrip("\n").split("\t")
                found[test] = float(seconds)
    return found


def refresh(paths):
    rows = []
    for path in paths:
        with open(path, encoding="utf-8") as results:
            rows += every_test(json.load(results))
    print("# Browser smoke tests that take a while, as CI timed them;")
    print("# tools/ci/e2e_shard.py balances the shards with these. Refresh from a")
    print("# run's ci-reports-e2e-* artifacts: e2e_shard.py --times */*/results.json")
    for test, seconds in sorted(rows):
        if seconds >= KEEP_FROM:
            print(f"{test}\t{seconds:.1f}")


def main():
    if len(sys.argv) > 2 and sys.argv[1] == "--times":
        refresh(sys.argv[2:])
        return
    try:
        index, count = (int(part) for part in sys.argv[1].split("/"))
        if not 1 <= index <= count or len(sys.argv) != 3:
            raise ValueError
    except (IndexError, ValueError):
        sys.exit("usage: e2e_shard.py K/N TIMES (1 <= K <= N)")

    every = [test for test, _ in every_test(json.load(sys.stdin))]
    if not every:
        sys.exit("e2e_shard: Playwright listed no tests")
    times = weights(sys.argv[2])
    loads = [0.0] * count
    shards = [set() for _ in range(count)]
    for test in sorted(every, key=lambda test: (-times.get(test, UNLISTED), test)):
        lightest = min(range(count), key=lambda shard: (loads[shard], shard))
        loads[lightest] += times.get(test, UNLISTED)
        shards[lightest].add(test)
    mine = [test for test in every if test in shards[index - 1]]
    if not mine:
        sys.exit(f"e2e_shard: shard {index}/{count} has no tests")
    print(
        f"# shard {index}/{count}: {len(mine)} of {len(every)} tests, "
        f"about {loads[index - 1]:.0f} of {sum(loads):.0f} seconds"
    )
    print("\n".join(mine))


if __name__ == "__main__":
    main()
