"""The prebuilt copy a cloud session starts from (tools/cloud/prebuilt.py)."""

import importlib.util
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile


SCRIPT = Path(__file__).resolve().parents[1] / "cloud" / "prebuilt.py"
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("prebuilt", SCRIPT)
prebuilt = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prebuilt)

HOUR = 3600


class Repository(unittest.TestCase):
    """A small repository with a commit and something in target/debug."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name)
        self.root = self.base / "repo"
        self.root.mkdir()
        for name in ("src/a.rs", "src/b.rs", "other/c.rs", "rust-toolchain.toml"):
            self.write(name, name)
        self.write(".gitignore", "target/\n")
        self.git("init", "-q")
        self.commit = self.save()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def git(self, *args):
        return subprocess.run(
            ["git", "-C", str(self.root), "-c", "user.name=t", "-c", "user.email=t@example.com",
             "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", *args],
            check=True, capture_output=True, text=True,
        ).stdout.strip()

    def save(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def date(self, name):
        return (self.root / name).stat().st_mtime


class DateTests(Repository):
    def age_everything(self, date):
        for folder, _, files in os.walk(self.root):
            for name in [*files, "."]:
                os.utime(Path(folder) / name, (date, date))

    def test_only_what_differs_is_newer_than_the_pack(self):
        self.write("src/b.rs", "committed since")
        self.write("other/new.rs", "added since")
        self.save()
        self.write("src/a.rs", "edited, not committed")
        self.write("src/untracked.rs", "not added yet")
        # The clone is older than the pack: its own dates would make cargo
        # take the changed files for ones it had already built.
        now = time.time()
        self.age_everything(now - 2 * HOUR)
        packed = now - HOUR
        prebuilt.set_dates(self.root, self.commit, now)
        for name in ("src/a.rs", "src/b.rs", "src/untracked.rs", "other/new.rs", "src", "other"):
            self.assertGreater(self.date(name), packed, name)
        for name in ("other/c.rs", "rust-toolchain.toml"):
            self.assertLess(self.date(name), packed, name)

    def test_a_removed_file_makes_its_folder_new(self):
        (self.root / "src/a.rs").unlink()
        now = time.time()
        self.age_everything(now - 2 * HOUR)
        prebuilt.set_dates(self.root, self.commit, now)
        self.assertGreater(self.date("src"), now - HOUR)
        self.assertLess(self.date("other"), now - HOUR)

    def test_a_file_saved_while_the_pack_arrives_stays_new(self):
        before = time.time() - 10
        prebuilt.set_dates(self.root, self.commit, before)
        self.assertGreater(self.date("src/a.rs"), before)


@unittest.skipUnless(shutil.which("zstd"), "needs zstd")
class PackTests(Repository):
    def setUp(self):
        super().setUp()
        self.write("target/debug/deps/big.rlib", "x" * 5000)
        self.write("target/debug/deps/small.d", "y")
        self.write("target/debug/.cargo-lock", "")
        (self.root / "target/debug/build/empty").mkdir(parents=True)
        os.link(self.root / "target/debug/deps/big.rlib", self.root / "target/debug/libbig.rlib")
        os.utime(self.root / "target/debug/deps/small.d", ns=(1_700_000_000_123_456_789,) * 2)
        self.out = self.base / "out"
        prebuilt.pack(self.root, self.out)

    def debug(self):
        return self.root / "target" / "debug"

    def test_a_pack_comes_back_as_it_was(self):
        shutil.rmtree(self.root / "target")
        prebuilt.fetch(self.root, self.out)
        big = self.debug() / "deps/big.rlib"
        self.assertEqual(big.read_text(), "x" * 5000)
        self.assertTrue(big.samefile(self.debug() / "libbig.rlib"))
        self.assertEqual((self.debug() / "deps/small.d").stat().st_mtime_ns, 1_700_000_000_123_456_789)
        self.assertTrue((self.debug() / "build/empty").is_dir())
        self.assertLess(self.date("src/a.rs"), 1_700_000_000)

    def test_an_existing_build_is_left_alone(self):
        self.write("target/debug/deps/small.d", "mine")
        with self.assertRaisesRegex(prebuilt.Unusable, "already has a build"):
            prebuilt.fetch(self.root, self.out)
        self.assertEqual((self.debug() / "deps/small.d").read_text(), "mine")

    def test_a_broken_part_leaves_nothing_behind(self):
        shutil.rmtree(self.root / "target")
        part = self.out / "prebuilt-1.tar.zst"
        part.write_bytes(part.read_bytes()[:-20])
        with self.assertRaises(prebuilt.Unusable):
            prebuilt.fetch(self.root, self.out)
        self.assertEqual({entry.name for entry in self.debug().iterdir()}, set(prebuilt.LOCKS))

    def test_another_rust_version_is_refused(self):
        shutil.rmtree(self.root / "target")
        self.write("rust-toolchain.toml", "newer")
        with self.assertRaisesRegex(prebuilt.Unusable, "Rust version"):
            prebuilt.fetch(self.root, self.out)

    def test_another_folder_is_refused(self):
        shutil.rmtree(self.root / "target")
        moved = self.root.rename(self.base / "elsewhere")
        with self.assertRaisesRegex(prebuilt.Unusable, "only works in"):
            prebuilt.fetch(moved, self.out)

    def test_a_running_cargo_is_not_disturbed(self):
        shutil.rmtree(self.root / "target")
        held = prebuilt.hold_target(self.debug())
        self.addCleanup(lambda: [lock.close() for lock in held])
        with self.assertRaisesRegex(prebuilt.Unusable, "already building"):
            prebuilt.fetch(self.root, self.out)


class DownloadTests(unittest.TestCase):
    def zipped(self, data):
        # As GitHub writes one: not compressed, sizes only after the file.
        class Unseekable(io.BytesIO):
            def seekable(self):
                return False

            def seek(self, *_):
                raise OSError

            def tell(self):
                raise OSError

        out = Unseekable()
        with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as archive:
            archive.writestr("prebuilt-1.tar.zst", data)
        return out.getvalue()

    def test_a_zip_is_read_as_it_arrives(self):
        for size in (1, prebuilt.TAIL, prebuilt.CHUNK - 40, prebuilt.CHUNK, 3 * prebuilt.CHUNK + 17):
            with self.subTest(size=size):
                data = os.urandom(size)
                self.assertEqual(b"".join(prebuilt.unzipped(io.BytesIO(self.zipped(data)))), data)

    def test_a_cut_off_zip_is_noticed(self):
        whole = self.zipped(os.urandom(3 * prebuilt.CHUNK))
        for size in (10, len(whole) // 2):
            with self.subTest(size=size), self.assertRaises(prebuilt.Unusable):
                list(prebuilt.unzipped(io.BytesIO(whole[:size])))


class SourceTests(unittest.TestCase):
    """A pack holds programs this machine runs, so only main's own count."""

    RUN = {
        "head_branch": "main", "event": "push", "conclusion": "success", "head_sha": "a" * 40,
        "head_repository": {"id": 1}, "repository": {"id": 1},
    }

    def test_main_counts(self):
        self.assertTrue(prebuilt.made_by_main(self.RUN))

    def test_nothing_else_does(self):
        for change in (
            {"head_repository": {"id": 2}},
            {"event": "pull_request"},
            {"head_branch": "other"},
            {"conclusion": "failure"},
            {"head_sha": "--upload-pack=x"},
        ):
            with self.subTest(change=change):
                self.assertFalse(prebuilt.made_by_main({**self.RUN, **change}))


class WorkflowTests(unittest.TestCase):
    def test_the_workflow_uploads_every_part(self):
        workflow = (SCRIPT.parents[2] / ".github/workflows/prebuilt.yml").read_text(encoding="utf-8")
        for number in range(1, prebuilt.PARTS + 1):
            self.assertIn(f"name: {prebuilt.PART.format(number)}\n", workflow)
        self.assertIn(f"name: {prebuilt.ABOUT}\n", workflow)


if __name__ == "__main__":
    unittest.main()
