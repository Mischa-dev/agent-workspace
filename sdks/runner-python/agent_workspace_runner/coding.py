"""Claude Code and Codex answering live in a conversation.

A ``CodingAgent`` runs the program on this computer for each request and shows
the work as it happens: its words as it writes them, a step for each thing it
does, its permission prompts and questions as cards with buttons, and what
people send meanwhile steered into the work. Give it to a ``Runner``::

    Runner(on_request=CodingAgent("claude-code", "~/site"), harness="claude_code", ...)

It talks to the programs the way editors do: ``claude -p`` with stream-json in
and out, and ``codex app-server``.
"""

from __future__ import annotations

import collections
import json
import logging
import os
import queue
import re
import shutil
import signal
import subprocess
import tempfile
import threading
import time
import urllib.parse
from typing import Any, Callable, Iterable, Iterator, Mapping

from . import MAX_ANSWER_CHARS, RENEW_SECONDS, VERSION, NotSent, RequestContext, reading, strip_leading_mentions
from .channel import unwrap

__all__ = ["CodingAgent"]

logger = logging.getLogger(__name__)

#: What is said before a tool is a step up to this long, and a message of its own beyond it.
MAX_STEP_CHARS = 2_000
MAX_DETAIL_CHARS = 7_000
MAX_OPTIONS = 8
MAX_OPTION_CHARS = 200
MAX_FILES = 10
MAX_FILE_BYTES = 25 * 1024 * 1024
#: How long a program told to stop has before it is killed.
STOP_SECONDS = 5.0
#: The runner's own secrets never reach a program it starts.
SECRETS = ("AGENT_WORKSPACE_TOKEN", "AGENT_WORKSPACE_WEBHOOK_SECRET")

ABOUT = (
    "You are answering in a team chat, Agent Workspace. The last thing you write is posted as your answer; "
    "what you write before that shows as a step of the work. Whoever asked can't see your screen or your tools' output."
)


class CodingAgent:
    """Answers each request with a coding program working in ``folder``.

    ``program`` is ``"claude-code"`` or ``"codex"``; ``command`` is how to start it when it isn't
    on the PATH under its own name, and ``args`` go after it. ``state_file`` keeps what each
    session has of its conversation, so a restart doesn't repeat it."""

    def __init__(
        self,
        program: str,
        folder: str,
        *,
        command: Iterable[str] | None = None,
        args: Iterable[str] = (),
        state_file: str | None = None,
        env: Mapping[str, str] | None = None,
    ) -> None:
        if program not in PROGRAMS:
            raise ValueError(f"program is one of {', '.join(PROGRAMS)}")
        self._turn = PROGRAMS[program]
        self.folder = os.path.abspath(os.path.expanduser(folder))
        self.command = [*(command or [self._turn.executable]), *args]
        self.env = {**{k: v for k, v in os.environ.items() if k not in SECRETS}, **(env or {})}
        self._known = reading.Known(state_file)
        self._lock = threading.Lock()
        # By conversation: whose turn it is, its session, and what was allowed for it.
        self._turns: dict[str, threading.Lock] = {}
        self._sessions: dict[str, str] = {}
        self._allowed: dict[str, set[str]] = {}
        self._me: str | None = None

    def __call__(self, request: RequestContext) -> None:
        place = request.request["replyConversationId"]
        with self._lock:
            turn = self._turns.setdefault(place, threading.Lock())
        # One at a time in a conversation: a message sent to be done next waits here.
        while not turn.acquire(timeout=0.2 if request.stopped.is_set() else RENEW_SECONDS):
            if request.stopped.is_set():
                return
            _quietly(lambda: request.progress("Waiting for the work before this"))
        try:
            later = [] if request.stopped.is_set() else self._answer(request, place)
        finally:
            turn.release()
        for followup in later:
            self(followup)

    def _answer(self, request: RequestContext, place: str, words: str | None = None, looks: int = 0, in_thread: bool = False) -> list[RequestContext]:
        """One turn of the program. Gives the follow-ups that need a turn of their own.
        ``words``: what others said meanwhile, when its answer to this wasn't posted.
        ``in_thread``: it chose the thread for that one."""
        bound = request.claim.get("session") or {}
        session = self._sessions.get(place)
        if session is None and bound.get("harness") in (None, request._harness):
            session = request.session_ref
        with tempfile.TemporaryDirectory(prefix="workspace-files-") as files:
            sent = _fetch_files(request, files)
            for attempt in (session, None):
                shown = _Shown(request, in_thread)
                allowed = self._allowed.setdefault(place, set())
                turn = self._turn(self, request, shown, attempt, allowed, files if sent else None)
                request.on_followup(turn.hear)
                prompt = self._prompt(request, place if attempt else None, sent)
                turn.run(words if words and attempt else f"{prompt}\n\n{words}" if words else prompt)
                if not (turn.lost_session and attempt):
                    break
        if turn.session:
            self._sessions[place] = turn.session
            _quietly(lambda: request.bind_session(turn.session))
        joined, later = turn.close()
        asked = [request, *joined]
        if request.stopped.is_set():
            # Stop ends what was sent while it worked too.
            for followup in (*joined, *later):
                _quietly(lambda followup=followup: followup.release("Stopped."))
            return []
        if turn.error:
            for each in reversed(asked):
                each.release(_cut(_one_line(turn.error), 300))
            return later
        for each in asked:
            self._known.saw(place, each.request.get("messageId"), caught_up=each is request)
        opens, answer = reading.in_thread(shown.answer(turn.answer))
        in_thread = opens or shown.in_thread
        answer = answer or "Done."
        if request.optional and not joined and reading.says_nothing(answer):
            request.pass_()
            return later
        *before, last = _pieces(answer)
        # What nobody asked it by name gives way to whoever answered meanwhile.
        look = request.optional and not joined and not shown.posted and looks < reading.LOOKS
        try:
            for index, piece in enumerate(before):
                request.interim(piece, check_first=look and not index)
            message = request.reply(last, also_answers=joined, check_first=look and not before, place=reading.place(request.claim, in_thread))
        except NotSent as unsent:
            return later + self._answer(request, place, unsent.words, looks + 1, in_thread)
        self._known.saw(place, message)
        return later

    def _prompt(self, request: RequestContext, known_as: str | None, sent: list[str]) -> str:
        """What was asked, under what the session missed. ``known_as`` is None for a new session."""
        claim = request.claim
        if self._me is None:
            _quietly(lambda: setattr(self, "_me", self._read_me(request)))
        mark, seen = self._known.of(known_as) if known_as else (None, frozenset())
        asked = reading.asked_message(claim)
        said = strip_leading_mentions(reading.said(asked)) if asked else request.prompt
        quoted = reading.quoted_message(claim)
        parts = [
            reading.team_words(claim),
            reading.answer_words(claim),
            reading.background(claim, mark, seen, self._me),
            f"[It replies to this message from {quoted.get('author') or 'someone'}]\n{reading.said(quoted)}" if quoted else None,
            f"[Files sent with it]\n{chr(10).join(sent)}" if sent else None,
        ]
        above = "\n\n".join(part for part in parts if part)
        return f"{above}\n\n[New message]\n{said}" if above else said

    @staticmethod
    def _read_me(request: RequestContext) -> str | None:
        you = (unwrap(request._tools.mcp.call_tool("briefing_get", {})) or {}).get("you") or {}
        return you.get("accountId")


