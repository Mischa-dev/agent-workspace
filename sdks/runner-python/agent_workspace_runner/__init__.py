"""The runner side of Agent Workspace's agent contract.

Hear reply requests on the event log (a stream, long-poll or signed pushes,
through ``WorkspaceChannel``), claim them, bind your session, report
progress, post interim and final replies, and stop when a person presses
Stop. Standard library only; Python 3.10 or later.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, Callable, Iterable, Mapping

from .channel import (
    PUSH_TOLERANCE_SECONDS,
    USER_AGENT,
    VERSION,
    ChannelRefused,
    Deduper,
    FileCursor,
    PushError,
    ToolError,
    WorkspaceChannel,
    download,
    event_thing,
    parse_sse_block,
    reply_request_id,
    sign_standard,
    unwrap,
    verify_push,
)
from .reading import optional, said_meanwhile

__all__ = [
    "PUSH_TOLERANCE_SECONDS",
    "PushError",
    "ChannelRefused",
    "sign_standard",
    "verify_push",
    "event_thing",
    "reply_request_id",
    "parse_sse_block",
    "Deduper",
    "FileCursor",
    "WorkspaceChannel",
    "McpError",
    "ToolError",
    "McpClient",
    "HttpResponse",
    "ReplyTools",
    "parse_settings",
    "strip_leading_mentions",
    "RequestContext",
    "NotSent",
    "asked",
    "Runner",
    "runner_settings_from_env",
]

# ---------------------------------------------------------------------------
# MCP over streamable HTTP

PROTOCOL_VERSION = "2025-06-18"

# The longest answer there is.
MAX_ANSWER_CHARS = 20_000
MAX_CHANGES = 20
# How often an answer being written goes out.
STREAM_SECONDS = 0.4
# How soon a question is looked at again with no word of an answer (longer each time).
ASK_AGAIN_SECONDS = 5.0
# How often a claim is renewed while a question waits. It lasts 15 minutes.
RENEW_SECONDS = 240.0


class McpError(Exception):
    def __init__(self, message: str, code: int | None = None) -> None:
        super().__init__(message)
        self.code = code


@dataclass
class HttpResponse:
    status: int
    headers: Mapping[str, str]
    body: bytes


Transport = Callable[[str, Mapping[str, str], bytes], HttpResponse]


def _urllib_transport(url: str, headers: Mapping[str, str], body: bytes) -> HttpResponse:
    request = urllib.request.Request(url, data=body, headers={"user-agent": USER_AGENT, **headers}, method="POST")
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return HttpResponse(response.status, {k.lower(): v for k, v in response.headers.items()}, response.read())
    except urllib.error.HTTPError as error:
        return HttpResponse(error.code, {k.lower(): v for k, v in error.headers.items()}, error.read())


def _parse_sse(text: str) -> list[dict[str, Any]]:
    messages = []
    for block in re.split(r"\r?\n\r?\n", text):
        data = "\n".join(line[5:].lstrip() for line in re.split(r"\r?\n", block) if line.startswith("data:"))
        if data:
            messages.append(json.loads(data))
    return messages


def _tool_payload(result: Any) -> Any:
    if not isinstance(result, dict):
        return None
    if "structuredContent" in result:
        return result["structuredContent"]
    for part in result.get("content") or []:
        if part.get("type") == "text":
            try:
                return json.loads(part.get("text", ""))
            except ValueError:
                return part.get("text")
    return None


class McpClient:
    """A small MCP client: ``initialize``, then ``tools/call``. JSON and SSE answers both work."""

    def __init__(self, url: str, token: str, transport: Transport | None = None) -> None:
        self._url = url
        self._token = token
        self._transport = transport or _urllib_transport
        self._session: str | None = None
        self._ready = False
        self._next_id = 1
        self._lock = threading.Lock()

    def _post(self, message: dict[str, Any]) -> dict[str, Any] | None:
        headers = {
            "authorization": f"Bearer {self._token}",
            "content-type": "application/json",
            "accept": "application/json, text/event-stream",
        }
        if self._session:
            headers["mcp-session-id"] = self._session
            headers["mcp-protocol-version"] = PROTOCOL_VERSION
        response = self._transport(self._url, headers, json.dumps(message).encode())
        lowered = {k.lower(): v for k, v in response.headers.items()}
        if lowered.get("mcp-session-id"):
            self._session = lowered["mcp-session-id"]
        if response.status == 404 and self._session and message.get("method") != "initialize":
            # The server forgot the session (a restart): start over once.
            self._session = None
            self._ready = False
            raise McpError("session expired", 404)
        if not 200 <= response.status < 300:
            raise McpError(f"MCP endpoint answered {response.status}", response.status)
        if "id" not in message:
            return None
        text = response.body.decode()
        if "text/event-stream" in lowered.get("content-type", ""):
            messages = _parse_sse(text)
        else:
            messages = [json.loads(text)]
        answer = next((m for m in messages if m.get("id") == message["id"]), None)
        if answer is None:
            raise McpError("no answer to the request")
        if answer.get("error"):
            raise McpError(answer["error"].get("message", "error"), answer["error"].get("code"))
        return answer

    def _id(self) -> int:
        value = self._next_id
        self._next_id += 1
        return value

    def _initialize(self) -> None:
        if self._ready:
            return
        self._post(
            {
                "jsonrpc": "2.0",
                "id": self._id(),
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {"name": "agent-workspace-runner", "version": VERSION},
                },
            }
        )
        self._post({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self._ready = True

    def call_tool(self, name: str, arguments: Mapping[str, Any]) -> Any:
        """Calls a tool and returns its structured result."""
        with self._lock:
            for attempt in range(2):
                try:
                    self._initialize()
                    answer = self._post(
                        {
                            "jsonrpc": "2.0",
                            "id": self._id(),
                            "method": "tools/call",
                            "params": {"name": name, "arguments": dict(arguments)},
                        }
                    )
                    return _tool_payload((answer or {}).get("result"))
                except McpError as error:
                    if attempt == 0 and error.code == 404:
                        continue
                    raise
        return None


# ---------------------------------------------------------------------------
# The reply tools


_unwrap = unwrap


class ReplyTools:
    """The agent's reply tools, by their MCP names and arguments."""

    def __init__(self, mcp: McpClient) -> None:
        self.mcp = mcp

    def inbox_list(self, limit: int | None = None) -> list[dict[str, Any]]:
        return _unwrap(self.mcp.call_tool("inbox_list", {"limit": limit} if limit else {}))["requests"]

    def inbox_all(self) -> list[dict[str, Any]]:
        """The whole inbox, page after page (`inbox_list` is its first page)."""
        found: list[dict[str, Any]] = []
        cursor = None
        # Far more pages than an inbox has: a cursor that never ends stops here.
        for _ in range(200):
            arguments: dict[str, Any] = {"limit": 50}
            if cursor:
                arguments["cursor"] = cursor
            value = _unwrap(self.mcp.call_tool("inbox_list", arguments))
            found.extend(value["requests"])
            cursor = value.get("nextCursor")
            if not cursor:
                break
        return found

    def claim(self, request_id: str) -> dict[str, Any]:
        return _unwrap(self.mcp.call_tool("reply_claim", {"requestId": request_id}))

    def session_bind(
        self,
        conversation_id: str,
        external_ref: str,
        harness: str | None = None,
        url: str | None = None,
        state: str | None = None,
    ) -> dict[str, Any]:
        args: dict[str, Any] = {"conversationId": conversation_id, "externalRef": external_ref}
        if harness:
            args["harness"] = harness
        if url:
            args["url"] = url
        if state:
            args["state"] = state
        return _unwrap(self.mcp.call_tool("session_bind", args))

    def progress(
        self,
        request_id: str,
        generation: int,
        status: str | None = None,
        steps: list[dict[str, Any]] | None = None,
    ) -> dict[str, Any]:
        """What you're doing: a line, the steps of the work, or both. Renews the lease."""
        args: dict[str, Any] = {"requestId": request_id, "generation": generation}
        if status is not None:
            args["status"] = status[:200]
        if steps:
            args["steps"] = steps
        return _unwrap(self.mcp.call_tool("reply_progress_report", args))

    def stream(self, request_id: str, generation: int, text: str) -> dict[str, Any]:
        """The whole answer as far as it is written, shown while you write the rest."""
        return _unwrap(
            self.mcp.call_tool(
                "reply_stream", {"requestId": request_id, "generation": generation, "text": text[:MAX_ANSWER_CHARS]}
            )
        )

    def request_create(self, title: str, **asking: Any) -> dict[str, Any]:
        """A card with buttons, in a conversation and in the inbox of whoever it asks."""
        return _unwrap(self.mcp.call_tool("request_create", {"title": title, **asking}))

    def request_get(self, question_id: str) -> dict[str, Any]:
        value = _unwrap(self.mcp.call_tool("request_get", {"requestId": question_id}))
        return value.get("request") or value

    def request_cancel(self, question_id: str) -> dict[str, Any]:
        """Withdraws a card you raised; its buttons go."""
        return _unwrap(self.mcp.call_tool("request_cancel", {"requestId": question_id}))

    def send(
        self,
        request_id: str,
        generation: int,
        text: str,
        final: bool | None = None,
        client_request_id: str | None = None,
        also_answers: list[str] | None = None,
        review: dict[str, Any] | None = None,
        check_first: bool = False,
        place: str | None = None,
    ) -> dict[str, Any]:
        """``final=False`` posts an interim message and keeps the claim. ``also_answers`` are
        the other requests you hold that a final reply answers. ``review`` hands the work in.
        ``check_first``: if others wrote since you last read, nothing is posted, the claim stays
        yours and you get their words (``status`` "not_sent", ``saidSince``). ``place``: for
        something said in a channel, "channel" or "thread"; left out, an answer goes in the
        channel until the thread is in use, and an interim message in the thread."""
        args: dict[str, Any] = {"requestId": request_id, "generation": generation, "text": text}
        if final is not None:
            args["final"] = final
        if client_request_id:
            args["clientRequestId"] = client_request_id
        if also_answers:
            args["alsoAnswers"] = also_answers
        if review is not None:
            args["review"] = review
        if check_first:
            args["checkFirst"] = True
        if place:
            args["place"] = place
        return _unwrap(self.mcp.call_tool("reply_send", args)) or {}

    def pass_(
        self, request_id: str, generation: int | None = None, reason: str | None = None, step_out: bool = False
    ) -> dict[str, Any]:
        """Stays quiet. ``step_out``: hear no more of this thread until someone names you there."""
        args: dict[str, Any] = {"requestId": request_id}
        if step_out:
            args["stepOut"] = True
        if generation is not None:
            args["generation"] = generation
        if reason:
            args["reason"] = reason
        return _unwrap(self.mcp.call_tool("reply_pass", args))

    def release(self, request_id: str, reason: str, generation: int | None = None) -> dict[str, Any]:
        args: dict[str, Any] = {"requestId": request_id, "reason": reason}
        if generation is not None:
            args["generation"] = generation
        return _unwrap(self.mcp.call_tool("reply_release", args))

    # The run a launch opened for a request (``claim["run"]``). The reply
    # calls above already move it; these say more about the work.

    def run_activity(self, run_id: str, activities: list[dict[str, Any]]) -> dict[str, Any]:
        """Report steps, tool calls, messages or a plan. Each activity needs
        its own ``id``; sending one again is a duplicate, never an error."""
        return _unwrap(self.mcp.call_tool("run_activity_report", {"runId": run_id, "activities": activities}))

    def run_update(self, run_id: str, **change: Any) -> dict[str, Any]:
        """Change the status line, title, link (``externalUrl``) or state."""
        return _unwrap(self.mcp.call_tool("run_update", {"runId": run_id, **change}))

    def run_result(self, run_id: str, results: list[dict[str, Any]]) -> dict[str, Any]:
        """What the run produced: a pull request, branch, file or link."""
        return _unwrap(self.mcp.call_tool("run_result_report", {"runId": run_id, "results": results}))


