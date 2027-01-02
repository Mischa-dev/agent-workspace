"""The program that puts new builds live (deploy/redhat/agent-workspace-updater),
run against a pretend host: real folders, links, archives and HTTP, with the
app, its database and the restart played by the script below."""

import hashlib
import http.server
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tarfile
import tempfile
import threading
import time
import unittest
from unittest import mock
import urllib.parse
import zipfile

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "deploy/redhat/agent-workspace-updater"
sys.dont_write_bytecode = True
loader = importlib.machinery.SourceFileLoader("updater", str(SCRIPT))
updater = importlib.util.module_from_spec(importlib.util.spec_from_loader("updater", loader))
loader.exec_module(updater)

OLD, NEW, NEWER = "a" * 40, "b" * 40, "c" * 40

# The app as the updater meets it: `world.json` holds what its database would.
# A build is a folder whose build.json says how it behaves.
FAKE = r'''
import json, sys, pathlib, time
world_file = pathlib.Path(sys.argv[1]); what = sys.argv[2]
world = json.loads(world_file.read_text())
def save(): world_file.write_text(json.dumps(world))
def build(release): return json.loads((pathlib.Path(release) / "build.json").read_text())
def option(name): return sys.argv[sys.argv.index(name) + 1]
if what == "restart":
    release = pathlib.Path(world["install"], "current").resolve()
    world["log"].append("restart " + release.name[:1])
    if not build(release).get("stops_before_database"):
        world["database"] = sorted(set(world["database"]) | set(build(release)["migrations"]))
    save()
    if build(release).get("hangs_restart"): time.sleep(60)
    sys.exit()
if what in ("backup", "check-backup"):
    world["log"].append(what); save()
    if world.get("no_" + what): print("the disk is full", file=sys.stderr); sys.exit(1)
    pathlib.Path(sys.argv[3]).mkdir(exist_ok=True); sys.exit()
release = pathlib.Path(what); mine = build(release); rest = sys.argv[3:]
if rest == ["preflight"]:
    world["log"].append("preflight " + release.name[:1]); save()
    if mine.get("hangs_preflight"): time.sleep(60)
    if mine.get("fails_preflight"): print("ok   fine\nFAIL a migration stops on the live data"); sys.exit(1)
    sys.exit()
verb = rest[1]
if verb == "facts":
    print(json.dumps({"commit": mine["commit"],
        "pending": len(set(mine["migrations"]) - set(world["database"])),
        "unknown": len(set(world["database"]) - set(mine["migrations"])), "changed": 0})); sys.exit()
if set(world["database"]) - set(mine["migrations"]) or world.get("deaf"):
    print("the database is newer than this build", file=sys.stderr); sys.exit(1)
world["log"].append(" ".join([verb, *(rest[rest.index(n) + 1] for n in ("--step", "--outcome") if n in rest)]))
answer = {"act": "wait"}
if verb == "offer":
    world["offers"].append(json.loads(pathlib.Path(option("--file")).read_text()))
    answer = {"act": "wait", "updateId": "u1", "asks": []}
if verb == "next" and world.get("busy"):
    answer = {"act": "busy", "updateId": "u1"}
elif verb == "next" and world.get("approved"):
    offer = world.get("approves") or world["offers"][-1]; world["approved"] = False
    answer = {"act": "go", "updateId": "u1", "commit": offer["commit"], "digest": world.get("digest") or offer["digest"]}
if verb == "switch":
    world["measured"] = json.loads(pathlib.Path(option("--file")).read_text())
    answer = {"act": world.get("switch", "go"), "updateId": "u1"}
if verb == "end":
    world["ended"] = [option("--outcome"), option("--detail")]; answer = {"act": "done"}
save(); print(json.dumps(answer))
'''


