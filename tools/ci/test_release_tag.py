"""The release tag check (tools/release/check_tag.py): an image is only
published under a tag that matches the version the server reports and has
its section in the changelog.
"""

import importlib.util
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "check_tag", ROOT / "tools" / "release" / "check_tag.py"
)
check_tag = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check_tag)

CARGO = '[workspace]\nmembers = []\n\n[workspace.package]\nedition = "2024"\nversion = "0.2.0"\n\n[workspace.dependencies]\nserde = { version = "1.0.0" }\n'


class ReleaseTag(unittest.TestCase):
    def test_a_matching_tag_with_its_section_passes(self):
        self.assertEqual(check_tag.problems("v0.2.0", CARGO, "## 0.2.0 (2027-01-05)\n"), [])

    def test_the_tag_must_match_the_version(self):
        for tag in ("v0.2.1", "0.2.0", "v0.2.0-alpha.1"):
            with self.subTest(tag=tag):
                self.assertEqual(len(check_tag.problems(tag, CARGO, "## 0.2.0\n")), 1)

    def test_the_changelog_must_have_the_released_section(self):
        self.assertEqual(len(check_tag.problems("v0.2.0", CARGO, "## 0.20.0\n")), 1)
        self.assertEqual(
            len(check_tag.problems("v0.2.0", CARGO, "## 0.2.0 (not released yet)\n")), 1
        )

    def test_the_notes_are_the_section_alone(self):
        changelog = "# Changelog\n\n## 0.2.0 (2027-01-05)\n\n- Second.\n\n## 0.1.0 (2026-12-10)\n\n- First.\n"
        self.assertEqual(check_tag.notes("0.2.0", changelog), "- Second.\n")
        self.assertEqual(check_tag.notes("0.1.0", changelog), "- First.\n")
        self.assertEqual(check_tag.notes("0.3.0", changelog), "")

    def test_the_tree_has_a_workspace_version(self):
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertRegex(check_tag.workspace_version(cargo) or "", r"^\d+\.\d+\.\d+")

    def test_the_feed_names_no_release_newer_than_the_tree(self):
        """docs/release-feed.json is what running servers read to hear of a
        release; it follows a release and never runs ahead of one."""

        def numbers(version):
            return tuple(int(part) for part in version.split("-")[0].split("."))

        feed = json.loads((ROOT / "docs" / "release-feed.json").read_text(encoding="utf-8"))
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertRegex(feed["latest"], r"^\d+\.\d+\.\d+$")
        self.assertLessEqual(numbers(feed["latest"]), numbers(check_tag.workspace_version(cargo)))


if __name__ == "__main__":
    unittest.main()
