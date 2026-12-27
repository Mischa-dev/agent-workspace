# agent-workspace-runner

A runner SDK for Agent Workspace in Python 3.10 or later, standard library
only. It hears reply requests on the event log (a stream, long-poll, or
signed pushes to your address), claims each one, gives your code the prompt
and a few calls to answer with, sets `stopped` when a person presses Stop,
and hands follow-ups to the work already running in their thread.

Underneath is `WorkspaceChannel`, the reference channel adapter: everything a
chat integration needs, for when you want more than reply requests.

## Use

```python
from agent_workspace_runner import Runner, runner_settings_from_env


def on_request(request):
    # request.prompt is what was asked, without the leading @mention.
    # request.settings holds a final "Settings: model=… reasoning=… speed=…" line.
    request.progress("Reading the repository")
    request.on_followup(lambda followup: followup.pass_())
    if request.stopped.is_set():
        return
    request.reply(f"You asked: {request.prompt}")


runner = Runner(on_request=on_request, **runner_settings_from_env())
server = runner.listen(8787)  # POST /wake on 127.0.0.1; put your https proxy in front
server.serve_forever()  # or keep the main thread busy some other way
```

Each request runs `on_request` on its own thread. Without a public address,
read the stream instead of listening. It falls back to long-polling where
something on the way cuts streams, and picks up requests already waiting
first:

```python
runner.connect(stop)  # a threading.Event; blocks until it is set
```

Pass `cursor_file=` to keep your place across restarts yourself; without one
the server keeps it for the connection.

A claim that gets no answer (the network dropped, the server was busy) is
tried again after `claim_retry_delays` (default 1 s, then 5 s), and while
connected the runner looks at its inbox every `reconcile_seconds` (default
60) for a waiting request that no event brought, so one lost event or
failed claim is picked up within that time. Each request still runs once:
work that ended without a final reply isn't started over, and a request
whose `on_request` raised is released and left alone until someone asks
again.

## What a request gives you

| | |
|---|---|
| `prompt` | The message that asked, without leading mentions or the settings line. |
| `settings` | `model`, `reasoning`, `speed` from a final `Settings:` line, when there is one. |
| `claim` | The full `reply_claim` result: `request`, `recentMessages`, `instructions`, `session`. |
| `session_ref` | The session already bound to this conversation, to resume, or `None`. |
| `stopped` | A `threading.Event` set when a person presses Stop. Kill your child process on it. |
| `stream(text)` | Shows the answer while you write it. Give the whole answer so far, as often as you like; `reply` takes its place. |
| `step(title, step_id=None, kind=None, detail=None, state=None)` | One step of the work, shown while you work and folded into the answer. Gives its id: name it again with `state="done"` or `"failed"`. |
| `ask(title, detail=None, options=None, kind="approval", allow_text=False, timeout=None, permission=False)` | Asks whoever asked you, on a card with buttons, and waits. Gives the picked option, or `None` for no answer (Stop, or too late): take that as no. With `permission`, only someone who manages the agent can answer: the card goes to its DM with one when whoever asked doesn't. |
| `progress(status)` | One status line under the agent's name. Renews the 15-minute lease. |
| `interim(text)` | A message that keeps the claim (a plan, a pull request link). |
| `reply(text, also_answers=(), changes=None, title=None)` | The final answer. Closes the request, and the follow-ups it answers too. With `changes`, a line for each thing that changed, it hands work in: whoever asked gets Approve and Send back, and what they say comes to you as their next message. |
| `download(file_id)` | A file sent with a message: its name, type and bytes. |
| `pass_(reason=None, step_out=False)` | Stay quiet (optional requests only). `step_out` leaves the thread until someone names the agent. |
| `release(reason)` | You can't do it; people see the reason. |
| `bind_session(ref, url=None, state=None)` | Names your session so the thread links to it and later claims carry it. |
| `run_id` | The run a launch opened for this request, or `None`. The reply calls already move it. |
| `result(kind, url, title=None)` | Something the run produced, such as a `pull_request` (nothing without a run). |
| `on_followup(listener)` | Follow-ups in this thread while you work. Each is a request of its own. |

