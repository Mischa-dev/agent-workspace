"""``link.pyz``: link this computer, run the link, see how it is, unlink."""

from __future__ import annotations

import argparse
import os
import shlex
import signal
import sys
import time
from pathlib import Path
from typing import Optional, Sequence

from . import VERSION
from .computer import Computer, Unlinked, computer_name
from .host import HostClient, HostError
from .programs import programs
from .service import Detached, search_path, service_for
from .state import LinkHome, base_folder, write_private


def say(text: str = "") -> None:
    print(text, flush=True)


def link(origin: str, code: Optional[str], name: Optional[str]) -> int:
    origin = origin.rstrip("/")
    home = LinkHome.of(origin)
    before = home.link()
    if not code and not before:
        say("Copy the line again from Agents in your workspace: this one is missing its code.")
        return 1
    home.make()
    _keep_program(home)
    if code:
        try:
            linked = HostClient(origin).enrol(code, name or computer_name(), VERSION, before.get("token"))
        except HostError as error:
            say(_why_not(error, origin))
            return 1
        home.save_link(
            {"origin": origin, "hostId": linked["hostId"], "token": linked["credential"]["token"], "name": name or computer_name()}
        )
    # So the programs are found the way the person's own shell finds them.
    os.environ["PATH"] = search_path()
    computer = Computer(home)
    say(f"Linked to {origin}.")
    try:
        computer.look()
    except HostError as error:
        say(_why_not(error, origin))
        return 1
    found = [program for program in programs() if program.id in computer._found]
    if found:
        say("Found here:")
        for program in found:
            here = computer._found[program.id]
            say(f"  {program.title}{' ' + here.version if here.version else ''}{'. ' + here.problem if here.problem else ''}")
    else:
        say("No agents are installed here yet. Install one, and it shows up in your workspace within five minutes.")
    service = service_for(home)
    if not service.start():
        service = Detached(home)
        if not service.start():
            say(f"The link couldn't be started in the background. Start it with: {_launcher()} run")
            return 1
    say()
    say("Go back to your workspace to pick which ones join.")
    if not service.lasting:
        say(f"After this computer restarts, start the link again with: {_launcher()} start")
    return 0


def _why_not(error: HostError, origin: str) -> str:
    if error.status == 0:
        return f"Couldn't reach {origin}. Check the connection, then paste the line again."
    if error.code == "enrolment_refused":
        return "That code was used already or has run out. Copy a new line from Agents in your workspace."
    return str(error)


def _launcher() -> Path:
    return base_folder() / "link"


def _keep_program(home: LinkHome) -> None:
    """The archive this runs from, where the service finds it, and a short
    command beside it."""
    running = Path(os.path.realpath(sys.argv[0]))
    if running.is_file() and running != home.program and running.suffix != ".py":
        temporary = home.program.with_suffix(".new")
        temporary.write_bytes(running.read_bytes())
        os.chmod(temporary, 0o600)
        os.replace(temporary, home.program)
    launcher = _launcher()
    write_private(launcher, f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(home.program))} \"$@\"\n")
    os.chmod(launcher, 0o700)


def run(home: LinkHome) -> int:
    computer = Computer(home)

    def ended(*_: object) -> None:
        computer.stop()

    signal.signal(signal.SIGTERM, ended)
    signal.signal(signal.SIGINT, ended)
    try:
        computer.run()
    except Unlinked:
        computer.log("Unlinked in the workspace")
        computer.forget()
        _forget(home)
        # Last: stopping the service ends this process.
        service_for(home).remove()
    return 0


def _forget(home: LinkHome) -> None:
    for name in ("link.json", "commands.json", "adopted.json"):
        try:
            (home.folder / name).unlink()
        except OSError:
            pass


def start(homes: Sequence[LinkHome]) -> int:
    for home in homes:
        if not (service_for(home).start() or Detached(home).start()):
            say(f"The link to {home.link().get('origin')} couldn't be started. Its log is {home.log}")
            return 1
        say(f"Started the link to {home.link().get('origin')}.")
    return 0


def status(homes: Sequence[LinkHome]) -> int:
    for home in homes:
        kept = home.link()
        try:
            given = HostClient(kept["origin"], kept["token"]).agents()
        except HostError as error:
            say(f"{kept['origin']}: {'unlinked in the workspace' if error.unlinked else error}")
            continue
        say(f"{kept['origin']}: linked as {kept.get('name')}")
        for agent in given:
            say(f"  {agent.get('name') or agent['hostAgentRef']} ({agent['hostAgentRef']}): {agent['status']}")
        say(f"  Log: {home.log}")
    return 0


def unlink(homes: Sequence[LinkHome]) -> int:
    for home in homes:
        kept = home.link()
        os.environ["PATH"] = search_path()
        service_for(home).remove()
        Detached(home).remove()
        try:
            HostClient(kept["origin"], kept["token"]).leave()
        except HostError as error:
            if not error.unlinked and error.status != 401:
                say(f"Couldn't tell {kept['origin']}: {error}")
                say("Unlink this computer there too, under Agents.")
        computer = Computer(home)
        for program in programs():
            if program.runs_itself:
                found = program.find()
                if found:
                    computer._found[program.id] = found
        computer.forget()
        _forget(home)
        say(f"Unlinked from {kept['origin']}. The agents' own files are as they were.")
    return 0


def main(arguments: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(prog="link", description="Links the agents on this computer to Agent Workspace.")
    parser.add_argument("--version", action="version", version=VERSION)
    commands = parser.add_subparsers(dest="command")
    making = commands.add_parser("link", help="link this computer")
    making.add_argument("--origin", required=True)
    making.add_argument("--code")
    making.add_argument("--name")
    for name, words in (
        ("start", "start the link in the background"),
        ("status", "what this computer is linked to"),
        ("unlink", "take this computer off the workspace"),
    ):
        commands.add_parser(name, help=words)
    running = commands.add_parser("run", help="run the link here")
    running.add_argument("--home", type=Path)
    tools = commands.add_parser("mcp", help="the workspace's tools, for a program on this computer")
    tools.add_argument("--home", type=Path, required=True)
    tools.add_argument("--agent", required=True)
    asked = parser.parse_args(arguments)

    if asked.command == "link":
        return link(asked.origin, asked.code, asked.name)
    if asked.command == "mcp":
        from .bridge import serve

        serve(LinkHome(asked.home).agent(asked.agent))
        return 0
    homes = LinkHome.all()
    if asked.command == "run" and asked.home:
        homes = [home for home in homes if home.folder == asked.home]
    if not homes:
        say("This computer isn't linked.")
        # A service whose link is gone ends well, and isn't started again.
        return 0 if asked.command == "run" else 1
    if asked.command == "run":
        return run(homes[0])
    if asked.command == "start":
        return start(homes)
    if asked.command == "unlink":
        return unlink(homes)
    return status(homes)