class Host(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name)
        self.install = self.base / "opt"
        self.incoming = self.base / "incoming"
        self.incoming.mkdir()
        (self.base / "data").mkdir()
        fake = self.base / "fake.py"
        fake.write_text(FAKE, encoding="utf-8")
        self.world_file = self.base / "world.json"
        self.world(install=str(self.install), database=["1"], log=[], offers=[])
        old = self.install / "releases" / OLD
        (old / "web").mkdir(parents=True)
        (old / "build.json").write_text(json.dumps({"commit": OLD, "migrations": ["1"]}))
        (self.install / "current").symlink_to(old)
        self.ill = set()
        self.address = self.serve(self.app_answers)
        call = f"{sys.executable} -I {fake} {self.world_file}"
        self.settings = {
            **updater.DEFAULTS,
            "UPDATER_SOURCE": "folder",
            "UPDATER_FOLDER": str(self.incoming),
            "UPDATER_INSTALL_ROOT": str(self.install),
            "UPDATER_STATE_DIR": str(self.base / "state"),
            "UPDATER_DATA_ROOT": str(self.base / "data"),
            "UPDATER_BACKUP_ROOT": str(self.base / "backups"),
            "UPDATER_ADDRESS": self.address,
            "UPDATER_START_SECONDS": "0",
            "UPDATER_MIGRATE_SECONDS": "0",
            "UPDATER_WATCH_SECONDS": "0",
            "UPDATER_RUN": f"{call} {{release}}",
            "UPDATER_RESTART": f"{call} restart",
            "UPDATER_BACKUP": f"{call} backup {{backup}}",
            "UPDATER_BACKUP_CHECK": f"{call} check-backup {{backup}}",
        }

    def serve(self, answers):
        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                code, headers, body = answers(self)
                self.send_response(code)
                for name, value in headers.items():
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *arguments):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}"

    def app_answers(self, request):
        commit = self.live()
        if commit in self.ill:
            return 503, {}, b""
        if request.path == "/":
            return 200, {}, b"<!doctype html><html></html>"
        return 200, {}, json.dumps({"commit": commit}).encode()

    def world(self, **changes):
        world = json.loads(self.world_file.read_text()) if self.world_file.exists() else {}
        world.update(changes)
        self.world_file.write_text(json.dumps(world))
        return world

    def live(self):
        return (self.install / "current").resolve().name

    def archive(self, commit, says=None, extra=None, **build):
        """A build's archive in the folder, with its .sha256."""
        name = f"agent-workspace-{commit}-linux-arm64"
        path = self.incoming / f"{name}.tar.gz"
        files = {
            "COMMIT": (says or commit) + "\n",
            "bin/agent-workspace-server": "#!/bin/sh\n",
            "web/index.html": "<html></html>",
            "build.json": json.dumps({"commit": commit, "migrations": ["1"], **build}),
        }
        with tarfile.open(path, "w:gz") as tar:
            for file, text in files.items():
                info = tarfile.TarInfo(f"{name}/{file}")
                info.size, info.mode = len(text), 0o755 if file.startswith("bin/") else 0o644
                tar.addfile(info, io.BytesIO(text.encode()))
            if extra:
                tar.addfile(extra)
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        path.with_name(path.name + ".sha256").write_text(f"{digest}  {path.name}\n")
        return path

    def once(self, **settings):
        self.updater = updater.Updater({**self.settings, **settings}, sleep=lambda seconds: None)
        with open(self.base / "said.txt", "a", encoding="utf-8") as said:
            out, sys.stdout = sys.stdout, said
            try:
                self.updater.once()
            finally:
                sys.stdout = out
        return self.world()

    def approve(self, **settings):
        """Offers what is in the folder, then runs again with a yes."""
        self.once(**settings)
        self.world(approved=True, log=[])
        return self.once(**settings)


