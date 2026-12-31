#!/usr/bin/env bash
# No backend, Xcode project generation, or Swift dependencies to fetch.
set -euo pipefail
cd "$(dirname "$0")/.."
sources=Workspace.swiftpm/Sources
swift --version
swiftc -frontend -parse "$sources"/*.swift "$sources"/Core/*.swift
swiftc -typecheck -swift-version 6 -warnings-as-errors "$sources"/Core/*.swift
swift format lint --strict -r "$sources" Tests
plutil -lint -- Workspace.xcodeproj/project.pbxproj
python3 -B -m unittest discover -s tools -p 'test_*.py'
swift test --enable-code-coverage -Xswiftc -warnings-as-errors
python3 - "$(swift test --show-codecov-path)" <<'PY'
import json
from pathlib import Path
import sys

files = json.loads(Path(sys.argv[1]).read_text())["data"][0]["files"]
core = [entry["summary"]["lines"] for entry in files
        if "/Workspace.swiftpm/Sources/Core/" in entry["filename"]]
covered = sum(row["covered"] for row in core)
total = sum(row["count"] for row in core)
if not total:
    sys.exit("No core source lines found in the Swift coverage report")
print(f"Core lines covered: {covered}/{total} ({covered / total:.2%})")
PY
swift test -c release -Xswiftc -warnings-as-errors
