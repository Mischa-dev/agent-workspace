"""Codex, through its app server: JSON-RPC over standard input and output,
one process per conversation."""

from __future__ import annotations

import json
from typing import Any, Mapping, Optional

from .. import VERSION
from ..process import Ended, JsonRpc, LineProcess, ProgramError, RpcRefused, result_of
from ..talk import Talk
from .base import CannotResume, Found, Program, Session, Setup, ask_program, short, version_in, which

APPROVALS = (
    "item/commandExecution/requestApproval",
    "item/fileChange/requestApproval",
    "item/permissions/requestApproval",
)


class Codex(Program):
    id = "codex"
    title = "Codex"

    def find(self) -> Optional[Found]:
        path = which("codex")
        if not path:
            return None
        version = version_in(ask_program([path, "--version"]))
        if not version:
            return Found(path, problem="It doesn't start. Run codex on that computer to see why.")
        found = Found(path, version)
        if ask_program([path, "login", "status"], timeout=20) is None:
            found.problem = "Nobody is signed in to it. Run codex login on that computer."
        return found

    def session(self, found: Found, setup: Setup, resume: Optional[str]) -> Session:
        return CodexSession(found.path, setup, resume)

    def models(self, found: Found) -> list[dict[str, str]]:
        own = [{"id": "", "title": "Its own default"}]
        try:
            process = LineProcess([found.path, "app-server"], "/")
        except ProgramError:
            return own
        try:
            rpc = _opened(process)
            listed = rpc.call("model/list", {"limit": 50}, timeout=15) or {}
        except (Ended, ProgramError, RpcRefused):
            return own
        finally:
            process.close(grace=1)
        return own + [
            {"id": str(model["id"]), "title": str(model.get("displayName") or model["id"])}
            for model in listed.get("data") or []
            if isinstance(model, dict) and model.get("id") and not model.get("hidden")
        ]


def _opened(process: LineProcess) -> JsonRpc:
    rpc = JsonRpc(process)
    rpc.call(
        "initialize",
        {"clientInfo": {"name": "agent-workspace-link", "title": "Agent Workspace", "version": VERSION}},
        timeout=30,
    )
    rpc.notify("initialized")
    return rpc


