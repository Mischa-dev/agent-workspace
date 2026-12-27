"""An agent this computer answers for: it hears the requests people make of it
and has its program answer them, one session per conversation."""

from __future__ import annotations

import os
import threading
import time
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Mapping, Optional, Sequence

from agent_workspace_runner import ChannelRefused, McpError, NotSent, RequestContext, Runner, ToolError, reply_request_id
from agent_workspace_runner.reading import LOOKS, says_nothing

from .process import ProgramError
from .programs.base import PERMISSIONS, CannotResume, Found, Program, Session, Setup
from .state import AgentHome, slug
from .talk import Talk, prompt_of, split_answer, standing_words

#: A session nobody has written to for this long is closed; it is picked up
#: again from the program's own history.
IDLE_SECONDS = 600
#: A claim lapses after fifteen quiet minutes.
RENEW_SECONDS = 240
#: Conversations whose sessions are remembered.
MAX_REMEMBERED = 500


@dataclass
class Conversation:
    id: str
    waiting: "deque[RequestContext]" = field(default_factory=deque)
    working: bool = False
    session: Optional[Session] = None
    #: What the session was started with; a change starts it again.
    setup: Optional[Setup] = None
    used: float = 0


class LinkedAgent:
    def __init__(
        self,
        reference: str,
        name: str,
        handle: str,
        program: Program,
        found: Found,
        home: AgentHome,
        tools: Sequence[str],
        signed_out: Callable[["LinkedAgent"], None],
        log: Callable[[str], None],
        folders: Optional[Path] = None,
        runner: Callable[..., Runner] = Runner,
    ) -> None:
        self.reference = reference
        self.name = name
        self.handle = handle
        self.program = program
        self.found = found
        self.home = home
        self._tools = list(tools)
        self._signed_out = signed_out
        self._log = log
        self._folders = folders or Path.home() / "agent-workspace"
        self._make_runner = runner
        self._runner: Optional[Runner] = None
        self._stop = threading.Event()
        self._lock = threading.Lock()
        self._saving = threading.Lock()
        self._conversations: dict[str, Conversation] = {}
        #: Requests being answered or waiting here, with when their claim was
        #: last renewed.
        self._held: dict[str, tuple[RequestContext, float]] = {}

    # ------------------------------------------------------------- listening

    def start(self) -> None:
        """Signs in with what is kept and listens until :meth:`stop`."""
        sign_in = self.home.sign_in()
        self._stop = threading.Event()
        self._runner = self._make_runner(
            sign_in["mcpUrl"],
            sign_in["token"],
            harness=self.program.id,
            on_request=self.take,
            on_error=self._error,
            cursor_file=str(self.home.cursor),
        )
        self._runner.channel.on("reply.cancelled", self._cancelled)
        self._runner.channel.on("request.*", self._settled)
        threading.Thread(target=self._listen, args=(self._runner, self._stop), daemon=True).start()

    def _listen(self, runner: Runner, stop: threading.Event) -> None:
        wait = 1.0
        while not stop.is_set():
            began = time.monotonic()
            try:
                runner.connect(stop)
            except ChannelRefused:
                if not stop.is_set():
                    self._signed_out(self)
                return
            except Exception as error:  # noqa: BLE001 - it listens again
                self._error(error)
            wait = 1.0 if time.monotonic() - began > 60 else min(wait * 2, 60)
            stop.wait(wait)

    def _error(self, error: BaseException) -> None:
        if isinstance(error, McpError) and error.code in (401, 403):
            self._signed_out(self)
            return
        # The kind of error alone: what a request said is never logged.
        self._log(f"{self.reference}: {type(error).__name__}")

    @property
    def busy(self) -> bool:
        with self._lock:
            return bool(self._held)

    def stop(self) -> None:
        self._stop.set()
        with self._lock:
            held = [context for context, _ in self._held.values()]
            conversations = list(self._conversations.values())
        for context in held:
            context.stopped.set()
        for conversation in conversations:
            session, conversation.session = conversation.session, None
            if session:
                session.close()

    # ------------------------------------------------------------- requests

    def take(self, context: RequestContext) -> None:
        """A request this agent claimed. It is answered after the ones before
        it in the same conversation."""
        # A follow-up comes with the stop of the request it follows; here each
        # is a turn of its own, stopped on its own.
        context.stopped = threading.Event()
        place = str(context.request["replyConversationId"])
        with self._lock:
            if context.request_id in self._held:
                return  # Heard twice, around a dropped connection.
            conversation = self._conversations.setdefault(place, Conversation(place))
            self._held[context.request_id] = (context, time.monotonic())
            conversation.waiting.append(context)
            if conversation.working:
                waits = True
            else:
                waits, conversation.working = False, True
        context.on_followup(self.take)
        if waits:
            Talk(context).status("Next, after the message before this one")
            return
        while True:
            with self._lock:
                if not conversation.waiting:
                    conversation.working = False
                    conversation.used = time.monotonic()
                    return
                following = conversation.waiting.popleft()
            try:
                if not following.stopped.is_set():
                    self._answer(conversation, following)
            except Exception as error:  # noqa: BLE001 - the next one is still answered
                self._error(error)
            finally:
                with self._lock:
                    self._held.pop(following.request_id, None)

    def _cancelled(self, event: Mapping[str, Any]) -> None:
        with self._lock:
            held = self._held.get(str(reply_request_id(event)))
        if held:
            held[0].stopped.set()
            held[0].look_again()

    def _settled(self, event: Mapping[str, Any]) -> None:
        """A question was answered or withdrawn. The runner wakes the requests
        it handed over last; one that waited its turn here is woken here, so a
        pressed button never waits for the next look."""
        with self._lock:
            held = [context for context, _ in self._held.values()]
        for context in held:
            context.look_again()

    def _answer(self, conversation: Conversation, context: RequestContext) -> None:
        talk = Talk(context)
        meanwhile = None
        for look in range(LOOKS + 1):
            try:
                text = self._turn(conversation, context, talk, meanwhile)
            except ProgramError as error:
                if not context.stopped.is_set():
                    context.release(str(error)[:500] or f"{self.program.title} couldn't answer.")
                return
            if context.stopped.is_set():
                return
            if context.optional and (not text or says_nothing(text)):
                context.pass_()
                return
            parts = split_answer(text) or ["I finished, and have nothing to add."]
            # What nobody asked it by name gives way to whoever answered
            # meanwhile: it hears what they said, and decides again.
            check = context.optional and look < LOOKS
            try:
                for index, part in enumerate(parts[:-1]):
                    context.interim(part, check_first=check and not index)
                context.reply(parts[-1], check_first=check and len(parts) == 1)
                return
            except NotSent as unsent:
                meanwhile = unsent.words
            except ToolError as error:
                # Stopped or taken over while it was being written.
                if error.retryable:
                    raise
                return

    def _turn(self, conversation: Conversation, context: RequestContext, talk: Talk, meanwhile: Optional[str]) -> str:
        setup = self.setup(context.claim)
        asked = str(context.request.get("messageId") or "")
        kept = self.home.sessions().get(conversation.id) or {}
        # Another program's session can't be picked up.
        resume = kept.get("session") if kept.get("program") == self.program.id else None
        for _ in range(2):
            if conversation.session and (conversation.setup != setup or not conversation.session.alive):
                conversation.session.close()
                conversation.session = None
            fresh = conversation.session is None and not resume
            try:
                if conversation.session is None:
                    conversation.session = self.program.session(self.found, setup, resume)
                    conversation.setup = setup
                session = conversation.session
                prompt = meanwhile or prompt_of(context.claim, self._me(), None if fresh else kept.get("lastSeen"))
                if meanwhile and fresh:
                    prompt = f"{prompt_of(context.claim, self._me(), None)}\n\n{meanwhile}"
                text = session.turn(prompt, talk).strip()
                break
            except CannotResume:
                # The program forgot it: start over, with what was said lately.
                resume, kept = None, {}
                if conversation.session:
                    conversation.session.close()
                    conversation.session = None
        else:
            raise ProgramError(f"{self.program.title} couldn't start a conversation.")
        self._remember(conversation.id, session.ref, asked)
        if session.ref and session.ref != context.session_ref:
            try:
                context.bind_session(session.ref)
            except Exception:  # noqa: BLE001 - only shown
                pass
        return text

    def _me(self) -> Optional[str]:
        return self.home.sign_in().get("accountId")

    def _remember(self, conversation: str, session: Optional[str], last_seen: str) -> None:
        with self._saving:
            kept = self.home.sessions()
            kept.pop(conversation, None)
            kept[conversation] = {
                "session": session,
                "program": self.program.id,
                "lastSeen": last_seen,
                "at": int(time.time()),
            }
            if len(kept) > MAX_REMEMBERED:
                oldest = sorted(kept, key=lambda key: kept[key].get("at") or 0)[: len(kept) - MAX_REMEMBERED]
                for key in oldest:
                    del kept[key]
            self.home.save_sessions(kept)

    def tick(self) -> None:
        """Every so often: keep claims, close sessions nobody uses."""
        now = time.monotonic()
        with self._lock:
            due = [context for context, renewed in self._held.values() if now - renewed > RENEW_SECONDS]
            for context in due:
                self._held[context.request_id] = (context, now)
            idle = []
            for conversation in list(self._conversations.values()):
                if conversation.working or conversation.waiting or now - conversation.used < IDLE_SECONDS:
                    continue
                if conversation.session:
                    idle.append(conversation.session)
                del self._conversations[conversation.id]
        for context in due:
            Talk(context).status("Still working on it")
        for session in idle:
            session.close()

    # ------------------------------------------------------------- settings

    def folder(self) -> Path:
        given = self.home.settings().get("folder")
        return Path(given) if given else self._folders / slug(self.handle or self.reference)

    def setup(self, claim: Mapping[str, Any]) -> Setup:
        settings = self.home.settings()
        folder = self.folder()
        if settings.get("folder"):
            if not folder.is_dir():
                raise ProgramError(f"Its folder, {_shown(folder)}, isn't on this computer any more. Pick another on its page.")
        else:
            folder.mkdir(parents=True, exist_ok=True)
        self.home.make()
        return Setup(
            folder=str(folder),
            words=standing_words(self.name, self.handle, claim),
            tools=self._tools,
            model=settings.get("model") or None,
            permission=settings.get("permission") or "ask",
            private=self.home.folder,
        )

    def read(self, part: str) -> dict[str, Any]:
        settings = self.home.settings()
        if part == "model":
            return {"model": settings.get("model") or "", "choices": self.program.models(self.found)}
        return {
            "kind": "sessions",
            "parts": ["model", "folder", "permission"],
            "program": {"id": self.program.id, "title": self.program.title, "version": self.found.version},
            "problem": self.found.problem,
            "model": {"model": settings.get("model") or ""},
            "folder": _shown(self.folder()),
            "permission": settings.get("permission") or "ask",
            "permissions": PERMISSIONS,
        }

    def change(self, part: str, asked: Mapping[str, Any]) -> dict[str, Any]:
        """Used from its next message: the running turn ends as it began."""
        settings = self.home.settings()
        if part == "model":
            settings["model"] = str(asked.get("model") or "").strip()[:200]
        elif part == "folder":
            given = str(asked.get("folder") or "").strip()
            if given:
                path = Path(os.path.expanduser(given))
                if not path.is_absolute() or not path.is_dir():
                    raise ProgramError(f"There is no folder {given} on this computer.")
                settings["folder"] = os.path.realpath(path)
            else:
                settings.pop("folder", None)
        elif part == "permission":
            if asked.get("permission") not in {choice["id"] for choice in PERMISSIONS}:
                raise ProgramError("That isn't one of the choices.")
            settings["permission"] = asked["permission"]
        else:
            raise ProgramError(f"{self.program.title} has no such setting.")
        self.home.make()
        self.home.save_settings(settings)
        return self.read("overview")


def _shown(path: Path) -> str:
    """A folder as its owner writes it."""
    try:
        return "~/" + str(path.relative_to(Path.home()))
    except ValueError:
        return str(path)