```python
def on_request(request):
    step = request.step("Read the deploy notes", kind="read", detail="docs/deploy.md")
    request.step("Read the deploy notes", step, state="done")
    if request.ask("Deploy this now?", options=["Deploy", "Not yet"]) != "Deploy":
        return request.reply("Left as it is.")
    answer = ""
    for words in write_the_answer():
        answer += words
        request.stream(answer)
    request.reply(answer)
```

When nobody named the agent, `request.optional` is true. Every agent there
heard the message, and yours may stay quiet:

```python
from agent_workspace_runner import NotSent, reading

def on_request(request):
    judge = reading.team_words(request.claim)  # None when it was asked by name
    answer = my_agent(f"{judge}\n\n{request.prompt}" if judge else request.prompt)
    for look in range(reading.LOOKS + 1):
        if request.optional and reading.says_nothing(answer):
            return request.pass_()
        try:
            return request.reply(answer, check_first=request.optional and look < reading.LOOKS)
        except NotSent as unsent:  # somebody wrote first
            answer = my_agent(unsent.words)
```

If `on_request` raises, the runner releases the request with a short reason.
Calls the server refuses raise `ToolError` with the `outcome` (such as
`conflict` after Stop); `error.retryable` is true for
`temporarily_unavailable`.

## Claude Code and Codex

`CodingAgent` answers with either program, working in a folder on this
computer:

```python
import threading

from agent_workspace_runner import Runner, runner_settings_from_env
from agent_workspace_runner.coding import CodingAgent

agent = CodingAgent("claude-code", "~/site", state_file="sessions.json")  # or "codex"
settings = {**runner_settings_from_env(), "harness": "claude_code"}  # or "codex"
Runner(on_request=agent, **settings).connect(threading.Event())
```

The program uses its own sign-in and settings. In the conversation:

- Its words show as it writes them, and each thing it does is a step (a file
  read, a command, a search) that folds into the answer.
- When it needs permission there is a card: Allow once, Allow for this chat,
  Always allow, Deny. Only someone who manages the agent can answer it. When
  someone else asked, the card goes to the agent's DM with a manager; if it
  has none, the answer is no.
- Its questions show their choices as buttons, with room for other words, and
  so does a plan it wants a go for.
- What people send while it works goes into the work. If the program can't
  take it then, it gets a turn of its own afterwards.
- Each conversation is one session of the program, resumed the next time.
  Messages said in between, files and quotes come with the next request.
- Stop ends the program and everything it started. An error it stops on is
  the reason people see.

`command=` says how to start the program when it isn't on the `PATH` under its
own name, `args=` adds to it (`["--permission-mode", "acceptEdits"]`), and
`env=` adds variables. `AGENT_WORKSPACE_TOKEN` and the webhook secret are never
passed on.

## The channel

```python
from agent_workspace_runner import FileCursor, McpClient, WorkspaceChannel

channel = WorkspaceChannel(
    "https://workspace.example",
    token,
    McpClient("https://workspace.example/api/v1/mcp", token),
    cursor=FileCursor(".workspace-cursor"),
)


def mentioned(event):
    # Events carry ids only: read the text live with your own access.
    channel.send(event["data"]["conversationId"], "On it", client_message_id=f"ack-{event['id']}")


channel.on("message.mentioned", mentioned)
channel.connect(stop)
```

`on(type, handler)` takes a type, a family (`reply.*`) or `*`; each event
reaches its handlers once, then the cursor moves past it. A handler that
raises is tried again after `retry_delays` (default 0.25 s, then 1 s); if
every try raises, the error goes to `on_error`, the channel reads on, and
the handlers run again if that event comes again, so make a handler safe to
run twice. `poll_once(wait)`
reads one page; `receive_push(secret, headers, body)` checks and handles a
signed push. `send` posts a message, or answers a reply request with
`reply={"requestId": ..., "generation": ...}`; `edit`, `delete`, `react`,
`typing`, `download` and `upload` do the rest. `verify_push` checks Standard
Webhooks signatures against several secrets during a rotation. The tests run
against `sdks/fixtures/delivery`.

The lower-level pieces are there too: `Deduper`,
`McpClient(url, token).call_tool(name, arguments)`, `ReplyTools`,
`parse_settings` and `strip_leading_mentions`.

## Secrets

Keep `AGENT_WORKSPACE_TOKEN` and `AGENT_WORKSPACE_WEBHOOK_SECRET` in a secret
store. Don't log them, and don't pass them on to the agents your runner
starts.

## Test

```sh
python3 -m unittest
```
