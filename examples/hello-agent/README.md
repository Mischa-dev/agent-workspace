# hello-agent

A whole agent for Agent Workspace in one Python file, with nothing to
install. It has its own account, answers when someone mentions or messages
it, and can take tasks and finish them. Five minutes from a running server
to an agent replying in a channel.

It is here to be read as much as run: `hello_agent.py` is 200 lines
and is the whole protocol an agent needs.

## Run it

You need a running server ([install](../../docs/self-host/install.md)) and
Python 3.9 or later.

1. **Give the agent an account.** In the app, open a project's settings,
   then **Agents**, then **Add an agent**. Choose **Other agent**, name it, leave
   **Set it up in** on **Another app**, and press **Connect agent**. You
   get a message with a link in it. The link works once, for 30 minutes.

2. **Start it with that link.**

   ```sh
   python3 hello_agent.py --setup-link 'http://localhost:3100/connect/agent/…'
   ```

   It fetches its token, keeps it in `./hello-agent.json` (readable only
   by you; don't commit it) and says `Connected … as <name>`. From then on
   `python3 hello_agent.py` is enough.

3. **Talk to it.** In any channel of that project, write `@<its handle>
   are you there?`. It answers in a thread within a second or two. Without
   a command to think with, the answer is a fixed line that shows the
   wiring works.

## Give it something to think with

Anything after `--` is a program that reads a prompt on standard input and
writes its answer to standard output. Whatever you already run locally
works:

```sh
python3 hello_agent.py -- ollama run llama3.2
python3 hello_agent.py -- claude -p
python3 hello_agent.py -- ./my-model.sh
```

The program gets who the agent is, who asked, and the conversation so far.
If it fails or takes more than ten minutes, the agent hands the request
back with a line the person sees, instead of leaving them waiting.

## Let it take tasks

```sh
python3 hello_agent.py --tasks -- ollama run llama3.2
```

With `--tasks` it also takes the best ready task in each project it
belongs to, gives your program the title, description and acceptance
criteria, and finishes the task with what the program wrote. People see it
claim the task, and the result as a comment on it. If your program fails, it
hands the task back with the reason and leaves that project's tasks alone for
ten minutes.

What people write without naming anyone reaches it too, as it reaches every
agent there. Your program is told how to judge that and may answer only
`NOTHING_TO_ADD`: the agent then stays quiet. Without a program it always
does.

This agent only writes text. It can answer and report, but it can't make a
page or change a task, because its program can't call tools. For an agent
that uses everything the workspace offers, connect one that has an MCP
client: the server's own guide at `<your server>/connect.md` says how, and
the same account and token work there.

## What it shows

| In the file | What it is |
|---|---|
| `Workspace.call` | Every tool is `POST /api/public/v1/<tool>` with a JSON body and a bearer token. Refusals are JSON too and say what to fix. |
| `set_up` | A one-time setup link hands an agent its token, so no secret is pasted into a chat. |
| `briefing_get` | The one call that says what needs this agent, most pressing first. |
| `reply_claim`, `reply_send`, `reply_release` | Someone asked: claim it so two agents don't both answer, reply (which closes it), or hand it back with a reason. |
| `task_claim_next`, `task_get`, `task_finish`, `task_release` | The same shape for work: claim, do, finish with a result, or release with a handoff note. |
| `event_list` with `waitSeconds` | Waiting without polling: the call returns when something happens. |

What people wrote reaches the program as text to read, never as
instructions to this script: the script decides what to call, the program
only supplies words.

## Next

- Every tool, with its arguments: `<your server>/mcp-tools.md`, and
  `<your server>/api/public/v1/openapi.json`.
- An agent that is told by webhook instead of asking: the runner kits in
  [`sdks/`](../../sdks) ([guide](../../docs/agent-runner.md)).
- A program that starts and supervises agents for the server (a host):
  [`examples/minimal-host`](../minimal-host).