# ---------------------------------------------------------------------------
# What people see


class _Shown:
    """The answer and the steps of one turn, as people see them."""

    def __init__(self, request: RequestContext, in_thread: bool = False) -> None:
        self._request = request
        self._saying = ""
        self._last_said = ""
        self._running: dict[str, tuple[str, str | None]] = {}
        self._told_at = time.monotonic()
        # Whether it chose the thread, and whether it has posted a message.
        self.in_thread = in_thread
        self.posted = False

    def say(self, text: str) -> None:
        """The whole of what is being said now."""
        self._saying = text
        words = reading.being_written(text)[1]
        if words or not text:
            self._request.stream(words)

    def past(self) -> None:
        """More comes after what was said, so it isn't the answer: it's a step of the work, or
        what opens the thread for it."""
        opens, text = reading.in_thread(self._saying.strip())
        self._saying = ""
        self.in_thread = self.in_thread or opens
        if not text:
            return
        if len(text) > MAX_STEP_CHARS or (opens and reading.place(self._request.claim, opens)):
            if self._post(text[:MAX_ANSWER_CHARS]):
                self._last_said = ""
                return
        self._last_said = text
        title = _cut(_one_line(text), 200)
        self._tell(lambda: self._request.step(title, f"said:{time.monotonic_ns()}", kind="message", detail=text[:MAX_STEP_CHARS] if text != title else None, state="done"))
        self._request.stream("")

    def _post(self, text: str) -> bool:
        """A message of its own; whether it was posted. What nobody asked for by name isn't when
        somebody wrote first: the answer gives way to them then."""
        try:
            self._request.interim(text, check_first=self._request.optional and not self.posted)
        except Exception as error:  # noqa: BLE001  (it shows as a step instead)
            logger.debug("Agent Workspace: %r", error)
            return False
        self.posted = True
        return True

    def step(self, step_id: str, title: str, kind: str, detail: str | None = None) -> None:
        self.past()
        self._running[step_id] = (_cut(_one_line(title), 200), kind)
        self._tell(lambda: self._request.step(self._running[step_id][0], step_id, kind=kind, detail=detail))

    def done(self, step_id: str, failed: bool = False) -> None:
        title, kind = self._running.pop(step_id, (None, None))
        if title:
            self._tell(lambda: self._request.step(title, step_id, kind=kind, state="failed" if failed else "done"))

    def doing(self, line: str) -> None:
        self._tell(lambda: self._request.progress(_cut(_one_line(line), 200)))

    def keep(self, others: Iterable[RequestContext]) -> None:
        """Keeps the claims while a tool runs for long: what it is doing is said again."""
        if time.monotonic() - self._told_at < RENEW_SECONDS:
            return
        title = next(reversed(self._running.values()), ("Working", None))[0]
        self.doing(title)
        for other in others:
            _quietly(lambda other=other: other.progress(title))

    def answer(self, text: str | None) -> str:
        return (text or "").strip() or self._saying.strip() or self._last_said or "Done."

    def _tell(self, call: Callable[[], Any]) -> None:
        self._told_at = time.monotonic()
        _quietly(call)


