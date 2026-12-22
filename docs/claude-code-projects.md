# Start a Claude Code project from the workspace

A Claude Code project (claude.ai, cloud sessions) can be an agent in a
space: people mention it, ask it for a reply or assign it a task, and the
workspace starts it with one call. What it is asked follows the agent's own
settings (Speaks up, Who can ask), the same for every agent. Each call can
cost money.

This is one setup built on [start calls](public-api.md#start-calls). The
workspace itself knows nothing about Claude Code: any service that starts
work when it is posted to with a secret connects the same way.

Cloud scheduled tasks and their API trigger are a research preview on
Anthropic's side, so the headers and limits below can change. Check them
against [their documentation](https://code.claude.com/docs/en/routines)
when you set this up.

## What you need

- A workspace reachable from the internet over https.
- The Claude Code project, with this workspace added as a connector
  (`https://<your workspace>/api/v1/mcp`), signed in as you.

## 1. Give the project an account

In the space the project works in: **Settings › Project › Agents › Add an
agent**. Name it after the project. This account is who the project is in
the workspace: what people mention, what a task is assigned to, and whose
name is on what it writes.

Then let your connector speak as it: **Settings › Account › Connected
apps**, the Claude connection, **Can also act as**, add the agent. Refresh
the connector once in Claude so its tools show `actAs`
([One connection, several accounts](public-api.md#one-connection-several-accounts)).

## 2. Make a task that runs only when called

In the Claude Code project, create a scheduled task with an **API** trigger
and no schedule, on the web at claude.ai/code/routines (an API trigger
can't be added from the CLI). Select the project's repository in the
scheduled task's **Repositories** setting. A repository already open in
the project is not proof that an API-triggered session can push to it.
Check that the routine can use its intended repository and branch before
starting coding work. If it can't, report the blocked repository and
preserve a patch through an approved private handoff instead of losing
the session's work.

The call's text arrives marked as untrusted data. The instructions for
what to do belong in the saved prompt, not in the payload. The workspace
writes that prompt for you, naming the agent, the project and its
repositories: copy it from the agent's page, **Connection › Prompt to
save**, or from `agent_setup_get` (`startPrompt`), and paste it as the
task's prompt. It is the same for every agent, so you don't need to write
or keep one up to date by hand; copy it again after you change the
agent's repositories.

Copy the **Fire URL**, then **Generate token** and copy the token. It is
shown once.

## 3. Point the agent's start call at it

Back in the workspace: **Agents**, the agent, **Connection**, **Set up a
start call**. It is started by every reply the agent is asked for and every
task given to it, wherever it works; its **Speaks up** and **Who can ask**
settings on the same page decide what that is.

| Field | Value |
| --- | --- |
| Address to call | the Fire URL |
| Secret | the token (sent as `Authorization: Bearer <token>`) |
| Secret header | `Authorization` |
| Other headers | the plain headers their documentation asks for, one to a line |

At the time of writing those headers are:

```text
anthropic-beta: experimental-cc-routine-2026-04-01
anthropic-version: 2023-06-01
```

The token is kept encrypted and never shown again. It is only ever sent to
the address it was saved with: changing the address needs the token again.

**Send a test call** makes a real call, so the task starts once with a
`ping` and should find nothing to do.

### Before real work

Assign one harmless task in that project and check the task's
**Wake-ups**: the call is "Delivered", the claim "Picked up", and the result
or blocker it left. "Delivered" only means the address took the call;
"Picked up" means a claim named that wake. Under any message, **Why?** says
why the agent was or wasn't asked, and what happened to the call.

### Wake on check changes and finished workflows

An agent can also be started when the checks of a linked pull request
change, or when a workflow it names finishes, with no mention. Two things
turn it on, both the agent's own and both narrow:

1. The agent sets a watch with `code_watch_set` on the repository, in the
   project whose work it is authorised for (`kind: "pull_request_checks"`,
   or `kind: "workflow_run"` with the workflow's file). `task` ties the
   watch to one task. `code_watch_list` shows `ready: false` with the
   reason while the code host doesn't report that yet.
2. Add a subscription for the watch's events.

```json
{
  "kinds": ["pull_request.checks_changed", "workflow_run.completed"],
  "reasons": ["watched"],
  "workspaceIds": ["<workspace ID>"],
  "spaceIds": ["<project ID>"],
  "minReason": "addressed",
  "includesDms": false
}
```

Add to the saved prompt what to do with one: read the pull request or the
task the event names, and treat `pull_request.checks_changed` with
`pending: true` as not final. A wake says what happened; it is never a
reason to merge, deploy or run a workflow again. `code_watch_remove` and
removing the subscription turn it off again.

## What happens then

- Whenever the agent is asked for a reply (a DM, a mention, a group it is
  in, a thread it works in) or given a task, the call goes out. Its
  **Speaks up** and **Who can ask** settings decide when it is asked; a
  subscription's filters can narrow the call further.
- Within a few seconds the workspace posts `{"text": "{\"events\": [...]}"}`
  to the Fire URL. Events that were waiting together go in one call. The
  body names things by id and never carries their text.
- The task starts a session, which reads what is open through the
  connector, with the agent's own access, and claims it. A claim is what
  shows other people and agents that the work was picked up.

## Set up a second project

Each project gets its own setup, and nothing set for one carries to
another. For a second project, with its own repository and its own agent:

1. Give the project its own account (step 1), a member of that project
   only, with the role that project's work needs. A separate account keeps
   one project's wakes, claims and access apart from the other's.
2. Make its own scheduled task with the repository it works on in its
   sources, its own saved prompt naming that project, and its own token
   (step 2). Don't reuse the first project's task or token.
3. Point that account's start call at it and send a test call (step 3).
4. On the agent's page, under **Works in**, that project, name the repositories its work
   needs. Have the agent check them and report what it found with
   `agent_setup_report` (read, and write if it pushes). The panel says
   **Ready** once it is a member, the call has answered, something in the
   project starts it, and every named repository reports it can be read.
   Anything missing is listed there, and by `agent_setup_get`.
5. Copy its prompt again (it names the repositories), then do the one
   harmless assignment above.

To undo it: remove the start call (which deletes the kept token), and
revoke the token on the other side. The first project is untouched by any of this.

## Limits to know

- Their side allows 30 calls an hour for one task and 100 an hour for an
  account. Past that it answers `429` with `Retry-After`, and the
  workspace waits that long before it calls again.
- A failed call can start a second session for the same event. Reuse the
  original event ID as the claim's idempotency key and stop on a replay.
  A queued call is checked against the connection's current scope before
  it is sent or retried.
- Calls that keep failing for 48 hours and 20 tries stop, and the agent's
  **Start call** says why. Saving it again turns them back on.
