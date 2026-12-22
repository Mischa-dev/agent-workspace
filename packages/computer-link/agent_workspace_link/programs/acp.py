"""Programs that speak the Agent Client Protocol: one adapter for them all."""

from __future__ import annotations

import json
from typing import Any, Mapping, Optional

from ..process import Ended, JsonRpc, LineProcess, ProgramError, RpcRefused, child_environment, result_of
from ..talk import Talk
from .base import CannotResume, Found, Program, Session, Setup, ask_program, short, version_in, which

#: id, title, command, the arguments that make it speak the protocol, and
#: settings it needs for that. As the protocol's own registry lists them
#: (https://agentclientprotocol.com/get-started/registry, December 2026).
KNOWN: list[tuple[str, str, str, tuple[str, ...], dict[str, str]]] = [
    ("gemini", "Gemini CLI", "gemini", ("--acp",), {}),
    ("cursor", "Cursor", "cursor-agent", ("acp",), {}),
    ("copilot", "GitHub Copilot", "copilot", ("--acp",), {}),
    ("grok", "Grok Build", "grok", ("agent", "stdio"), {}),
    ("muse", "Muse Code", "muse", ("acp",), {"MUSE_EXPERIMENTAL_ACP": "on"}),
    ("opencode", "OpenCode", "opencode", ("acp",), {}),
    ("goose", "Goose", "goose", ("acp",), {}),
    ("qwen", "Qwen Code", "qwen", ("--acp",), {}),
    ("kimi", "Kimi Code", "kimi", ("acp",), {}),
    ("vibe", "Mistral Vibe", "vibe-acp", (), {}),
]

KINDS = {
    "read": "read",
    "edit": "edit",
    "delete": "edit",
    "move": "edit",
    "search": "search",
    "execute": "run",
    "think": "think",
    "fetch": "web",
}


class AcpProgram(Program):
    def __init__(self, id: str, title: str, command: str, arguments: tuple[str, ...], settings: Mapping[str, str]) -> None:
        self.id = id
        self.title = title
        self._command = command
        self._arguments = arguments
        self._settings = settings

    def find(self) -> Optional[Found]:
        path = which(self._command)
        if not path:
            return None
        version = version_in(ask_program([path, "--version"]))
        if not version:
            return Found(path, problem=f"It doesn't start. Run {self._command} on that computer to see why.")
        return Found(path, version)

    def session(self, found: Found, setup: Setup, resume: Optional[str]) -> Session:
        return AcpSession([found.path, *self._arguments], self._settings, self.title, setup, resume)


