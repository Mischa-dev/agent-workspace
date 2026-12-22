"""Hermes. It keeps its own gateway running and answers messages through its
Agent Workspace plugin, so the link signs its profiles in and looks after the
plugin rather than holding conversations itself. Every profile is an agent of
its own."""

from __future__ import annotations

import hashlib
import json
import os
import pkgutil
import re
import shlex
import shutil
import subprocess
import tempfile
import threading
import time
import urllib.parse
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping, Optional

from ..process import ProgramError, child_environment
from ..state import read_json, write_json
from .base import Found, Program, ask_program, short, version_in, which

ANSWER = "agent-workspace-answer:"
FOLDER = "agent-workspace"
#: Written beside the plugin, so its version is known without Hermes.
MARK = "installed-by-link.json"
PLUGIN_NAME = "agent-workspace-platform"
#: The plugin with the runner it needs, which it finds before any older copy
#: in Hermes's environment.
ENTRY = '''"""Agent Workspace for Hermes, put here by the computer's link. Its files are
replaced when the plugin is updated."""

import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "vendor"))

from .adapter import register  # noqa: E402

__all__ = ["register"]
'''
PLUGIN_FILES = ("adapter.py", "plugin.yaml")
RUNNER_FILES = ("__init__.py", "channel.py", "reading.py")


@dataclass
class Profile:
    reference: str
    name: str
    home: Path


def plugin_files() -> dict[str, str]:
    """The plugin this link carries, by path."""
    files = {"__init__.py": ENTRY}
    for name in PLUGIN_FILES:
        files[name] = _carried("hermes_plugin", name)
    for name in RUNNER_FILES:
        files[f"vendor/agent_workspace_runner/{name}"] = _carried("agent_workspace_runner", name)
    return files


def _carried(folder: str, name: str) -> str:
    """A file of the link's own archive, or of the repository it runs from."""
    loader: Any = getattr(__spec__, "loader", None)
    archive = getattr(loader, "archive", None)
    if archive:
        return loader.get_data(os.path.join(archive, folder, name)).decode()
    root = Path(__file__).resolve().parents[4]
    source = {"hermes_plugin": "sdks/adapters/hermes", "agent_workspace_runner": "sdks/runner-python/agent_workspace_runner"}
    return (root / source[folder] / name).read_text(encoding="utf-8")


def plugin_version(files: Mapping[str, str]) -> str:
    counted = hashlib.sha256()
    for name in sorted(files):
        counted.update(name.encode() + b"\0" + files[name].encode() + b"\0")
    return counted.hexdigest()[:12]


def python_of(command: str) -> Optional[str]:
    """The Python Hermes runs with, read from the script that starts it,
    through the wrappers package managers put around it."""
    path = os.path.realpath(command)
    for _ in range(5):
        try:
            with open(path, "rb") as file:
                head = file.read(16_384)
        except OSError:
            return None
        if not head.startswith(b"#!"):
            # A compiled wrapper names what it runs in its data.
            named = re.search(rb"(/[\w./+-]*?/bin/\.?hermes[\w.-]*wrapped)", head) or re.search(
                rb"(/[\w./+-]*/bin/\.hermes[\w.-]*wrapped)", _whole(path)
            )
            if not named or os.path.realpath(named.group(1).decode()) == path:
                return None
            path = os.path.realpath(named.group(1).decode())
            continue
        text = head.decode("utf-8", "replace")
        words = shlex.split(text.splitlines()[0][2:])
        interpreter = words[-1] if words and os.path.basename(words[0]) == "env" else (words[0] if words else "")
        if "python" in os.path.basename(interpreter):
            return interpreter if os.path.isabs(interpreter) else shutil.which(interpreter)
        # A shell script that starts it: `exec …/python …` or another script.
        python = re.search(r"[\"']?(/[^\s\"']*/bin/python[\d.]*)", text)
        if python:
            return python.group(1)
        following = next(
            (word for word in re.findall(r"[\"']?(/[^\s\"'$]*hermes[^\s\"'$]*)", text) if os.path.isfile(word) and os.path.realpath(word) != path),
            None,
        )
        if not following:
            return None
        path = os.path.realpath(following)
    return None


def _whole(path: str) -> bytes:
    try:
        return Path(path).read_bytes() if os.path.getsize(path) < 4 * 1024 * 1024 else b""
    except OSError:
        return b""