class PuttingLive(Host):
    def test_a_build_is_held_and_offered_and_nothing_else_happens(self):
        archive = self.archive(NEW)
        archive.with_name(archive.name + ".json").write_text(
            json.dumps({"changes": [{"commit": NEW, "title": "Faster search"}]})
        )
        world = self.once()
        offer = world["offers"][0]
        self.assertEqual(offer["commit"], NEW)
        self.assertEqual(offer["fromCommit"], OLD)
        self.assertEqual(offer["digest"], hashlib.sha256(archive.read_bytes()).hexdigest())
        self.assertEqual(offer["changes"], [{"commit": NEW, "title": "Faster search"}])
        self.assertEqual(offer["measured"]["checks"], "unknown")
        self.assertTrue(offer["measured"]["rehearsed"])
        self.assertFalse(offer["safeOnesGo"])
        self.assertEqual(world["log"], ["preflight b", "offer", "next"])
        self.assertEqual(self.live(), OLD)
        # The next minute it only asks again.
        world = self.once()
        self.assertEqual(len(world["offers"]), 1)
        self.assertEqual(world["log"][3:], ["next"])

    def test_an_approved_build_goes_live_after_a_backup_and_another_try(self):
        self.archive(NEW)
        world = self.approve()
        self.assertEqual(self.live(), NEW)
        self.assertEqual(world["ended"], ["live", ""])
        self.assertEqual(
            world["log"],
            ["next", "step backup", "backup", "check-backup", "step rehearse", "preflight b",
             "switch", "restart b", "step check", "end live"],
        )
        self.assertFalse((self.base / "state/journal.json").exists())

    def test_one_that_is_not_well_goes_back_by_itself(self):
        self.archive(NEW)
        self.ill = {NEW}
        world = self.approve()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "went_back")
        self.assertIn("after the switch: ", world["ended"][1])
        self.assertEqual(
            world["log"][-5:],
            ["restart b", "step check", "restart a", "step go_back", "end went_back"],
        )

    def test_one_that_changed_the_database_cannot_go_back(self):
        self.archive(NEW, migrations=["1", "2"])
        self.ill = {NEW}
        world = self.approve()
        self.assertEqual(world["measured"]["migrations"], 1)
        self.assertEqual(self.live(), NEW)
        self.assertEqual(world["ended"][0], "stuck")
        self.assertIn("backup", world["ended"][1])

    def test_one_that_stopped_before_its_database_change_goes_back(self):
        self.archive(NEW, migrations=["1", "2"], stops_before_database=True)
        self.ill = {NEW}
        world = self.approve()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "went_back")

    def test_without_a_backup_nothing_is_changed(self):
        for part in ("no_backup", "no_check-backup"):
            with self.subTest(part=part):
                self.archive(NEW)
                self.world(**{"no_backup": False, "no_check-backup": False, part: True})
                shutil.rmtree(self.base / "state", ignore_errors=True)
                world = self.approve()
                self.assertEqual(self.live(), OLD)
                self.assertEqual(world["ended"][0], "stopped")
                self.assertIn("the disk is full", world["ended"][1])
                self.assertNotIn("switch", world["log"])

    def test_the_app_has_the_last_word_before_the_switch(self):
        self.archive(NEW)
        self.world(switch="wait")
        world = self.approve()
        self.assertEqual(self.live(), OLD)
        self.assertNotIn("restart b", world["log"])
        self.assertNotIn("ended", world)

    def test_only_the_build_that_was_approved(self):
        self.archive(NEW)
        self.once()
        self.world(approved=True, digest="0" * 64)
        world = self.once()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "stopped")

    def test_a_build_its_own_checks_stop_is_offered_as_that(self):
        self.archive(NEW, fails_preflight=True)
        offer = self.once()["offers"][0]
        self.assertFalse(offer["measured"]["rehearsed"])
        self.assertEqual(offer["detail"], "FAIL a migration stops on the live data")

    def test_an_approved_build_starts_though_trying_a_newer_one_hangs(self):
        self.archive(NEW)
        self.once()
        approved = self.world()["offers"][0]
        # The newest one in the folder is the one looked at.
        self.archive(NEWER, hangs_preflight=True)
        found = self.incoming / f"agent-workspace-{NEWER}-linux-arm64.tar.gz"
        os.utime(found, (time.time() + 60, time.time() + 60))
        self.world(approved=True, approves=approved, log=[])
        with mock.patch.object(updater, "TRY_SECONDS", 2):
            world = self.once()
        offer = world["offers"][1]
        self.assertEqual(offer["commit"], NEWER)
        self.assertFalse(offer["measured"]["rehearsed"])
        self.assertIn("didn't finish", offer["detail"])
        self.assertEqual(self.live(), NEW)
        self.assertEqual(world["ended"], ["live", ""])

    def test_a_restart_that_hangs_is_still_checked(self):
        for ill, outcome, live in ((set(), "live", NEW), ({NEW}, "went_back", OLD)):
            with self.subTest(outcome=outcome):
                self.archive(NEW, hangs_restart=True)
                shutil.rmtree(self.base / "state", ignore_errors=True)
                self.ill = ill
                if self.live() == NEW:
                    self.updater.point_at(self.install / "releases" / OLD)
                with mock.patch.object(updater, "RESTART_SECONDS", 2):
                    world = self.approve()
                self.assertEqual(world["ended"][0], outcome)
                self.assertEqual(self.live(), live)
                self.assertFalse((self.base / "state/journal.json").exists())

    def test_nothing_starts_while_the_app_is_not_well(self):
        self.archive(NEW)
        self.ill = {OLD}
        with self.assertRaises(updater.NotYet):
            self.once()
        self.assertEqual(self.world()["log"], [])


