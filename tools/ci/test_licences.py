"""The repository's own licences stay what README.md says they are.

Everything is under the AGPL (LICENSE at the root) except the folders that
carry their own Apache-2.0 LICENSE: what other programs are built on. Two
things would quietly undo that promise, so they are checked: a crate with
no licence declared, and an Apache-licensed crate that depends on an
AGPL-licensed one (whoever builds on it would then be bound by the AGPL
after all).
"""

import re
import subprocess
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APACHE_FOLDERS = ["sdks", "examples", "crates/host-protocol", "crates/tls"]


def crates():
    """Each workspace crate's folder, licence and path dependencies."""
    listed = subprocess.run(
        ["git", "ls-files", "*Cargo.toml"], cwd=ROOT, capture_output=True, check=True, text=True
    ).stdout.split()
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    default = workspace["workspace"]["package"]["license"]
    found = {}
    for name in listed:
        if name == "Cargo.toml":
            continue
        manifest = tomllib.loads((ROOT / name).read_text(encoding="utf-8"))
        folder = Path(name).parent
        licence = manifest["package"].get("license")
        if isinstance(licence, dict):
            licence = default if licence.get("workspace") else None
        paths = []
        for table in ("dependencies", "build-dependencies"):
            for dependency in manifest.get(table, {}).values():
                if isinstance(dependency, dict) and "path" in dependency:
                    paths.append((ROOT / folder / dependency["path"]).resolve().relative_to(ROOT))
        found[folder] = (licence, paths)
    return found


def under_apache(folder):
    return any(folder == Path(apache) or Path(apache) in folder.parents for apache in APACHE_FOLDERS)


class Licences(unittest.TestCase):
    def test_the_licence_files_are_the_ones_named(self):
        self.assertIn(
            "GNU AFFERO GENERAL PUBLIC LICENSE", (ROOT / "LICENSE").read_text(encoding="utf-8")[:200]
        )
        for folder in APACHE_FOLDERS:
            with self.subTest(folder=folder):
                text = (ROOT / folder / "LICENSE").read_text(encoding="utf-8")
                self.assertIn("Apache License", text[:200])

    def test_every_crate_says_its_licence_and_it_matches_its_folder(self):
        for folder, (licence, _) in sorted(crates().items()):
            with self.subTest(crate=str(folder)):
                expected = "Apache-2.0" if under_apache(folder) else "AGPL-3.0-only"
                self.assertEqual(licence, expected)

    def test_an_apache_crate_depends_on_no_agpl_crate(self):
        found = crates()
        for folder, (licence, paths) in sorted(found.items()):
            if licence != "Apache-2.0":
                continue
            for dependency in paths:
                with self.subTest(crate=str(folder), dependency=str(dependency)):
                    self.assertEqual(found[dependency][0], "Apache-2.0")

    def test_the_image_carries_the_apache_text_its_notice_names(self):
        # Apache crates are built into the server, so the image needs the
        # Apache text too. Every Apache folder holds the same text, so the one
        # copy the Containerfile takes stands for all of them.
        texts = {(ROOT / folder / "LICENSE").read_bytes() for folder in APACHE_FOLDERS}
        self.assertEqual(len(texts), 1)
        containerfile = (ROOT / "deploy/container/Containerfile").read_text(encoding="utf-8")
        copied = re.search(r"^COPY (\S+/LICENSE) /app/LICENSE-APACHE-2\.0$", containerfile, re.M)
        self.assertIsNotNone(copied)
        self.assertTrue(under_apache(Path(copied.group(1)).parent))
        self.assertIn("LICENSE-APACHE-2.0", (ROOT / "NOTICE").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
