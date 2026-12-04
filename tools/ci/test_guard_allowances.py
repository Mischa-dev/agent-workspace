"""guard_allowances.py refuses an allowance that went up since the base."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parent / "guard_allowances.py"
REPOSITORY = SCRIPT.parents[2]
SERVER = "apps/server/src/structure_guards/allowances.json"
SERVER_RULES = "apps/server/src/structure_guards.rs"
WEB = "apps/web/src/structure.allowances.json"
WEB_RULES = "apps/web/src/structure.test.ts"
RATCHET = "apps/server/src/tenancy/ratchet.json"
QUERIES = "apps/server/src/spaces/conversation_query_allowlist.txt"

RULES = """
    Rule {
        id: "account_kind_checks",
        agents_rule: "rule 2, \\"No permission depends on the kind of account\\"",
        count: account_kind_checks,
    },
    Rule {
        id: "background_spawns",
        agents_rule: "rule 5, \\"State lives in PostgreSQL\\"",
        count: background_spawns,
    },
"""
WEB_RULE_SOURCE = """
  { id: "web_role_name_gates", agentsRule: 1, what: "a role name" },
  { id: "web_vendor_names", agentsRule: 8, what: "a vendor name" },
"""


class Branch:
    """A scratch repository with allowances on its base, and a branch off it."""

    def __init__(self, root):
        self.root = Path(root)
        self.git("init", "-q", "-b", "main")
        self.write(SERVER_RULES, RULES)
        self.write(WEB_RULES, WEB_RULE_SOURCE)
        self.allow(SERVER, {"account_kind_checks": {"a.rs": 2}, "background_spawns": {"b.rs": 3}})
        self.allow(WEB, {"web_role_name_gates": {"a.tsx": 1}, "web_vendor_names": {"b.tsx": 4}})
        self.allow(RATCHET, {"access/": 0, "src a-c": 2})
        self.write(QUERIES, "# why\nsearch.rs::recent | checked before\n")
        self.commit("base")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("checkout", "-q", "-b", "work")

    def git(self, *args):
        return subprocess.run(
            ["git", "-c", "user.name=ci", "-c", "user.email=ci@example.invalid", *args],
            cwd=self.root,
            check=True,
            capture_output=True,
            text=True,
        )

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def allow(self, path, allowances):
        self.write(path, json.dumps(allowances, indent=2) + "\n")

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)

    def check(self, head="HEAD"):
        return subprocess.run(
            [sys.executable, str(SCRIPT), self.base, head],
            cwd=self.root,
            capture_output=True,
            text=True,
        )


class GuardAllowancesTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.branch = Branch(temp.name)

    def test_moving_and_lowering_allowances_passes(self):
        # The same total in other files, one rule lower, one entry gone.
        self.branch.allow(
            SERVER, {"account_kind_checks": {"c.rs": 1, "d.rs": 1}, "background_spawns": {"b.rs": 1}}
        )
        self.branch.allow(RATCHET, {"access/": 0, "src a-c": 1})
        self.branch.write(QUERIES, "# why\n")
        self.branch.commit("tidy")
        result = self.branch.check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_protecting_rule_never_goes_up_even_with_a_reason(self):
        self.branch.allow(
            SERVER, {"account_kind_checks": {"a.rs": 3}, "background_spawns": {"b.rs": 3}}
        )
        self.branch.commit("one more\n\nGuard-raise: account_kind_checks: in a hurry")
        result = self.branch.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("account_kind_checks went from 2 to 3", result.stderr)
        self.assertIn("never goes up", result.stderr)

    def test_a_tidy_rule_goes_up_only_with_its_reason_in_a_commit(self):
        self.branch.allow(
            SERVER, {"account_kind_checks": {"a.rs": 2}, "background_spawns": {"b.rs": 4}}
        )
        self.branch.commit("a loop")
        refused = self.branch.check()
        self.assertEqual(refused.returncode, 1)
        self.assertIn("Guard-raise: background_spawns: <why>", refused.stderr)
        self.branch.git(
            "commit", "-q", "--allow-empty", "-m",
            "say why\n\nGuard-raise: background_spawns: the importer streams outside a job",
        )
        allowed = self.branch.check()
        self.assertEqual(allowed.returncode, 0, allowed.stderr)
        self.assertIn("the importer streams outside a job", allowed.stdout)

    def test_the_web_allowances_follow_the_same_rule(self):
        self.branch.allow(
            WEB, {"web_role_name_gates": {"a.tsx": 2}, "web_vendor_names": {"b.tsx": 5}}
        )
        self.branch.commit("more\n\nGuard-raise: web_vendor_names: a manifest fallback")
        result = self.branch.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("web_role_name_gates went from 1 to 2", result.stderr)
        self.assertNotIn("web_vendor_names went", result.stderr)

    def test_a_ratchet_and_a_list_that_only_shrinks_never_grow(self):
        self.branch.allow(RATCHET, {"access/": 1, "src a-c": 1})
        # One entry swapped for another: the same length, a new exception.
        self.branch.write(QUERIES, "# why\ninbox.rs::unread | trust me\n")
        self.branch.commit("more\n\nGuard-raise: access/: please")
        result = self.branch.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("access/ went from 0 to 1", result.stderr)
        self.assertIn("inbox.rs::unread is new", result.stderr)

    def test_the_working_tree_is_checked_before_it_is_committed(self):
        self.branch.allow(
            SERVER, {"account_kind_checks": {"a.rs": 9}, "background_spawns": {"b.rs": 3}}
        )
        result = self.branch.check("WORKTREE")
        self.assertEqual(result.returncode, 1)
        self.assertIn("account_kind_checks went from 2 to 9", result.stderr)

    def test_the_base_moving_on_does_not_fail_a_branch_that_changed_nothing(self):
        # Main lowered an allowance after this branch left it.
        self.branch.write("unrelated.txt", "work\n")
        self.branch.commit("work")
        self.branch.git("checkout", "-q", "main")
        self.branch.allow(
            SERVER, {"account_kind_checks": {"a.rs": 1}, "background_spawns": {"b.rs": 3}}
        )
        self.branch.commit("main tidied")
        self.branch.base = self.branch.git("rev-parse", "HEAD").stdout.strip()
        self.branch.git("checkout", "-q", "work")
        result = self.branch.check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_every_real_guard_names_its_rule(self):
        # The script reads each guard's AGENTS.md rule from its declaration;
        # one it can't read counts as protecting, which is the safe side, but
        # a tidy rule would then never be allowed up.
        sys.path.insert(0, str(SCRIPT.parent))
        try:
            import guard_allowances
        finally:
            sys.path.pop(0)
        numbers = guard_allowances.rule_numbers(
            (REPOSITORY / SERVER_RULES).read_text(), (REPOSITORY / WEB_RULES).read_text()
        )
        web = json.loads((REPOSITORY / WEB).read_text())
        for rule in web:
            self.assertIn(rule, numbers, f"{rule} needs agentsRule in structure.test.ts")
        server = json.loads((REPOSITORY / SERVER).read_text())
        unnumbered = sorted(rule for rule in server if rule not in numbers)
        # A1 guard G10 is no AGENTS.md rule; it never goes up.
        self.assertLessEqual(set(unnumbered), {"server_runs_agents"}, unnumbered)


if __name__ == "__main__":
    unittest.main()
