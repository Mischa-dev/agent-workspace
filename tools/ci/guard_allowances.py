#!/usr/bin/env python3
"""Guard allowances only come down.

    tools/ci/guard_allowances.py <base-sha> <head-sha>
    tools/ci/guard_allowances.py <base-sha> WORKTREE

A guard test (AGENTS.md, "Rules while the foundations are rebuilt") counts
today's offenders and holds the tree to an allowance kept in a file beside
it. The test alone can't tell an allowance that was raised from one that was
always there: whoever adds an offender can add one to the number in the same
change. This compares each allowance with the one the base branch has, at
the commit the change started from, and refuses a total that went up.

A rule that keeps the code tidy (AGENTS.md rules 3, 4, 5, 6, 8, 12, 13 and
17) may go up when real work needs it, said in a commit message on the
branch, one line per rule:

    Guard-raise: <rule id>: <why>

A rule that protects people's data or the hosting model (rules 1, 2, 7, 10,
11, 14, 15, 16), and every list that is only ever meant to shrink, never
goes up.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

# AGENTS.md: the rules that keep the code tidy; the rest protect.
TIDY_RULES = {3, 4, 5, 6, 8, 12, 13, 17}

SERVER_ALLOWANCES = "apps/server/src/structure_guards/allowances.json"
SERVER_RULES = "apps/server/src/structure_guards.rs"
WEB_ALLOWANCES = "apps/web/src/structure.allowances.json"
WEB_RULES = "apps/web/src/structure.test.ts"
TENANCY_RATCHET = "apps/server/src/tenancy/ratchet.json"
KIND_LITERALS = "apps/server/src/spaces/guards/kind_literals.json"
PERSONAL_HOSTS = "tools/ci/personal_hosts.allowances.json"
CONVERSATION_QUERIES = "apps/server/src/spaces/conversation_query_allowlist.txt"

WORKTREE = "WORKTREE"


def git(*arguments: str, cwd: Path) -> str:
    return subprocess.run(
        ["git", *arguments], cwd=cwd, check=True, capture_output=True, text=True
    ).stdout


def read(root: Path, commit: str, path: str) -> str | None:
    """The file at `commit` (or on disk), or None when it isn't there."""
    if commit == WORKTREE:
        file = root / path
        return file.read_text() if file.exists() else None
    shown = subprocess.run(
        ["git", "show", f"{commit}:{path}"], cwd=root, capture_output=True, text=True
    )
    return shown.stdout if shown.returncode == 0 else None


def rule_numbers(server_rules: str | None, web_rules: str | None) -> dict[str, int]:
    """Each guard's AGENTS.md rule number, read from where the guard is declared."""
    numbers: dict[str, int] = {}
    for found in re.finditer(
        r'id:\s*"(\w+)",\s*agents_rule:\s*"rule (\d+)', server_rules or ""
    ):
        numbers[found.group(1)] = int(found.group(2))
    for found in re.finditer(
        r'id:\s*"(\w+)",\s*agentsRule:\s*(\d+)', web_rules or ""
    ):
        numbers[found.group(1)] = int(found.group(2))
    return numbers


def totals_by_rule(text: str | None) -> dict[str, int]:
    """`{rule: {file: count}}`: each rule's allowances added up."""
    if text is None:
        return {}
    return {rule: sum(files.values()) for rule, files in json.loads(text).items()}


def totals_by_key(text: str | None) -> dict[str, int]:
    """`{key: count}`: each key its own number."""
    return {} if text is None else dict(json.loads(text))


def total_of(text: str | None, label: str) -> dict[str, int]:
    """`{file: count}`: one number for the whole file."""
    return {} if text is None else {label: sum(json.loads(text).values())}


def personal_hosts(text: str | None) -> dict[str, int]:
    if text is None:
        return {}
    data = json.loads(text)
    return {
        "personal_hosts": sum(data.get("files", {}).values()),
        "personal_hosts ceiling": data.get("ceiling", 0),
    }


def listed(text: str | None) -> set[str]:
    """An allowlist's entries: what comes before the reason on each line."""
    if text is None:
        return set()
    return {
        line.split("|", 1)[0].strip()
        for line in text.splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    }


def raises_declared(messages: str) -> dict[str, str]:
    declared: dict[str, str] = {}
    for found in re.finditer(r"^Guard-raise:\s*(\w+):\s*(\S.*)$", messages, re.MULTILINE):
        declared[found.group(1)] = found.group(2).strip()
    return declared


def problems(root: Path, base: str, head: str, messages: str) -> list[str]:
    declared = raises_declared(messages)
    numbers = rule_numbers(read(root, head, SERVER_RULES), read(root, head, WEB_RULES))
    found: list[str] = []

    def compare(path: str, totals, may_rise: bool) -> None:
        before_text = read(root, base, path)
        if before_text is None:
            # New on this branch: nothing to compare with yet.
            return
        before = totals(before_text)
        after = totals(read(root, head, path))
        for name, now in sorted(after.items()):
            was = before.get(name, 0)
            if now <= was:
                continue
            tidy = may_rise and numbers.get(name) in TIDY_RULES
            if tidy and name in declared:
                print(f"{name}: {was} -> {now}, raised because: {declared[name]}")
                continue
            where = f"{path}: {name} went from {was} to {now}."
            if tidy:
                found.append(
                    f"{where} It keeps the code tidy (AGENTS.md rule {numbers[name]}), so it may "
                    f"go up when real work needs it: say why in a commit message on this branch "
                    f"with a line `Guard-raise: {name}: <why>`."
                )
            else:
                found.append(
                    f"{where} It protects people's data or the hosting model, or is a list that "
                    f"only shrinks, so it never goes up: change the code so the guard doesn't "
                    f"count it (each guard's message says how)."
                )

    compare(SERVER_ALLOWANCES, totals_by_rule, may_rise=True)
    compare(WEB_ALLOWANCES, totals_by_rule, may_rise=True)
    compare(TENANCY_RATCHET, totals_by_key, may_rise=False)
    compare(KIND_LITERALS, lambda text: total_of(text, "space kind literals"), may_rise=False)
    compare(PERSONAL_HOSTS, personal_hosts, may_rise=False)

    before_queries = read(root, base, CONVERSATION_QUERIES)
    if before_queries is not None:
        added = sorted(listed(read(root, head, CONVERSATION_QUERIES)) - listed(before_queries))
        for entry in added:
            found.append(
                f"{CONVERSATION_QUERIES}: {entry} is new. The list only shrinks: filter the "
                f"query with conversation_visible_to instead (AGENTS.md rule 7)."
            )
    return found


def main(arguments: list[str]) -> int:
    if len(arguments) != 2:
        print(__doc__, file=sys.stderr)
        return 64
    base, head = arguments
    root = Path(git("rev-parse", "--show-toplevel", cwd=Path.cwd()).strip())
    tip = "HEAD" if head == WORKTREE else head
    start = git("merge-base", base, tip, cwd=root).strip()
    messages = git("log", "--format=%B", f"{start}..{tip}", cwd=root)
    found = problems(root, start, head, messages)
    if not found:
        return 0
    print("Guard allowances went up since this branch left the base:", file=sys.stderr)
    for problem in found:
        print(f"  {problem}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
