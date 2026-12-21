"""Keeping the link running: started when the person signs in, and again if it
ever stops. launchd on macOS, a systemd user service on Linux, and a plain
background process where there is neither."""

from __future__ import annotations

import os
import plistlib
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path
from typing import Optional

from .state import LinkHome, write_private

#: Where agents are commonly installed. A service starts with a bare PATH.
USUAL_PLACES = (
    "~/.local/bin",
    "~/.claude/local",
    "~/.npm-global/bin",
    "~/.bun/bin",
    "~/.deno/bin",
    "~/.cargo/bin",
    "~/.volta/bin",
    "~/.local/share/mise/shims",
    "~/.asdf/shims",
    "~/.nix-profile/bin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/run/current-system/sw/bin",
    "/etc/profiles/per-user/$USER/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
)


def search_path(current: Optional[str] = None) -> str:
    """The PATH of the shell the link was made in, then the usual places."""
    entries = (os.environ.get("PATH", "") if current is None else current).split(os.pathsep)
    entries += [os.path.expandvars(os.path.expanduser(place)) for place in USUAL_PLACES]
    kept: list[str] = []
    for entry in entries:
        # A relative entry would mean something else in the service.
        if os.path.isabs(entry) and entry not in kept:
            kept.append(entry)
    return os.pathsep.join(kept)


def _run(*command: str, timeout: float = 20) -> bool:
    try:
        return subprocess.run(command, capture_output=True, timeout=timeout, check=False).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


class Service:
    """One link's service. ``start`` installs and (re)starts it."""

    #: Whether it comes back by itself after a restart of the computer.
    lasting = True

    def __init__(self, home: LinkHome) -> None:
        self.home = home

    def command(self) -> list[str]:
        return [sys.executable, str(self.home.program), "run", "--home", str(self.home.folder)]

    def start(self) -> bool:
        raise NotImplementedError

    def remove(self) -> None:
        raise NotImplementedError


class Launchd(Service):
    def __init__(self, home: LinkHome, agents: Optional[Path] = None) -> None:
        super().__init__(home)
        self.label = f"agent-workspace.link.{home.name}"
        self.file = (agents or Path.home() / "Library" / "LaunchAgents") / f"{self.label}.plist"
        self._domain = f"gui/{os.getuid()}"

    def definition(self) -> bytes:
        return plistlib.dumps(
            {
                "Label": self.label,
                "ProgramArguments": self.command(),
                "RunAtLoad": True,
                "KeepAlive": {"SuccessfulExit": False},
                "ThrottleInterval": 10,
                "ProcessType": "Background",
                "EnvironmentVariables": {"PATH": search_path(), "PYTHONUNBUFFERED": "1"},
                "StandardOutPath": str(self.home.log),
                "StandardErrorPath": str(self.home.log),
            }
        )

    def start(self) -> bool:
        write_private(self.file, self.definition().decode())
        _run("launchctl", "bootout", f"{self._domain}/{self.label}")
        # A service still shutting down refuses the first tries.
        for _ in range(10):
            if _run("launchctl", "bootstrap", self._domain, str(self.file)):
                return True
            time.sleep(0.5)
        return False

    def remove(self) -> None:
        try:
            self.file.unlink()
        except OSError:
            pass
        _run("launchctl", "bootout", f"{self._domain}/{self.label}")


def _quoted(text: str) -> str:
    """One word of a unit file."""
    escaped = text.replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%").replace("$", "$$")
    return f'"{escaped}"'


class Systemd(Service):
    def __init__(self, home: LinkHome, units: Optional[Path] = None) -> None:
        super().__init__(home)
        self.unit = f"agent-workspace-link-{home.name}.service"
        config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        self.file = (units or config / "systemd" / "user") / self.unit

    @staticmethod
    def here() -> bool:
        return bool(shutil.which("systemctl")) and _run("systemctl", "--user", "show-environment")

    def definition(self) -> str:
        # An Environment= value takes no $ expansion, so only % is doubled.
        path = search_path().replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%")
        return "\n".join(
            [
                "[Unit]",
                "Description=Agent Workspace link",
                "After=network-online.target",
                "",
                "[Service]",
                "ExecStart=" + " ".join(_quoted(word) for word in self.command()),
                f'Environment="PATH={path}"',
                "Environment=PYTHONUNBUFFERED=1",
                "Restart=on-failure",
                "RestartSec=10",
                "",
                "[Install]",
                "WantedBy=default.target",
                "",
            ]
        )

    def start(self) -> bool:
        write_private(self.file, self.definition())
        if not _run("systemctl", "--user", "daemon-reload"):
            return False
        started = _run("systemctl", "--user", "enable", self.unit) and _run("systemctl", "--user", "restart", self.unit)
        # Without lingering it stops when the person signs out.
        if started:
            self.lasting = _run("loginctl", "enable-linger")
        return started

    def remove(self) -> None:
        _run("systemctl", "--user", "disable", self.unit)
        try:
            self.file.unlink()
        except OSError:
            pass
        _run("systemctl", "--user", "daemon-reload")
        _run("systemctl", "--user", "stop", self.unit)


class Detached(Service):
    """No service manager: a background process, until the computer restarts."""

    lasting = False

    @property
    def _pid_file(self) -> Path:
        return self.home.folder / "pid"

    def _stop(self) -> None:
        try:
            pid = int(self._pid_file.read_text())
        except (OSError, ValueError):
            return
        if pid == os.getpid() or not _is_link(pid, self.home):
            return
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            return
        for _ in range(50):
            if not _is_link(pid, self.home):
                return
            time.sleep(0.1)

    def start(self) -> bool:
        self._stop()
        environment = {**os.environ, "PATH": search_path(), "PYTHONUNBUFFERED": "1"}
        with open(self.home.log, "ab") as log:
            process = subprocess.Popen(
                self.command(),
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
                env=environment,
                cwd=str(self.home.folder),
                start_new_session=True,
            )
        write_private(self._pid_file, str(process.pid))
        time.sleep(0.5)
        return process.poll() is None

    def remove(self) -> None:
        self._stop()
        try:
            self._pid_file.unlink()
        except OSError:
            pass


def _is_link(pid: int, home: LinkHome) -> bool:
    """Whether ``pid`` is still this link: a number can be another program's
    by now."""
    try:
        listed = subprocess.run(
            ["ps", "-o", "args=", "-p", str(pid)], capture_output=True, text=True, timeout=10, check=False
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return str(home.folder) in listed.stdout


def service_for(home: LinkHome) -> Service:
    if sys.platform == "darwin":
        return Launchd(home)
    if Systemd.here():
        return Systemd(home)
    return Detached(home)