class Hermes(Program):
    id = "hermes"
    title = "Hermes"
    #: It runs by itself; the link only signs it in and looks after it.
    runs_itself = True

    def __init__(self) -> None:
        self._changing = threading.Lock()

    def find(self) -> Optional[Found]:
        path = which("hermes")
        if not path:
            return None
        version = version_in(ask_program([path, "--version"], timeout=40))
        if not version:
            return Found(path, problem="It doesn't start. Run hermes on that computer to see why.")
        python = python_of(path)
        if not python:
            return Found(path, version, "Its Python wasn't found, so it can't be set up from here.")
        return Found(path, version, more={"python": python})

    # ---------------------------------------------------------- its profiles

    @staticmethod
    def root() -> Path:
        given = os.environ.get("HERMES_HOME")
        root = Path(given).expanduser() if given else Path.home() / ".hermes"
        # Started from inside a profile: the profiles are beside it.
        return root.parent.parent if root.parent.name == "profiles" else root

    def profiles(self) -> list[Profile]:
        root = self.root()
        found = [Profile("hermes:default", "Hermes", root)] if root.is_dir() else []
        folder = root / "profiles"
        if folder.is_dir():
            for entry in sorted(folder.iterdir()):
                if entry.is_dir() and re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", entry.name):
                    found.append(Profile(f"hermes:{entry.name}", entry.name.replace("-", " ").replace("_", " ").capitalize(), entry))
        return found

    def profile(self, reference: str) -> Profile:
        found = next((profile for profile in self.profiles() if profile.reference == reference), None)
        if not found:
            raise ProgramError("That Hermes profile isn't on this computer any more.")
        return found

    def ask(self, found: Found, profile: Profile, question: str, timeout: float = 60, **asked: Any) -> dict[str, Any]:
        """One question to Hermes's own code, in this profile."""
        python = found.more.get("python")
        if not python:
            raise ProgramError(found.problem or "Hermes can't be reached on this computer.")
        source = pkgutil.get_data(__package__, "hermes_side.py")
        assert source is not None
        with tempfile.TemporaryDirectory(prefix="agent-workspace-") as folder:
            script = Path(folder) / "ask_hermes.py"
            script.write_bytes(source)
            try:
                done = subprocess.run(
                    [python, str(script)],
                    input=json.dumps({"ask": question, **asked}).encode(),
                    capture_output=True,
                    timeout=timeout,
                    env=self._environment(profile),
                    cwd=str(profile.home),
                    check=False,
                )
            except subprocess.TimeoutExpired:
                raise ProgramError("Hermes took too long to answer. Try again.") from None
            except OSError as error:
                raise ProgramError(f"Hermes couldn't be started: {error.strerror}.") from None
        line = next(
            (line for line in reversed(done.stdout.decode("utf-8", "replace").splitlines()) if line.startswith(ANSWER)), None
        )
        if line is None:
            said = done.stderr.decode("utf-8", "replace").strip().splitlines()
            raise ProgramError(f"Hermes couldn't answer. {short(said[-1]) if said else ''}".strip())
        value = json.loads(line[len(ANSWER) :])
        if "answer" in value:
            return value["answer"]
        raise ProgramError(value.get("refused") or f"Hermes couldn't do that. {value.get('failed') or ''}".strip())

    @staticmethod
    def _environment(profile: Profile) -> dict[str, str]:
        environment = child_environment({"HERMES_HOME": str(profile.home)})
        environment.pop("_HERMES_GATEWAY", None)
        environment.pop("PYTHONPATH", None)
        environment.pop("PYTHONHOME", None)
        return environment

    # ------------------------------------------------------------ the plugin

    def _plugin_folder(self, profile: Profile) -> Path:
        """Where the plugin is, under whatever name it was put there, or where
        it goes."""
        plugins = profile.home / "plugins"
        if plugins.is_dir():
            for entry in sorted(plugins.iterdir()):
                try:
                    if re.search(rf"^name:\s*{PLUGIN_NAME}\s*$", (entry / "plugin.yaml").read_text(encoding="utf-8"), re.M):
                        return entry
                except (OSError, UnicodeDecodeError):
                    continue
        return plugins / FOLDER

    def plugin(self, profile: Profile, managed: Optional[str] = None) -> dict[str, Any]:
        """``state``: missing, current, old, or elsewhere (its files are
        someone else's to change)."""
        files = plugin_files()
        latest, folder = plugin_version(files), self._plugin_folder(profile)
        there = (folder / "plugin.yaml").exists()
        if there:
            same = all(_text(folder / name) == text for name, text in files.items() if name in PLUGIN_FILES)
            writable = not managed and not folder.is_symlink() and os.access(os.path.realpath(folder), os.W_OK)
            state = "current" if same else ("old" if writable else "elsewhere")
        else:
            state = "missing" if not managed else "elsewhere"
        return {
            "state": state,
            "latest": latest,
            "version": read_json(folder / MARK).get("version") or (latest if there and state == "current" else None),
            "managedBy": managed,
        }

    def install_plugin(self, profile: Profile, keep: Path) -> bool:
        """Puts the carried plugin in place. Returns whether anything changed.
        What was there is kept in ``keep``, once."""
        files = plugin_files()
        folder = self._plugin_folder(profile)
        if folder.is_symlink():
            raise ProgramError("The plugin's folder is a link to files kept elsewhere, so it is updated there.")
        mark = {"version": plugin_version(files)}
        if read_json(folder / MARK) == mark and all(_text(folder / name) == text for name, text in files.items()):
            return False
        folder.parent.mkdir(parents=True, exist_ok=True)
        new = Path(tempfile.mkdtemp(prefix=".agent-workspace-", dir=str(profile.home)))
        try:
            for name, text in files.items():
                path = new / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            write_json(new / MARK, mark)
            os.chmod(new, 0o755)
            if folder.exists():
                if keep.exists():
                    shutil.rmtree(keep)
                keep.parent.mkdir(parents=True, exist_ok=True)
                shutil.move(str(folder), str(keep))
            os.replace(new, folder)
        except OSError as error:
            shutil.rmtree(new, ignore_errors=True)
            if not folder.exists() and keep.exists():
                shutil.move(str(keep), str(folder))
            raise ProgramError(f"The plugin couldn't be put in place: {error.strerror}.") from None
        return True

    # ----------------------------------------------------------- its gateway

    def gateway(self, found: Found, profile: Profile, what: str) -> bool:
        """Starts, restarts or stops the profile's gateway. It is a service
        where Hermes can make it one; elsewhere (a container, WSL) the link
        keeps it running, and the answer is ``True``."""
        service = self.ask(found, profile, "profile").get("service")
        if what == "stop":
            self._gateway_step(found, profile, "stop")
            return False
        if service:
            trouble = self._gateway_step(found, profile, what)
            if trouble is None and self._up(found, profile):
                return False
            raise ProgramError(f"Hermes couldn't {what} its gateway. {trouble or ''}".strip())
        if what == "restart":
            # Without a service, Hermes's own restart would stay in front.
            self._gateway_step(found, profile, "stop")
        elif self._gateway_step(found, profile, "install", "--start-now", "--start-on-login") is None and self._up(found, profile):
            return False
        self._run_gateway(found, profile, what)
        return True

    def _gateway_step(self, found: Found, profile: Profile, *step: str) -> Optional[str]:
        """Has Hermes do one thing with its gateway; what it said when it
        couldn't."""
        try:
            done = subprocess.run(
                [found.path, "gateway", *step],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                # A restart waits for the turns that are running.
                timeout=300,
                env=self._environment(profile),
                cwd=str(profile.home),
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired):
            return "It took too long."
        if done.returncode == 0:
            return None
        lines = (done.stderr + b"\n" + done.stdout).decode("utf-8", "replace").strip().splitlines()
        return short(lines[-1]) if lines else ""

    def _run_gateway(self, found: Found, profile: Profile, what: str) -> None:
        """Runs the gateway in the background, apart from the link."""
        with tempfile.TemporaryFile() as said:
            try:
                running = subprocess.Popen(
                    [found.path, "gateway", "run", "--quiet"],
                    stdin=subprocess.DEVNULL,
                    stdout=said,
                    stderr=subprocess.STDOUT,
                    env=self._environment(profile),
                    cwd=str(profile.home),
                    start_new_session=True,
                )
            except OSError as error:
                raise ProgramError(f"Hermes couldn't {what} its gateway: {error.strerror}.") from None
            # Waited for, so an ended one doesn't pass for a running one.
            threading.Thread(target=running.wait, daemon=True).start()
            if self._up(found, profile, running=running):
                return
            said.seek(0)
            lines = said.read().decode("utf-8", "replace").strip().splitlines()
        raise ProgramError(f"Hermes couldn't {what} its gateway. {short(lines[-1]) if lines else ''}".strip())

    def _up(self, found: Found, profile: Profile, seconds: float = 30, running: Optional[subprocess.Popen[bytes]] = None) -> bool:
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            if running and running.poll() is not None:
                return False
            if self.ask(found, profile, "profile").get("running"):
                return True
            time.sleep(1)
        return False

    # ------------------------------------------------------------- signing in

    def held(self, found: Found, profile: Profile, origin: str) -> dict[str, Any]:
        """What the profile says of itself, with ``token`` only when it is one
        for this workspace."""
        state = self.ask(found, profile, "profile")
        if _origin(state.get("url")) != _origin(origin):
            state["token"] = None
        return state

    def sign_in(self, found: Found, profile: Profile, sign_in: Mapping[str, Any], keep: Path) -> None:
        with self._changing:
            state = self.ask(found, profile, "profile")
            if state.get("managedBy"):
                raise ProgramError(
                    f"{state['managedBy']} manages this Hermes. Put the plugin and the sign-in in its own configuration."
                )
            self.install_plugin(profile, keep)
            self.ask(found, profile, "connect", url=sign_in["mcpUrl"], token=sign_in["token"])

    def begin(self, found: Found, profile: Profile, waiting: Optional[str] = None) -> bool:
        """Has a signed-in profile listen. ``waiting`` is what an earlier try
        couldn't do. Whether the link keeps its gateway running."""
        with self._changing:
            state = self.ask(found, profile, "profile")
            if state.get("running") and waiting == "start":
                return not state.get("service")
            return self.gateway(found, profile, "restart" if state.get("running") else "start")

    def sign_out(self, found: Found, profile: Profile) -> None:
        with self._changing:
            state = self.ask(found, profile, "profile")
            if state.get("managedBy") or not state.get("token"):
                return
            self.ask(found, profile, "disconnect")
            if state.get("running"):
                self.gateway(found, profile, "restart")

    # --------------------------------------------------------- its settings

    def read(self, found: Found, profile: Profile, part: str, asked: Mapping[str, Any]) -> dict[str, Any]:
        if part == "overview":
            state = self.ask(found, profile, "profile")
            return {
                "kind": "hermes",
                "parts": ["model", "personality", "memory", "skills", "jobs", "plugin", "gateway"],
                "managedBy": state.get("managedBy"),
                "model": self.ask(found, profile, "model"),
                "plugin": self.plugin(profile, state.get("managedBy")),
                "gateway": {name: state.get(name) for name in ("running", "connected", "problem")},
            }
        if part == "model":
            return self.ask(found, profile, "model", choices=True)
        if part in ("personality", "memory", "skills", "jobs"):
            return self.ask(found, profile, part, id=asked.get("id"))
        raise ProgramError("Hermes has no such setting.")

    def change(self, found: Found, profile: Profile, part: str, asked: Mapping[str, Any], keep: Path) -> dict[str, Any]:
        if part in ("model", "personality", "memory", "skills", "jobs"):
            return self.ask(found, profile, f"set_{part}", **{name: value for name, value in asked.items() if name not in ("part", "ask")})
        state = self.ask(found, profile, "profile")
        managed = state.get("managedBy")
        if part == "plugin":
            with self._changing:
                if managed:
                    raise ProgramError(f"{managed} manages this Hermes, so its plugin is updated there.")
                changed = self.install_plugin(profile, keep)
                if changed and state.get("running"):
                    self.gateway(found, profile, "restart")
            return {"plugin": self.plugin(profile, managed)}
        if part == "gateway":
            what = str(asked.get("do"))
            if what not in ("start", "restart"):
                raise ProgramError("That can't be done with its gateway.")
            with self._changing:
                self.gateway(found, profile, what)
            state = self.ask(found, profile, "profile")
            return {"gateway": {name: state.get(name) for name in ("running", "connected", "problem")}}
        raise ProgramError("Hermes has no such setting.")


def _text(path: Path) -> Optional[str]:
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return None


def _origin(url: Any) -> Optional[tuple[str, str]]:
    parts = urllib.parse.urlsplit(str(url or ""))
    return (parts.scheme, parts.netloc.lower()) if parts.netloc else None