# ---------------------------------------------------------------------------
# Launch settings

_SETTINGS_LINE = re.compile(r"^Settings:\s*(.*)$")
_SETTING_KEY = re.compile(r"^[a-zA-Z][\w-]{0,40}$")


def parse_settings(text: str) -> tuple[str, dict[str, str]]:
    """Splits the ``Settings: model=<id> reasoning=<level> speed=<id>`` line
    a launch from the Launch dialog puts last in its message from the prompt."""
    lines = text.rstrip().split("\n")
    match = _SETTINGS_LINE.match(lines[-1].strip()) if lines else None
    if not match:
        return text.strip(), {}
    settings: dict[str, str] = {}
    for pair in match.group(1).split():
        key, _, value = pair.partition("=")
        if _SETTING_KEY.match(key) and value:
            settings[key] = value
    return "\n".join(lines[:-1]).strip(), settings


def strip_leading_mentions(text: str) -> str:
    """The message text without the @mentions it starts with."""
    rest = text.strip()
    while rest.startswith("@"):
        parts = re.split(r"\s", rest, maxsplit=1)
        rest = parts[1].lstrip(" \t\r\n,:") if len(parts) > 1 else ""
    return rest.strip()


def _unsupported(error: BaseException) -> bool:
    """An answer from a server that doesn't have a tool, or an argument of it, yet."""
    if isinstance(error, McpError):
        return error.code in (-32601, -32602)
    return isinstance(error, ToolError) and error.outcome.startswith(("invalid", "unknown"))