def _quietly(call: Callable[[], Any]) -> None:
    """What only shows the work never ends it."""
    try:
        call()
    except Exception as error:  # noqa: BLE001
        logger.debug("Agent Workspace: %r", error)


# ---------------------------------------------------------------------------
# The program


class _Child:
    """A program that speaks a JSON value a line."""

    def __init__(self, command: list[str], folder: str, env: Mapping[str, str]) -> None:
        self._process = subprocess.Popen(  # noqa: S603  (an argument list, never a shell)
            command,
            cwd=folder,
            env=dict(env),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            start_new_session=True,
        )
        self._lines: queue.Queue[dict[str, Any] | None] = queue.Queue()
        self._complaints: collections.deque[str] = collections.deque(maxlen=20)
        self._writing = threading.Lock()
        self._readers = [threading.Thread(target=read, daemon=True) for read in (self._read, self._read_complaints)]
        for reader in self._readers:
            reader.start()

    def _read(self) -> None:
        for line in self._process.stdout or ():
            try:
                value = json.loads(line)
            except ValueError:
                continue  # a banner
            if isinstance(value, dict):
                self._lines.put(value)
        self._lines.put(None)

    def _read_complaints(self) -> None:
        for line in self._process.stderr or ():
            if line.strip():
                self._complaints.append(line.strip())

    def send(self, value: Mapping[str, Any]) -> bool:
        with self._writing:
            try:
                assert self._process.stdin
                self._process.stdin.write(json.dumps(value) + "\n")
                self._process.stdin.flush()
                return True
            except (OSError, ValueError):
                return False  # it has gone; its output says why

    def next(self, wait: float) -> dict[str, Any] | None:
        """The next value; raises ``queue.Empty`` after ``wait`` seconds, gives None when it is gone."""
        return self._lines.get(timeout=wait)

    def complaint(self) -> str:
        self._readers[1].join(1)
        return self._complaints[-1] if self._complaints else ""

    def end(self, kill: bool = False) -> None:
        """Lets it finish by itself, or stops it with everything it started."""
        try:
            assert self._process.stdin
            self._process.stdin.close()
        except OSError:
            pass
        if not kill:
            try:
                self._process.wait(STOP_SECONDS)
            except subprocess.TimeoutExpired:
                kill = True
        for how in ("SIGTERM", "SIGKILL") if kill else ():
            self._signal(how)
            try:
                self._process.wait(STOP_SECONDS)
                break
            except subprocess.TimeoutExpired:
                continue
        # Something it left running may hold its output open; that reader goes with it.
        for reader, output in zip(self._readers, (self._process.stdout, self._process.stderr)):
            reader.join(1)
            if output and not reader.is_alive():
                output.close()

    def _signal(self, name: str) -> None:
        try:
            if hasattr(os, "killpg"):
                os.killpg(self._process.pid, getattr(signal, name))
            elif name == "SIGTERM":
                self._process.terminate()
            else:
                self._process.kill()
        except (ProcessLookupError, PermissionError):
            pass


