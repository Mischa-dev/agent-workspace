"""Claude Code, kept open per conversation in its streaming mode: messages go
in and events come out as lines of JSON, and it asks before using a tool it
wasn't allowed."""

from __future__ import annotations

import json
import uuid
from typing import Any, Optional

from ..process import Ended, LineProcess, ProgramError
from ..talk import Talk
from .base import CannotResume, Found, Program, Session, Setup, ask_program, short, version_in, which

MODES = {"ask": "default", "edit": "acceptEdits", "read": "default"}
#: What an agent that only reads isn't given at all.
CHANGING = "Bash,Edit,MultiEdit,Write,NotebookEdit"
MODELS = [
    {"id": "", "title": "Its own default"},
    {"id": "opus", "title": "Opus"},
    {"id": "sonnet", "title": "Sonnet"},
    {"id": "haiku", "title": "Haiku"},
]
KINDS = {
    "Read": "read",
    "Glob": "search",
    "Grep": "search",
    "LS": "read",
    "Edit": "edit",
    "MultiEdit": "edit",
    "Write": "edit",
    "NotebookEdit": "edit",
    "Bash": "run",
    "WebFetch": "web",
    "WebSearch": "web",
    "Task": "think",
    "Agent": "think",
}


class ClaudeCode(Program):
    id = "claude_code"
    title = "Claude Code"

    def find(self) -> Optional[Found]:
        path = which("claude")
        if not path:
            return None
        version = version_in(ask_program([path, "--version"]))
        if not version:
            return Found(path, problem="It doesn't start. Run claude on that computer to see why.")
        found = Found(path, version)
        status = ask_program([path, "auth", "status", "--json"], timeout=20)
        try:
            signed_in = json.loads(status or "{}").get("loggedIn")
        except (ValueError, AttributeError):
            signed_in = None
        # An older version has no such command: it says when it is asked.
        if signed_in is False:
            found.problem = "Nobody is signed in to it. Run claude on that computer and sign in."
        return found

    def models(self, found: Found) -> list[dict[str, str]]:
        return MODELS

    def session(self, found: Found, setup: Setup, resume: Optional[str]) -> Session:
        return ClaudeSession(found.path, setup, resume)


def title_of(tool: str, data: dict[str, Any]) -> str:
    """What a tool call does, in a person's words."""
    path = data.get("file_path") or data.get("notebook_path") or data.get("path")
    if tool == "Bash":
        return short(data.get("description") or data.get("command") or "Running a command")
    if tool == "Read":
        return f"Reading {short(path)}"
    if tool in ("Edit", "MultiEdit", "NotebookEdit"):
        return f"Editing {short(path)}"
    if tool == "Write":
        return f"Writing {short(path)}"
    if tool in ("Grep", "Glob"):
        return f"Searching for {short(data.get('pattern'))}"
    if tool == "WebSearch":
        return f"Searching the web for {short(data.get('query'))}"
    if tool == "WebFetch":
        return f"Reading {short(data.get('url'))}"
    if tool in ("Task", "Agent"):
        return short(data.get("description") or "Working on a part of it")
    if tool.startswith("mcp__"):
        return short(tool.split("__")[-1].replace("_", " ").capitalize())
    return short(tool)