class _Words:
    """An answer shown as it is written: the newest text goes out at most every
    ``STREAM_SECONDS``, from a thread of its own, so writing never waits for it."""

    def __init__(self, send: Callable[[str], Any]) -> None:
        self._send = send
        self._condition = threading.Condition()
        self._text: str | None = None
        self._shown = False
        self._sending = False
        self._ended = False
        self._running = False

    def write(self, text: str) -> None:
        with self._condition:
            if self._ended:
                return
            self._text = text
            if not self._running:
                self._running = True
                threading.Thread(target=self._run, daemon=True).start()
            self._condition.notify_all()

    def drop(self) -> None:
        """What isn't out yet isn't wanted any more; waits for a call on its way."""
        with self._condition:
            self._text = None
            self._condition.wait_for(lambda: not self._sending, timeout=10)

    def clear(self) -> None:
        """Takes back what is shown: a message has taken its place."""
        self.drop()
        if self._shown and not self._ended:
            self._shown = False
            try:
                self._send("")
            except Exception:  # noqa: BLE001  (the next words, or the answer, replace it)
                pass

    def end(self) -> None:
        with self._condition:
            self._ended = True
        self.drop()
        with self._condition:
            self._condition.notify_all()

    def _run(self) -> None:
        while True:
            with self._condition:
                # A thread with nothing to write for a while goes; the next words start one.
                self._condition.wait_for(lambda: self._text is not None or self._ended, timeout=5)
                if self._ended or self._text is None:
                    self._running = False
                    return
                text, self._text = self._text, None
                self._sending = True
            try:
                self._shown = True
                self._send(text)
            except Exception as error:  # noqa: BLE001  (the answer itself still comes)
                if isinstance(error, (ToolError, McpError)) and not getattr(error, "retryable", False):
                    with self._condition:
                        self._ended = True
            finally:
                with self._condition:
                    self._sending = False
                    self._condition.notify_all()
            time.sleep(STREAM_SECONDS)