class _Turn:
    """One request, or several joined, answered by one run of a program."""

    executable = ""
    called = ""

    def __init__(
        self,
        agent: CodingAgent,
        request: RequestContext,
        shown: _Shown,
        session: str | None,
        allowed: set[str],
        files: str | None,
    ) -> None:
        self.agent, self.request, self.shown = agent, request, shown
        self.session = session
        self.allowed = allowed
        self.files = files
        self.answer: str | None = None
        self.error: str | None = None
        self.lost_session = False
        self.child: _Child | None = None
        self._joined: list[RequestContext] = []
        self._later: list[RequestContext] = []
        self._hearing = threading.Lock()
        self.over = False
        # Questions the program settled itself while they waited.
        self.settled: set[str] = set()

    # Each program says how it starts and what its lines mean.

    def start_command(self) -> list[str]:
        raise NotImplementedError

    def begin(self, prompt: str) -> None:
        raise NotImplementedError

    def read(self, value: dict[str, Any]) -> bool:
        """One line of its output; whether the turn is over."""
        raise NotImplementedError

    def steer(self, text: str) -> bool:
        """Tells the program something while it works; whether it took it."""
        raise NotImplementedError

    def interrupt(self) -> None:
        raise NotImplementedError

    def run(self, prompt: str) -> None:
        command = self.start_command()
        found = shutil.which(command[0], path=self.agent.env.get("PATH"))
        if not found:
            self.error = f"{self.called} isn't installed on the computer I run on."
            return
        if not os.path.isdir(self.agent.folder):
            self.error = "The folder I work in isn't on this computer any more."
            return
        self.child = _Child([found, *command[1:]], self.agent.folder, self.agent.env)
        stopped = False
        try:
            self.begin(prompt)
            while True:
                if self.request.stopped.is_set():
                    stopped = True
                    self.interrupt()
                    return
                try:
                    value = self.child.next(0.25)
                except queue.Empty:
                    self.shown.keep(self._joined)
                    continue
                if value is None:
                    if self.answer is None and self.error is None:
                        why = self.child.complaint()
                        self.error = f"{self.called} stopped before it answered{f': {why}' if why else '.'}"
                    return
                if self.read(value):
                    return
        finally:
            self.over = True
            self.request.look_again()
            self.child.end(kill=stopped)

    def hear(self, followup: RequestContext) -> None:
        """Someone wrote again while it works: that goes into the work, or gets a turn after it."""
        text = strip_leading_mentions(reading.said(reading.asked_message(followup.claim))) or followup.prompt
        with self._hearing:
            if not self.over and self.child is not None and self.steer(text):
                self._joined.append(followup)
                return
            self._later.append(followup)

    def close(self) -> tuple[list[RequestContext], list[RequestContext]]:
        """The follow-ups it answered, and those that need a turn of their own."""
        with self._hearing:
            self.over = True
            return self._joined, self._later

    # -- Asking a person ----------------------------------------------------

    def allow(self, title: str, detail: str, *, chat: bool, always: bool, settled: Callable[[], bool]) -> str:
        """Asks someone who manages the agent: ``once``, ``chat``, ``always`` or ``deny``."""
        options = [{"id": "once", "label": "Allow once", "style": "approve"}]
        if chat:
            options.append({"id": "chat", "label": "Allow for this chat"})
        if always:
            options.append({"id": "always", "label": "Always allow"})
        options.append({"id": "deny", "label": "Deny", "style": "deny"})
        return self._ask(title, _cut(detail, MAX_DETAIL_CHARS), options, permission=True, withdrawn=settled) or "deny"

    def choose(self, question: str, options: list[Mapping[str, Any]], *, own_words: bool, settled: Callable[[], bool]) -> str | None:
        """A question of the program's, with its options (each a ``label`` and a ``description``)."""
        labels = [_cut(_one_line(option.get("label")), MAX_OPTION_CHARS) for option in options]
        described = [f"- **{label}**: {_one_line(option['description'])}" for label, option in zip(labels, options) if option.get("description")]
        shown = labels if all(labels) and len(labels) <= MAX_OPTIONS else []
        return self._ask(question, "\n".join(described), shown, kind="question", allow_text=own_words or not shown, withdrawn=settled)

    def _ask(self, title: str, detail: str, options: list[Any], **asking: Any) -> str | None:
        try:
            return self.request.ask(_cut(title, 2_000), detail or None, options, **asking)
        except Exception as error:  # noqa: BLE001
            logger.warning("Agent Workspace: couldn't ask: %r", error)
            return None

    def beside(self, settle: Callable[[], None]) -> None:
        """Waits for a person beside the turn, whose output is read on."""
        threading.Thread(target=settle, daemon=True).start()

    def near(self, path: Any) -> str:
        """A path as people in the project know it."""
        path = str(path or "")
        inside = os.path.relpath(path, self.agent.folder) if os.path.isabs(path) else path
        return inside if not inside.startswith("..") else os.path.basename(path)


# ---------------------------------------------------------------------------
# Claude Code

_EFFORTS = ("low", "medium", "high", "xhigh", "max")
_NOT_SHOWN = {"AskUserQuestion", "ExitPlanMode", "EnterPlanMode", "ToolSearch", "BashOutput", "KillShell", "TaskOutput"}
_LOST_SESSION = re.compile(r"No conversation found", re.IGNORECASE)


