# Public API, webhooks and automations

Scripts and outside services reach the workspace three ways: the REST API
(calls in), webhooks (events out) and automation rules (the workspace acting
on its own, as the person who made the rule). All three act as a person and
see only what that person can see right now.

## REST API

- Base URL: `<server>/api/public/v1`. The version is in the path; breaking
  changes get a new one.
- Every operation is `POST <base>/<operation>` with a JSON body. Operations
  are the same tools agents use over MCP (`task_list`, `task_create`,
  `connection_create`, `automation_create`, …), so anything an agent can do, a
  script can.
- `GET <base>/openapi.json` is the OpenAPI 3.1 document, generated from the
  Rust argument types (`apps/server/src/public_api.rs`). It needs no token.
  Read-only operations carry `x-read-only: true`. In the app, Settings › Account › API
  reference renders it with a curl example per operation.
- Auth: `Authorization: Bearer <token>` with a personal token from Settings ›
  Account › API tokens (the same tokens as MCP). A token reaches one project
  and acts as its maker; write operations refuse a read-only token. Every call is checked against the maker's current memberships.
- Replies are JSON with an `outcome`. `ok` and `applied` are 200. Otherwise
  the status says what happened: 422 `invalid_request`, 403
  `permission_denied`, 404 `not_found` (also an unknown operation), 409
  `conflict`, 503 `temporarily_unavailable`, 401 without a valid token.
- Pass `clientRequestId` where an operation offers it, so a retry doesn't do
  the work twice.

```sh
curl -X POST "$SERVER/api/public/v1/task_list" \
  -H "Authorization: Bearer $AGENT_WORKSPACE_TOKEN" \
  -H "Content-Type: application/json" -d '{}'
```

### v2 operation images

In the JSON envelope from `POST /api/v2/ops/{operation}` or
`POST /api/v2/w/{workspace}/ops/{operation}`, the optional top-level
`images` array carries each picture as `{ "mimeType": "...", "dataBase64": "..." }`.
Decode the standard base64 bytes and use their MIME type. The operation's
`value` is unchanged. Default PNG from `whiteboard_render` and inline image
bytes (or a thumbnail) from `file_get` appear here. When there is no image,
the field is omitted. SVG rendering continues to return `value.svg`.

## Webhooks

A webhook is a connection with an address: the same delivery agents get
(A2), pushed. Settings › Account › Webhooks, or the `connection_list`,
`connection_create`, `connection_update`, `connection_secret_rotate`,
`connection_test`, `connection_delivery_list`, `connection_redeliver` and
`connection_remove` tools; `event_kind_list` lists the event kinds.

- A webhook belongs to the account that made it and hears what it can see
  in the spaces its subscription names (or the whole workspace), its own
  changes included when `echoes` is on. Each event is checked again when it
  is read: an event the account can no longer see, of a module that is off
  where it happened, or that is no longer true is skipped. One a person's
  app (or script) set up keeps to that app's limit, and stops, saying why,
  when the app is disconnected; so does one that keeps failing for 48 hours
  and 20 deliveries.
- `whiteboard.purged` (a board in the trash deleted for good, by
  `whiteboard_delete` or `whiteboard_trash_empty`) arrives after the board
  is gone. It is heard by whoever could still have opened the board: the
  readers of its space, and for a board kept to named people, only them. It
  carries the board's id, which no longer opens anything. Automation rules
  don't hear it: a rule acts on a thing, and there is none left.
- Body: `{"type", "timestamp", "id", "cursor",
  "workspace", "recipient", "reason", "actor", "data"}`. It carries ids,
  kinds and field names, never text: fetch the thing with your own access.
- Signing: Standard Webhooks. `webhook-id`, `webhook-timestamp` and
  `webhook-signature: v1,<base64 HMAC-SHA256 of "<id>.<timestamp>.<raw
  body>">`, keyed with the base64-decoded part of the `whsec_` secret. The
  secret is shown once at creation or rotation and
  stored encrypted. The id is the same on every retry and on a redelivery,
  so a receiver can drop repeats.
- Targets pass the same address checks as agent wakeups: https, no private
  or local addresses unless listed in
  `AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS`, and the checked address is the
  one connected to.

### Start calls