class Interrupted(Host):
    """The host went down halfway."""

    def journal(self, phase, **more):
        self.archive(NEW, **more)
        self.once()
        self.world(log=[])
        (self.base / "state/journal.json").write_text(json.dumps({
            "format": 1, "phase": phase, "update": "u1", "commit": NEW, "migrations": 0,
            "before": str(self.install / "releases" / OLD), "beforeCommit": OLD,
            "outcome": "live", "detail": "",
        }))

    def test_before_the_switch_nothing_was_changed(self):
        self.journal("before")
        world = self.once()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "stopped")

    def test_one_that_started_and_left_no_journal_is_given_up(self):
        self.world(busy=True)
        world = self.once()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "stopped")

    def test_during_the_switch_it_finishes_it(self):
        self.journal("switch")
        world = self.once()
        self.assertEqual(self.live(), NEW)
        self.assertEqual(world["ended"][0], "live")

    def test_during_the_switch_to_one_that_fails_it_goes_back(self):
        self.journal("switch")
        self.ill = {NEW}
        world = self.once()
        self.assertEqual(self.live(), OLD)
        self.assertEqual(world["ended"][0], "went_back")

    def test_how_it_ended_is_said_until_it_is_heard(self):
        self.journal("tell")
        self.world(deaf=True)
        with self.assertRaises(updater.Problem):
            self.once()
        self.world(deaf=False)
        self.assertEqual(self.once()["ended"], ["live", ""])
        self.assertEqual(self.live(), OLD)


class Archives(Host):
    def refused(self, words):
        world = self.once()
        self.assertEqual(world["offers"], [])
        said = (self.base / "said.txt").read_text()
        self.assertIn(words, said)
        self.assertEqual([path.name for path in (self.install / "releases").iterdir()], [OLD])
        # And it isn't fetched and refused again each minute.
        self.once()
        self.assertEqual((self.base / "said.txt").read_text().count(words), 1)

    def test_not_the_file_its_digest_names(self):
        path = self.archive(NEW)
        path.write_bytes(path.read_bytes() + b"x")
        self.refused("isn't the file its .sha256 names")

    def test_made_from_another_commit(self):
        self.archive(NEW, says=NEWER)
        self.refused("wasn't made from the commit")

    def test_a_file_outside_it(self):
        self.archive(NEW, extra=tarfile.TarInfo(f"agent-workspace-{NEW}-linux-arm64/../../evil"))
        self.refused("outside itself")

    def test_a_link(self):
        link = tarfile.TarInfo(f"agent-workspace-{NEW}-linux-arm64/bin/link")
        link.type, link.linkname = tarfile.SYMTYPE, "/etc/passwd"
        self.archive(NEW, extra=link)
        self.refused("isn't a plain file")


class Keeping(Host):
    def test_it_removes_only_old_ones_it_made(self):
        by_hand = self.install / "releases" / ("d" * 40)
        by_hand.mkdir()
        backups = self.base / "backups"
        backups.mkdir()
        (backups / "predeploy-by-hand").mkdir()
        for number, commit in enumerate(("1" * 40, "2" * 40, NEW)):
            made = backups / f"update-aaaaaaa-2026010{number + 1}T000000Z"
            made.mkdir()
            updater.os.utime(made, (number + 1, number + 1))
            self.archive(commit)
            for old in self.incoming.glob("*.tar.gz*"):
                if commit not in old.name:
                    old.unlink()
            self.approve(UPDATER_KEEP="1")
            self.assertEqual(self.live(), commit)
        names = {path.name for path in (self.install / "releases").iterdir()}
        self.assertEqual(names, {OLD, "d" * 40, "2" * 40, NEW})
        left = {path.name for path in backups.iterdir()}
        self.assertIn("predeploy-by-hand", left)
        self.assertEqual(len(left), 2)