class AcpSession(Session):
    def __init__(
        self, command: list[str], settings: Mapping[str, str], title: str, setup: Setup, resume: Optional[str]
    ) -> None:
        self._title = title
        self._setup = setup
        # It takes no standing words of its own: they come with the first
        # message, of a session picked up again too, as they may have changed.
        self._words = setup.words
        self._process = LineProcess(command, setup.folder, child_environment(settings))
        self._rpc = JsonRpc(self._process)
        servers = [{"name": "agent_workspace", "command": setup.tools[0], "args": list(setup.tools[1:]), "env": []}]
        try:
            opened = self._rpc.call(
                "initialize",
                {
                    "protocolVersion": 1,
                    "clientCapabilities": {"fs": {"readTextFile": False, "writeTextFile": False}, "terminal": False},
                },
            )
            able = (opened or {}).get("agentCapabilities") or {}
            if resume:
                if not able.get("loadSession"):
                    raise CannotResume("It can't pick a session up again.")
                try:
                    self._rpc.call(
                        "session/load", {"sessionId": resume, "cwd": setup.folder, "mcpServers": servers}, timeout=120
                    )
                except RpcRefused as error:
                    raise CannotResume(short(error)) from None
                self.ref = resume
            else:
                started = self._rpc.call("session/new", {"cwd": setup.folder, "mcpServers": servers}, timeout=120)
                self.ref = str(started["sessionId"])
        except RpcRefused as error:
            self._process.close(grace=1)
            if error.code == -32000:
                raise ProgramError(f"Nobody is signed in to {title} on its computer. Open it there and sign in.") from None
            raise ProgramError(f"{title} didn't start. {short(error)}") from None
        except (Ended, KeyError, TypeError):
            said = self._process.last_error()
            self._process.close(grace=1)
            raise ProgramError(f"{title} didn't start. {short(said)}".strip()) from None
        except ProgramError:
            self._process.close(grace=1)
            raise

    @property
    def alive(self) -> bool:
        return self._process.alive

    def close(self) -> None:
        self._process.close()

    def turn(self, prompt: str, talk: Talk) -> str:
        try:
            return self._turn(prompt, talk)
        except Ended:
            raise ProgramError(f"{self._title} stopped. {short(self._process.last_error())}".strip()) from None

    def _turn(self, prompt: str, talk: Talk) -> str:
        text = f"{self._words}\n\n{prompt}" if self._words else prompt
        self._words = ""
        asked = self._rpc.start("session/prompt", {"sessionId": self.ref, "prompt": [{"type": "text", "text": text}]})
        cancelled = False
        # What it writes after its last tool call is the answer.
        writing = ""
        broke = False
        tools: dict[str, dict[str, Any]] = {}
        while True:
            if talk.stopped.is_set() and not cancelled:
                cancelled = True
                self._rpc.notify("session/cancel", {"sessionId": self.ref})
            message = self._process.read(0.25)
            if message is None:
                continue
            method, data = message.get("method"), message.get("params") or {}
            if method is None:
                if message.get("id") != asked:
                    continue
                try:
                    result_of(message)
                except RpcRefused as error:
                    raise ProgramError(short(error, 400)) from None
                return writing
            if "id" in message:
                if method == "session/request_permission":
                    self._rpc.answer(message, {"outcome": self._decided(data, tools, talk)})
                else:
                    self._rpc.refuse(message)
                continue
            if method != "session/update" or data.get("sessionId") != self.ref:
                continue
            update = data.get("update") or {}
            kind = update.get("sessionUpdate")
            if kind == "agent_message_chunk":
                if broke:
                    writing, broke = "", False
                writing += str((update.get("content") or {}).get("text") or "")
                talk.stream(writing)
            elif kind in ("tool_call", "tool_call_update"):
                broke = True
                key = str(update.get("toolCallId"))
                tool = tools.setdefault(key, {})
                tool.update({name: value for name, value in update.items() if value is not None})
                state = {"completed": "done", "failed": "failed"}.get(str(tool.get("status")), "running")
                talk.step(short(tool.get("title") or "Working"), key, KINDS.get(str(tool.get("kind")), "run"), state)

    def _decided(self, data: Mapping[str, Any], tools: Mapping[str, Mapping[str, Any]], talk: Talk) -> dict[str, Any]:
        call = data.get("toolCall") or {}
        known = {**tools.get(str(call.get("toolCallId")), {}), **{k: v for k, v in call.items() if v is not None}}
        options = data.get("options") or []

        def pick(*kinds: str) -> Optional[str]:
            return next((str(o["optionId"]) for kind in kinds for o in options if o.get("kind") == kind), None)

        kind = known.get("kind")
        if self._setup.permission == "read":
            yes = kind in ("read", "search", "think")
        elif self._setup.permission == "edit" and kind in ("read", "search", "think", "edit"):
            yes = True
        else:
            yes = talk.allowed(f"{short(known.get('title') or 'Use a tool')}?", _raw(known))
        # Only this once: a standing yes is the person's to give on the computer.
        option = pick("allow_once", "allow_always") if yes else pick("reject_once", "reject_always")
        return {"outcome": "selected", "optionId": option} if option else {"outcome": "cancelled"}


def _raw(call: Mapping[str, Any]) -> str:
    raw = call.get("rawInput")
    return "```json\n" + json.dumps(raw, indent=2, ensure_ascii=False)[:4_000] + "\n```" if raw else ""
