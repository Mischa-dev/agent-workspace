"""What every program has in common."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any, Mapping, Optional, Sequence

from ..process import ProgramError, child_environment

if TYPE_CHECKING:
    from ..talk import Talk

#: The actions the workspace shows for an agent on a linked computer.
CONTROLS = [
    {"id": "controls_get", "label": "Read its settings", "needs": "panel"},
    {"id": "controls_set", "label": "Change its settings", "needs": "panel"},
]

#: What an agent may do on the computer without asking first.
PERMISSIONS = [
    {"id": "ask", "title": "Ask first", "summary": "It asks in the conversation before it changes files or runs commands."},
    {"id": "edit", "title": "Edit files", "summary": "It changes files in its folder. It asks before running commands."},
    {"id": "read", "title": "Only read", "summary": "It reads files in its folder and changes nothing."},
]


@dataclass
class Found:
    """One program found on this computer."""

    path: str
    version: Optional[str] = None
    #: What keeps it from working, with what to do, or None.
    problem: Optional[str] = None
    more: dict[str, Any] = field(default_factory=dict)


@dataclass
class Setup:
    """How one agent's sessions start."""

    folder: str
    words: str
    #: The command that serves the workspace's tools on standard input.
    tools: Sequence[str]
    model: Optional[str] = None
    permission: str = "ask"
    #: Where files only this agent's program reads can be put.
    private: Optional[Path] = None


class Session:
    """One conversation held with a program. Turns run one at a time."""

    #: The program's own name for it, to resume it by later.
    ref: Optional[str] = None

    @property
    def alive(self) -> bool:
        raise NotImplementedError

    def turn(self, prompt: str, talk: "Talk") -> str:
        """Runs one turn and returns the answer. Returns early, with what it
        has, once ``talk.stopped`` is set."""
        raise NotImplementedError

    def close(self) -> None:
        raise NotImplementedError


class Program:
    """A program that answers messages one session per conversation."""

    id = ""
    title = ""
    #: Whether it answers messages by itself once it is signed in.
    runs_itself = False

    def find(self) -> Optional[Found]:
        raise NotImplementedError

    def session(self, found: Found, setup: Setup, resume: Optional[str]) -> Session:
        """Starts a session, or picks ``resume`` up. Raises
        :class:`ProgramError` when it can't, :class:`CannotResume` when only
        the resuming failed."""
        raise NotImplementedError

    def models(self, found: Found) -> list[dict[str, str]]:
        """The models to choose from, when the program says."""
        return []


class CannotResume(ProgramError):
    pass


def which(*names: str) -> Optional[str]:
    for name in names:
        path = shutil.which(name)
        if path:
            return path
    return None


def ask_program(command: Sequence[str], timeout: float = 15, env: Optional[Mapping[str, str]] = None) -> Optional[str]:
    """What a short command prints, or None when it fails."""
    try:
        done = subprocess.run(
            list(command),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            timeout=timeout,
            env=dict(env) if env is not None else child_environment(),
            cwd=os.path.expanduser("~"),
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    return done.stdout.decode("utf-8", "replace") if done.returncode == 0 else None


def version_in(text: Optional[str]) -> Optional[str]:
    match = re.search(r"\d+\.\d+(?:\.\d+)?(?:[-.][0-9A-Za-z.]+)?", text or "")
    return match.group(0)[:40] if match else None


def short(value: Any, limit: int = 200) -> str:
    text = " ".join(str(value or "").split())
    return text if len(text) <= limit else text[: limit - 1] + "…"