class FromGithub(Host):
    def setUp(self):
        super().setUp()
        self.checks = [{"name": "ci", "status": "completed", "conclusion": "success"}]
        self.status = {"total_count": 0, "state": "pending"}
        self.ahead = "ahead"
        self.run = {"head_sha": NEW, "head_branch": "main", "repository_id": 1, "head_repository_id": 1}
        self.seen = []
        self.commits = [
            self.commit("e", "wip", OLD),
            self.commit(NEW, "Merge pull request #7 from someone/branch\n\nFaster search", OLD, "e"),
        ]
        self.total = None
        self.storage = self.serve(self.storage_answers)
        token = self.base / "token"
        token.write_text("for-the-tests\n")
        self.settings.update(
            UPDATER_SOURCE="github",
            UPDATER_REPOSITORY="someone/app",
            UPDATER_TOKEN_FILE=str(token),
            UPDATER_GITHUB_API=self.serve(self.github_answers),
        )
        path = self.archive(NEW)
        bundle = io.BytesIO()
        with zipfile.ZipFile(bundle, "w") as inside:
            inside.write(path, path.name)
            inside.write(path.with_name(path.name + ".sha256"), path.name + ".sha256")
        self.bundle = bundle.getvalue()
        self.digest = hashlib.sha256(self.bundle).hexdigest()

    def commit(self, sha, message, *parents):
        """As the code host names one; a letter stands for a whole commit."""
        return {
            "sha": sha[0] * 40 if len(sha) == 1 else sha,
            "commit": {"message": message},
            "parents": [{"sha": each * 40 if len(each) == 1 else each} for each in parents],
        }

    def storage_answers(self, request):
        self.seen.append(("storage", request.headers.get("Authorization")))
        return 200, {}, self.bundle

    def github_answers(self, request):
        self.seen.append((request.path, request.headers.get("Authorization")))
        path, _, query = request.path.removeprefix("/repos/someone/app/").partition("?")
        page = int(urllib.parse.parse_qs(query).get("page", ["1"])[0])
        if path == "actions/artifacts/7/zip":
            return 302, {"Location": f"{self.storage}/bundle"}, b""
        answer = {
            "commits/main": {"sha": NEW},
            f"commits/{NEW}/check-runs": {"check_runs": self.checks},
            f"commits/{NEW}/status": self.status,
            "actions/artifacts": {"artifacts": [
                {"id": 7, "expired": False, "digest": f"sha256:{self.digest}", "workflow_run": self.run}
            ]},
            f"compare/{OLD}...{NEW}": {
                "status": self.ahead, "total_commits": self.total or len(self.commits),
                "html_url": "https://example.com/compare",
                "commits": self.commits[(page - 1) * 100 : page * 100],
            },
        }[path]
        return 200, {}, json.dumps(answer).encode()

    def test_a_green_build_is_offered_with_what_changed(self):
        offer = self.once()["offers"][0]
        self.assertEqual(offer["measured"]["checks"], "green")
        self.assertEqual(offer["changes"], [{"commit": NEW, "title": "Faster search"}])
        self.assertEqual(offer["codeAddress"], "https://example.com/compare")
        # The key goes to the code host and not on to its storage.
        self.assertIn(("storage", None), self.seen)
        self.assertEqual(
            {key for path, key in self.seen if path != "storage"}, {"Bearer for-the-tests"}
        )

    def listed(self):
        changes, _ = updater.Github(self.settings).changes(OLD, NEW)
        return [change["title"] for change in changes]

    def test_merges_and_squashes_in_one_release_are_all_listed(self):
        self.commits = [
            self.commit("1", "Squashed first (#1)", OLD),
            self.commit("2", "wip", OLD),
            self.commit("3", "Merge main into the branch", "2", "1"),
            self.commit("4", "Merge pull request #2 from someone/branch\n\nMerged", "1", "3"),
            self.commit(NEW, "Squashed last (#3)", "4"),
        ]
        self.assertEqual(self.listed(), ["Squashed last (#3)", "Merged", "Squashed first (#1)"])

    def test_a_release_longer_than_a_page_is_listed_whole(self):
        shas = [OLD, *(f"{number:040x}" for number in range(1, 250)), NEW]
        self.commits = [
            self.commit(sha, f"Change {sha}", before) for before, sha in zip(shas, shas[1:])
        ]
        self.assertEqual(self.listed(), [f"Change {sha}" for sha in reversed(shas[1:])])

    def test_a_list_with_something_missing_is_not_offered(self):
        self.total = 3
        with self.assertRaises(updater.Problem):
            updater.Github(self.settings).changes(OLD, NEW)
        self.assertEqual(self.once()["offers"], [])

    def test_what_counts_as_green(self):
        def one(conclusion, name="other"):
            return {"name": name, "status": "completed", "conclusion": conclusion}

        ci = one("success", "ci")
        for checks, status, said in (
            ([ci, one("skipped")], None, "green"),
            ([ci, one("failure")], None, "failed"),
            ([ci, one("cancelled")], None, "failed"),
            ([ci, one("action_required")], None, "failed"),
            ([one("success")], None, "unknown"),
            ([one("skipped", "ci")], None, "unknown"),
            ([], None, "unknown"),
            ([ci], "failure", "failed"),
            ([ci], "success", "green"),
        ):
            with self.subTest(checks=checks, status=status):
                self.checks = checks
                self.status = {"total_count": int(bool(status)), "state": status or "pending"}
                source = updater.Github(self.settings)
                self.assertEqual(source.checks(NEW), said)
        self.checks = [ci, {"name": "slow", "status": "in_progress", "conclusion": None}]
        with self.assertRaises(updater.NotYet):
            updater.Github(self.settings).checks(NEW)

    def test_what_is_not_offered(self):
        cases = {
            "a fork's build": lambda: self.run.update(head_repository_id=2),
            "another branch's build": lambda: self.run.update(head_branch="try"),
            "another commit's build": lambda: self.run.update(head_sha=NEWER),
            "an older commit": lambda: setattr(self, "ahead", "behind"),
            "another line of work": lambda: setattr(self, "ahead", "diverged"),
            "a download that isn't the one kept": lambda: setattr(self, "digest", "0" * 64),
        }
        for what, change in cases.items():
            with self.subTest(what=what):
                run, digest, self.ahead = dict(self.run), self.digest, "ahead"
                change()
                shutil.rmtree(self.base / "state", ignore_errors=True)
                self.assertEqual(self.once()["offers"], [])
                self.run, self.digest = run, digest


