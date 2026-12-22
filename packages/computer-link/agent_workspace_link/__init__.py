"""The program a computer linked to Agent Workspace runs.

It finds the agents installed on the computer (Claude Code, Codex, Hermes and
others), tells the workspace about them, and lets each answer the messages
people send it there. Standard library only; Python 3.9 or later.
"""

from __future__ import annotations

import pkgutil


def _version() -> str:
    try:
        data = pkgutil.get_data(__name__, "version.txt")
    except OSError:
        data = None
    return data.decode().strip() if data else "dev"


VERSION = _version()
USER_AGENT = f"agent-workspace-link/{VERSION}"
