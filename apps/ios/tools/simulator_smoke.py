#!/usr/bin/env python3
"""Build the offline app once, then open and drive it on two disposable Apple simulators."""

import argparse
import json
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time
import uuid


ROOT = Path(__file__).resolve().parents[1]
APP_ID = "example.workspace.offline"
MODELS = {"phone": "iPhone 16", "pad": "iPad Pro 11-inch (M4)"}


# A fresh hosted runner has taken over a minute to answer the first simctl list
# and to launch the app, so allow well past that before calling it stuck.
def output(*command, timeout=240):
    return subprocess.run(
        command, cwd=ROOT, text=True, check=True, stdout=subprocess.PIPE, timeout=timeout
    ).stdout.strip()


def simctl(*args, **options):
    return output("xcrun", "simctl", *args, **options)


def targets(inventory, version):
    runtimes = {r["name"]: r["identifier"] for r in inventory["runtimes"] if r["isAvailable"]}
    devices = {d["name"]: d["identifier"] for d in inventory["devicetypes"]}
    try:
        runtime = runtimes[f"iOS {version}"]
        pair = {family: devices[name] for family, name in MODELS.items()}
    except KeyError as error:
        sys.exit(f"Missing {error.args[0]}. Check xcrun simctl list with the selected Xcode.")
    return runtime, pair


def build(directory):
    subprocess.run(
        [
            "xcodebuild", "-project", "Workspace.xcodeproj", "-scheme", "Workspace",
            "-sdk", "iphonesimulator", "-destination", "generic/platform=iOS Simulator",
            "-derivedDataPath", str(directory), "build-for-testing",
        ],
        cwd=ROOT, check=True, timeout=480,
    )
    app = directory / "Build/Products/Debug-iphonesimulator/Workspace.app"
    info = plistlib.loads((app / "Info.plist").read_bytes())
    if info["CFBundleIdentifier"] != APP_ID or info["DTPlatformName"] != "iphonesimulator":
        sys.exit("Expected the offline Workspace simulator product")
    return app


def interact(directory, device, family):
    """Run the UI tests and count them, because a run without tests can also succeed."""
    plan, = (directory / "Build/Products").glob("*.xctestrun")
    results = directory / f"{family}.xcresult"
    subprocess.run(
        [
            "xcodebuild", "test-without-building", "-xctestrun", str(plan),
            "-destination", f"id={device}", "-resultBundlePath", str(results),
        ],
        cwd=ROOT, check=True, timeout=600,
    )
    summary = json.loads(output(
        "xcrun", "xcresulttool", "get", "test-results", "summary", "--path", str(results)))
    counts = {key: summary[f"{key}Tests"] for key in ("passed", "failed", "skipped")}
    if not counts["passed"] or counts["failed"] or counts["skipped"]:
        sys.exit(f"{family} UI tests did not all pass: {counts}")
    return counts["passed"]


def capture(app, directory, runtime, family, device_type):
    # Never boot, reset, install on, or delete a pre-existing simulator.
    created = simctl("create", f"Workspace sample {family}", device_type, runtime)
    device = str(uuid.UUID(created)).upper()
    try:
        simctl("bootstatus", device, "-b", timeout=150)
        simctl("install", device, str(app))
        launch = simctl("launch", device, APP_ID)
        pid = int(launch.rsplit(":", 1)[-1])
        time.sleep(3)  # Leave the launch screen before taking the smoke capture.
        path = directory / f"{family}.png"
        simctl("io", device, "screenshot", str(path))
        process = output("ps", "-p", str(pid), "-o", "comm=")
        if Path(process).name != "Workspace" or not path.stat().st_size:
            sys.exit(f"{family} did not remain open for its screenshot")
        tests = interact(directory, device, family)
        return {"model": MODELS[family], "pid": pid, "image": path.name, "ui_tests": tests}
    finally:
        try:
            simctl("shutdown", device)
        finally:
            simctl("delete", device)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", default="18.5", help="Installed iOS version (default 18.5)")
    args = parser.parse_args()
    if sys.platform != "darwin":
        sys.exit("Apple Simulator requires macOS, Xcode and an installed iOS runtime.")
    runtime, pair = targets(json.loads(simctl("list", "--json")), args.runtime)
    metadata = {
        "revision": output("git", "rev-parse", "HEAD"),
        "modified": bool(output("git", "status", "--porcelain", "--", ".")),
        "xcode": output("xcodebuild", "-version"),
        "runtime": runtime,
    }
    print(json.dumps(metadata, indent=2), flush=True)
    (ROOT / ".build").mkdir(exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="simulator-", dir=ROOT / ".build"))
    app = build(directory)
    for family, device_type in pair.items():
        metadata[family] = capture(app, directory, runtime, family, device_type)
    report = json.dumps(metadata, indent=2)
    (directory / "launch.json").write_text(report + "\n")
    print(report)
    print(f"Inspect both screenshots in {directory}")


if __name__ == "__main__":
    main()