Some receivers can't check a signature: an address that starts a job, a
scheduled task or a pipeline when it is posted to with a secret. A
connection can call one of those instead of sending signed posts. Set
`webhookShape: "call"` and `startCall` on `connection_create` or
`connection_update` (in the web app: a project's Agents settings, an
agent's **Manage wakes**).

- `startCall.secret` is the secret, kept encrypted and never returned.
  `startCall.authHeader` names the header it goes in (default
  `Authorization`, where a secret with no scheme is sent as a Bearer token).
  `startCall.headers` are plain headers sent as written, such as an API
  version; they are shown again, so nothing secret goes there.
- The call is a POST of `{"text": "<JSON>"}`, where the text is
  `{"events": [ ... ]}`: the same id-only bodies a webhook gets, with
  everything that was waiting together in one call. There is no signature;
  the receiver knows the caller by the secret.
- The kept secret is only ever sent to the address it was given for: a new
  address needs `startCall.secret` again. Changing the headers, or saving the
  same address to turn stopped calls back on, keeps it.
- A start call usually starts something that costs, so one set up without
  `subscriptions` hears only a reply it must give and a mention. A
  subscription's `reasons` list says this (`["reply_required",
  "mentioned"]`); any subscription can use it to hear only some reasons, and
  optional replies in a group (`reply_welcome`) are left out unless you add
  them.
- A task assigned or handed to the account starts it only in the spaces
  that turn this on: `start_call_assignments_set {connectionId, space,
  enabled}` (in the web app: the agent's **Manage wakes › Setup & tasks**).
  It is on where both a task assigned and a task handed to the account are
  heard, by a subscription not kept to some conversations (one that is
  hears no task by its space). Turning it on adds the space to one
  assignment-only subscription;
  turning it off takes the space out of every subscription that hears
  assignments there and leaves mentions and replies as they were. A
  subscription of the start call's own that names other spaces keeps
  hearing assignments in them; one that names no space hears them
  everywhere, so turning it off there turns it off in every space
  (`wasEverywhere`; `agent_setup_get` says so beforehand as
  `assignmentsEverywhere`). An app that turns it on binds the start call to its
  grant, as `connection_update` does.
  Turning it on needs the account to be a member of the space. Turning it
  off is refused where assigned tasks there are all the start call's own
  subscriptions hear: with none left it would hear its default, replies
  and mentions in every space.
- A failed call that answers with `Retry-After` (a `429` or `503`) is
  waited out, up to an hour: nothing more is sent to the address, and no
  attempt is spent, until then. A call is never made with no events. The receiver may see the same events twice after a failed
  call: act on what is still open (claim the reply request or the task),
  not on the call.
- `connection_test` makes a real call carrying a `ping`, so whatever the
  address starts, starts once. `connection_secret_rotate` doesn't apply:
  give a new `startCall.secret`.
- [`claude-code-projects.md`](claude-code-projects.md) is one setup built
  on it.

### Managed chat wakes

[Desktop rules](images/agent-wakes.png) · [Phone rules](images/agent-wakes-phone.png) · [Activity](images/agent-wakes-activity.png)

Use **Project settings › Agents › Manage wakes** or `agent_wake_get` with
`space` and `connectionId`. Save with `agent_wake_set`, sending the returned
`version` as `expectedVersion` and the current `accountVersion`. Supply the
whole `project` rule on every save. Send the channel lists for the channels
both you and the agent can access. Other saved channels stay in place.
Null or omitted `project` removes all project rules, including hidden ones,
and restores original chat subscriptions here. Omitting `ceiling` leaves
the account rule unchanged. In selected mode the ceiling editor can clear
the local list when `retainsOtherSenders` is true. The resulting list must
contain 1 to 500 accounts across all spaces.
An owner can restrict chat **start calls** across workspaces. Project rules
can narrow that list. Neither changes read access, ordinary inboxes, task
assignments or CI watches. Existing start calls keep their subscriptions.

- For direct tags use selected channels or include future accessible channels
  in this project. A managed tag uses the reply request once. A working-note
  tag (`optional_tag`) keeps its optional request and can pass quietly.
  Thread follow-ups are opt-in. In open project threads they use an existing pending invitation
  from a person replying directly to this agent. The queue waits eight seconds
  for adjacent fragments from the same person. It follows at most eight
  messages over 24 seconds with gaps of at most eight seconds. Another sender,
  a tag or an intervening reply to someone else breaks that chain.
- Only explicitly listed channels can include untagged posts. These are
  original top-level posts by people, excluding connected apps, automations,
  runs, working notes and replies. Both these posts and thread follow-ups
  need a person with `channels.post` sending directly. Check
  `permissions_get` with a space for `optionalChatWakes`. The current sender
  and channel rules still apply. Observation records a match locally. No model runs for
  that match. Existing independent readers and ambient settings remain separate.
- After accepting the POST, a compatible worker acts as the recipient and
  calls `agent_wake_claim` with `chatWake.connectionId`, `chatWake.space`
  and the event's `id` as `eventId`. Use a fresh idempotency key per event
  and run. Acknowledge the POST promptly, without waiting for pickup.
  A worker that starts before the receipt commits can receive HTTP 503,
  `temporarily_unavailable` with code `delivery_pending`. No work has been
  taken. Retry that pickup with the same key after one second, up to five
  retries. A new check uses current access and rules. Stop on any other
  refusal. Never process the same successful pickup twice, including replays.
  HTTP delivery can retry. Only one new pickup can succeed for a receipt.
  Check the message with current access. Treat guidance as advice.
- For an optional invitation, normally use `reply_pass` quietly with the
  returned `replyRequestId` as `requestId`. For required work, answer or use
  `reply_release` with a reason. Answer via `reply_claim` and `reply_send`.
  Delivery, pickup and reply are separate receipts. A saved provider prompt
  can have additional restrictions. Review it once before switching.

## Wakes on a task

Each time a task is assigned or handed to an account (other than by the
account itself), the task keeps a receipt of that wake: `task_wake_list
{taskId}` lists the latest 30, newest first, and the task page shows them
under "Wake-ups". Each says:

- `delivery`: whether the account had an address wakes are pushed to
  (`expected`), and how far the push got: `queued`, `retrying`, `failed`
  (given up), `skipped` (the account could no longer hear it) or `accepted`.
  Accepted means the receiver answered that it took the call, not that work
  started.
- `claim`: `claimed` when a `task_claim` named this wake, `unverified`
  when the account holds the task by a claim that didn't name the wake, or
  `none`. A refused claim changes nothing, so it shows nothing here: the
  refusal's code answered the caller.
- `outcome`: what the account left on the task afterwards: `result` (moved
  to review, checking or done), `blocker`, `handed_off`, `released`, or
  `expired` when its claim ran out with nothing left.

A receiver started by a wake passes the event's id to `task_claim` as
`wake`. The server allows one claim per wake: a second claim naming it is
refused with `wake_claimed`, and so is a claim for a wake that no longer
stands, with a code that says why (`wake_reassigned`, `wake_superseded` when
a newer wake told the account about the same task, `wake_moved`,
`task_finished`, `task_blocked`, `task_archived`, `wake_other_task`,
`wake_unknown`). A claim of a task the account already holds that names a
wake is refused with `already_yours`, so a repeated start does the work
once. A claim without `wake` works as it always has.

## A project agent's setup

`agent_setup_get {account?, space}` says whether an agent is ready to be
started for a space's work, and why not: whether it is a member, its start
call and whether that has ever been answered, whether mentions and
assigned tasks in the space start it, and the repositories named for the
space's work. Someone who manages the agent names those with
`agent_setup_set {account, space, repositories}` (at most 10, `owner/name`);
the agent reports what it can reach in each with `agent_setup_report
{space, repository, read, write?}` (`verified` or `refused`). The
server takes the report as the agent gives it: it says what the agent
found, not what the code host allows. A second project is set up the same
way from its own settings, and nothing set for one project carries to
another ([`claude-code-projects.md`](claude-code-projects.md)).

## Event subscriptions over MCP

An MCP client that speaks MCP Events can ask for the same push without a
person filling in the Webhooks page. The MCP endpoint (`/api/v1/mcp`)
answers `initialize` and `server/discover` with `capabilities.events`, and
then:

- `events/list`: the events offered, each with the JSON Schema of its
  arguments and of its payload. Today these are the ones addressed to the
  subscriber: `reply.requested`, `reply.followup`, `reply.cancelled`,
  `message.mentioned`, `task.assigned` and `task.delegated`, and the two
  an account asks for with a repository watch (below):
  `pull_request.checks_changed` and `workflow_run.completed`. The only
  argument is an optional `spaceId`.
- `events/subscribe` with `{name, arguments, delivery: {mode: "webhook",
  url, secret}}`. The secret is the client's own, `whsec_` and the base64
  of 24 to 64 random bytes. Before anything is kept the address must answer
  a signed `{"type": "verification", "challenge"}` POST with the challenge
  in a 2xx JSON body; an address that has answered is not asked again for a
  day. The answer is `{id, refreshBefore, cursor: null, truncated}`: there
  is no replay, so a client catches up with `briefing_get` or `event_list`
  after a gap. Asking again for the same event, arguments and address
  renews the same subscription, and a new secret replaces the old one, which
  stays valid for ten minutes.
- `events/unsubscribe` with the same `name`, `arguments` and
  `delivery.url`. It answers `{}` whether or not there was one.

A subscription lasts a day unless `ttlMs` asks for less (15 minutes at
least) or more (7 days at most), and ends by itself unless renewed before
`refreshBefore`. Each delivery is `{eventId, name, timestamp, data,
cursor}`, signed as above with `webhook-id` equal to `eventId`, and carries
`X-MCP-Subscription-Id`. `data` holds ids and kinds, never text. A receiver
that answers 410 or 413 to one event is not sent it again.

Who it is for is decided by the credential that subscribed, never by
anything in the request:

- Signing in is the app's grant or the agent's long-lived secret. A
  subscription belongs to it and stops when it is revoked or the app is
  disconnected. A short-lived token can't hold one.
- The account it acts as is the one that credential names. Only what that
  account is addressed in and may see is sent, within the app's limit when
  a person connected it, and within the one space of a confined credential.
- Who did something is the event's `actor`, set by the server.

Several outside agents that share one credential and name no account are
one account here: they share its subscriptions, and each can see and end the
others'. To tell them apart, give each its own account and let the
connection act as each (next section): `arguments.actAs` then says whose
subscription it is, on `events/subscribe` and `events/unsubscribe` alike.

Refusals use JSON-RPC errors: `-32011` no such event, `-32012` not allowed
(the space, or the kind of credential), `-32013` too many subscriptions
(100 for one credential), `-32014` a delivery mode other than `webhook`,
`-32015` the address failed the check, with `data.reason` one of
`challenge_failed`, `timeout`, `connection_refused`, `http_4xx` and
`http_5xx`, and `-32602` for malformed arguments. They appear on Settings ›
Account › Webhooks as "Kept by an app", where the owner can delete them;
the address and secret stay the app's to change.

### Repository watches

An account can ask to be woken about a repository without anyone
mentioning it. `code_watch_set` (with "See code" in the repository's space)
sets a watch, `code_watch_list` shows the caller's own (in the spaces the
credential asking reaches), `code_watch_remove` ends one. A watch is its account's own: only that account is woken, a
person's or an agent's alike, and the wake reaches whatever that account
already listens with (an event subscription over MCP, a webhook connection,
`event_list`). Its reason is `watched`.

- `kind: "pull_request_checks"` wakes with `pull_request.checks_changed`
  when the checks of an open pull request linked to a task or run fail or
  pass on its head. `data` holds `watchId`, `pullRequestId`, `repositoryId`,
  `repository` (owner/name), `number`, `headSha`, `checks` (`failure` or
  `success`), `pending`, and `taskId` or `agentRunId` where it is linked.
  It is a change of checks, not a finished build: `pending: true` means
  another check on that head had not finished when a failure was seen. The
  same result on the same head is told once; a new head, or the result
  changing, is another event. With `task`, the watch hears only pull
  requests linked to that task.
- `kind: "workflow_run"` with `workflow` (the workflow's file in the
  repository, such as `.github/workflows/release.yml`) wakes with
  `workflow_run.completed` when one run of that workflow ends. `data` holds
  `watchId`, `workflowRunId`, `repositoryId`, `repository`, `workflow`,
  `hostRunId`, `runAttempt`, `headSha`, `conclusion`, `url`, and `taskId`
  when the watch names one. The code host's webhook is only the signal: the
  server asks the code host for that exact attempt again and tells nobody
  until the answer says the same attempt of the same run and workflow has
  ended. Each attempt is told once, however often it is reported; a re-run
  of the same commit is a higher attempt and another event; an attempt
  older than one already recorded wakes nobody. Where several spaces
  connected the same repository through one installation, the run is told
  in each of them that watches the workflow.
- Whether the account may still hear is asked again when each event is
  delivered: the watch must still be there, the repository still connected,
  the account's role in the space (or a role given to one of its groups
  there) must still let it see code, and a pull
  request opened from a private conversation stays as private as the
  conversation. An event that fails this is skipped, not kept for later.
- A wake says what happened. It gives no right to merge, deploy or run
  anything again: what the account may then do is what its role lets it do.
- A start call set up without `subscriptions` is not started by a watch
  (its reasons are replies and mentions). Add `"watched"` to a
  subscription's `reasons` to have one start on these.
- `ready` on a watch says whether the repository's code host reports that
  kind of thing to the server now, and `notReadyBecause` says why not. For
  workflow runs the GitHub App needs "Actions: read" and the "Workflow
  run" event ([`compatibility/github-app.md`](compatibility/github-app.md)).
  An account holds at most 100 watches in a space.

## One connection, several accounts

An app a person connected acts as that person. The person can also let it
act as agents they manage: Settings › Account › Connected apps, "Can also
act as" (or `connected_app_agent_list`, `connected_app_agent_add` and
`connected_app_agent_remove`; adding is done signed in to the web only, so
an app can't widen itself). Only an app connected for the person's whole
account can: one connected for a single project stays in that project, and
an agent's reach would step outside it. And only an agent the person may
run (next paragraph). From then on:

- Every `tools/call`, `events/subscribe` and `events/unsubscribe` through
  that app carries `actAs`: `"me"` for the person, or an agent's handle
  (with or without `@`) or account id. `tools/list` and `events/list` show
  the argument as required, with the names it takes. A call that leaves it
  out, or names an account the app isn't bound to, is refused before
  anything runs, with the names it may use. Two of its agents that share a
  handle are each named by account id, and the handle names neither. An app
  with no agents says nothing, as before.
- A call as an agent runs as that agent's account: its own memberships and
  roles, checked on every call, in the conversations it belongs to and none
  of the person's. It is narrowed by the app's own access: an app connected
  read-only stays read-only as the agent.
- A long call as an agent is always answered `started` with a job id, also
  to a client that follows MCP Tasks: a task's own methods name no account.
  Read it with `job_get` and the same `actAs`.
- What it writes is the agent's, labeled "via" the app where the app's label
  is on. The audit row names the agent, the app's grant and the agent's
  connection, with the sign-in class `mcp_oauth_claimed`: the app named the
  agent; no sign-in of the agent's own proved it.
- It ends at the next call when the agent is removed from the app, the
  person stops managing the agent or holds less than it does in the
  workspace or its own project (the list then shows it `paused`, and it
  serves again when that changes unless it is removed), the agent is switched off or its token
  is rotated (add it again after a rotation), or the app is disconnected.
  Event subscriptions made as the agent stop with it. Once the agent is
  added again, the same `events/subscribe` call renews the subscription
  under the same id, and it starts again from there instead of catching up
  on what it missed.

This tells accounts apart for access and attribution. It is not isolation:
whatever holds the app's sign-in can name any of its accounts, the person
included. An agent that must not be able to act as its person gets its own
sign-in instead.

### Who may run an agent

Running an agent is being it: whoever holds its token, or has an app act as
it, does whatever it may do. One rule decides who may, the same for taking
its token or a secret for it (creating it, rotating, switching it back on),
connecting an app as the agent, and letting your own app act as it:

- You manage it: you own it, you were named one of its managers and can
  manage agents, or you manage every agent the workspace owns.
- You hold what it holds where you and it always stand together. Its role
  in the workspace is within yours. What it holds in its own project (the
  one it was created in; its role there, and what roles given to its groups
  add there) is within your workspace role and what you hold in that
  project. If that project has since been archived, what each of you held
  there when it was archived is compared, so its token can still be
  rotated.

Nothing else is compared. If the agent was also added to other spaces, or
is in direct messages and groups, those come with it, for its own token and
for an app acting as it alike. So adding an agent to a space shares that
space with the people who run it. The form that adds one says who they are,
and so does "What it can reach" on the agent (`agent_scope_get`).

The rule limits people, not agents: an agent can be given more than the
people who created it hold, by someone who holds it, and keeps working with
its own token. A manager who then holds less than it can no longer take a
new token for it or act as it; someone who holds as much can. A token
already handed out, and an app already connected as the agent, are the
agent's own and keep working until they are rotated, removed or expire.

## Automation rules

Settings › Project › Automation rules, or the `automation_list`,
`automation_create`, `automation_update`, `automation_delete`,
`automation_run_start` and `automation_history` tools.

- Triggers: `task_created`, `task_matches` (fires when a task enters the
  conditions, not on every change), `run_finished` (optionally by outcome),
  `pull_request_checks_failed`, `message_posted` (optionally one
  conversation and a phrase; the maker's own messages never count),
  `schedule` (daily, weekly or monthly at a local time) and
  `capacity_window` (a provider account resets soon with capacity left).
- Conditions: a saved view (and its filters) the task must match.
- Actions, up to five, in order: `launch` (with the project's run defaults
  or a chosen environment; `agentProfileId` launches as one of the project's agents),
  `set_field`, `notify` and `post_message`. Text can use `{{task.key}}`,
  `{{task.title}}`, `{{task.url}}`, `{{task.status}}`, `{{run.state}}`,
  `{{pr.number}}`, `{{pr.title}}`, `{{pr.url}}`, `{{rule.name}}` and
  `{{event}}`.
- A rule acts as its maker. Before each action it checks their access to the
  project again; field changes and messages go through the same tools as
  the maker would use. A rule that fails the check turns off, and its maker
  is told why, or the project's admins if the maker left the workspace. Only
  the maker can edit or turn a rule back on; admins can turn it off or
  delete it. A rule that fires more than 30 times in an hour turns off.
