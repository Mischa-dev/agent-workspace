"""What the computer keeps, under ``~/.agent-workspace``.

One folder per workspace server it is linked to. Files that hold a token are
readable by their owner only, and so is the folder.
"""

from __future__ import annotations

import json
import os
import re
import tempfile
import urllib.parse
from pathlib import Path
from typing import Any


def base_folder() -> Path:
    return Path(os.environ.get("AGENT_WORKSPACE_LINK_HOME") or Path.home() / ".agent-workspace")


def slug(text: str) -> str:
    """A file name for ``text`` that two different texts never share."""
    clean = re.sub(r"[^a-zA-Z0-9._-]+", "-", text).strip("-.")[:80]
    if clean == text:
        return clean
    import hashlib

    return f"{clean or 'x'}-{hashlib.sha256(text.encode()).hexdigest()[:8]}"


def write_private(path: Path, text: str) -> None:
    """Replaces ``path`` whole, readable by its owner only, following a link to
    the file it points at so a managed file's link stays a link."""
    path = Path(os.path.realpath(path))
    path.parent.mkdir(parents=True, exist_ok=True)
    handle, temporary = tempfile.mkstemp(dir=str(path.parent), prefix=f".{path.name}.")
    try:
        # mkstemp makes it 0600 already.
        with os.fdopen(handle, "w", encoding="utf-8") as file:
            file.write(text)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except OSError:
            pass
        raise


def read_json(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return value if isinstance(value, dict) else {}


def write_json(path: Path, value: dict[str, Any]) -> None:
    write_private(path, json.dumps(value, indent=2, sort_keys=True) + "\n")


class LinkHome:
    """The folder of one link."""

    def __init__(self, folder: Path) -> None:
        self.folder = folder

    @classmethod
    def of(cls, origin: str) -> "LinkHome":
        return cls(base_folder() / "links" / slug(urllib.parse.urlsplit(origin).netloc))

    @classmethod
    def all(cls) -> list["LinkHome"]:
        root = base_folder() / "links"
        if not root.is_dir():
            return []
        return [cls(entry) for entry in sorted(root.iterdir()) if (entry / "link.json").is_file()]

    @property
    def name(self) -> str:
        return self.folder.name

    @property
    def program(self) -> Path:
        return self.folder / "link.pyz"

    @property
    def log(self) -> Path:
        return self.folder / "log.txt"

    def make(self) -> None:
        self.folder.mkdir(parents=True, exist_ok=True)
        os.chmod(self.folder, 0o700)
        if base_folder() in self.folder.parents:
            os.chmod(base_folder(), 0o700)

    def link(self) -> dict[str, Any]:
        """``origin``, ``hostId``, ``token`` and ``name`` once linked."""
        return read_json(self.folder / "link.json")

    def save_link(self, value: dict[str, Any]) -> None:
        write_json(self.folder / "link.json", value)

    def agent(self, reference: str) -> "AgentHome":
        return AgentHome(self.folder / "agents" / slug(reference))


class AgentHome:
    """What is kept for one agent on this computer."""

    def __init__(self, folder: Path) -> None:
        self.folder = folder

    def make(self) -> None:
        self.folder.mkdir(parents=True, exist_ok=True)
        os.chmod(self.folder, 0o700)

    @property
    def cursor(self) -> Path:
        return self.folder / "cursor"

    def sign_in(self) -> dict[str, Any]:
        """``accountId``, ``mcpUrl`` and ``token``, once it has them."""
        return read_json(self.folder / "sign-in.json")

    def save_sign_in(self, value: dict[str, Any]) -> None:
        write_json(self.folder / "sign-in.json", value)

    def forget_sign_in(self) -> None:
        try:
            (self.folder / "sign-in.json").unlink()
        except OSError:
            pass

    def settings(self) -> dict[str, Any]:
        """``folder``, ``model`` and ``permission``, as people set them."""
        return read_json(self.folder / "settings.json")

    def save_settings(self, value: dict[str, Any]) -> None:
        write_json(self.folder / "settings.json", value)

    def sessions(self) -> dict[str, Any]:
        """Per conversation: the program's own session, and the last message
        it was given."""
        return read_json(self.folder / "sessions.json")

    def save_sessions(self, value: dict[str, Any]) -> None:
        write_json(self.folder / "sessions.json", value)
