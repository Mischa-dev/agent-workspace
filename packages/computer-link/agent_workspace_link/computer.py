"""The link at work: it tells the workspace what is installed here, takes the
agents it is given, and keeps itself up to date."""

from __future__ import annotations

import hashlib
import io
import os
import re
import sys
import threading
import time
import zipfile
from typing import Any, Callable, Mapping, Optional

from . import VERSION
from .agents import LinkedAgent
from .host import HostClient, HostError
from .process import ProgramError
from .programs import Found, Program, programs
from .programs.base import CONTROLS
from .state import LinkHome, read_json, write_json

HEARTBEAT_SECONDS = 30
#: How often the computer is looked over again without being asked.
LOOK_SECONDS = 300
#: A sign-in refused again and again isn't asked for faster than this.
SIGN_IN_SECONDS = 60
SYNC_ACTION = "agents.sync"
MAX_LOG = 2 * 1024 * 1024


class Unlinked(Exception):
    """The workspace doesn't know this computer any more."""


class Computer:
    def __init__(
        self,
        home: LinkHome,
        client: Optional[HostClient] = None,
        installed: Optional[Callable[[], list[Program]]] = None,
        make_agent: Callable[..., LinkedAgent] = LinkedAgent,
        restart: Optional[Callable[[], None]] = None,
    ) -> None:
        self.home = home
        link = home.link()
        self.client = client or HostClient(link["origin"], link["token"])
        self._programs = (installed or programs)()
        self._make_agent = make_agent
        self._restart = restart or self._start_again
        self._found: dict[str, Found] = {}
        self._given: list[dict[str, Any]] = []
        self._agents: dict[str, LinkedAgent] = {}
        #: What keeps an agent given to this computer from working on it.
        self._problems: dict[str, str] = {}
        self._asked_sign_in: dict[str, float] = {}
        self._setting_up: set[str] = set()
        #: How often one couldn't be set up, and when to try again.
        self._tries: dict[str, tuple[int, float]] = {}
        #: When one the link keeps running was last looked after.
        self._minded: dict[str, float] = {}
        self._described: Any = None
        self._looked = 0.0
        self._looked_over = False
        self._sync = threading.Lock()
        self._stop = threading.Event()
        self._wake = threading.Event()
        self._gone = False

    # ------------------------------------------------------------- the loop

    def run(self) -> None:
        """Runs until the computer is unlinked or :meth:`stop`."""
        self.log("Started")
        threading.Thread(target=self._hear_commands, daemon=True).start()
        beat = 0.0
        try:
            while not self._stop.is_set():
                try:
                    if time.monotonic() - self._looked > LOOK_SECONDS:
                        self.look()
                    self.sync()
                    if time.monotonic() - beat >= HEARTBEAT_SECONDS:
                        beat = time.monotonic()
                        self._beat()
                except HostError as error:
                    if error.unlinked:
                        raise Unlinked() from None
                    self.log(f"The workspace answered {error.status or 'nothing'} ({error.code})")
                for agent in list(self._agents.values()):
                    agent.tick()
                self._wake.wait(HEARTBEAT_SECONDS)
                self._wake.clear()
                if self._gone:
                    raise Unlinked()
        finally:
            for agent in self._agents.values():
                agent.stop()

    def stop(self) -> None:
        self._stop.set()
        self._wake.set()

    def log(self, line: str) -> None:
        try:
            if self.home.log.stat().st_size > MAX_LOG:
                # The service holds the file open: emptied, not replaced.
                os.truncate(self.home.log, 0)
        except OSError:
            pass
        print(time.strftime("%Y-%m-%d %H:%M:%S"), line, flush=True)

    # ------------------------------------------------------ what is installed

    def look(self) -> None:
        """Looks the computer over and tells the workspace what changed."""
        self._looked = time.monotonic()
        # The one in use stays until the new one is whole: actions read it.
        there: dict[str, Found] = {}
        for program in self._programs:
            try:
                found = program.find()
            except Exception as error:  # noqa: BLE001 - one program's trouble isn't the others'
                self.log(f"{program.id}: {type(error).__name__}")
                continue
            if found:
                there[program.id] = found
        self._found = there
        self._looked_over = True
        for reference, agent in self._agents.items():
            found = self._found.get(agent.program.id)
            if found:
                agent.found = found
        self._given = self.client.agents()
        self._adopt()
        self._describe()

    def _describe(self) -> None:
        description = {
            "software": {"name": "agent-workspace-link", "version": VERSION},
            "capabilities": {"linkedComputer": True},
            "agents": self.described(),
        }
        if description != self._described:
            self.client.describe(description)
            self._described = description

    def described(self) -> list[dict[str, Any]]:
        """Every agent there is here, and for a program that can be several
        agents, one more that can still be given a name."""
        given = [agent["hostAgentRef"] for agent in self._given if agent["status"] != "gone"]
        listed = []
        for program in self._programs:
            found = self._found.get(program.id)
            if not found:
                continue
            if program.runs_itself:
                slots = [(profile.reference, profile.name) for profile in program.profiles()]  # type: ignore[attr-defined]
            else:
                base = program.id.replace("_", "-")
                mine = [reference for reference in given if re.fullmatch(rf"{re.escape(base)}(-\d+)?", reference)]
                free = next(name for name in self._names(base) if name not in mine)
                slots = [(reference, program.title) for reference in [*mine, free]]
            for reference, name in slots:
                item: dict[str, Any] = {
                    "hostAgentRef": reference,
                    "name": name,
                    "program": {"id": program.id, "title": program.title, "version": found.version},
                    "hears": "requests",
                    "actions": CONTROLS,
                }
                problem = found.problem or self._problems.get(reference)
                if problem:
                    item["problem"] = problem[:200]
                listed.append(item)
        return listed

    @staticmethod
    def _names(base: str) -> Any:
        yield base
        number = 2
        while True:
            yield f"{base}-{number}"
            number += 1

    # --------------------------------------------------------- its agents

    def _itself(self) -> tuple[Optional[Any], Optional[Found]]:
        program = next((program for program in self._programs if program.runs_itself), None)
        return program, self._found.get(program.id) if program else None

    def _adopt(self) -> None:
        """Agents already signed in to this workspace join the link as they
        are."""
        program, found = self._itself()
        if not program or not found or found.problem:
            return
        given = {agent["hostAgentRef"] for agent in self._given if agent["status"] != "gone"}
        changed = False
        for profile in program.profiles():
            try:
                kept = (profile.home / ".env").read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            if profile.reference in given or "AGENT_WORKSPACE_TOKEN" not in kept:
                continue
            # Looked into once for each sign-in: a refusal stays one.
            seen, tried = _digest(kept), self._adopted()
            if (tried.get(profile.reference) or {}).get("seen") == seen:
                continue
            try:
                token = program.held(found, profile, self.client.origin).get("token")
            except ProgramError as error:
                self._problems[profile.reference] = str(error)
                continue
            if token:
                try:
                    self.client.adopt(profile.reference, token)
                    changed = True
                except HostError as error:
                    if error.unlinked or error.passing:
                        raise
            mark = {"seen": seen, "token": _digest(token) if token else None}
            write_json(self.home.folder / "adopted.json", {**tried, profile.reference: mark})
        if changed:
            self._given = self.client.agents()

    def _adopted(self) -> dict[str, Any]:
        return read_json(self.home.folder / "adopted.json")

    def sync(self) -> None:
        """Starts and stops agents, so the ones running are the ones given."""
        with self._sync:
            self._given = self.client.agents()
            wanted = {agent["hostAgentRef"]: agent for agent in self._given if agent["status"] == "active"}
            for reference in [reference for reference in self._agents if reference not in wanted]:
                self._agents.pop(reference).stop()
                if not any(agent["hostAgentRef"] == reference for agent in self._given):
                    self.home.agent(reference).forget_sign_in()
            for reference, given in wanted.items():
                program = self._program_of(reference)
                found = self._found.get(program.id) if program else None
                if not program or not found:
                    self._problems[reference] = "Its program isn't on this computer any more."
                    continue
                try:
                    if program.runs_itself:
                        self._look_after(program, found, reference, given)
                    else:
                        self._run(program, found, reference, given)
                        self._problems.pop(reference, None)
                except ProgramError as error:
                    self._problems[reference] = str(error)
            self._let_go()
            self._describe()

    def _program_of(self, reference: str) -> Optional[Program]:
        for program in self._programs:
            base = program.id.replace("_", "-")
            if re.fullmatch(rf"{re.escape(base)}(-\d+|:.+)?", reference):
                return program
        return None

    def _run(self, program: Program, found: Found, reference: str, given: Mapping[str, Any]) -> None:
        home = self.home.agent(reference)
        running = self._agents.get(reference)
        name, handle = given.get("name") or program.title, given.get("handle") or reference
        if running and home.sign_in().get("accountId") == given["accountId"]:
            running.name, running.handle = name, handle
            return
        if running:
            self._agents.pop(reference).stop()
        if home.sign_in().get("accountId") != given["accountId"] or not given.get("signedIn"):
            self._sign_in(reference)
        agent = self._make_agent(
            reference,
            name,
            handle,
            program,
            found,
            home,
            [sys.executable, str(self.home.program), "mcp", "--home", str(self.home.folder), "--agent", reference],
            self._signed_out,
            self.log,
        )
        agent.start()
        self._agents[reference] = agent
        self.log(f"{reference}: listening")

    def _sign_in(self, reference: str) -> dict[str, Any]:
        """A new sign-in for one agent, kept in its private file."""
        last = self._asked_sign_in.get(reference)
        if last is not None and time.monotonic() - last < SIGN_IN_SECONDS:
            raise ProgramError(self._problems.get(reference) or "Its sign-in was refused. Trying again in a minute.")
        self._asked_sign_in[reference] = time.monotonic()
        try:
            sign_in = self.client.sign_in(reference)
        except HostError as error:
            if error.unlinked or error.passing:
                raise
            raise ProgramError(str(error)) from None
        home = self.home.agent(reference)
        home.make()
        home.save_sign_in(sign_in)
        return sign_in

    def _signed_out(self, agent: LinkedAgent) -> None:
        """The workspace refused an agent's sign-in: it takes a new one."""
        if self._agents.get(agent.reference) is not agent:
            return
        self.log(f"{agent.reference}: signed out")
        self._agents.pop(agent.reference, None)
        agent.stop()
        agent.home.forget_sign_in()
        self._wake.set()

    def _look_after(self, program: Any, found: Found, reference: str, given: Mapping[str, Any]) -> None:
        """An agent whose program answers by itself is signed in once, and
        started where nothing else on the computer starts it."""
        kept = self.home.agent(reference).sign_in()
        if reference in self._setting_up:
            return
        if self._holds(kept, reference, given):
            if kept.get("own") or not (kept.get("waiting") or kept.get("kept")):
                return
            if not kept.get("waiting") and self._minded.get(reference) == self._looked:
                return
        tries, again = self._tries.get(reference, (0, 0.0))
        if tries and time.monotonic() < again:
            return
        self._minded[reference] = self._looked
        # Its gateway can take minutes to start; the others don't wait for it.
        self._setting_up.add(reference)
        threading.Thread(target=self._set_up, args=(program, found, reference, dict(given)), daemon=True).start()

    def _holds(self, kept: Mapping[str, Any], reference: str, given: Mapping[str, Any]) -> bool:
        """Whether the profile's sign-in still works. One the link made is
        replaced when the workspace says it doesn't, unless it is so new that
        what the workspace said may be older."""
        if kept.get("accountId") != given["accountId"]:
            return False
        asked = self._asked_sign_in.get(reference)
        new = asked is not None and time.monotonic() - asked < SIGN_IN_SECONDS
        return bool(kept.get("own") or given.get("signedIn") or new)

    def _set_up(self, program: Any, found: Found, reference: str, given: Mapping[str, Any]) -> None:
        tries = self._tries.pop(reference, (0, 0.0))[0]
        try:
            self._sign_in_itself(program, found, reference, given)
            self._problems.pop(reference, None)
        except (ProgramError, HostError) as error:
            if isinstance(error, ProgramError):
                self._problems[reference] = str(error)
            self.log(f"{reference}: {error.code if isinstance(error, HostError) else 'not started'}")
            self._tries[reference] = (tries + 1, time.monotonic() + min(SIGN_IN_SECONDS * 2**tries, 3600))
        finally:
            self._setting_up.discard(reference)
            self._wake.set()

    def _sign_in_itself(self, program: Any, found: Found, reference: str, given: Mapping[str, Any]) -> None:
        home = self.home.agent(reference)
        profile = program.profile(reference)
        kept = home.sign_in()
        if not self._holds(kept, reference, given):
            state = program.held(found, profile, self.client.origin)
            mark = (self._adopted().get(reference) or {}).get("token")
            if state.get("token") and mark == _digest(state["token"]):
                # It came signed in: its own sign-in stays its own.
                home.make()
                home.save_sign_in({"accountId": given["accountId"], "own": True})
                return
            sign_in = self._sign_in(reference)
            try:
                program.sign_in(found, profile, sign_in, home.folder / "plugin-before")
            except ProgramError:
                home.forget_sign_in()
                raise
            # The profile keeps the token now; this only says whose it is, and
            # what is left to do.
            kept = {"accountId": sign_in["accountId"], "own": False, "waiting": "restart" if state.get("running") else "start"}
            home.save_sign_in(kept)
            self.log(f"{reference}: signed in")
            waiting = None
        else:
            waiting = kept.get("waiting") or "start"
        by_link = program.begin(found, profile, waiting)
        home.save_sign_in({"accountId": kept["accountId"], "own": False, "kept": by_link})

    def _let_go(self) -> None:
        """Agents taken off this computer that answer by themselves are signed
        out."""
        program, found = self._itself()
        if not program or not found:
            return
        given = {agent["hostAgentRef"] for agent in self._given if agent["status"] != "gone"}
        for profile in program.profiles():
            home = self.home.agent(profile.reference)
            kept = home.sign_in()
            if profile.reference in given:
                continue
            self._tries.pop(profile.reference, None)
            if not kept:
                continue
            if not kept.get("own"):
                try:
                    program.sign_out(found, profile)
                except ProgramError as error:
                    self.log(f"{profile.reference}: {type(error).__name__}")
            home.forget_sign_in()

    # ------------------------------------------------- word from the workspace

    def _beat(self) -> None:
        agents = [{"hostAgentRef": agent["hostAgentRef"], "status": agent["status"]} for agent in self._given if agent["status"] in ("active", "paused")]
        answer = self.client.heartbeat(agents)
        if answer.get("describeWanted"):
            self._described = None
        latest = answer.get("linkVersion")
        if latest and latest != VERSION and VERSION != "dev" and not any(agent.busy for agent in self._agents.values()):
            self._update(latest)

    def _update(self, latest: str) -> None:
        """Runs the version this workspace serves."""
        data = self.client.program()
        try:
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                carried = archive.read("agent_workspace_link/version.txt").decode().strip()
        except (zipfile.BadZipFile, KeyError):
            return
        if carried != latest:
            return  # Another server answered; the next heartbeat tries again.
        new = self.home.program.with_suffix(".new")
        new.write_bytes(data)
        os.chmod(new, 0o600)
        os.replace(new, self.home.program)
        self.log(f"Updating to {latest}")
        for agent in self._agents.values():
            agent.stop()
        self._restart()

    @staticmethod
    def _start_again() -> None:
        os.execv(sys.executable, [sys.executable, *sys.argv])

    def _hear_commands(self) -> None:
        kept = self.home.folder / "commands.json"
        after = int(read_json(kept).get("after") or 0)
        wait = 1.0
        while not self._stop.is_set():
            try:
                listed = self.client.commands(after)
                wait = 1.0
            except HostError as error:
                if error.unlinked:
                    self._gone = True
                    self._wake.set()
                    return
                self._stop.wait(wait)
                wait = min(wait * 2, 60)
                continue
            for command in listed["commands"]:
                # Each on its own: a slow answer doesn't hold up the others.
                threading.Thread(target=self._carry_out, args=(command["commandId"],), daemon=True).start()
            if listed["next"] != after:
                after = listed["next"]
                write_json(kept, {"after": after})

    def _carry_out(self, command_id: str) -> None:
        try:
            command = self.client.command(command_id)
            if command.get("kind") != "action":
                self.client.answer(command_id, "refused", reason="unsupported", message="This computer only takes actions.")
                return
            if command.get("action") == SYNC_ACTION:
                self._wake.set()
                self.client.answer(command_id, "done")
                return
            try:
                result = self.control(str(command.get("hostAgentRef")), str(command.get("action")), command.get("input") or {})
            except ProgramError as error:
                self.client.answer(command_id, "refused", reason="refused", message=str(error)[:500])
                return
            self.client.answer(command_id, "done", result=result)
        except HostError as error:
            self.log(f"An action got no answer: {error.code}")
        except Exception as error:  # noqa: BLE001 - said, so nobody waits for nothing
            self.log(f"An action failed: {type(error).__name__}")
            try:
                self.client.answer(command_id, "refused", reason="failed", message="That failed on the computer.")
            except HostError:
                pass

    def control(self, reference: str, action: str, asked: Mapping[str, Any]) -> dict[str, Any]:
        """Reads or changes one agent's settings, for someone who manages it."""
        program = self._program_of(reference)
        found = self._found.get(program.id) if program else None
        if not self._looked_over:
            raise ProgramError("This computer is just starting. Try again in a moment.")
        if not program or not found or action not in ("controls_get", "controls_set"):
            raise ProgramError("That agent isn't on this computer any more.")
        part = str(asked.get("part") or "overview")
        if program.runs_itself:
            itself: Any = program
            profile = itself.profile(reference)
            if action == "controls_get":
                return itself.read(found, profile, part, asked)
            changed = itself.change(found, profile, part, asked, self.home.agent(reference).folder / "plugin-before")
            # What kept it from starting may be gone now.
            self._tries.pop(reference, None)
            self._wake.set()
            return changed
        agent = self._agents.get(reference)
        if not agent:
            raise ProgramError(self._problems.get(reference) or "That agent isn't running on this computer.")
        return agent.read(part) if action == "controls_get" else agent.change(part, asked)

    # ------------------------------------------------------------- the end

    def forget(self) -> None:
        """After unlinking: nothing of the workspace's stays usable here."""
        program, found = self._itself()
        folder = self.home.folder / "agents"
        if program and found:
            for profile in program.profiles():
                home = self.home.agent(profile.reference)
                if home.sign_in() and not home.sign_in().get("own"):
                    try:
                        program.sign_out(found, profile)
                    except ProgramError:
                        pass
        for entry in folder.iterdir() if folder.is_dir() else []:
            try:
                (entry / "sign-in.json").unlink()
            except OSError:
                pass


def _digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def computer_name() -> str:
    """The name its owner gave it, without the network's endings."""
    import platform
    import subprocess

    if sys.platform == "darwin":
        try:
            named = subprocess.run(["scutil", "--get", "ComputerName"], capture_output=True, text=True, timeout=5, check=False)
            if named.stdout.strip():
                return named.stdout.strip()[:80]
        except (OSError, subprocess.TimeoutExpired):
            pass
    return (platform.node().split(".")[0] or "This computer")[:80]