class CodexSession(Session):
    def __init__(self, path: str, setup: Setup, resume: Optional[str]) -> None:
        self._setup = setup
        command = [
            path,
            "app-server",
            "-c",
            f"mcp_servers.agent_workspace.command={json.dumps(setup.tools[0])}",
            "-c",
            f"mcp_servers.agent_workspace.args={json.dumps(list(setup.tools[1:]))}",
        ]
        self._process = LineProcess(command, setup.folder)
        try:
            self._rpc = _opened(self._process)
            if resume:
                try:
                    self._rpc.call("thread/resume", {"threadId": resume, "cwd": setup.folder})
                except RpcRefused as error:
                    raise CannotResume(short(error)) from None
                self.ref = resume
            else:
                started = self._rpc.call("thread/start", self._thread())
                self.ref = str(started["thread"]["id"])
        except (Ended, RpcRefused, KeyError, TypeError) as error:
            said = self._process.last_error() or ("" if isinstance(error, Ended) else str(error))
            self._process.close(grace=1)
            raise ProgramError(f"Codex didn't start. {short(said)}".strip()) from None
        except ProgramError:
            self._process.close(grace=1)
            raise

    def _thread(self) -> dict[str, Any]:
        params: dict[str, Any] = {
            "cwd": self._setup.folder,
            "approvalPolicy": self._policy(),
            "sandbox": "workspace-write" if self._setup.permission == "edit" else "read-only",
            "developerInstructions": self._setup.words,
        }
        if self._setup.model:
            params["model"] = self._setup.model
        return params

    def _policy(self) -> str:
        return "never" if self._setup.permission == "read" else "on-request"

    @property
    def alive(self) -> bool:
        return self._process.alive

    def close(self) -> None:
        self._process.close()

    def turn(self, prompt: str, talk: Talk) -> str:
        try:
            return self._turn(prompt, talk)
        except Ended:
            raise ProgramError(f"Codex stopped. {short(self._process.last_error())}".strip()) from None

    def _turn(self, prompt: str, talk: Talk) -> str:
        # What it may do is said on every turn: a thread picked up again
        # otherwise keeps what it was started with.
        params: dict[str, Any] = {
            "threadId": self.ref,
            "cwd": self._setup.folder,
            "input": [{"type": "text", "text": prompt}],
            "approvalPolicy": self._policy(),
            "sandboxPolicy": {"type": "workspaceWrite", "writableRoots": [self._setup.folder], "networkAccess": False}
            if self._setup.permission == "edit"
            else {"type": "readOnly"},
        }
        if self._setup.model:
            params["model"] = self._setup.model
        asked = self._rpc.start("turn/start", params)
        turn_id: Optional[str] = None
        interrupted = False
        writing: dict[str, str] = {}
        answer = ""
        while True:
            if talk.stopped.is_set() and turn_id and not interrupted:
                interrupted = True
                self._rpc.start("turn/interrupt", {"threadId": self.ref, "turnId": turn_id})
            message = self._process.read(0.25)
            if message is None:
                continue
            method, data = message.get("method"), message.get("params") or {}
            if method is None:
                if message.get("id") == asked:
                    try:
                        turn_id = str((result_of(message) or {})["turn"]["id"])
                    except RpcRefused as error:
                        raise ProgramError(short(error, 400)) from None
                    except (KeyError, TypeError):
                        turn_id = None
                continue
            if "id" in message:
                self._asked(message, data, talk)
                continue
            if data.get("threadId") not in (None, self.ref):
                continue
            item = data.get("item") or {}
            if method == "item/agentMessage/delta":
                key = str(data.get("itemId"))
                writing[key] = writing.get(key, "") + str(data.get("delta") or "")
                talk.stream(writing[key])
            elif method in ("item/started", "item/completed"):
                if item.get("type") == "agentMessage":
                    if method == "item/completed" and str(item.get("text") or "").strip():
                        answer = str(item["text"])
                else:
                    _show(item, method == "item/completed", talk)
            elif method == "turn/completed":
                turn = data.get("turn") or {}
                if turn.get("status") == "failed" and not talk.stopped.is_set():
                    raise ProgramError(short((turn.get("error") or {}).get("message") or "Codex couldn't finish this.", 400))
                return answer

    def _asked(self, message: Mapping[str, Any], data: Mapping[str, Any], talk: Talk) -> None:
        method = message["method"]
        if method in APPROVALS:
            title, detail = _approval(method, data)
            self._rpc.answer(message, {"decision": "accept" if talk.allowed(title, detail) else "decline"})
        elif method == "item/tool/requestUserInput":
            answers = {}
            for question in data.get("questions") or []:
                labels = [str(option.get("label") or "") for option in question.get("options") or []]
                said = talk.question(str(question.get("question") or ""), labels)
                answers[str(question.get("id"))] = {"answers": [said or "Nobody answered. Use your judgement."]}
            self._rpc.answer(message, {"answers": answers})
        else:
            self._rpc.refuse(message)


def _show(item: Mapping[str, Any], done: bool, talk: Talk) -> None:
    kind, key = item.get("type"), str(item.get("id"))
    failed = item.get("status") in ("failed", "declined")
    state = ("failed" if failed else "done") if done else "running"
    if kind == "commandExecution":
        talk.step(short(item.get("command") or "Running a command"), key, "run", state, item.get("aggregatedOutput"))
    elif kind == "fileChange":
        paths = [str(change.get("path")) for change in item.get("changes") or [] if change.get("path")]
        talk.step(f"Editing {short(', '.join(paths) or 'files')}", key, "edit", state)
    elif kind == "webSearch":
        talk.step(f"Searching the web for {short(item.get('query'))}", key, "web", state)
    elif kind == "mcpToolCall":
        talk.step(short(str(item.get("tool") or "Using a tool").replace("_", " ").capitalize()), key, "run", state)


def _approval(method: str, data: Mapping[str, Any]) -> tuple[str, str]:
    reason = str(data.get("reason") or "").strip()
    if method == "item/commandExecution/requestApproval":
        host = (data.get("networkApprovalContext") or {}).get("host")
        title = f"Run this command, reaching {short(host)}?" if host else "Run this command?"
        detail = "```\n" + str(data.get("command") or "") + "\n```"
    elif method == "item/fileChange/requestApproval":
        root = data.get("grantRoot")
        title, detail = (f"Change files under {short(root)}?" if root else "Change files?"), ""
    else:
        title = "Give it more access?"
        detail = "```json\n" + json.dumps(data.get("permissions") or {}, indent=2)[:4_000] + "\n```"
    return title, "\n\n".join(part for part in (reason, detail) if part)
