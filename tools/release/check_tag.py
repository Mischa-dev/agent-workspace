#!/usr/bin/env python3
"""Checks a release tag against the tree it points at, before an image is
published under it.

    python3 tools/release/check_tag.py v0.1.0
    python3 tools/release/check_tag.py v0.1.0 --notes > notes.md

The tag must be `v` plus the workspace version in Cargo.toml (the version
the server reports and the update check compares), and CHANGELOG.md must
have that version's section, no longer marked "not released yet". With
`--notes` it also prints that section, for the release's notes. The Image
workflow runs this first on a tag; see docs/operations/releasing.md.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def workspace_version(cargo_toml):
    section = re.search(r"^\[workspace\.package\]\n(.*?)(?=^\[|\Z)", cargo_toml, re.M | re.S)
    found = section and re.search(r'^version\s*=\s*"([^"]+)"', section.group(1), re.M)
    return found.group(1) if found else None


def problems(tag, cargo_toml, changelog):
    version = workspace_version(cargo_toml)
    if version is None:
        return ["Cargo.toml has no [workspace.package] version"]
    found = []
    if tag != f"v{version}":
        found.append(f"the tag is {tag} but Cargo.toml says {version}: the tag must be v{version}")
    heading = re.search(rf"^## {re.escape(version)}\b(.*)$", changelog, re.M)
    if heading is None:
        found.append(f"CHANGELOG.md has no section for {version}")
    elif "not released" in heading.group(1):
        found.append(f"CHANGELOG.md still marks {version} as not released yet")
    return found


def notes(version, changelog):
    """The body of the version's section, without its heading."""
    section = re.search(
        rf"^## {re.escape(version)}\b[^\n]*\n(.*?)(?=^## |\Z)", changelog, re.M | re.S
    )
    return section.group(1).strip() + "\n" if section else ""


def main():
    arguments = [argument for argument in sys.argv[1:] if argument != "--notes"]
    if len(arguments) != 1:
        sys.exit(__doc__)
    cargo_toml = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    found = problems(arguments[0], cargo_toml, changelog)
    for problem in found:
        print(f"release tag: {problem}", file=sys.stderr)
    if found:
        sys.exit(1)
    if "--notes" in sys.argv[1:]:
        sys.stdout.write(notes(workspace_version(cargo_toml), changelog))


if __name__ == "__main__":
    main()
