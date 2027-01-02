"""Exercise CI area validation without running toolchains or contacting hosts."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


CI_DIR = Path(__file__).resolve().parent


class AreaValidationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.calls = self.root / "calls"
        self.env = {
            "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}",
            "HOME": str(self.root),
            "LC_ALL": "C",
            "CI_TEST_CALLS": str(self.calls),
            "CI_DATABASE_BASE": "postgres://ci-test",
            "CI_RUN_ID": "area-test",
            "PLAYWRIGHT_CHROMIUM_EXECUTABLE": str(self.root / "chromium"),
        }
        # Fail immediately if validation reaches scheduling or repository work.
        for name in ("nice", "git", "ssh", "rsync"):
            self.stub(self.bin / name, status=97)
        for name in ("cargo", "rustup", "rustfmt", "node", "pnpm", "python3", "psql", "createdb", "dropdb"):
            self.stub(self.bin / name)
        self.stub(self.root / "tools" / "verify-self-hosted-guide.sh")
        self.stub(self.root / "tools" / "ci" / "test_admission.sh")
        self.stub(self.root / "tools" / "ci" / "test_pinned_node.sh")
        self.stub(self.root / "tools" / "db" / "schema-snapshot.sh")
        self.stub(self.root / "target" / "debug" / "agent-workspace-server")
        # Keep combined checks sequential for deterministic call logs.
        self.stub(self.bin / "nproc", output="4")

    def stub(self, path, status=0, output=""):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            '#!/bin/sh\n'
            # One write a call: the e2e lanes make theirs at the same time.
            'printf "%s%s\\n" "${0##*/}" "$(printf " %s" "$@")" >> "$CI_TEST_CALLS"\n'
            f'printf "%s" "{output}"\n'
            f'exit {status}\n'
        )
        path.chmod(0o755)

    def run_script(self, name, args, scoped=False):
        self.calls.write_text("")
        env = dict(self.env)
        if scoped:
            env["CI_SCOPED"] = "1"
        result = subprocess.run(
            ["bash", str(CI_DIR / name), *args],
            cwd=self.root,
            env=env,
            text=True,
            capture_output=True,
            timeout=10,
        )
        return result, self.calls.read_text().splitlines()

    def test_invalid_areas_fail_before_side_effects(self):
        for areas in ("rst", "rust,rst", "", "rust,,web", "rust,"):
            for name, args in (
                ("checks.sh", [areas]),
                ("run.sh", ["--areas", areas]),
            ):
                with self.subTest(script=name, areas=areas):
                    result, calls = self.run_script(name, args)
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    self.assertNotIn("All checks passed", result.stdout)
                    self.assertEqual(calls, [], "invalid input reached external tooling")

    def test_checks_dispatch_documented_areas_and_default(self):
        for args, rust, web in (
            ([], True, True),
            (["rust,web"], True, True),
            (["rust"], True, False),
            (["web"], False, True),
        ):
            with self.subTest(args=args):
                result, calls = self.run_script("checks.sh", args, scoped=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("All checks passed", result.stdout)
                self.assertEqual("cargo fmt --check" in calls, rust)
                self.assertEqual(any(c.startswith("rustfmt --check") for c in calls), rust)
                self.assertEqual(any(c.split() == ["test_admission.sh"] for c in calls), rust)
                self.assertEqual(any(c.split() == ["test_pinned_node.sh"] for c in calls), rust)
                self.assertEqual("cargo nextest run --workspace --profile ci" in calls, rust)
                self.assertEqual(any(c.split() == ["schema-snapshot.sh"] for c in calls), rust)
                self.assertEqual("pnpm lint" in calls, web)
                self.assertEqual("pnpm build" in calls, web)
                # The browser smoke tests drive the server too, so they run
                # for a change on either side.
                self.assertIn("pnpm install --frozen-lockfile --reporter=silent", calls)
                self.assertIn("pnpm test:e2e", calls)

    def test_parts_split_the_checks_without_losing_one(self):
        """GitHub's parallel jobs (CI_PART) run between them what one run does."""
        self.env["CI_NEXTEST_ARCHIVE"] = str(self.root / "archive.tar.zst")
        nextest = self.root / ".cargo" / "bin" / "cargo-nextest"
        self.stub(nextest)
        parts = {}
        for part, shard in (
            ("lint", None),
            ("server-build", None),
            ("rust-unit", None),
            ("rust-build", None),
            ("rust-tests", "2/4"),
            ("web", None),
            ("e2e", "1/3"),
        ):
            self.env["CI_PART"] = part
            if shard:
                self.env["CI_SHARD"] = shard
            else:
                self.env.pop("CI_SHARD", None)
            with self.subTest(part=part):
                result, calls = self.run_script("checks.sh", ["rust,web"], scoped=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("All checks passed", result.stdout)
                parts[part] = calls

        lint, server, unit, build, tests, web, e2e = (
            parts[p]
            for p in ("lint", "server-build", "rust-unit", "rust-build", "rust-tests", "web", "e2e")
        )
        self.assertIn("cargo fmt --check", lint)
        self.assertTrue(any(c.startswith("rustfmt --check") for c in lint))
        self.assertIn("cargo clippy --workspace --all-targets --all-features -- -D warnings", lint)
        self.assertIn("cargo deny check", lint)
        # The unit tests in one part and every other test in the archive are
        # together what `cargo nextest run --workspace` runs: cargo's kinds of
        # target it takes tests from are the library, binaries and tests.
        self.assertIn("cargo nextest run --workspace --lib --profile ci", unit)
        self.assertTrue(any(c.startswith("createdb ") for c in unit), unit)
        self.assertTrue(any(c.split() == ["schema-snapshot.sh"] for c in unit))
        the_rest = "--workspace --bins --test *"
        self.assertIn(
            f"cargo nextest archive {the_rest} --archive-file {self.env['CI_NEXTEST_ARCHIVE']}",
            build,
        )
        self.assertIn(f"cargo nextest list {the_rest} --message-format json", build)
        self.assertIn("cargo test --workspace --doc --quiet", build)
        # Each builds the server one way only: a second in the same job
        # compiles it again from the start.
        binary = "cargo build -p agent-workspace-server --bin agent-workspace-server"
        self.assertEqual([c for c in server if c.startswith("cargo")], [binary])
        self.assertFalse(any(c.startswith("cargo build") for c in unit + build), unit + build)
        self.assertFalse(any("--lib" in c for c in build), build)
        run = [c for c in tests if c.startswith("cargo-nextest nextest run")]
        self.assertEqual(len(run), 1, tests)
        self.assertIn(f"--archive-file {self.env['CI_NEXTEST_ARCHIVE']}", run[0])
        # The slice's tests are chosen by time (rust_shard.py) from the list
        # rust-build made, then run as one filter.
        self.assertTrue(
            any(c.startswith("python3 -I tools/ci/rust_shard.py 2/4 tools/ci/rust-test-times.tsv") for c in tests),
            tests,
        )
        self.assertIn(" -E ", run[0])
        self.assertIn("--profile ci", run[0])
        self.assertTrue(any(c.startswith("createdb ") for c in tests), tests)
        for call in ("pnpm lint", "pnpm typecheck", "pnpm test", "pnpm build"):
            self.assertIn(call, web)
        # The shard's tests are listed, dealt out (e2e_shard.py) and run from
        # that list, against the app as built.
        self.assertIn("pnpm --filter @agent-workspace/web exec vite build", e2e)
        self.assertIn("pnpm --filter @agent-workspace/web exec playwright test --list --reporter=json", e2e)
        self.assertTrue(any(c.startswith("python3 -I tools/ci/e2e_shard.py 1/3 tools/ci/e2e-test-times.tsv") for c in e2e), e2e)
        self.assertTrue(
            any(c.startswith("pnpm --filter @agent-workspace/web exec playwright test --test-list ") for c in e2e),
            e2e,
        )
        # Each part runs only its own checks: no cargo build in the e2e or web
        # jobs, no browser in the others, no tests run twice.
        self.assertFalse(any(c.startswith("cargo") for c in web + e2e), web + e2e)
        for calls in (lint, server, unit, build, tests, web):
            self.assertFalse(any("playwright" in c or "test:e2e" in c for c in calls))
        self.assertNotIn("cargo nextest run --workspace --profile ci", sum(parts.values(), []))

    def test_lanes_split_a_shard_and_a_failed_one_fails_the_part(self):
        self.env.update(CI_PART="e2e", CI_SHARD="2/3", CI_E2E_LANES="2")
        result, calls = self.run_script("checks.sh", ["rust,web"], scoped=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        dealt = sorted(c.split()[3] for c in calls if "e2e_shard.py" in c)
        self.assertEqual(dealt, ["3/6", "4/6"])
        # One lane's failure is enough, whichever ends last.
        for failing in ("3/6", "4/6"):
            with self.subTest(failing=failing):
                (self.bin / "python3").write_text(f'#!/bin/sh\n[ "$3" != {failing} ]\n')
                result, _ = self.run_script("checks.sh", ["rust,web"], scoped=True)
                self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertNotIn("All checks passed", result.stdout)

    def test_invalid_part_or_shard_fails_before_side_effects(self):
        for name, value in (("CI_PART", "rust"), ("CI_SHARD", "1of4"), ("CI_SHARD", "0/4"), ("CI_E2E_LANES", "0")):
            env = {name: value}
            with self.subTest(**env):
                self.env.update(env)
                result, calls = self.run_script("checks.sh", ["rust,web"])
                del self.env[name]
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertEqual(calls, [])

    def test_browser_smoke_fails_in_ci_instead_of_skipping(self):
        del self.env["PLAYWRIGHT_CHROMIUM_EXECUTABLE"]
        result, calls = self.run_script("checks.sh", ["web"], scoped=True)
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Browser smoke tests can't run: no Chromium", result.stdout + result.stderr)
        self.assertNotIn("All checks passed", result.stdout)
        self.assertNotIn("pnpm test:e2e", calls)

        # Outside a CI run, a missing browser is a skip with a note.
        del self.env["CI_RUN_ID"]
        result, calls = self.run_script("checks.sh", ["web"], scoped=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Skipping browser smoke tests: no Chromium", result.stdout)
        self.assertIn("All checks passed", result.stdout)

    def test_node_check_failure_stops_before_dependency_install(self):
        self.stub(self.bin / "node", status=97)
        result, calls = self.run_script("checks.sh", ["web"], scoped=True)
        self.assertEqual(result.returncode, 97, result.stdout + result.stderr)
        self.assertIn("Node version failed", result.stdout)
        self.assertFalse(any(call.startswith("pnpm ") for call in calls))

    def test_host_on_the_pinned_node_fetches_nothing(self):
        (self.root / ".node-version").write_text("24.22.1\n")
        self.stub(self.bin / "node", output="v24.22.1")
        self.stub(self.bin / "curl", status=97)
        result, calls = self.run_script("checks.sh", ["web"], scoped=True)
        self.assertFalse(any(call.startswith("curl ") for call in calls), calls)
        self.assertNotIn("Node toolchain failed", result.stdout)

    def test_host_on_another_node_fetches_the_pin_or_stops(self):
        (self.root / ".node-version").write_text("24.22.1\n")
        self.stub(self.bin / "node", output="v22.22.2")
        self.stub(self.bin / "curl", status=22)
        result, calls = self.run_script("checks.sh", ["web"], scoped=True)
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Node toolchain failed", result.stdout)
        self.assertTrue(any("nodejs.org/dist/v24.22.1/" in call for call in calls), calls)
        self.assertFalse(any(call.startswith("pnpm ") for call in calls))

    def test_runner_accepts_documented_areas_and_default(self):
        for args in ([], ["--areas", "rust,web"], ["--areas", "rust"], ["--areas", "web"]):
            with self.subTest(args=args):
                result, calls = self.run_script("run.sh", args)
                self.assertEqual(result.returncode, 97, result.stdout + result.stderr)
                self.assertEqual(calls, ["git rev-parse --show-toplevel"])


if __name__ == "__main__":
    unittest.main()