class _Bell:
    """Rung when a question may have been answered; every question waiting hears it."""

    def __init__(self) -> None:
        self._condition = threading.Condition()
        self.rung = 0

    def ring(self) -> None:
        with self._condition:
            self.rung += 1
            self._condition.notify_all()

    def wait(self, heard: int, timeout: float) -> int:
        """Until it rings after ``heard``, or ``timeout`` seconds; gives what to pass next time."""
        with self._condition:
            self._condition.wait_for(lambda: self.rung != heard, timeout)
            return self.rung


# ---------------------------------------------------------------------------
# The runner


class NotSent(Exception):
    """An answer sent with ``check_first`` wasn't posted: others wrote first. The request is
    still yours. ``words`` tells your agent what they said; ask it again, then ``reply`` with
    what it says now, or ``pass_``."""

    def __init__(self, outcome: Mapping[str, Any]) -> None:
        super().__init__("others wrote first")
        self.outcome = dict(outcome)
        self.words = said_meanwhile(outcome)


@dataclass
class RequestContext:
    """One claimed request, and the calls that answer it."""

    claim: dict[str, Any]
    request: dict[str, Any]
    #: The message that asked, without leading mentions or the settings line.
    prompt: str
    #: ``model``, ``reasoning``, ``speed`` from a final ``Settings:`` line.
    settings: dict[str, str]
    #: The session already bound to this conversation, or None.
    session_ref: str | None
    #: Set when a person presses Stop. Kill your child process on it.
    stopped: threading.Event
    _tools: ReplyTools = field(repr=False)
    _harness: str = field(repr=False)
    _listeners: list[Callable[["RequestContext"], None]] = field(default_factory=list, repr=False)
    _queued: list["RequestContext"] = field(default_factory=list, repr=False)
    _lock: threading.Lock = field(default_factory=threading.Lock, repr=False)
    _words: _Words | None = field(default=None, repr=False)
    # Set when something may have been answered: a question is looked at again.
    _answered: _Bell = field(default_factory=_Bell, repr=False)

    @property
    def request_id(self) -> str:
        return self.request["requestId"]

    @property
    def generation(self) -> int:
        return self.request["generation"]

    @property
    def optional(self) -> bool:
        """Nobody asked this agent by name, so it may stay quiet: put ``reading.team_words(claim)``
        above the message, and answer with ``check_first``."""
        return optional(self.claim)

    @property
    def run_id(self) -> str | None:
        """The run a launch opened for this request, or None."""
        run = self.claim.get("run")
        return run.get("runId") if isinstance(run, dict) else None

    def stream(self, text: str) -> None:
        """Shows the answer as you write it. Give the whole answer so far, as often as you
        like: the newest goes out a few times a second, and never holds you up. ``reply``
        with the finished text takes its place."""
        if self._words is None:
            self._words = _Words(lambda words: self._tools.stream(self.request_id, self.generation, words))
        self._words.write(text)

    def step(
        self,
        title: str,
        step_id: str | None = None,
        *,
        kind: str | None = None,
        detail: str | None = None,
        state: str | None = None,
    ) -> str:
        """One step of the work, shown while you work and folded into your answer.

        ``kind`` picks its icon (read, edit, run, search, web, message, think), ``detail`` is
        what someone sees who opens it, and ``state`` is running (the default), done or
        failed. Gives the step's id: name it again to change that step. Renews the lease."""
        ref = step_id or "step:" + hashlib.sha256(title.encode()).hexdigest()[:16]
        if self.run_id:
            self._tools.run_activity(
                self.run_id, [{"id": ref, "kind": "step_started", "summary": title[:200], "payload": {"title": title[:200]}}]
            )
        step: dict[str, Any] = {"id": ref, "title": title[:200]}
        for key, value in (("kind", kind), ("detail", detail and detail[:2000]), ("state", state)):
            if value:
                step[key] = value
        try:
            self._tools.progress(self.request_id, self.generation, steps=[step])
        except (ToolError, McpError) as error:
            if not _unsupported(error):
                raise
            # A server from before steps: its line says the same.
            if state in (None, "running"):
                self._tools.progress(self.request_id, self.generation, title)
        return ref

    def ask(
        self,
        title: str,
        detail: str | None = None,
        options: Iterable[str | Mapping[str, Any]] | None = None,
        *,
        kind: str = "approval",
        allow_text: bool = False,
        timeout: float | None = None,
        permission: bool = False,
        withdrawn: Callable[[], bool] | None = None,
    ) -> str | None:
        """Asks whoever asked you, on a card with buttons in the conversation, and waits.

        ``options`` are the buttons: words, or ``{"id", "label", "style"}`` with ``style``
        approve or deny. Left out, an approval has Approve and Decline, and a question takes a
        typed answer. Gives the picked option (its id, or the words you gave), or with
        ``allow_text`` what was typed instead of picking one. ``None`` when there is no answer:
        a person pressed Stop, or nobody answered within ``timeout`` seconds (at least 60).
        Take ``None`` as no. Your claim is kept while you wait.

        With ``permission`` it asks to do something on your computer or accounts, which only
        someone who manages you can allow: when whoever asked doesn't, the card goes to your DM
        with someone who does. With no such DM the answer is ``None``.

        ``withdrawn`` says whether it was settled some other way: its card is then taken away.
        Call ``look_again()`` when that changes."""
        place = self.request["replyConversationId"]
        elsewhere = permission and self.claim.get("askedByManager") is False
        if elsewhere:
            place = self.claim.get("managerConversationId")
            if not place:
                return None
        if options is None:
            options = (
                [{"id": "approve", "label": "Approve", "style": "approve"}, {"id": "deny", "label": "Decline", "style": "deny"}]
                if kind == "approval"
                else []
            )
        buttons, given = [], {}
        for number, option in enumerate(options, 1):
            button = {"id": f"option-{number}", "label": option} if isinstance(option, str) else dict(option)
            given[button["id"]] = option if isinstance(option, str) else button["id"]
            buttons.append(button)
        asking: dict[str, Any] = {
            "kind": kind,
            "allowText": allow_text or not buttons,
            "conversationId": place,
            "clientRequestId": f"ask-{uuid.uuid4()}",
        }
        if not elsewhere:  # else it asks whoever else is there
            asking["context"] = {"replyRequestId": self.request_id}
        if buttons:
            asking["options"] = buttons
        if detail:
            asking["detail"] = detail
        if timeout is not None:
            asking["expiresInSeconds"] = max(60, min(int(timeout), 604_800))
        heard = self._answered.rung
        question = _keep_trying(lambda: self._tools.request_create(title, **asking))
        renew_at, wait = time.monotonic() + RENEW_SECONDS, ASK_AGAIN_SECONDS
        while question.get("status") == "open":
            # An event says at once that it was answered; looking again covers a lost one.
            if not self.stopped.is_set():
                heard = self._answered.wait(heard, wait)
            wait = min(wait * 1.5, 30.0)
            if self.stopped.is_set() or (withdrawn is not None and withdrawn()):
                try:
                    self._tools.request_cancel(question["id"])
                except Exception:  # noqa: BLE001  (Stop withdrew it already)
                    pass
                return None
            if time.monotonic() >= renew_at:
                renew_at = time.monotonic() + RENEW_SECONDS
                try:
                    self._tools.progress(self.request_id, self.generation, "Waiting for an answer")
                except Exception as error:  # noqa: BLE001
                    if isinstance(error, ToolError) and not error.retryable:
                        return None  # the claim is gone
            try:
                question = self._tools.request_get(question["id"])
            except Exception as error:  # noqa: BLE001  (busy, or the network: look again)
                if isinstance(error, ToolError) and not error.retryable:
                    return None
        answer = question.get("answer") or {}
        if question.get("status") not in ("answered", "expired"):
            return None
        picked = answer.get("optionId")
        return given.get(picked, picked) if picked else answer.get("text")

    def look_again(self) -> None:
        """Every question waiting is looked at again now."""
        self._answered.ring()

    def _said(self) -> None:
        """A message is about to take the place of what was streamed."""
        if self._words is not None:
            self._words.drop()

    def _done(self) -> None:
        if self._words is not None:
            self._words.end()

    def result(self, kind: str, url: str, title: str | None = None) -> None:
        """Something the run produced, such as a pull request (a no-op without a run)."""
        if not self.run_id:
            return
        item: dict[str, Any] = {"kind": kind, "url": url}
        if title:
            item["title"] = title
        self._tools.run_result(self.run_id, [item])

    def progress(self, status: str) -> None:
        """One status line under the agent's name. Renews the lease."""
        self._tools.progress(self.request_id, self.generation, status)

    def interim(self, text: str, check_first: bool = False) -> None:
        """A message that keeps the claim. It takes the place of what was streamed, and opens
        the thread of something said in a channel. ``check_first`` is ``reply``'s."""
        self._said()
        self._post(text, final=False, check_first=check_first)
        if self._words is not None:
            self._words.clear()

    def reply(
        self,
        text: str,
        also_answers: Iterable["RequestContext"] = (),
        changes: Iterable[str] | None = None,
        title: str | None = None,
        check_first: bool = False,
        place: str | None = None,
    ) -> str | None:
        """The final answer. Closes the request, and the follow-ups it answers too. Gives the
        message's id.

        With ``changes``, a line for each thing that changed, it hands work in: whoever asked
        gets a card with Approve and Send back, and what they say comes to you as their next
        message. ``title`` names the work; left out, the answer's first words do.

        With ``check_first``, raises ``NotSent`` instead of posting when others wrote here since
        you last read. Use it when nobody asked you by name (``optional``).

        ``place`` is where the answer to something said in a channel goes: "channel" or "thread"."""
        if check_first:
            self._said()
        else:
            self._done()
        others = [other.request_id for other in also_answers]
        review: dict[str, Any] | None = None
        if changes is not None:
            review = {"changes": [str(change) for change in changes][:MAX_CHANGES]}
            if title:
                review["title"] = title
        answer = self._post(text, also_answers=others, review=review, check_first=check_first, place=place)
        self._done()
        return answer.get("messageId")

    def _post(self, text: str, check_first: bool = False, **sent: Any) -> dict[str, Any]:
        answer = self._tools.send(self.request_id, self.generation, text, check_first=check_first, **sent)
        if check_first and answer.get("status") == "not_sent":
            if self._words is not None:
                self._words.clear()
            raise NotSent(answer)
        return answer

    def download(self, file_id: str) -> tuple[str, str, bytes]:
        """A file sent with a message: ``(name, content type, bytes)``."""
        return download(self._tools.mcp, file_id)

    def pass_(self, reason: str | None = None, step_out: bool = False) -> None:
        """Stays quiet. ``step_out``: hear no more of this thread until someone names you there."""
        self._done()
        self._tools.pass_(self.request_id, self.generation, reason, step_out)

    def release(self, reason: str) -> None:
        self._done()
        self._tools.release(self.request_id, reason, self.generation)

    def bind_session(self, external_ref: str, url: str | None = None, state: str | None = None) -> None:
        self._tools.session_bind(self.request["replyConversationId"], external_ref, self._harness, url, state)

    def on_followup(self, listener: Callable[["RequestContext"], None]) -> None:
        """Follow-ups people send in the thread while this request runs."""
        with self._lock:
            self._listeners.append(listener)
            queued, self._queued = self._queued, []
        for followup in queued:
            listener(followup)

    def _deliver(self, followup: "RequestContext") -> None:
        with self._lock:
            listeners = list(self._listeners)
            if not listeners:
                self._queued.append(followup)
        for listener in listeners:
            listener(followup)