class ClaudeSession(Session):
    def __init__(self, path: str, setup: Setup, resume: Optional[str]) -> None:
        self.ref = resume or str(uuid.uuid4())
        self._resumed = resume is not None
        self._answered = False
        command = [
            path,
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            MODES.get(setup.permission, "default"),
            "--append-system-prompt",
            setup.words,
            "--mcp-config",
            json.dumps(
                {"mcpServers": {"agent_workspace": {"command": setup.tools[0], "args": list(setup.tools[1:])}}}
            ),
            # Its own role in the workspace says what these may do.
            "--allowedTools",
            "mcp__agent_workspace",
            "--resume" if resume else "--session-id",
            self.ref,
        ]
        if setup.permission == "read":
            command += ["--disallowedTools", CHANGING]
        if setup.model:
            command += ["--model", setup.model]
        self._process = LineProcess(command, setup.folder)

    @property
    def alive(self) -> bool:
        return self._process.alive

    def close(self) -> None:
        self._process.close()

    def turn(self, prompt: str, talk: Talk) -> str:
        try:
            return self._turn(prompt, talk)
        except Ended:
            said = self._process.last_error()
            if self._resumed and not self._answered:
                raise CannotResume(short(said)) from None
            raise ProgramError(f"Claude Code stopped. {short(said)}".strip()) from None

    def _turn(self, prompt: str, talk: Talk) -> str:
        self._process.send({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}})
        answer = ""
        writing = ""
        tools: dict[str, tuple[str, str]] = {}
        interrupted = False
        while True:
            if talk.stopped.is_set() and not interrupted:
                interrupted = True
                self._process.send(
                    {"type": "control_request", "request_id": str(uuid.uuid4()), "request": {"subtype": "interrupt"}}
                )
            event = self._process.read(0.25)
            if event is None:
                continue
            kind = event.get("type")
            # A helper agent's own words aren't the answer.
            aside = event.get("parent_tool_use_id") is not None
            if kind == "stream_event" and not aside:
                part = event.get("event") or {}
                if part.get("type") == "message_start":
                    writing = ""
                delta = part.get("delta") or {}
                if part.get("type") == "content_block_delta" and delta.get("type") == "text_delta":
                    writing += str(delta.get("text") or "")
                    talk.stream(writing)
            elif kind == "assistant":
                blocks = (event.get("message") or {}).get("content") or []
                said = "\n\n".join(str(block.get("text") or "") for block in blocks if block.get("type") == "text")
                if said.strip() and not aside:
                    answer = said
                for block in blocks:
                    if block.get("type") == "tool_use":
                        tool, data = str(block.get("name") or ""), block.get("input") or {}
                        title, icon = title_of(tool, data), KINDS.get(tool, "run")
                        tools[str(block.get("id"))] = (title, icon)
                        talk.step(title, str(block.get("id")), icon, detail=data.get("command"))
            elif kind == "user":
                content = (event.get("message") or {}).get("content")
                for block in content if isinstance(content, list) else []:
                    if block.get("type") == "tool_result" and block.get("tool_use_id") in tools:
                        title, icon = tools[block["tool_use_id"]]
                        state = "failed" if block.get("is_error") else "done"
                        talk.step(title, block["tool_use_id"], icon, state, _text(block.get("content")))
            elif kind == "control_request":
                self._asked(event, talk)
            elif kind == "result":
                self._answered = True
                if event.get("is_error") and not talk.stopped.is_set():
                    raise ProgramError(_problem(event))
                return str(event.get("result") or "") or answer

    def _asked(self, event: dict[str, Any], talk: Talk) -> None:
        request = event.get("request") or {}
        if request.get("subtype") != "can_use_tool":
            self._process.send(
                {
                    "type": "control_response",
                    "response": {
                        "subtype": "error",
                        "request_id": event.get("request_id"),
                        "error": f"{request.get('subtype')} is not supported here",
                    },
                }
            )
            return
        tool, data = str(request.get("tool_name") or "a tool"), request.get("input") or {}
        response: dict[str, Any]
        if tool == "AskUserQuestion":
            answers = {}
            for question in data.get("questions") or []:
                asked = str(question.get("question") or "")
                labels = [str(option.get("label") or "") for option in question.get("options") or []]
                answers[asked] = talk.question(asked, labels) or "Nobody answered. Use your judgement."
            response = {"behavior": "allow", "updatedInput": {**data, "answers": answers}}
        elif talk.allowed(_ask_title(tool, data), _ask_detail(tool, data)):
            response = {"behavior": "allow", "updatedInput": data}
        else:
            response = {"behavior": "deny", "message": "The person you're working for didn't allow it."}
        self._process.send(
            {
                "type": "control_response",
                "response": {"subtype": "success", "request_id": event.get("request_id"), "response": response},
            }
        )


def _ask_title(tool: str, data: dict[str, Any]) -> str:
    if tool == "Bash":
        return "Run this command?"
    path = data.get("file_path") or data.get("notebook_path")
    if path:
        return f"Change {short(path)}?"
    if tool == "WebFetch":
        return f"Open {short(data.get('url'))}?"
    return f"Use {short(tool.replace('mcp__', '').replace('__', ': ').replace('_', ' '))}?"


def _ask_detail(tool: str, data: dict[str, Any]) -> str:
    if tool == "Bash":
        why = str(data.get("description") or "").strip()
        return (f"{why}\n\n" if why else "") + "```\n" + str(data.get("command") or "") + "\n```"
    if "content" in data:
        return str(data["content"])
    if "new_string" in data:
        return "Replace:\n\n```\n" + str(data.get("old_string")) + "\n```\n\nWith:\n\n```\n" + str(data["new_string"]) + "\n```"
    return "```json\n" + json.dumps(data, indent=2, ensure_ascii=False)[:4_000] + "\n```" if data else ""


def _text(content: Any) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(str(part.get("text")) for part in content if isinstance(part, dict) and part.get("text"))
    return ""


def _problem(event: dict[str, Any]) -> str:
    said = short(event.get("result") or "; ".join(str(error) for error in event.get("errors") or []), 400)
    if "log" in said.lower() and "in" in said.lower() and ("/login" in said or "api key" in said.lower()):
        return "Nobody is signed in to Claude Code on its computer. Run claude there and sign in."
    if event.get("subtype") == "error_max_turns":
        return "It reached its limit of steps before it had an answer."
    return said or "Claude Code couldn't finish this."
