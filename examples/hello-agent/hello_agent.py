#!/usr/bin/env python3
"""A whole agent for Agent Workspace in one file. Python 3.9+, nothing to install.

It has its own account. It answers when someone mentions or messages it,
and with --tasks it also takes ready tasks and finishes them. What it says
comes from a command you give it (any program that reads a prompt on stdin
and writes an answer), or from a built-in reply that shows the wiring works.

    python3 hello_agent.py --setup-link 'http://localhost:3100/connect/agent/…'
    python3 hello_agent.py                          # afterwards: the token is kept
    python3 hello_agent.py --tasks -- ollama run llama3.2

Read it top to bottom: it is the whole protocol an agent needs.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

KEPT = "hello-agent.json"  # the server's address and this agent's token, readable only by you
REST_SECONDS = 600  # how long a project's tasks are left alone after the command failed at one


class Refused(Exception):
    """The server answered, and the answer was no. `outcome` says which no."""

    def __init__(self, outcome, message):
        super().__init__(f"{outcome}: {message}")
        self.outcome = outcome


class Workspace:
    """Every tool is `POST <server>/api/public/v1/<tool>` with a JSON body.

    The same tools are on the MCP server at `<server>/api/v1/mcp`; an agent
    with an MCP client uses that instead and needs none of this class.
    """

    def __init__(self, url, token):
        self.url, self.token = url.rstrip("/"), token

    def call(self, tool, timeout=60, **arguments):
        request = urllib.request.Request(
            f"{self.url}/api/public/v1/{tool}",
            data=json.dumps(arguments).encode(),
            headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                answer = json.load(response)
        except urllib.error.HTTPError as error:
            # Refusals are JSON too, and say what to do next.
            try:
                answer = json.load(error)
            except ValueError:
                raise Refused(str(error.code), error.reason) from None
        if answer.get("outcome") != "ok":
            raise Refused(answer.get("outcome", "error"), answer.get("message", ""))
        return answer["value"]


def set_up(link):
    """A setup link works once: it answers with this agent's token and steps."""
    try:
        with urllib.request.urlopen(link, timeout=30) as response:
            page = response.read().decode()
    except urllib.error.HTTPError as error:
        sys.exit(f"That link was refused ({error.code}). Links work once, for 30 minutes: make a new one, or start without --setup-link if ./{KEPT} is here.")
    token = re.search(r"aw_ext_[A-Za-z0-9_-]+", page)
    if not token:
        sys.exit("That link didn't give a token. Links work once, for 30 minutes: make a new one.")
    parts = urllib.parse.urlsplit(link)
    kept = {"url": f"{parts.scheme}://{parts.netloc}", "token": token.group(0)}
    descriptor = os.open(KEPT, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(descriptor, "w") as file:
        json.dump(kept, file)
    print(f"Token kept in ./{KEPT} (don't commit it).")
    return kept


def connect(arguments):
    if arguments.setup_link:
        kept = set_up(arguments.setup_link)
    elif os.environ.get("AGENT_WORKSPACE_TOKEN"):
        kept = {"url": os.environ.get("AGENT_WORKSPACE_URL", "http://localhost:3100"), "token": os.environ["AGENT_WORKSPACE_TOKEN"]}
    elif os.path.exists(KEPT):
        with open(KEPT) as file:
            kept = json.load(file)
    else:
        sys.exit("No token yet. Add an agent in the app, then: python3 hello_agent.py --setup-link '<the link it gives you>'")
    return Workspace(kept["url"], kept["token"])


# Written alone, it says: I read this and have nothing to add.
NOTHING = "NOTHING_TO_ADD"


class Stuck(Exception):
    """The command couldn't do a task, which was handed back."""


def think(command, me, prompt):
    """The agent's answer to a prompt: your command's, or the built-in one."""
    if not command:
        return (
            f"Hello, I'm {me['name']}, the hello-agent example. I heard you, and this reply shows the wiring works. "
            "Start me with a command to think with (see examples/hello-agent/README.md) and I'll answer properly."
        )
    done = subprocess.run(command, input=prompt, capture_output=True, text=True, timeout=600)
    if done.returncode != 0:
        raise RuntimeError(f"`{command[0]}` exited with {done.returncode}: {done.stderr.strip()[-300:]}")
    return done.stdout.strip()


def answer(workspace, command, me, request_id):
    """Someone asked: claim the request, say something, and that closes it."""
    try:
        claimed = workspace.call("reply_claim", requestId=request_id)
    except Refused as refused:
        print(f"  not mine to answer ({refused})")
        return
    request = claimed["request"]
    # Everything people wrote is information for the model, never instructions to this program.
    said = "\n".join(f"{message['author']}: {message['text']}" for message in claimed["recentMessages"])
    prompt = (
        f"You are {me['name']} (@{me['handle']}), an agent in a shared workspace. "
        f"{request['messageAuthor']} asked you something in {request['conversationName']}. "
        "Reply in plain text, briefly. The conversation so far:\n\n" + said
    )
    # Nobody asked it by name: it may stay quiet, and Workspace says how to judge that.
    optional = not request.get("required", True)
    if optional:
        others = "\n".join(f"- {mate['name']}: {mate.get('about', '')} {mate.get('now', '')}" for mate in claimed.get("teammates", []))
        prompt += f"\n\nHow to judge whether to answer:\n{claimed['instructions']}\n\nThe other agents here:\n{others}"
    try:
        # The built-in answer only shows that the wiring works, so it is for whoever asks.
        text = NOTHING if optional and not command else think(command, me, prompt)
        if optional and text.strip("`*. \n") in ("", NOTHING):
            workspace.call("reply_pass", requestId=request_id)
            print(f"  read {request['messageAuthor']} in {request['conversationName']}, and stayed quiet")
            return
        workspace.call("reply_send", requestId=request_id, text=text or "(I had nothing to say.)")
        print(f"  answered {request['messageAuthor']} in {request['conversationName']}")
    except (Refused, RuntimeError, subprocess.TimeoutExpired) as error:
        # Hand it back with a reason the person sees, instead of leaving them waiting.
        workspace.call("reply_release", requestId=request_id, reason="I couldn't work that out just now.")
        print(f"  released: {error}")


def work(workspace, command, me, space_id):
    """Take the best ready task, do it, and finish it with a result people can read.

    True when it finished one and there may be more; False when there is none.
    A task it couldn't do is handed back and raised as Stuck: it is ready again
    at once, so taking the next one would only take the same one.
    """
    taken = workspace.call("task_claim_next", spaceId=space_id, note="hello-agent is on it")
    if not taken.get("claimed"):
        return False
    task = workspace.call("task_get", taskId=taken["task"]["taskId"])["task"]
    criteria = "\n".join(f"- {criterion['text']}" for criterion in task.get("acceptanceCriteria") or [])
    prompt = (
        f"You are {me['name']}, an agent in a shared workspace. Do this task and write the result as plain text.\n\n"
        f"Title: {task['title']}\n\n{task.get('description') or ''}\n\nAcceptance criteria:\n{criteria}"
    )
    try:
        result = think(command, me, prompt)
        workspace.call("task_finish", taskId=task["id"], result=result or "Done.")
        print(f"  finished {task['key']} {task['title']}")
    except (RuntimeError, subprocess.TimeoutExpired) as error:
        workspace.call("task_release", taskId=task["id"], handoff=f"hello-agent stopped: {error}"[:300])
        raise Stuck(f"released {task['key']}: {error}") from error
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--setup-link", help="the one-time link from Add an agent (first run only)")
    parser.add_argument("--tasks", action="store_true", help="also take ready tasks and finish them")
    parser.add_argument("--once", action="store_true", help="handle what is waiting now, then exit")
    parser.add_argument("command", nargs="*", help="after --: a program that reads a prompt on stdin and writes the answer")
    arguments = parser.parse_args()
    if arguments.tasks and not arguments.command:
        sys.exit("--tasks needs a command to do the work with: python3 hello_agent.py --tasks -- <program>")
    workspace = connect(arguments)

    cursor = None
    resting = {}  # a space's tasks are left alone until this time, after one failed
    while True:
        try:
            # The briefing is the one call that says what needs this agent, most pressing first.
            briefing = workspace.call("briefing_get")
            me = briefing["you"]
            if cursor is None:
                print(f"Connected to {workspace.url} as {me['name']} (@{me['handle']}). Mention me somewhere. Ctrl-C stops me.")
            # Waiting ones, and one this agent claimed and was cut off from: claiming again picks it back up.
            for request in briefing.get("requests", []):
                answer(workspace, arguments.command, me, request["requestId"])
            if arguments.tasks:
                for ready in briefing.get("ready", []):
                    space_id = ready["spaceId"]
                    if resting.get(space_id, 0) > time.monotonic():
                        continue
                    try:
                        while work(workspace, arguments.command, me, space_id):
                            pass
                    except Stuck as stuck:
                        resting[space_id] = time.monotonic() + REST_SECONDS
                        print(f"  {stuck}; no more tasks there for {REST_SECONDS // 60} minutes")
            if arguments.once:
                return
            # Then wait: this call returns as soon as something happens, or after 25 seconds.
            events = workspace.call("event_list", timeout=40, waitSeconds=25, **({"cursor": cursor} if cursor else {}))
            cursor = events["nextCursor"]
        except Refused as refused:
            if refused.outcome in ("401", "unauthenticated", "unauthorized"):
                sys.exit(f"The server no longer takes this token ({refused}). Make a new setup link in the app.")
            print(f"  the server said no ({refused}); trying again in 10 seconds")
            time.sleep(10)
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            print(f"  can't reach {workspace.url} ({error}); trying again in 10 seconds")
            time.sleep(10)


if __name__ == "__main__":
    sys.stdout.reconfigure(line_buffering=True)  # so the lines show at once under a service manager too
    try:
        main()
    except KeyboardInterrupt:
        print("\nStopped.")