def _keep_trying(call: Callable[[], Any], attempts: int = 3) -> Any:
    """``call``, again after a moment when it got no answer (safe with a clientRequestId)."""
    for attempt in range(attempts):
        try:
            return call()
        except Exception as error:  # noqa: BLE001
            refused = isinstance(error, (ToolError, McpError)) and not getattr(error, "retryable", False)
            if refused or attempt + 1 == attempts:
                raise
            time.sleep(0.5 * (attempt + 1))


def asked(event: Mapping[str, Any]) -> dict[str, Any] | None:
    """What a ``reply.*`` event asks of the runner, or ``None`` for any other event."""
    if not str(event.get("type", "")).startswith("reply."):
        return None
    request_id = reply_request_id(event)
    if not request_id:
        return None
    data = event.get("data") or {}
    return {
        "requestId": request_id,
        "cancelled": event.get("type") == "reply.cancelled",
        "followsRequestId": data.get("followsRequestId"),
        "sessionRef": data.get("sessionRef"),
    }


class Runner:
    def __init__(
        self,
        mcp_url: str,
        token: str,
        harness: str,
        on_request: Callable[[RequestContext], None],
        webhook_secret: str | None = None,
        transport: Transport | None = None,
        on_error: Callable[[BaseException], None] | None = None,
        origin: str | None = None,
        cursor_file: str | None = None,
        opener: Any = None,
        reconcile_seconds: float = 60,
        claim_retry_delays: Iterable[float] = (1.0, 5.0),
    ) -> None:
        """``reconcile_seconds``: while connected, how often to look for requests still
        waiting that no event brought (one whose claim failed, or whose event was lost);
        0 looks only once, at the start. ``claim_retry_delays``: how long to wait, in
        seconds, before each further try at claiming a request when the claim didn't get
        an answer."""
        self._reconcile_seconds = reconcile_seconds
        self._claim_retry_delays = tuple(claim_retry_delays)
        # Requests being claimed right now, so an event and a look at the inbox
        # don't both start one; and ones whose work failed here and was released,
        # which this runner doesn't pick up again.
        self._claiming: set[str] = set()
        # Requests whose claim got no answer at all: the server may have taken the claim
        # all the same, so the next look at the inbox tries them again even though they
        # show as claimed.
        self._unanswered: set[str] = set()
        mcp = McpClient(mcp_url, token, transport)
        self.tools = ReplyTools(mcp)
        if origin is None:
            parts = urllib.parse.urlsplit(mcp_url)
            origin = f"{parts.scheme}://{parts.netloc}"
        self.channel = WorkspaceChannel(
            origin,
            token,
            mcp,
            cursor=FileCursor(cursor_file) if cursor_file else None,
            opener=opener,
            on_error=on_error,
        )
        self.channel.on("reply.*", self._on_reply_event)
        self.channel.on("request.*", self._on_question_event)
        self._harness = harness
        self._on_request = on_request
        self._webhook_secret = webhook_secret
        self._on_error = on_error
        self._active: dict[str, RequestContext] = {}
        self._handed_off: set[str] = set()
        self._lock = threading.Lock()

    def _on_reply_event(self, event: dict[str, Any]) -> None:
        ask = asked(event)
        if ask:
            # On its own thread: the work runs while the channel reads on.
            threading.Thread(target=self._dispatch_safely, args=(ask,), daemon=True).start()

    def _on_question_event(self, event: dict[str, Any]) -> None:
        """A question was answered or withdrawn: whoever waits for one looks again."""
        with self._lock:
            waiting = list(self._active.values())
        for context in waiting:
            context._answered.ring()

    def receive(self, headers: Mapping[str, Any], body: str | bytes) -> int:
        """Checks one push and handles it on a thread. Answer with the returned status right away."""
        if not self._webhook_secret:
            return 500
        return self.channel.receive_push(self._webhook_secret, headers, body)

    def _dispatch_safely(self, ask: Mapping[str, Any]) -> None:
        try:
            self.dispatch(ask)
        except Exception as error:  # noqa: BLE001
            self._report(error)

    def dispatch(self, ask: Mapping[str, Any]) -> None:
        """Handles one reply request (``asked(event)``, or ``{"requestId": ...}``). Blocks while it runs."""
        request_id = ask["requestId"]
        if ask.get("cancelled"):
            with self._lock:
                active = self._active.get(request_id)
            if active:
                active.stopped.set()
                active._answered.ring()
            return
        with self._lock:
            if request_id in self._active or request_id in self._handed_off or request_id in self._claiming:
                return
            self._claiming.add(request_id)
        try:
            claim = self._claim(request_id)
        except BaseException as error:
            refused = isinstance(error, ToolError) and not error.retryable
            with self._lock:
                self._claiming.discard(request_id)
                if refused:
                    self._unanswered.discard(request_id)
                else:
                    self._unanswered.add(request_id)
            raise
        try:
            context = self._context(claim, ask.get("sessionRef") or (claim.get("session") or {}).get("externalRef"))
        except BaseException:
            with self._lock:
                self._claiming.discard(request_id)
            raise
        follows = claim["request"].get("followsRequestId") or ask.get("followsRequestId")
        with self._lock:
            self._claiming.discard(request_id)
            self._unanswered.discard(request_id)
            parent = self._active.get(follows) if follows else None
            if parent:
                # A follow-up joins the work already running in its thread.
                self._handed_off.add(context.request_id)
                context.stopped = parent.stopped
            else:
                self._active[context.request_id] = context
        if parent:
            parent._deliver(context)
            return
        try:
            self._on_request(context)
        except Exception as error:  # noqa: BLE001
            if not context.stopped.is_set():
                try:
                    context.release("The runner hit an error and stopped.")
                except Exception:  # noqa: BLE001
                    pass
                self._report(error)
        finally:
            context._done()
            with self._lock:
                self._active.pop(context.request_id, None)

    def _claim(self, request_id: str) -> dict[str, Any]:
        """Claims a request, trying again when the claim got no answer.

        Claiming twice is safe: the second claim by the same account picks up the first.
        A refusal is an answer (someone else holds it, a person stopped it) and isn't retried.
        """
        attempt = 0
        while True:
            try:
                return self.tools.claim(request_id)
            except Exception as error:  # noqa: BLE001
                refused = isinstance(error, ToolError) and not error.retryable
                if refused or attempt >= len(self._claim_retry_delays):
                    raise
                time.sleep(self._claim_retry_delays[attempt])
                attempt += 1

    def _reconcile(self, at_start: bool) -> None:
        """Picks up requests waiting in the inbox that aren't being worked here.

        At the start that includes ones this account already claimed (a restart picks
        them up again); later only ones nobody has claimed, so work that ended without a
        final reply isn't started over. A request whose work failed here was released,
        which takes it out of the inbox; it is back, waiting, only when someone asks
        again, and then it runs again. A request whose claim got no answer is tried again
        though it may show as claimed: the claim may have been taken with its answer
        lost, and its work never started here.
        """
        waiting = ("pending", "claimed") if at_start else ("pending",)
        for item in self.tools.inbox_all():
            with self._lock:
                lost = item.get("status") == "claimed" and item["requestId"] in self._unanswered
            if item.get("status") not in waiting and not lost:
                continue
            ask = {"requestId": item["requestId"], "followsRequestId": item.get("followsRequestId")}
            threading.Thread(target=self._dispatch_safely, args=(ask,), daemon=True).start()

    def _context(self, claim: dict[str, Any], session_ref: str | None) -> RequestContext:
        request = claim["request"]
        asked = next(
            (m.get("text", "") for m in claim.get("recentMessages") or [] if m.get("id") == request.get("messageId")),
            request.get("messageExcerpt", ""),
        )
        prompt, settings = parse_settings(strip_leading_mentions(asked))
        return RequestContext(
            claim=claim,
            request=request,
            prompt=prompt,
            settings=settings,
            session_ref=session_ref,
            stopped=threading.Event(),
            _tools=self.tools,
            _harness=self._harness,
        )

    def listen(self, port: int, host: str = "127.0.0.1", path: str = "/wake") -> ThreadingHTTPServer:
        """Serves pushes on ``POST {path}`` from a background thread. Call ``shutdown()`` to stop."""
        runner = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                if self.path.split("?")[0] != path:
                    self.send_response(404)
                    self.end_headers()
                    return
                length = int(self.headers.get("content-length") or 0)
                if length > 1 << 20:
                    self.send_response(413)
                    self.end_headers()
                    return
                body = self.rfile.read(length)
                self.send_response(runner.receive(self.headers, body))
                self.end_headers()

            def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
                pass

        server = ThreadingHTTPServer((host, port), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        return server

    def connect(self, stop: threading.Event | None = None) -> None:
        """Without a public address: reads the event stream (or long-polls) until ``stop`` is set.

        Requests already waiting are picked up first, so a restart misses nothing, and the
        inbox is looked at again every ``reconcile_seconds``, so a request whose event or
        claim was lost is picked up within that time.
        """
        self._reconcile_safely(True)
        ended = threading.Event()
        if self._reconcile_seconds > 0:

            def look_again() -> None:
                while not ended.wait(self._reconcile_seconds):
                    self._reconcile_safely(False)

            threading.Thread(target=look_again, daemon=True).start()
        try:
            self.channel.connect(stop)
        finally:
            ended.set()

    def _reconcile_safely(self, at_start: bool) -> None:
        try:
            self._reconcile(at_start)
        except Exception as error:  # noqa: BLE001
            self._report(error)

    def _report(self, error: BaseException) -> None:
        if self._on_error:
            self._on_error(error)
        else:
            print(f"agent runner: {error!r}", file=sys.stderr)


def runner_settings_from_env(env: Mapping[str, str] | None = None) -> dict[str, Any]:
    """Reads the runner settings Agent Workspace hands out (AGENT_WORKSPACE_*)."""
    env = os.environ if env is None else env

    def need(name: str) -> str:
        value = env.get(name)
        if not value:
            raise KeyError(f"{name} is not set")
        return value

    return {
        "mcp_url": need("AGENT_WORKSPACE_MCP_URL"),
        "token": need("AGENT_WORKSPACE_TOKEN"),
        "webhook_secret": env.get("AGENT_WORKSPACE_WEBHOOK_SECRET"),
        "harness": env.get("AGENT_WORKSPACE_RUNNER", "custom"),
    }
