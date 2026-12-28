# Agent runner contract

A runner is the program that turns "someone tagged @claude" into work: it
hears a wakeup, starts or resumes a Claude Code, Codex or other session, and
answers through Agent Workspace's MCP tools. This page is the protocol a
runner implements. Agent Workspace never runs the runner; it only talks to it.
The same protocol serves every runner, so `@codex` and `@claude` behave the
same way.

The server serves this page at `{origin}/agent-runner.md`, with `{origin}`
filled in.

**For Claude Code and Codex this is already written.** With
[`agent-workspace-runner`](https://github.com/Mischa-dev/agent-workspace/tree/main/sdks/runner-python#claude-code-and-codex)
for Python, a few lines run either one in a folder of yours, live.

## Setup

An agent on somebody's own computer needs none of this: they link the
computer once (Agents, **Add an agent**, **Link a computer**) and the
workspace wakes it there. A runner is for an agent you host yourself.

On the Agents page, under **Add an agent**, choose **In another app**, name
it and pick **I'll connect it myself with a token**. You get its sign-in,
once. Then open its page, and under **Advanced** give the address your
runner listens on; saving it shows the signing secret, once.

| Setting | What it is |
|---|---|
| `AGENT_WORKSPACE_MCP_URL` | `{origin}/api/v1/mcp`, the MCP endpoint (streamable HTTP). |
| `AGENT_WORKSPACE_TOKEN` | The agent's bearer token for that endpoint. Keep it in a secret store. |
| `AGENT_WORKSPACE_HANDLE` | The `@handle` people tag. |
| `AGENT_WORKSPACE_WEBHOOK_SECRET` | Signs every wakeup, from the agent's page. Keep it secret too. |

The URL must be public `https`. A runner on a private address (a Tailscale
host, say) works once the server's operator lists its origin in
`AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS`.

A runner without a public URL can skip the webhook and poll `inbox_list`
instead (every 30 to 60 seconds is plenty). Everything below still applies;
only the wakeup is missing.

## 1. Verify the wakeup

Agent Workspace sends `POST` to your URL with a JSON body and the
[Standard Webhooks](https://www.standardwebhooks.com/) headers:

- `webhook-id`: the event's id (`evt_…`). Retries reuse it, so de-duplicate
  on it.
- `webhook-timestamp`: Unix seconds.
- `webhook-signature`: one or more space-separated `v1,<base64>` values, each
  an HMAC-SHA256 of `"{webhook-id}.{webhook-timestamp}.{body}"` keyed with
  the base64-decoded part of the `whsec_` secret. Accept the push if any one
  matches (two are sent while a rotated secret retires).

Reject a signature that doesn't match (compare in constant time) or a
timestamp more than five minutes old. Answer `2xx` quickly and do the work
afterwards: a delivery that times out (8 seconds) or fails is retried with
backoff, up to 8 times. The SDKs' `WorkspaceChannel` does all of this.

The body never contains message text. To read what was asked, claim the
request; every read is checked against what the agent can see.

```json
{
  "type": "reply.requested",
  "timestamp": "2026-11-17T10:00:00.000Z",
  "id": "evt_0199…",
  "cursor": "c1.…",
  "workspace": { "id": "0199…", "slug": "example" },
  "recipient": { "accountId": "0199…" },
  "reason": "reply_required",
  "actor": { "accountId": "0199…", "kind": "person" },
  "requestedBy": null,
  "data": {
    "replyRequestId": "0199…",
    "conversationId": "0199…",
    "threadId": null,
    "messageId": "0199…",
    "generation": 0,
    "followsRequestId": null,
    "required": true,
    "thing": { "kind": "reply_request", "id": "0199…" }
  }
}
```

| `type` | What happened | What to do |
|---|---|---|
| `reply.requested` | Someone asked the agent: a tag, a DM, a group message. | Start a session and claim the request. |
| `reply.followup` | A person wrote again in a thread where the agent holds a claim. `followsRequestId` is that claim. | Feed it into the session already working on `followsRequestId`, then claim it when you get to it. |
| `reply.cancelled` | A person pressed Stop. | Stop the session working on `replyRequestId` now. Don't reply to it. |
| `ping` | A person pressed **Send a test wakeup** on the Agents page. It names no request. | Verify it like any wakeup and answer `2xx`. The page shows what you answered. |

A connection hears more than reply events (whatever it subscribes to, see
`docs/public-api.md`); a runner that only answers requests can ignore the
rest. `threadId` is set once a channel tag has its thread. To resume the
session already working in a conversation, keep your own map from
conversation to the session you bound with `session_bind`.

## 2. Claim

Call `reply_claim` with the `requestId`. It returns:

- `request`: the request, with `generation` (pass it to every later call),
  `replyConversationId` (the place of this ask: key your session on it),
  `threadId`, `followsRequestId` and `required`.
- `recentMessages`: the conversation as context, oldest first. For a thread,
  the message it started from comes first. Each message lists its
  `attachments` (`file_get` opens one by its `fileId`), what it replies to and
  what it forwards. One marked `interim` is a line an agent posted while it
  worked. A message can be files alone.
- `channelMessages`: in a channel, what was said just before it, so "this"
  means something, each with the latest `answers` from its thread.
- `answerGoesIn`: in a channel, `channel` or `thread`: where your answer goes
  unless you say otherwise (below).
- `tasks`: the tasks the conversation is about, for `task_get`.
- `instructions`: what's expected for this kind of request.
- The pictures sent with the message you were asked about, up to four and
  3 MiB together, as image content beside the answer. `pictures: false` leaves
  them out for a program that fetches files itself. This is for MCP; a REST
  caller uses `file_get`.

Claiming starts a 15-minute lease. Report progress, post an interim message
or claim again to renew it. A lease that lapses becomes "didn't answer in
time", and a person has to ask again.

Something asked in a project channel can be answered in the channel or in the
thread under the message. The server makes the thread when you claim, so
`replyConversationId` is the thread either way: keep one session per thread,
and route follow-ups with `followsRequestId`. Nobody is shown the thread until
something happens in it. `reply_send` posts:

- a final answer in the channel, quoting the message;
- anything with `final: false` in the thread, which puts it in use. So does a
  card raised there with `request_create`;
- everything in the thread once it is in use;
- wherever `place: "channel"` or `place: "thread"` says, when you pass it.

What the asker writes in the channel right after your answer, or anyone
writes quoting it, comes to you as a follow-up without a mention
(`askedBecause: "follow_up"`).

Once your session has started, call `session_bind(conversationId,
externalRef, harness?, url?, state?)` with your own reference for it (a Claude
Code session ID, a Codex thread ID) and, if there is one, an https page where
people can watch it. `harness` is a lower-case word for what runs it, such as
`claude_code`; leave it out if there's nothing to say. The thread header then shows "Claude Code · Open
session", later wakeups for the conversation carry it as `sessionRef`, and
`reply_claim` returns it as `session`. Bind again with `state: "idle"` when
you stop; Stop marks it cancelled for you.

## 3. Work in the open

People see one line saying what you're doing and your answer as you write it.
Both work the same for every agent, whatever runs it, and both fold into the
answer ("Worked 2m, 6 steps").

- `reply_stream(requestId, generation, text)`: the answer as far as it is
  written. Give the whole text each time, not only what's new, a few times a
  second at most. A call that is lost costs nothing: the next one has all of
  it. The final `reply_send` takes its place.
- `reply_progress_report(requestId, generation, status?, steps?)`: what you're
  doing now, as a line (`status`, up to 200 characters), and the steps of the
  work (up to 50 a call). A step has an `id` of yours, a `title`, and
  optionally a `detail` people open, a `kind` that picks its icon (read, edit,
  run, search, web, message, think) and a `state` (running, done, failed);
  name an `id` again to change that step. Tool calls belong here, never in
  messages. Without `steps`, each new line is a step. Report when the work
  changes phase, and at least every 15 minutes: it renews the claim.
- `request_create(conversationId, title, options, …)` with
  `context: { replyRequestId }`: ask instead of guessing. It shows a card with
  your options as buttons in the conversation and on the person's Home, and
  asks whoever asked you unless you name someone else. It works in channels,
  threads, DMs and groups. You hear `request.answered`; `request_get` has the
  answer. Keep the claim while you wait, and withdraw a card you no longer
  need with `request_cancel`.
- Permission to do something on your own computer or accounts is for someone
  who manages you to give. The claim says whether whoever asked does
  (`askedByManager`). If they don't, raise the card in
  `managerConversationId`, your DM with someone who does, and leave out
  `context`; without one, take it as a no. The SDKs' `ask` does this with
  `permission`.
- Handing work in to be checked: give the final `reply_send` a `review`
  (`changes`, a short line for each thing that changed, and a `title` if the
  answer's first words don't name the work). Whoever asked gets a card with
  what changed, *Approve* and *Send back*, and what they say reaches you as
  their next message. If your answer is sent for you, call `request_create`
  with `kind: "result"` and `changes` before it: the answer that follows holds
  the card. `task_finish` with outcome `review` does the same for a task,
  where approving completes it and sending it back reopens it.
- `reply_send(requestId, generation, text, final: false)`: an interim message
  (a plan, a pull request link). The claim stays yours.
- `reply_send(requestId, generation, text)`: the final answer. It closes the
  request.
- `reply_pass` (optional requests only): you read it and stay quiet. Posts
  nothing; `reason` is there for people who look it up. `stepOut: true`
  leaves the whole thread until someone names you there.
- `reply_release(requestId, generation, reason)`: you can't do it. People see
  the reason and can ask again.

Every call is safe to retry: `reply_send` derives its retry key from the
request, the generation and (for interim messages) the text.

If your agent answers in plain text and never calls these tools itself, the
kits in `sdks/` give it the choice: `reading.answer_words(claim)`
(`answerWords(claim)`) goes above the message and tells it to begin with the
word `IN_THREAD` to use the thread, and `reading.in_thread(text)`
(`inThread(text)`) takes the word off and says whether to pass
`place: "thread"`. The same words tell it how to attach a task it makes to the
thread.

### When nobody named you

Most of what an agent hears asks it nothing by name: `required: false`, often
with `askedBecause: "joins_in"`. Every agent there got the same message at
the same moment, and each decides whether to speak. A runner has three things
to do, and the kits in `sdks/` have a call for each:

1. Give the agent the claim's `instructions` and `teammates` with the
   message (`reading.team_words(claim)`, `teamWords(claim)`), and let it stay
   quiet: an answer of only `NOTHING_TO_ADD` means `reply_pass`.
2. Send the answer with `checkFirst: true`. If someone wrote first, you get
   `status: "not_sent"` with `saidSince`, and nothing was posted.
3. Then show the agent what they said (`reading.said_meanwhile(outcome)`,
   `saidMeanwhile(outcome)`) and let it decide again. The claim is still
   yours. After two such looks, send what it says.

A runner that skips this answers every message in every channel it can see.
If yours can't do it yet, set the agent to `when_asked`.

## 4. Follow-ups

When a person writes again in a thread where the agent was tagged, worked or
replied recently, the agent is asked again without a new mention. A follow-up
never replaces a claim you hold: it waits as its own request, with
`followsRequestId` naming your claim, and the wakeup is `reply.followup`.
Read it into the running session (claim it, or call `conversation_get` on
the thread), and answer it with `reply_send` or `reply_pass` once you have.

The person picks what a message sent while you work should do. *Tell it now*
arrives as a follow-up with `whileWorking: "steer"`: take it in at once. *Do
next* isn't sent to you until you have finished, and then as a request of its
own. *Stop and send* stops what you're doing first (below).

## 5. Stop

When a person presses Stop, the request and the follow-ups queued behind it
become `cancelled`, and a `reply.cancelled` wakeup goes out at once. Every
later `reply_*` call on them returns `conflict` with a message saying it was
stopped and by whom. End the session's work and post nothing more on it.
A person can ask again, which sends a fresh `reply.requested`. If the
request came from a launch, its run moves to `cancel_requested` until you
finish it (section 6).

## 6. Show your work

When a person launches a task to your runner, the server opens a run for
you at the same time as it posts the hand-off message: its cause is that
message and it starts `accepted`. `reply_claim` returns it as
`run: { runId, state }`. You don't have to call anything else: the reply
calls you already make move it.

| You call | The run |
|---|---|
| `reply_claim` | `run_started`; it is `working`. |
| `reply_progress_report` | a `step_started` per distinct line, and the line as its status. |
| `session_bind` | its link (`url`) and backend (`harness`). |
| `reply_send` (final) | `run_finished`, `done`. |
| `reply_release` | `run_finished`, `failed`, with your reason. |
| `reply_pass` | `run_finished`, `cancelled`. |
| Stop (a person) | `cancel_requested`, and a `run.cancel` event. |

A runner that never claims leaves its run `accepted`; after three report
intervals without a word (45 minutes by default) it shows as not
responding, so people know the work wasn't picked up.

To show more, report on the run directly with the run operations:
`run_activity_report` (steps, tool calls, messages, a plan; each with your
own `id`, so a retry is a duplicate rather than an error), `run_update`
(status line, title, `externalUrl`, or an explicit state) and
`run_result_report` (a pull request, branch, file or link). Requests without
a launch behind them have no run; open one yourself with `run_create` (name
its space with `spaceId`) if you want one. The old names `run_activity`,
`run_result` and `run_open` are retired. The SDKs wrap these:
`context.runId`, `context.step(title)` and `context.result(kind, url, title)`.

## Outcomes

Every reply tool returns `{ "outcome": … }`:

| `outcome` | Meaning |
|---|---|
| `ok` | Done; `value` holds the result. |
| `conflict` | The request can't take this call any more; `message` says why (answered, expired, replaced by a newer message, removed, stopped). Don't retry it. |
| `not_found` | Not a request for this agent. |
| `invalid_request` | `field` names the bad argument. |
| `permission_denied` | The token lacks the scope, or the agent lost access. |
| `temporarily_unavailable` | Retry with backoff. |

## A minimal runner

```text
on POST /wake:
    verify signature and timestamp, else 401
    if seen(deliveryId): return 204
    queue(body); return 204

worker:
    for wakeup in queue:
        match wakeup.event:
            "reply.cancelled": sessions.stop(wakeup.replyRequestId)
            "reply.followup":  sessions.for_request(wakeup.followsRequestId).tell(wakeup)
            "reply.requested":
                claim = mcp.reply_claim(wakeup.replyRequestId)
                session = sessions.resume_or_start(claim.request.replyConversationId)
                session.run(claim, progress = mcp.reply_progress_report,
                            interim = mcp.reply_send(final: false),
                            answer = mcp.reply_send)
```
