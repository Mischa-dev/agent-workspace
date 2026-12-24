#!/usr/bin/env python3
"""A finished cargo build of main, so a fresh cloud machine doesn't compile it.

    tools/cloud/prebuilt.py pack <dir>     after a build: write it to <dir>
    tools/cloud/prebuilt.py fetch          put main's latest pack in target/
    tools/cloud/prebuilt.py fetch --from <dir>    the same, from a local pack

GitHub makes the packs (.github/workflows/prebuilt.yml) and keeps them as
that run's artifacts; tools/cloud/setup.sh fetches one with `gh`. When there
is none, or anything about it doesn't fit, `fetch` says why, leaves target/
empty and exits 1, and the caller builds from scratch as before.

What makes it work:

- cargo writes absolute paths into a build, so a pack is only good in the
  folder it was made in. A pack says which, and `fetch` leaves it alone
  anywhere else. The workflow makes it where cloud sessions have the
  repository (the repository variable PREBUILT_ROOT).
- cargo tells a changed file by its date, and a fresh clone's files are all
  new. After unpacking, what is the same as in the pack's commit gets an old
  date, and what differs gets a new one and is rebuilt.
- fetch holds cargo's own locks on target/, so a cargo command started
  meanwhile waits for it instead of building beside it.
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import fcntl
from functools import partial
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time


WORKFLOW = "prebuilt.yml"
# Four artifacts at once came at 65 MB/s in a cloud session, one at 19.
PARTS = 4
PART = "prebuilt-{}"
# What a pack is of: its commit and the folder it was made in.
ABOUT = "prebuilt-about"
LOCKS = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
# Older than any build.
OLD = 1_577_836_800
CHUNK = 1 << 20
# More than what follows the file in an artifact's zip (about 100 bytes).
TAIL = 1 << 16


class Unusable(Exception):
    """There is no pack to use here; the message says why."""


def log(message: str) -> None:
    print(f"[prebuilt] {message}", file=sys.stderr, flush=True)


def git(root: Path, *args: str) -> bytes:
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, check=True).stdout


def names(output: bytes) -> set[str]:
    return {os.fsdecode(name) for name in output.split(b"\0") if name}


# Packing


def split(root: Path, parts: int = PARTS) -> list[list[str]]:
    """Everything in target/debug in `parts` lists of about the same size.

    Files that are hard links to each other stay in one part: tar keeps the
    link then, instead of storing the file twice.
    """
    groups: dict[tuple[int, int], list[str]] = {}
    sizes: dict[tuple[int, int], int] = {}
    empty = []
    top = root / "target" / "debug"
    for folder, folders, files in os.walk(top):
        if not folders and not files:
            empty.append(os.path.relpath(folder, root))
        for name in files:
            if Path(folder) == top and name in LOCKS:
                continue
            path = os.path.join(folder, name)
            stat = os.lstat(path)
            key = (stat.st_dev, stat.st_ino)
            groups.setdefault(key, []).append(os.path.relpath(path, root))
            sizes[key] = stat.st_size
    # Each names the folder itself, so unpacking always finds what it asks for.
    lists: list[list[str]] = [["target/debug"] for _ in range(parts)]
    totals = [0] * parts
    for key in sorted(groups, key=lambda key: (-sizes[key], groups[key])):
        smallest = totals.index(min(totals))
        lists[smallest] += groups[key]
        totals[smallest] += sizes[key]
    lists[0] += empty
    return lists


def pack(root: Path, out: Path) -> None:
    if git(root, "status", "--porcelain", "--untracked-files=no"):
        raise SystemExit("prebuilt: tracked files have changes; a pack is of a commit")
    out.mkdir(parents=True, exist_ok=True)
    commit = git(root, "rev-parse", "HEAD").decode().strip()
    (out / ABOUT).write_text(json.dumps({"commit": commit, "root": str(root)}), encoding="utf-8")
    for number, files in enumerate(split(root), start=1):
        target = out / f"{PART.format(number)}.tar.zst"
        # posix: whole dates, not only their seconds. cargo compares them.
        tar = subprocess.Popen(
            ["tar", "-C", str(root), "--create", "--format=posix", "--no-recursion",
             "--null", "--verbatim-files-from", "--files-from=-"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )
        with target.open("wb") as file:
            zstd = subprocess.Popen(["zstd", "-q", "-T0", "-3"], stdin=tar.stdout, stdout=file)
        tar.stdout.close()
        tar.stdin.write(b"".join(os.fsencode(name) + b"\0" for name in files))
        tar.stdin.close()
        if tar.wait() or zstd.wait():
            raise SystemExit(f"prebuilt: couldn't write {target}")
        log(f"{target.name}: {target.stat().st_size / 1e9:.2f} GB")


# Finding a pack


def gh(path: str) -> dict:
    result = subprocess.run(["gh", "api", path], capture_output=True, check=False)
    if result.returncode:
        raise Unusable(f"GitHub didn't answer ({result.stderr.decode(errors='replace').strip()[:200]})")
    return json.loads(result.stdout)


def made_by_main(run: dict) -> bool:
    """Whether a run built this repository's own main.

    A pack's files are programs this machine will run. Anyone can open a
    pull request from a fork whose branch is called main, so the branch's
    name alone says nothing.
    """
    return (
        run["head_branch"] == "main"
        and run["event"] in ("push", "workflow_dispatch")
        and run["conclusion"] == "success"
        and run["head_repository"]["id"] == run["repository"]["id"]
        and re.fullmatch(r"[0-9a-f]{40}", run["head_sha"]) is not None
    )


def latest(repository: str) -> tuple[str, dict, list[dict]]:
    """The newest pack still kept: its commit, what it says, and its parts."""
    runs = gh(f"repos/{repository}/actions/workflows/{WORKFLOW}/runs?branch=main&status=success&per_page=10")
    for run in filter(made_by_main, runs["workflow_runs"]):
        kept = {
            artifact["name"]: artifact
            for artifact in gh(f"repos/{repository}/actions/runs/{run['id']}/artifacts?per_page=100")["artifacts"]
            if not artifact["expired"]
        }
        wanted = [PART.format(number) for number in range(1, PARTS + 1)]
        if all(name in kept for name in [ABOUT, *wanted]):
            return run["head_sha"], kept[ABOUT], [kept[name] for name in wanted]
    raise Unusable("GitHub keeps no pack of main")


def repository_of(root: Path) -> str:
    url = git(root, "remote", "get-url", "origin").decode().strip()
    match = re.search(r"([\w.-]+/[\w.-]+?)(?:\.git)?/?$", url)
    if not match:
        raise Unusable(f"can't tell the GitHub repository from {url}")
    return match.group(1)


# Unpacking


def chunks(stream):
    while chunk := stream.read(CHUNK):
        yield chunk


def unzipped(stream):
    """The one file in a zip, read as it arrives.

    GitHub sends an artifact as a zip that says how long the file in it is
    only after the file, so the last bytes wait here until that is known.
    The workflow uploads without compression, so there is nothing to inflate.
    """
    number = lambda data, at, size: int.from_bytes(data[at:at + size], "little")
    source = chunks(stream)
    data = b""
    while len(data) < 30 or len(data) < 30 + number(data, 26, 2) + number(data, 28, 2):
        more = next(source, b"")
        if not more:
            raise Unusable("a part ended before it began")
        data += more
    if data[:4] != b"PK\x03\x04" or number(data, 8, 2) != 0:
        raise Unusable("a part isn't a zip without compression")
    data = data[30 + number(data, 26, 2) + number(data, 28, 2):]
    given = 0
    for chunk in source:
        ready = data[:-TAIL]
        given += len(ready)
        yield ready
        data = data[-TAIL:] + chunk
    # The end of a zip: an entry for each file, then a record of 22 bytes.
    end = data[-22:]
    index = data[-22 - number(end, 12, 4):-22]
    if end[:4] != b"PK\x05\x06" or index[:4] != b"PK\x01\x02" or number(end, 10, 2) != 1:
        raise Unusable("a part was cut off")
    left = number(index, 20, 4) - given
    if not 0 <= left <= len(data):
        raise Unusable("a part's length doesn't fit")
    yield data[:left]


class Hashed:
    def __init__(self, stream):
        self.stream = stream
        self.sha256 = hashlib.sha256()

    def read(self, size: int) -> bytes:
        chunk = self.stream.read(size)
        self.sha256.update(chunk)
        return chunk


def unpack(root: Path, blocks) -> None:
    """Write one part's files, taking only what is under target/debug."""
    zstd = subprocess.Popen(["zstd", "-q", "-d"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    tar = subprocess.Popen(["tar", "-C", str(root), "--extract", "target/debug"], stdin=zstd.stdout)
    zstd.stdout.close()
    try:
        for block in blocks:
            zstd.stdin.write(block)
        zstd.stdin.close()
    except BrokenPipeError:
        pass
    finally:
        if not zstd.stdin.closed:
            try:
                zstd.stdin.close()
            except BrokenPipeError:
                pass
        failed = [zstd.wait(), tar.wait()]
    if any(failed):
        raise Unusable("a part couldn't be unpacked")


def read_artifact(repository: str, artifact: dict, use):
    """Give `use` an artifact's file as it arrives, and check that all came."""
    download = subprocess.Popen(
        ["gh", "api", f"repos/{repository}/actions/artifacts/{artifact['id']}/zip"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    stream = Hashed(download.stdout)
    try:
        result = use(unzipped(stream))
    finally:
        download.stdout.close()
        status = download.wait()
    if status or f"sha256:{stream.sha256.hexdigest()}" != artifact["digest"]:
        raise Unusable(f"{artifact['name']} didn't arrive whole")
    return result


def unpack_file(root: Path, path: Path) -> None:
    with path.open("rb") as file:
        unpack(root, chunks(file))


# Dates


def set_dates(root: Path, commit: str, before: float) -> int:
    """Date the repository's files so cargo rebuilds just what differs.

    What is the same as in `commit` gets an old date. What differs gets
    `before`, the time this fetch began: a clone can be older than the pack,
    and cargo would then take a changed file for one it had already built.
    Anything dated later keeps its date: someone may be editing while a pack
    arrives. Returns how many files differ.
    """
    tracked = names(git(root, "ls-files", "-z"))
    # What was committed since, what isn't committed, and what is new here.
    changed = names(git(root, "diff", "--name-only", "--no-renames", "-z", commit, "--"))
    changed |= names(git(root, "ls-files", "--others", "--exclude-standard", "-z"))
    # A folder's date counts too: a build script can watch a whole folder.
    same_folders = {str(parent) for name in tracked for parent in Path(name).parents}
    changed_folders = {str(parent) for name in changed for parent in Path(name).parents}
    different = changed | changed_folders
    for name in tracked | same_folders | different:
        path = root / name
        date = before if name in different else OLD
        try:
            if path.lstat().st_mtime < before:
                os.utime(path, (date, date), follow_symlinks=False)
        except (FileNotFoundError, NotADirectoryError):
            pass
    return len(changed)


def have_commit(root: Path, commit: str) -> None:
    here = ["git", "-C", str(root), "cat-file", "-e", f"{commit}^{{commit}}"]
    if subprocess.run(here, capture_output=True, check=False).returncode:
        subprocess.run(
            ["git", "-C", str(root), "fetch", "-q", "--depth=1", "origin", commit],
            capture_output=True, check=False,
        )
        if subprocess.run(here, capture_output=True, check=False).returncode:
            raise Unusable(f"commit {commit[:12]} isn't in this clone")


# Fetching


def hold_target(debug: Path) -> list:
    """Take cargo's locks on an empty target/debug."""
    debug.mkdir(parents=True, exist_ok=True)
    held = []
    try:
        for name in LOCKS:
            lock = (debug / name).open("a")
            held.append(lock)
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise Unusable("cargo is already building here") from None
        if any(entry.name not in LOCKS for entry in debug.iterdir()):
            raise Unusable("target/ already has a build")
    except BaseException:
        for lock in held:
            lock.close()
        raise
    return held


def clear(debug: Path) -> None:
    for entry in debug.iterdir():
        if entry.name in LOCKS:
            continue
        if entry.is_dir() and not entry.is_symlink():
            shutil.rmtree(entry)
        else:
            entry.unlink()


def fetch(root: Path, source: Path | None) -> None:
    started = time.time()
    for tool in ("zstd", "tar") + (() if source else ("gh",)):
        if not shutil.which(tool):
            raise Unusable(f"{tool} isn't installed")
    debug = root / "target" / "debug"
    held = hold_target(debug)
    try:
        if source:
            about = json.loads((source / ABOUT).read_text(encoding="utf-8"))
            commit = about["commit"]
            jobs = [
                (unpack_file, root, source / f"{PART.format(number)}.tar.zst")
                for number in range(1, PARTS + 1)
            ]
        else:
            repository = repository_of(root)
            commit, described, artifacts = latest(repository)
            about = json.loads(read_artifact(repository, described, b"".join))
            jobs = [
                (read_artifact, repository, artifact, partial(unpack, root)) for artifact in artifacts
            ]
        if about["root"] != str(root):
            raise Unusable(f"the pack only works in {about['root']}, and this is {root}")
        have_commit(root, commit)
        if git(root, "diff", "--name-only", commit, "--", "rust-toolchain.toml"):
            raise Unusable("the pack was made with another Rust version")
        log(f"unpacking main at {commit[:12]} into target/")
        try:
            with ThreadPoolExecutor(PARTS) as pool:
                for job in [pool.submit(*job) for job in jobs]:
                    job.result()
            changed = set_dates(root, commit, started)
        except BaseException:
            clear(debug)
            raise
        log(f"ready in {time.time() - started:.0f} s; {changed} files differ from it")
    finally:
        for lock in held:
            lock.close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("pack").add_argument("out", type=Path)
    commands.add_parser("fetch").add_argument("--from", dest="source", type=Path)
    arguments = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    if arguments.command == "pack":
        pack(root, arguments.out)
        return 0
    try:
        fetch(root, arguments.source)
    except (Unusable, OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        log(f"no prebuilt copy: {error}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