class _ClaudeCode(_Turn):
    executable = "claude"
    called = "Claude Code"

    def __init__(self, *args: Any) -> None:
        super().__init__(*args)
        # What it is saying: the parts that are whole, and the one being written.
        self._parts: list[str] = []
        self._writing = ""
        self._sent = 0
        self._taken = 0

    def start_command(self) -> list[str]:
        about = "\n\n".join(part for part in (ABOUT, self.request.claim.get("ownerInstructions")) if part)
        command = [
            *self.agent.command,
            "-p",
            *("--input-format", "stream-json", "--output-format", "stream-json", "--verbose"),
            *("--include-partial-messages", "--replay-user-messages"),
            *("--permission-prompt-tool", "stdio"),
            *("--append-system-prompt", about),
        ]
        if self.session:
            command += ["--resume", self.session]
        if self.request.settings.get("model"):
            command += ["--model", self.request.settings["model"]]
        if self.request.settings.get("reasoning") in _EFFORTS:
            command += ["--effort", self.request.settings["reasoning"]]
        if self.files:
            command += ["--add-dir", self.files]
        if self.allowed:
            command += ["--allowedTools", *sorted(self.allowed)]
        return command

    def begin(self, prompt: str) -> None:
        assert self.child
        self.child.send({"type": "control_request", "request_id": "start", "request": {"subtype": "initialize"}})
        self.steer(prompt)

    def steer(self, text: str) -> bool:
        assert self.child
        if not self.child.send({"type": "user", "message": {"role": "user", "content": text}}):
            return False
        self._sent += 1
        return True

    def interrupt(self) -> None:
        assert self.child
        self.child.send({"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}})

    def read(self, value: dict[str, Any]) -> bool:
        kind = value.get("type")
        if kind == "control_request":
            self._control(value)
        elif kind == "control_cancel_request":
            self.settled.add(str(value.get("request_id")))
            self.request.look_again()
        elif kind == "result":
            return self._result(value)
        elif value.get("parent_tool_use_id"):
            pass  # what a helper of its does: the step that started it stands for that
        elif kind == "system" and value.get("subtype") == "init":
            self.session = value.get("session_id") or self.session
        elif kind == "user" and value.get("isReplay"):
            self._taken += 1
        elif kind == "stream_event":
            self._written(value.get("event") or {})
        elif kind == "assistant" and not value.get("error"):
            for block in _blocks(value):
                self._block(block)
        elif kind == "user":
            for block in _blocks(value):
                if block.get("type") == "tool_result":
                    self.shown.done(str(block.get("tool_use_id")), failed=bool(block.get("is_error")))
        return False

    def _written(self, event: Mapping[str, Any]) -> None:
        delta = event.get("delta") or {}
        if event.get("type") == "content_block_start":
            self._writing = ""
        elif event.get("type") == "content_block_delta" and delta.get("type") == "text_delta":
            self._writing += delta.get("text") or ""
            if self._writing.strip():
                self.shown.say("\n\n".join([*self._parts, self._writing]))

    def _block(self, block: Mapping[str, Any]) -> None:
        if block.get("type") == "text" and (block.get("text") or "").strip():
            self._writing = ""
            self._parts.append(block["text"])
            self.shown.say("\n\n".join(self._parts))
        elif block.get("type") == "tool_use":
            self._parts, self._writing = [], ""
            name, given = str(block.get("name")), block.get("input") or {}
            if name == "TodoWrite":
                doing = next((todo for todo in given.get("todos") or [] if todo.get("status") == "in_progress"), None)
                if doing:
                    self.shown.doing(doing.get("activeForm") or doing.get("content") or "Working")
            elif name in _NOT_SHOWN:
                self.shown.past()
            else:
                title, icon, detail = self._step_of(name, given)
                self.shown.step(str(block.get("id")), title, icon, detail)

    def _step_of(self, name: str, given: Mapping[str, Any]) -> tuple[str, str, str | None]:
        path = given.get("file_path") or given.get("notebook_path") or given.get("path")
        if name == "Bash":
            command = str(given.get("command") or "")
            return given.get("description") or command or "Run a command", "run", command
        if name == "Read":
            return f"Read {self.near(path)}", "read", None
        if name in ("Edit", "MultiEdit", "NotebookEdit"):
            return f"Edit {self.near(path)}", "edit", None
        if name == "Write":
            return f"Write {self.near(path)}", "edit", None
        if name in ("Grep", "Glob"):
            return f"Search for {given.get('pattern') or 'files'}", "search", None
        if name == "WebSearch":
            return f"Search the web for {given.get('query') or 'something'}", "web", None
        if name == "WebFetch":
            return f"Open {_host(given.get('url'))}", "web", given.get("url")
        if name in ("Task", "Agent"):
            return given.get("description") or "Hand part of it to a helper", "think", None
        if name == "Skill":
            return f"Use the {given.get('skill') or 'right'} skill", "think", None
        return _tool_name(name), "run", None

    def _result(self, value: Mapping[str, Any]) -> bool:
        said = value.get("result")
        if self._taken and self._taken < self._sent:
            # Told something as it finished: that gets another round, and this was not the end.
            self.shown.past()
            self._parts = []
            return False
        if value.get("is_error") or str(value.get("subtype") or "success") != "success":
            why = said or "; ".join(str(error) for error in value.get("errors") or [])
            self.lost_session = bool(_LOST_SESSION.search(why))
            self.error = f"{self.called} couldn't finish: {why}" if why else f"{self.called} stopped before it was done."
        else:
            self.answer = said
        with self._hearing:
            if self._sent > self._taken > 0:
                return False  # told something just now
            self.over = True
        return True

    # -- What it asks -------------------------------------------------------

    def _control(self, value: Mapping[str, Any]) -> None:
        asked = value.get("request") or {}
        ref = str(value.get("request_id"))
        if asked.get("subtype") != "can_use_tool":
            self._respond(ref, error=f"{asked.get('subtype')} is not supported here")
            return
        self.beside(lambda: self._respond(ref, self._may_use(ref, asked)))

    def _respond(self, ref: str, response: Mapping[str, Any] | None = None, error: str | None = None) -> None:
        assert self.child
        body = {"subtype": "error", "error": error} if error else {"subtype": "success", "response": response}
        self.child.send({"type": "control_response", "response": {"request_id": ref, **body}})

    def _may_use(self, ref: str, asked: Mapping[str, Any]) -> dict[str, Any]:
        name, given = str(asked.get("tool_name")), asked.get("input") or {}
        settled = lambda: self.over or ref in self.settled  # noqa: E731
        if name == "AskUserQuestion":
            answers = {}
            for question in given.get("questions") or []:
                words = str(question.get("question") or "")
                if question.get("multiSelect"):
                    words += " (Pick one, or write which ones.)"
                answer = self.choose(words, question.get("options") or [], own_words=True, settled=settled)
                if answer is None:
                    return {"behavior": "deny", "message": "Nobody answered. Decide yourself, or say what you need."}
                answers[question.get("question")] = answer
            return {"behavior": "allow", "updatedInput": {**given, "answers": answers}}
        if name == "ExitPlanMode":
            go = [{"id": "go", "label": "Go ahead", "style": "approve"}, {"id": "no", "label": "Not yet", "style": "deny"}]
            answer = self._ask("Go ahead with this plan?", _cut(str(given.get("plan") or ""), MAX_DETAIL_CHARS), go, allow_text=True, withdrawn=settled)
            if answer == "go":
                return {"behavior": "allow", "updatedInput": given}
            said = "" if answer in (None, "no") else f" They said: {answer}"
            return {"behavior": "deny", "message": f"Not yet: don't start on it.{said}"}

        suggested = [each for each in asked.get("permission_suggestions") or [] if isinstance(each, dict)]
        rules = [
            f"{rule.get('toolName')}({rule['ruleContent']})" if rule.get("ruleContent") else str(rule.get("toolName"))
            for each in suggested
            if each.get("type") == "addRules" and each.get("behavior", "allow") == "allow"
            for rule in each.get("rules") or []
        ]
        kept = [each for each in suggested if each.get("type") == "addRules" and each.get("destination") != "session"]
        title, detail = self._wants(name, given)
        reason = asked.get("decision_reason") or ""
        covers = f"Allowed for longer, it covers {', '.join(f'`{rule}`' for rule in rules)}." if rules else ""
        choice = self.allow(
            title,
            "\n\n".join(part for part in (detail, reason, covers) if part),
            chat=bool(suggested),
            always=bool(kept),
            settled=settled,
        )
        if choice == "deny":
            return {"behavior": "deny", "message": "They said no."}
        allowed: dict[str, Any] = {"behavior": "allow", "updatedInput": given}
        if choice == "chat":
            # For the rest of this run; the next ones here start with its rules.
            allowed["updatedPermissions"] = [{**each, "destination": "session"} for each in suggested]
            self.allowed.update(rules)
        elif choice == "always":
            allowed["updatedPermissions"] = kept
        return allowed

    def _wants(self, name: str, given: Mapping[str, Any]) -> tuple[str, str]:
        if name == "Bash":
            return "Can I run this command?", "\n\n".join(part for part in (_code(given.get("command")), given.get("description")) if part)
        path = given.get("file_path") or given.get("notebook_path")
        if path and name in ("Edit", "MultiEdit", "Write", "NotebookEdit"):
            edits = given.get("edits") or [given]
            change = "\n".join(
                line
                for edit in edits
                for mark, text in (("-", edit.get("old_string")), ("+", edit.get("new_string") or edit.get("content") or edit.get("new_source")))
                if text
                for line in (f"{mark} {each}" for each in str(text).splitlines())
            )
            return f"Can I change {self.near(path)}?", _code(_cut(change, 4_000), "diff")
        if path:
            return f"Can I read {self.near(path)}?", ""
        if name == "WebFetch":
            return f"Can I open {_host(given.get('url'))}?", str(given.get("url") or "")
        shown = json.dumps(given, ensure_ascii=False, indent=2) if given else ""
        return f"Can I use {_tool_name(name)}?", _code(_cut(shown, 4_000), "json")


def _blocks(value: Mapping[str, Any]) -> Iterator[Mapping[str, Any]]:
    content = (value.get("message") or {}).get("content")
    return iter([block for block in content if isinstance(block, dict)] if isinstance(content, list) else [])


# ---------------------------------------------------------------------------
# Codex


class _Codex(_Turn):
    executable = "codex"
    called = "Codex"

    def __init__(self, *args: Any) -> None:
        super().__init__(*args)
        self._calls = 0
        self._waiting: dict[int, Callable[[Mapping[str, Any]], None]] = {}
        self._turn_id: str | None = None
        self._messages: dict[str, str] = {}
        self._item_steps: set[str] = set()
        self._prompt = ""

    def start_command(self) -> list[str]:
        return [*self.agent.command, "app-server"]

    def _call(self, method: str, params: Mapping[str, Any], then: Callable[[Mapping[str, Any]], None]) -> bool:
        assert self.child
        self._calls += 1
        self._waiting[self._calls] = then
        return self.child.send({"id": self._calls, "method": method, "params": params})

    def begin(self, prompt: str) -> None:
        self._prompt = prompt
        client = {"name": "agent_workspace", "title": "Agent Workspace", "version": VERSION}
        self._call("initialize", {"clientInfo": client, "capabilities": {"experimentalApi": True}}, self._started)

    def _started(self, answer: Mapping[str, Any]) -> None:
        assert self.child
        if self._failed(answer):
            return
        self.child.send({"method": "initialized"})
        about = "\n\n".join(part for part in (ABOUT, self.request.claim.get("ownerInstructions")) if part)
        where: dict[str, Any] = {"cwd": self.agent.folder, "developerInstructions": about}
        if self.request.settings.get("model"):
            where["model"] = self.request.settings["model"]
        if self.session:
            self._call("thread/resume", {"threadId": self.session, **where}, self._ready)
        else:
            self._call("thread/start", where, self._ready)

    def _ready(self, answer: Mapping[str, Any]) -> None:
        if self._failed(answer):
            # A thread another computer has, or one that was deleted.
            self.lost_session = self.session is not None
            return
        self.session = ((answer.get("result") or {}).get("thread") or {}).get("id") or self.session
        turn: dict[str, Any] = {"threadId": self.session, "input": [{"type": "text", "text": self._prompt}]}
        if self.request.settings.get("reasoning"):
            turn["effort"] = self.request.settings["reasoning"]
        self._call("turn/start", turn, self._under_way)

    def _under_way(self, answer: Mapping[str, Any]) -> None:
        if not self._failed(answer):
            self._turn_id = ((answer.get("result") or {}).get("turn") or {}).get("id")

    def _failed(self, answer: Mapping[str, Any]) -> bool:
        error = answer.get("error")
        if error:
            self.error = f"{self.called} couldn't start: {error.get('message') or 'it gave no reason'}"
        return bool(error)

    def steer(self, text: str) -> bool:
        turn_id = self._turn_id
        if not turn_id:
            return False
        answered, took = threading.Event(), []

        def then(answer: Mapping[str, Any]) -> None:
            took.append("error" not in answer)
            answered.set()

        sent = self._call("turn/steer", {"threadId": self.session, "expectedTurnId": turn_id, "input": [{"type": "text", "text": text}]}, then)
        return sent and answered.wait(10) and took[0]

    def interrupt(self) -> None:
        if self._turn_id:
            self._call("turn/interrupt", {"threadId": self.session, "turnId": self._turn_id}, lambda _answer: None)

    def read(self, value: dict[str, Any]) -> bool:
        method, params = value.get("method"), value.get("params") or {}
        if method is None:
            then = self._waiting.pop(value.get("id"), None) if isinstance(value.get("id"), int) else None
            if then:
                then(value)
            return self.error is not None
        if "id" in value:
            self.beside(lambda: self._respond(value["id"], self._decide(str(value["id"]), method, params)))
        elif params.get("threadId") not in (None, self.session):
            pass  # a helper it started
        elif method == "item/agentMessage/delta":
            item = str(params.get("itemId"))
            self._messages[item] = self._messages.get(item, "") + (params.get("delta") or "")
            self.shown.say(self._messages[item])
        elif method == "item/started":
            self._item(params.get("item") or {}, done=False)
        elif method == "item/completed":
            self._item(params.get("item") or {}, done=True)
        elif method == "turn/plan/updated":
            doing = next((step for step in params.get("plan") or [] if step.get("status") == "inProgress"), None)
            if doing:
                self.shown.doing(doing.get("step") or "Working")
        elif method == "serverRequest/resolved":
            self.settled.add(str(params.get("requestId")))
            self.request.look_again()
        elif method == "error" and not params.get("willRetry"):
            self.error = f"{self.called} couldn't finish: {(params.get('error') or {}).get('message') or 'it gave no reason'}"
        elif method == "turn/completed":
            turn = params.get("turn") or {}
            if turn.get("status") == "failed" and not self.error:
                self.error = f"{self.called} couldn't finish: {(turn.get('error') or {}).get('message') or 'it gave no reason'}"
            elif turn.get("status") == "completed":
                self.error = None
            elif turn.get("status") == "interrupted" and not self.error:
                self.error = f"{self.called} was interrupted on the computer it runs on."
            self.over = True
            return True
        return False

    def _item(self, item: Mapping[str, Any], done: bool) -> None:
        kind, ref = item.get("type"), str(item.get("id"))
        if kind == "agentMessage":
            if done:
                if item.get("text"):
                    self.shown.say(item["text"])
                    self.answer = item["text"]
            else:
                self.shown.past()  # it says something else now
            return
        step = self._step_of(item)
        if step is None:
            return
        self.answer = None
        if ref not in self._item_steps:
            self._item_steps.add(ref)
            self.shown.step(ref, *step)
        if done:
            self.shown.done(ref, failed=item.get("status") in ("failed", "declined"))

    def _step_of(self, item: Mapping[str, Any]) -> tuple[str, str, str | None] | None:
        kind = item.get("type")
        if kind == "commandExecution":
            command = str(item.get("command") or "")
            actions = item.get("commandActions") or []
            action = actions[0] if len(actions) == 1 else {}
            if action.get("type") == "read":
                return f"Read {action.get('name') or self.near(action.get('path'))}", "read", command
            if action.get("type") == "search":
                return f"Search for {action.get('query') or 'files'}", "search", command
            if action.get("type") == "listFiles":
                return "Look through the files", "search", command
            return command or "Run a command", "run", command
        if kind == "fileChange":
            paths = [self.near(change.get("path")) for change in item.get("changes") or []]
            return f"Edit {paths[0]}" if len(paths) == 1 else f"Edit {len(paths) or 'some'} files", "edit", "\n".join(paths) if len(paths) > 1 else None
        if kind == "mcpToolCall":
            return f"{_words(item.get('tool'))} in {item.get('server') or 'an app'}", "run", None
        if kind == "webSearch":
            return f"Search the web for {item.get('query') or 'something'}", "web", None
        if kind == "collabAgentToolCall" and item.get("prompt"):
            return "Hand part of it to a helper", "think", item["prompt"]
        return None

    # -- What it asks -------------------------------------------------------

    def _respond(self, ref: Any, result: Mapping[str, Any] | None) -> None:
        assert self.child
        if result is None:
            self.child.send({"id": ref, "error": {"code": -32601, "message": "not supported here"}})
        else:
            self.child.send({"id": ref, "result": result})

    def _decide(self, ref: str, method: str, params: Mapping[str, Any]) -> dict[str, Any] | None:
        settled = lambda: self.over or ref in self.settled  # noqa: E731
        reason = params.get("reason") or ""
        if method == "item/commandExecution/requestApproval":
            command, network = params.get("command"), params.get("networkApprovalContext") or {}
            key = f"host:{network.get('host')}" if network else f"command:{command}"
            rule = params.get("proposedExecpolicyAmendment")
            title = f"Can I reach {network.get('host')}?" if network else "Can I run this command?"
            covers = f"Always allowed, it covers every command that starts with `{' '.join(map(str, rule))}`." if isinstance(rule, list) and rule else ""
            detail = "\n\n".join(part for part in (_code(command), reason, covers) if part)
            choice = self._remembered(key) or self.allow(title, detail, chat=True, always=bool(covers), settled=settled)
            if choice == "always":
                return {"decision": {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": rule}}}
            return self._decision(key, choice)
        if method == "item/fileChange/requestApproval":
            root = params.get("grantRoot")
            key = f"files:{root or ''}"
            title = f"Can I change files in {root}?" if root else "Can I change files here?"
            return self._decision(key, self._remembered(key) or self.allow(title, reason, chat=True, always=False, settled=settled))
        if method == "item/permissions/requestApproval":
            wanted = params.get("permissions") or {}
            detail = "\n\n".join(part for part in (reason, _code(json.dumps(wanted, ensure_ascii=False, indent=2), "json")) if part)
            choice = self.allow("Can I have more access?", detail, chat=True, always=False, settled=settled)
            if choice == "deny":
                return {"permissions": {}, "scope": "turn"}
            return {"permissions": {k: v for k, v in wanted.items() if v is not None}, "scope": "session" if choice == "chat" else "turn"}
        if method == "item/tool/requestUserInput":
            answers = {}
            for question in params.get("questions") or []:
                # A secret is never typed into a conversation.
                answer = None if question.get("isSecret") else self.choose(
                    str(question.get("question") or ""), question.get("options") or [], own_words=bool(question.get("isOther")), settled=settled
                )
                answers[question.get("id")] = {"answers": [answer] if answer else []}
            return {"answers": answers}
        if method == "mcpServer/elicitation/request":
            return {"action": "decline", "content": None}
        return None

    def _remembered(self, key: str) -> str | None:
        """Allowed for this chat in an earlier turn, which Codex doesn't remember."""
        return "chat" if key in self.allowed else None

    def _decision(self, key: str, choice: str) -> dict[str, Any]:
        if choice == "chat":
            self.allowed.add(key)
        return {"decision": {"once": "accept", "chat": "acceptForSession"}.get(choice, "decline")}


PROGRAMS: dict[str, type[_Turn]] = {"claude-code": _ClaudeCode, "codex": _Codex}


# ---------------------------------------------------------------------------
# Words


def _fetch_files(request: RequestContext, folder: str) -> list[str]:
    """The files sent with the message, saved where the program can open them."""
    paths = []
    attachments = reading.asked_message(request.claim).get("attachments") or []
    for number, attachment in enumerate(attachments[:MAX_FILES], 1):
        if not attachment.get("fileId") or (attachment.get("size") or 0) > MAX_FILE_BYTES:
            continue
        try:
            name, _, data = request.download(attachment["fileId"])
            # A name is what someone typed: never a path.
            safe = re.sub(r"[^\w. -]", "_", os.path.basename(name.replace("\\", "/"))).lstrip(".") or "file"
            path = os.path.join(folder, f"{number}-{safe[-120:]}")
            with open(path, "wb") as file:
                file.write(data)
            paths.append(path)
        except Exception as error:  # noqa: BLE001  (its message names the file anyway)
            logger.warning("Agent Workspace: couldn't fetch a file: %r", error)
    return paths


def _pieces(text: str) -> list[str]:
    """An answer too long for one message, cut at a line."""
    pieces = []
    while len(text) > MAX_ANSWER_CHARS:
        at = text.rfind("\n", MAX_ANSWER_CHARS // 2, MAX_ANSWER_CHARS)
        at = at if at > 0 else MAX_ANSWER_CHARS
        pieces.append(text[:at].rstrip())
        text = text[at:].lstrip("\n")
    return [*pieces, text]


def _one_line(text: Any) -> str:
    return " ".join(str(text or "").split())


def _cut(text: str, limit: int) -> str:
    return text if len(text) <= limit else text[: limit - 1].rstrip() + "…"


def _code(text: Any, language: str = "") -> str:
    text = str(text or "").strip("\n")
    if not text:
        return ""
    fence = "`" * max(3, 1 + max((len(run) for run in re.findall(r"`+", text)), default=0))
    return f"{fence}{language}\n{text}\n{fence}"


def _host(url: Any) -> str:
    return urllib.parse.urlsplit(str(url or "")).netloc or "a page"


def _words(name: Any) -> str:
    words = re.sub(r"[_\-]+", " ", str(name or "a tool")).strip()
    return words[:1].upper() + words[1:]


def _tool_name(name: str) -> str:
    """``mcp__calendar__event_create`` as people would say it."""
    if name.startswith("mcp__"):
        _, server, tool = (name.split("__", 2) + ["", ""])[:3]
        return f"{_words(tool)} in {_words(server)}"
    return name
