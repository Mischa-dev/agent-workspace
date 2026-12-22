"""The programs a linked computer can run agents in. Adding one is adding a
module here and its line in :func:`programs`."""

from __future__ import annotations

from .base import Found, Program, Session


def programs() -> list[Program]:
    from .acp import KNOWN, AcpProgram
    from .claude_code import ClaudeCode
    from .codex import Codex
    from .hermes import Hermes

    return [ClaudeCode(), Codex(), Hermes(), *(AcpProgram(*known) for known in KNOWN)]


__all__ = ["Found", "Program", "Session", "programs"]