class Settings(unittest.TestCase):
    def test_the_example_is_read_and_asks_about_everything(self):
        settings = updater.read_settings(ROOT / "deploy/redhat/updater.env.example")
        self.assertEqual(settings["UPDATER_SAFE_WITHOUT_ASKING"], "false")

    def test_a_setting_nobody_knows_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "updater.env")
            for text in ("UPDATER_SAFE=true\n", "UPDATER_SAFE_WITHOUT_ASKING=yes\n", "nonsense\n"):
                path.write_text(text)
                with self.assertRaises(updater.Problem):
                    updater.read_settings(path)

    def test_every_command_it_runs_is_in_a_release(self):
        listed = (ROOT / "deploy/redhat/install-host-scripts.sh").read_text(encoding="utf-8")
        commands = " ".join(value for name, value in updater.DEFAULTS.items())
        for name in set(re.findall(r"/bin/(agent-workspace-[a-z-]+)", commands)):
            if name != "agent-workspace-host-maintenance":
                self.assertRegex(listed, rf"(?m)^  {name}$")
        self.assertIn("  agent-workspace-updater\n", listed)
        for user in ("deploy/redhat/deploy-release.sh", ".github/workflows/host-release.yml"):
            self.assertIn("install-host-scripts.sh", (ROOT / user).read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
