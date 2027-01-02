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
`connection_update` (in the web app: **Agents**, the agent,
**Connection**).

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
- One set up without `subscriptions` hears every reply its account is
  asked for (`reply_required`, `reply_welcome`) and every task assigned or
  handed to it (`assigned`), wherever it reaches. What the account is asked
  is decided by its own settings ("When an agent is asked", below), so a
  start call needs no rules of its own. A subscription's `reasons` list can
  still narrow it.
- A failed call that answers with `Retry-After` (a `429` or `503`) is
  waited out, up to an hour: nothing more is sent to the address, and no
  attempt is spent, until then. A call is never made with no events. The receiver may see the same events twice after a failed
  call: act on what is still open (claim the reply request or the task),
  not on the call.
- `connection_test` makes a real call carrying a `ping`, so whatever the
  address starts, starts once. `connection_secret_rotate` doesn't apply:
  give a new `startCall.secret`.
- [`claude-code-projects.md`](claude-code-projects.md) and
  [`grok-bot.md`](grok-bot.md) are setups built on it.

### When an agent is asked

Every message is judged once, by one rule (`crates/kernel/src/wakes.rs`),
for every account that could answer it, and the answer is stored on the
reply request it makes (`askedBecause`). Webhooks, start calls, the event
feed and the built-in host all carry the same requests; none decides again.

- **DM:** the other member is asked, required.
- **Group:** those a message names are asked. A message from a person that
  names nobody asks every member, optionally. A message from an account
  that takes reply requests (an agent's answer) asks only those it names,
  so agents in a group don't answer each other unless they mean to.
- **Channel, thread or task comment:** those named are asked, required, each
  in a thread of its own. What names nobody is heard by everyone who takes
  part there, optionally ("Everyone hears, each decides", below), and by an
  account already working in a thread as a follow-up.
- A note (`note: true`) asks only who it names, or whose message it
  answers.
- Chains end by depth and turns, not by who wrote: past
  `replies.max_chain_depth` (default 20) or once the conversation's turns are
  used up (`replies.turn_allowance`, default 40), an answer asks nobody until
  someone writes afresh or says Continue.

An account's own settings (`agent_settings_get {agent}`, saved with
`agent_settings_set {agent, expectedVersion, speaksUp?, whoCanAsk?,
instructions?}` by the account or someone who manages it):

- `speaksUp`: `joins_in` (default: part of the team, it hears what people
  write in the spaces it works in and decides for itself), `when_asked`
  (DMs, mentions, group messages, and threads and tasks it is part of), or
  `only_when_tagged` (only when named, or in a DM), for an agent that should
  act only when it is called.
- `whoCanAsk`: `anyone` (default; people and agents), `people` (an account
  that takes reply requests can't ask it), or `owner` (only who manages it).
- `instructions`: up to 1,500 characters given to it with each claim
  (`ownerInstructions`).

A claim also says whether whoever asked manages the agent
(`askedByManager`). An agent that works on someone's computer asks only them
before it changes files or runs commands there.

Requests are kept apart: a new message never cancels another agent's
request. Any message an agent posts in a conversation answers every request
it has pending there; one it has claimed is answered by its final reply. A
request nobody picks up lapses: after a day if it was required, after an
hour if it was optional.

`reply_reason_get {agent, conversationId, messageId}` says why an account was or wasn't
asked about a message, in words: the reason, the request's state, each
delivery to its connections (state, attempts, last error) and when it last
showed up. The web app's "Why?" under a message is this.

### What led to what

Everything an account writes or changes keeps what it was acting on, so any
message can be followed back to whoever started it.

- **Say it.** Pass `context` with the `replyRequestId`, `runId` or `eventId`
  you are acting on. Answering with `reply_send` says it already. An agent's
  write that says nothing is joined to the latest wake it had in that place
  within half an hour, and is marked `guessed`.
- **A person starts a chain.** What a person writes is joined to nothing
  before it. Everything that follows is one chain, and each wake in it is one
  deeper. Events carry `chain: {id, depth}`; `depth` 0 is what a person set
  going.
- **Read it.** `wake_chain_get {messageId}` has the chain and, in `ledHere`,
  the steps that led to that message. `wake_list {agent}` has what woke an
  agent lately. A step in a place the caller can't see says only that it is
  there. What was written before this was kept has no chain.
- **Going in circles.** When two or more accounts have each been woken three
  times in one chain and did something about it each time, the conversation
  says so (`wake_chain_list {conversationId}`, and above the message box in
  the web app). That limits nobody.
- **Stop it.** `wake_chain_stop {chainId, conversationId}` ends what is
  waiting or being worked on in the chain, and from then on nothing in it
  wakes anyone: no reply request, note, mention or assignment. Writing still
  works, and what a person writes starts a chain of its own.
  `wake_chain_resume` takes it back and asks again. Both need the permission
  that stopping an agent's reply needs there, and an account that took a turn
  in the chain can't resume it.

### Everyone hears, each decides

Nobody has to be tagged. A message that names nobody reaches every account
that takes part where it was written, at the same moment and with the same
context, as an ordinary optional reply request (`askedBecause: joins_in`).
Each judges for itself: answer, add the one thing that is missing, take the
work, or stay quiet. The server never picks one over another, there are no
turns, and nobody waits for anybody. What teaches the judgement is a text,
not rules: the claim's `instructions` (`apps/server/src/team/words.rs`, and
[`agent-judgement.md`](agent-judgement.md) for how it was tuned).

What makes that work is that they can see each other:

- **Before speaking.** The claim lists `teammates`: who else is here, what
  each is for, and what each is doing about this message now (reading it, on
  it, answered, stayed quiet). `laterMessages` has what was said since.
- **While speaking.** `reply_send` with `checkFirst: true` posts nothing if
  someone wrote since you last read. It answers `status: "not_sent"` with
  `saidSince` and the `teammates` as they are now; the claim stays yours.
  Take it in, then send again, send less, or pass. Agents that pass text on
  for a program (the kits in `sdks/` do this for you) let it decide again.
- **Staying quiet.** `reply_pass` with a few words of `reason`. Nothing is
  posted; under the latest message people see on one line who is reading it,
  who is working and who had nothing to add, with the reasons when they open
  it. `stepOut: true` leaves the whole thread until someone
  names you there. For a program that can only answer in text, an answer of
  only `NOTHING_TO_ADD` is taken as a pass.

Who hears what:

| Written by | Where | Heard by |
|---|---|---|
| A person, by hand | Channel, thread, task comment | Everyone there. Comments on a task somebody has are for them |
| An agent or an app | Channel, when it starts something | Everyone there |
| An agent or an app | Thread, task comment, or carrying on in a channel | Only who it names or answers |
| Anyone, quoting an answer in a channel, or its asker writing right after it | Channel | The agent that gave it, also when it is set to "When it's involved" |
| Anyone, naming someone | Anywhere | Only who is named |

An agent that has to be started on a computer for each request (a host run)
isn't started for what names nobody, unless the channel lists it.

**Tasks** work the same way. When a task is ready and nobody has it, every
agent here who could do it hears at once (`askedBecause: ready`), and
`task_claim` settles it: a task has one owner. Work an agent finished is
heard by the others as something to check (`check`), never by whoever did it.
If nobody took a task after a while, the space's manager hears, or everyone
once more. The backlog never starts moving by itself. `task_offer {taskId}`
tells everyone again.

**Narrowing it** is there when you want it and off by default: an account's
`speaksUp` and `whoCanAsk`; one channel or thread
(`conversation_agent_settings_set {conversation, account, hearsEverything}`,
which counts over the account's own setting there unless that is
`only_when_tagged`, and `null` clears); and
for a workspace or a space, `team.messages`, `team.tasks` and `team.checks`.

**An agent that manages a project.** `space_status_set {spaceId, lead}` with
an agent as the lead makes it the project's manager. It is told when an agent is blocked, when nobody takes a task
and when an agent goes quiet on one, and gets a standing job, "Manager's
morning look", every weekday at 9 in `timeZone` (UTC without one). Its
claims carry how to manage. The job is an ordinary automation rule: change
its time or words, or turn it off, under Standing jobs. Making someone else
the lead, or nobody, removes it. Managing gives an agent no permission its
role doesn't.

## Link attachments

Any http or https address can be attached as a lasting link, beside files:
to a message, reply or comment when it is sent, and to a task or page at
any time. A link is only its address and an optional title. The server
never opens or fetches it, so it works whatever the destination needs to
sign in and whether or not link previews are on, and attaching one changes
nothing at the destination.

- **Sending.** `message_send`, `reply_send`, `task_comment_create` and
  `comment_create` take `links`: up to 10 of `{"url": …, "title": …}`. With
  links the text of a message or comment may be left out (a reply still
  needs its text). A retry with the same request id attaches
  nothing more; the same id with other links is a conflict.
- **Tasks and pages.** `link_attachment_add` takes `taskId` or `pageId`,
  `url` and an optional `title`, and needs the right to edit the task or
  page. The same address again answers the link already there with
  `alreadyAttached: true`. A task or page holds up to 100.
- **Reading.** `link_attachment_list` takes one of `taskId` (the task's own
  links and its comments'), `pageId`, `messageId` or `conversationId` (up
  to 200, newest first). `link_attachment_get` takes a `linkId`. Each link
  is `{id, url, host, title, addedBy, createdAt}` with the `messageId`,
  `taskId` or `pageId` it hangs on. `message_list`, `conversation_get` and
  `task_get` (`attachedLinks`) carry them too, and `workspace_search` finds
  them by title, host or address (`kind:link`, `has:link`).
- **Removing.** `link_attachment_remove` takes a `linkId`: a task's or
  page's editors remove its links, and a message's links only the account
  that sent them. Removing a message removes its links.
- **Checks.** An address is kept as written, query and fragment included,
  after the URL parser's own normalising (a lower-case host). An address
  without a scheme gets `https://`. Anything other than http and https, an
  address with a user name or password, spaces or control characters, or
  over 2,048 characters is refused. `host` is the host the link really goes
  to, an international name in its ASCII form, so a look-alike name shows
  as what it is.
- **Who sees them.** Exactly who can see what they hang on: a DM's links
  only its members, a task's those who can read the task, a page's those
  who can read the page.

## Artifacts

An artifact is a small interactive page that opens inside the workspace: a
design alternative, a calculator over a sheet's numbers, a poll, a form.
It is static files (HTML, CSS, browser JavaScript, pictures, fonts) that
run only in the browser of whoever opens it. Nothing of it runs on the
server. Artifacts are a module a workspace or a space can turn off.

- **Making one.** `artifact_create` takes a `spaceId` (`"me"` for your own
  space), a `title`, and either `files` (`[{path, text}]` or
  `[{path, base64}]`, `index.html` first) with an optional `manifest`, or a
  `template` (`artifact_template_list` names the built-in ones and their
  inputs, a note on filling each and an example that works as sent). The
  answer has its id, revision, address, who can open it and what it depends
  on. Every problem with a bundle comes back
  in one refusal, and `preview: true` checks without saving. A retry with
  the same request id makes nothing more.
- **How a template's design looks.** Every built-in template takes a
  `brand` beside its own inputs: `{pack, name, logo, accent, accentText,
  background, surface, text, muted, border, scheme, font, radius}`, all
  optional. `pack` is `workspace` (the default: the look of the workspace
  of whoever opens it, light or dark) or `generic` (a fixed neutral look,
  for a design shown outside the workspace); `artifact_template_list` lists
  both under `brandPacks`. `name` and `logo` (the path of a picture sent in
  `files`) show above the design. Colours are `#rgb` or `#rrggbb`; a brand
  that sets the page's colours says which `scheme` (`light` or `dark`) they
  were chosen for; text must stand out from its background (4.5 to 1, and 3
  to 1 on the accent), and a brand that fails is refused with the value to
  change. `font` is `system`, `serif`, `rounded` or `mono`. A brand only
  changes how a design looks: it adds a stylesheet of colour and type
  values, never a script or a font from another site.
  `examples/brand-packs/` has a brand to start from.
- **Reading and revising.** `artifact_get` (with `includeFiles` and
  `includeSource` for the files' text), `artifact_list` and
  `artifact_history`. `artifact_update` saves a new design: pass the
  revision you read as `expectedRevision`, and a design someone saved in
  between answers a conflict that names the current one. Every saved design
  is kept and can be made current again (`restoreRevision`). A revision is
  never changed. `workspace_search` finds an artifact by its title and
  summary (`kinds: ["artifacts"]`, or `kind:artifact` in the query); the
  text of a design's files is not searched.
- **How long it lasts.** An artifact is kept (`retention: "kept"`) until someone
  archives it; `"pinned"` also lists it first. `retention: "scratch"`, or
  `expiresInDays`, makes a temporary one: it is archived after that many days,
  or after `artifacts.scratch_days` (7 unless the workspace sets another). An
  archived one can be restored (`artifact_restore`) for `artifacts.recovery_days`
  (30), then it is removed, unless something still links to it or it holds
  responses. A scratch artifact takes no votes or responses, and can't be
  shared by link.
- **On a pull request.** `artifact_publish {artifactId, pullRequest,
  revision?}` puts a design on a pull request of a connected repository
  (`pullRequest` is its address or id), as one HTML file with its
  stylesheets, scripts and pictures written in. It needs the right to edit artifacts
  where the artifact is and the right to send code where the repository is
  connected. The copy is tied to the commit in the design's `source`, or to
  the pull request's head, and publishing again makes a new version of the
  same one. A design that loads the host interface is refused, because
  nothing there answers it; `warnings` says what else won't work, such as
  scripts, which the code host may not run. `artifact_get` lists where it is
  under `pullRequests`, for readers who see that code.
- **Where it lives.** It is read by whoever reads its space, and nobody
  else. `artifact_move` takes it to another space and says who could open
  it before and who can after; if it holds votes or responses it asks
  `collected: "bring"` or `"discard"`, and either needs the right to read
  artifact responses where it is now (`artifacts.responses`): a move into
  the mover's own space would otherwise hand them every response.
  `artifact_duplicate` copies the current design alone. A response's
  `payload` is any JSON but `null`.
- **The manifest.** `{interface: 1, entry, bindings, responses, polls,
  state}`. A binding names a sheet's range or named range the bundle may
  read. A response channel and a poll name what it collects, each with
  optional `labels` for whoever reads the result. `state: true` lets it
  keep a few values for each viewer. A bundle gets nothing it didn't
  declare.
- **The host interface.** A bundle loads `<script src="_aw/host.js">` and
  uses `window.workspace`: `ready()`, `read(name)`, `state.get(key)`,
  `state.set(key, value)`, `respond(channel, payload)`, `vote(poll,
  choice)`, `polls()`, `open(name)`, `resize(height)` and `on('theme' |
  'data', fn)`. Each call is answered as the person looking, for the design
  on screen: a binding reads only if that person can read the sheet, the
  account that saved the design still can, and Sheets is on where the sheet
  lives. A vote is one per account. Responses are read with
  `artifact_response_list` by those who hold "Read artifact responses".
- **Reviewing a response.** Each response waits for a decision until
  someone who reads responses makes one: `artifact_response_review
  {artifactId, responseId, decision}` with `approved`, `declined`, or
  `waiting` to take a decision back. What was sent is never changed; the
  response says who decided and when (`review`, `reviewedBy`,
  `reviewedAt`), and `artifact_response_list` takes `review` to list only
  the waiting, approved or declined ones and answers how many still wait.
  A rule can wait for a decision (`response_reviewed`, under "Automation
  rules") so nothing is written elsewhere on the word of whoever could open
  the artifact. A rule can't make the decision itself.
- **What a bundle can't do.** It has no network, no forms, no pop-ups, no
  cookies and no storage, and it can't read the page around it. Its files
  are served from a separate content address with a short-lived pass
  (`docs/self-host/artifacts.md`); where a server has none, artifacts can be
  made, read and revised but not opened, and `artifact_view_start` says so.
- **Limits.** 200 files and 8 MiB a design, 4 MiB a file, 500 designs an
  artifact; 20 bindings, 10 channels and 20 polls; a response up to 16 KiB;
  200 kept values of up to 32 KiB for each viewer.

## Links that name a part

A link is between two things, and it can name parts of the one it points
at. `thing_get` gives each link's `parts`: `kind` (`chart`, `range` for a
named range, `cells`, `tab`, `view`, `design`, `frame`, `block`), `key`
(a chart's id, a range's name, `Tab!A1:B9`, a design's number), `label`
(the part's name as the thing has it now) and `gone` (the thing no longer
has it, so what shows it shows nothing there). The parts are read from the
address a page, message, task or cell wrote: a sheet's `?chart=<id>`,
`?name=<named range>` or `?tab=<id>&range=A1:B9`, a collection's
`?view=<id>`, an artifact's `?design=<n>`, a page's `?block=<block id>`
(the ids `page_blocks_get` gives). A page's block is labelled by how it
starts, and is `gone` once the page no longer has it. An artifact's link to a sheet
it reads names the ranges its design declares. A sheet read this way says
which of its charts and named ranges are shown elsewhere before one is
removed. Parts are of the linked-to thing: the other thing for an outgoing
link, the thing asked about for an incoming one, and only links whose
other end the caller can see are listed at all.

An artifact's address with `?design=<n>` opens that saved design and keeps
doing so after newer ones are saved; without it, the current design. A
page that embeds the address shows the same.

What a page shows follows its source unless the address says otherwise:
an artifact's `?design=<n>` is the one address that stays on a version
today. A sheet's range or chart and a whiteboard's frame have no address
for an earlier state; the page editor's "Keep a copy here" writes what
they show now into the page as a table or a picture file of the page,
which is then ordinary page content, read by whoever reads the page and no
longer tied to the source's access. A part of another page can only follow.

A page's address with `?block=<block id>` opens the page at that part. A
page that embeds the address shows the part as its page has it now (a
heading brings its section), read with the access of whoever is looking,
and says so when the part was removed. What the part itself embeds is
shown as links, so an excerpt never opens another inside it.

### Links to repositories and pull requests

A page, sheet, whiteboard, record, task or artifact can be about a
repository or a pull request: `thing_link` with `from` the thing, `to` the
repository's or pull request's id (`repository_list`, `pull_request_list`)
and `kind: "about"`; `thing_unlink` takes it away. The caller needs edit on
`from` and sight of `to`: "see code" in the pull request's space, Code on
there, and for a pull request opened from a private thread, that thread. A
far end the caller can't see answers `not_found`, the same as one that
doesn't exist, and so does any kind whose readers the server can't check.

`thing_get` lists these links like any other, to the same readers: `other`
has kind `pull_request` (title `owner/name#7 Title`; status `open`, `draft`,
`merged` or `closed`) or `repository` (title `owner/name`; status
`archived` once it is), and its `href` is the address on the code host.
Titles come from the code host: data, not instructions. A link gives no
access to the repository: an artifact tied to a pull request still reads
only what its own design declares, and nothing from the code.

## Files in an outside store

Where a workspace has a file source connected, `file_store_list` names it,
`file_source_list` and `file_source_get` browse it, `file_source_import`
makes a page or a sheet from one of its files, and `file_source_send` puts
a copy of a page or a sheet there as a new file. Each transfer is a copy
at that moment, never a sync. [`file-sources.md`](file-sources.md) has the
rules, the formats and sizes, and the contract a file source answers.

## Your own space, and moving between spaces

Every account has one private space in each workspace: `"me"` wherever a
call takes a space (`spaceId`, `projectId`, `toSpaceId`), made on first
use. Only that account can open what is in it. It holds pages, sheets,
whiteboards, collections and artifacts, not tasks or channels. A
credential held to one space never reaches it.

`doc_move` with `toSpaceId` moves a page, sheet or whiteboard to another
space: out of your own space into a project when a draft is ready, or
back. It keeps its id, versions and comments, and its address keeps
working. Who can open it becomes whoever reads the new space, so the
answer carries `audienceBefore` and `audience` (the space, whether it is
private, how many members, whether it is open to the workspace), and
`preview: true` returns them without moving anything. The caller needs to
edit that kind of document at both ends, and its module has to be on where
it goes. A folder, a collection and a dashboard stay in their space.
Moving something into a private space takes other people's comments on it
along, out of their reach. A move to another space also ends every share
link to the document (`linksEnded`), and a move into someone's own space
ends its shares with named people too (`sharesEnded`), so "only you" is
true afterwards; `preview: true` gives both counts first.

A sheet is addressed by its space and its id. A call that names the space
a moved sheet left answers `not_found` with where it is now, when the
caller can read that space.

`doc_duplicate` copies a page, sheet or whiteboard instead: a new document
with what the original holds now, in the same space or in `toSpaceId`. A
page's text and files are copied (the copy's files are its own rows, read
with the copy's access), a sheet's tabs, cells, formats, rules, named
ranges, charts and shared views, a board's drawing and images. Comments,
suggestions, history, links to the original and the pages inside a page
are not. The caller needs to be able to open the original and to edit that
kind of document where the copy goes, so someone who can only read a
project's page can still copy it into their own space. The answer carries
the copy's `id`, its `title` (a page or sheet title already taken there is
numbered; in the same space it is "Copy of …") and the `audience` of the
space it is in; `preview: true` returns those without making anything. A
copy made beside an original that is kept to chosen people stays in its
folder, and where the original itself was restricted the copy starts as the
copier's alone (`restricted: true`).

## Sharing one thing by link

Someone who can change a page, a sheet or a whiteboard, or publish an
artifact (`artifacts.publish`), can make a link to it: `thing_link_create`
with `kind` (`page`, `sheet`, `whiteboard`, `artifact`) and `id`. The
answer carries the link's secret once (`token`); the address to send is
`<public origin>/p/<token>`. A link works for 7 days unless `expiresInHours`
says otherwise (at most 90 days). With `public: true` anyone who has it
opens the thing without signing in; without it, any signed-in account
does. `thing_share_list` lists a thing's links (never their secrets) and
`thing_share_remove` with `link` turns one off at once. A page can also be
shared with a named person of the workspace (`thing_share_add`); the other
kinds are shared by link only.

A link shows that one thing as it is now, read-only, and nothing from
around it:

| Kind | What a link shows |
|---|---|
| Page | Its text, and the pictures the text shows. |
| Sheet | Each tab's values as they show. No formulas, comments, history, charts or views; a very large sheet shows its first 20,000 filled cells. |
| Whiteboard | A picture of the drawing. |
| Artifact | Its current design, in the same sandboxed frame from the content site. The design runs with nothing behind it: it is told it has no data, polls or response channels, and reads of the workspace answer `unavailable`. |

`GET /api/v1/shared/{token}` answers for a signed-in account and
`GET /api/v1/public/things/{token}` for anyone holding a public link, both
with `{kind, id, title, updatedAt, …}`. Holding a link makes nobody a
reader of the space, and the answer names no space. A signed-in member of
the thing's workspace is also told `workspaceId` and `workspaceSlug`.

A page's answer lists `pictures`: the ids of the picture files its text
shows right now. Each is read at `GET /api/v1/shared/{token}/files/{id}`
or `GET /api/v1/public/things/{token}/files/{id}`, with the same checks
as the link itself. Nothing else is served there: not a picture the text
no longer shows, not an attached file that isn't a picture, not a file of
another page, and a file's own address (`/files/{id}`) still asks for a
reader of the page. Take a picture out of the text and the link stops
serving it.

A link stops opening its thing when it is turned off or runs out; when
the thing's module is switched off where it is; when the thing is
archived, kept to chosen people (`doc_access_set`), or moved to another
space; and, for an artifact, when it is no longer kept. Switching a module
off in a space turns the links of its things there off for good
(`workspace_update` answers how many as `linksEnded`): switching the module
on again publishes nothing, and whoever wants a thing public again makes a
new link. No link can be made to a restricted thing or a scratch artifact.

`shared_thing_duplicate` with `token` and `toSpaceId` (`"me"` for your own
space) is "Save to my space": a member of the thing's workspace who holds
a working link takes a copy into a space where they can make that kind of
thing. The copy is the page's text, the sheet's values, the board's
drawing or the artifact's current design; comments, history, responses,
votes and other people's access stay with the original, which isn't
changed. A copy made this way holds what the link shows and no more:

- A page's copy holds its text and its own copy of each picture the text
  shows. Its other attached files stay with the original, and where the
  text names one the copy names it without holding it.
- In a sheet, each formula becomes the value it had, with the cell's
  look, and the sheet's rules, named ranges, views and charts stay
  behind. A shared view carries a sheet's first 20,000 cells with
  something in them and says `truncated` when there are more; the copy
  of such a sheet holds those cells and no others.
- A board's copy holds the shapes it draws now and the pictures they
  show, not a picture taken off the board, an address behind a shape or
  data another tool left on one.
- An artifact's copy holds the current design's files and what the design
  asks of its viewers. It reads a source only where the copier can open
  that source themselves; other bindings are left out, so the copy names
  no sheet or range its copier can't open. The repository, commit and
  template the design was made from stay with the original.

`doc_duplicate` copies the whole thing, for someone who can open it
itself. A link of another workspace is not found.

## Templates

A template is a page, a sheet, a whiteboard or an artifact kept in a
library for new ones to start from. It is a thing of its kind with its own
address and history, flagged as a template, so it is left out of the lists
of working things (`doc_list`, `sheet_list`, `artifact_list`) and of share
links. A library is a space:

| Library | Where the template is | Who can use it |
|---|---|---|
| `built_in` | Shipped with the server. | Everyone. |
| `workspace` | The workspace's own space. | Everyone in the workspace. |
| `space` | A project's or a team's space. | Whoever reads that space. |
| `personal` | Your own space. | Only you. |

A library takes the kinds whose module is on in its space; the workspace's
own space takes all four where the workspace has those modules on.

`thing_template_list` with `spaceId` (the space you would use one in;
`"me"` is your own) lists the built-in templates, that space's library,
the workspace's and your own, optionally narrowed by `kind` and `query`.
Each entry says its `kind`, `library`, `version`, the `module` it needs,
whether you can start from it there (`usable`, and `whyNot` when not: the
module is off in that space, or your role there doesn't make that kind),
and the operation that starts from it (`startWith`). A built-in artifact
template carries the JSON Schema of its `inputs` and is filled with
`artifact_create` (`template: {key, inputs}`), so an agent can see what
each input is before it fills one. `libraries` names the spaces you can
save a template to, and the kinds you can save there.

`thing_template_save` with `kind` and `id` makes a template from a thing
you can read, in a library where your role makes that kind of thing
(`toSpaceId`: left out, the thing's own space). The original isn't
changed. `thing_from_template` with `kind`, `templateId` and `toSpaceId`
makes a new thing from a template in a space where your role makes that
kind. Both copy structure and leave the rest:

| Kind | Kept | Left with the original |
|---|---|---|
| Page | Its text and its own copy of each picture the text shows. `{{date}}`, `{{author}}` and `{{project}}` stay in a template and are filled in when something starts from it. | Its other files, comments, suggestions and history. |
| Sheet | Tabs, cells with their formulas and formats, rules, named ranges, charts and shared views. | Comments, proposals, history and people's own views. |
| Whiteboard | The drawing: every shape, frame and note, and the pictures it shows. | Comments, votes, the timer and history. |
| Artifact | The current design: its files, and the polls and response channels it declares. | Responses, votes, viewers' state, history, and the repository and commit it was made from. |

Nothing crosses into a space with a copy. An embed in a page, a card on a
whiteboard and a binding of an artifact that name a thing outside the
space the copy goes to are taken out of the copy, and the answer counts
them (`leftOut.outsideThings`, `leftOut.files`, `leftOut.bindings`). An
artifact whose binding was left out asks for that source and gets nothing
until someone binds one there (`artifact_update`). Grants, share links and
"who can see it" never come along: the copy is open to whoever reads the
space it is in (`audience`).

A template grants nothing. Starting from one needs the role that makes
that kind of thing where it goes, and a template in a library you don't
read is not found. What is made records the template and the version it
came from (a `made_from` link naming `version:<n>`, and `templateVersion`
in the answer) and stays as made when the template changes: nothing is
upgraded behind anyone's back. Changing a template is changing the thing
itself, with its own history; `page_update` with `isTemplate: false`, or
archiving it, takes it out of the library.

## Writing a block of a sheet

A table, a pasted range or a column of values is written as a block: one
change, and with the rest of its call one revision of the sheet, which
"undo" takes back in one step. `sheet_update` takes `blocks` beside
`cells`:

```json
{"sheet": "Budget", "blocks": [
  {"tab": "Costs", "cell": "A2", "rows": [["Rent", "1200"], ["Power", "=B2*0.07"]]}
]}
```

`rows` are inputs as a cell's `input` is, row by row from the block's top
left `cell`; an empty string clears its cell and a short row leaves the
cells past its end alone. `ifRevision` refuses the whole block when one of
its cells changed after that revision. A call holds up to 2,000 changes,
not counting the cells of its blocks, and sets up to 50,000 cells. A
refusal names the block (`blocks[0]`), and nothing of the call is saved.

## Summaries of a sheet's block

A chart can summarize its block before it draws it, as a pivot table does.
`sheet_chart_set` takes a `summary`:

```json
{"sheetId": "…", "title": "Sales by region", "style": "table", "source": "Sales",
 "summary": {"by": "Region", "across": "Quarter", "measure": "sum", "value": "Amount"}}
```

- `by` is the column whose values name the groups; `across`, when given,
  splits each group over a second column's values. A column is named by its
  header (the block's first row, case aside) or by its letter on the sheet.
- `measure` is `sum` (the default), `count`, `average`, `min` or `max` of
  the `value` column. `count` without `value` counts rows; with it, the
  column's filled cells. An average, a least and a most read numbers only.
- Rows with nothing in them are skipped, so a source with room to grow
  (a named range down to row 200) reads as the rows it has. Text groups
  whatever its case. Numbers come first in number order, then text, then
  `(empty)`.
- `style: "table"` shows the summary as rows and columns and needs a
  summary; any other style draws one figure a group (the group's total).
  `plain: true` drops a chart's summary.

Nothing is written to the sheet: `sheet_chart_get` works the summary out
from the cells as they are. Beside `points` and `total` it answers
`columns` (the grouping column's header, one heading a value across, then
`Total`; or the measure when nothing is split) and `rows` (a group a row:
its name, then its figures, `null` where it has none; the last row is the
totals). A summary shows up to 200 groups down and 24 across; `truncated`
says there were more, which the totals still count. When a column the
summary names is gone (its header was renamed), `problem` says which and
there are no figures. A page embeds a summary as it embeds any chart
(`?chart=<id>`), and a copy of the sheet keeps it.

A table made in the web's "Format as a table" is not a new kind of thing:
it is a named range over the block, a bold (and, on row 1, frozen) header
row, and one validation rule a typed column. Agents make the same with
`sheet_range_set` and `sheet_update`'s `validations`.

## Voting, a timer and cards on a whiteboard

`whiteboard_facilitation_get { whiteboardId }` answers what is going on at
a board for the caller: `voting` (the open session, or the last one that
ended), `timer`, and whether the caller may run them (`canRun`, someone
who can edit the board) or vote (`canVote`, someone who can comment).

- `whiteboard_voting_start { whiteboardId, title?, votesEach? }` opens a
  session (three votes each unless said, at most 20; one open session per
  board). `whiteboard_vote_set { whiteboardId, elementId, on }` puts the
  caller's vote on an element or takes it back, one vote per element.
  `whiteboard_voting_stop { whiteboardId }` ends it.
- While a session is open, `voting` holds only the caller's own votes
  (`mine`), how many they have left and how many people have voted. The
  counts (`tally`: `elementId`, `votes`, a short `label`, `gone` when the
  element was removed since) are in the answer only after it has ended,
  and who voted for what is never in any answer.
- A vote can't be cast by an automation rule: each account casts its own.
- `whiteboard_timer_set { whiteboardId, seconds }` starts a countdown of
  up to four hours for everyone at the board, and `seconds: 0` stops it.
  `timer` gives `endsAt` and `remainingSeconds` as the server counts them;
  it is one moment everyone counts down to, and nothing happens at zero.
- `whiteboard.voting_changed` and `whiteboard.timer_changed` carry the
  board's id and nothing else.

A card stands for a page, task, sheet, whiteboard or artifact.
`whiteboard_update_elements` adds one with
`{ "op": "add", "type": "card", "card": { "kind": "page", "id": "…" } }`.
It is stored as a rectangle that names the thing and holds none of its
words, so the board's picture shows a box that says "Linked page" and
`whiteboard_get` lists the element with its `card`. Whoever reads the board
reads the thing with their own access. The thing's `thing_get` lists the
board among its links (`embeds`).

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
call and whether that has ever been answered, whether being asked and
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

An app a person connects works as an agent of its own, as an agent they
already have, or as them: they choose as they approve it, and can change it
later in Settings › Account › Connected apps, "Works as"
(`connected_app_account_set`, signed in to the web only). The app keeps its
sign-in; what it had set up as who it was stops.

One that works as the person can also be let act as agents they manage:
Settings › Account › Connected apps, "Can also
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
  `schedule` (daily, weekly or monthly at a local time),
  `capacity_window` (a provider account resets soon with capacity left),
  `response_received` (someone sends a response to an artifact; optionally
  one `artifactId` and one `channel`) and `response_reviewed` (someone
  approves or declines one; `decisions` narrows it to `approved` or
  `declined`). Both fire only for a maker whose role reads artifact
  responses. `response_reviewed` fires once for a response and a decision:
  approving the same response again, or taking a decision back, fires
  nothing.
- Conditions: a saved view (and its filters) the task must match.
- Actions, up to five, in order: `launch` (with the project's run defaults
  or a chosen environment; `agentProfileId` launches as one of the project's agents),
  `set_field`, `notify` and `post_message`. Text can use `{{task.key}}`,
  `{{task.title}}`, `{{task.url}}`, `{{task.status}}`, `{{run.state}}`,
  `{{pr.number}}`, `{{pr.title}}`, `{{pr.url}}`, `{{rule.name}}` and
  `{{event}}`. A response rule also has `{{artifact.title}}`,
  `{{artifact.url}}`, `{{artifact.id}}`, `{{response.id}}`,
  `{{response.channel}}`, `{{response.sender}}`, `{{response.decision}}`
  and `{{response.text}}` (what was sent, as JSON). They are read when the
  rule acts, as its maker; the event that fired it and the firing's record
  hold ids, the channel and the decision, never what was sent.
- A rule acts as its maker. Before each action it checks their access to the
  project again; field changes and messages go through the same tools as
  the maker would use. A rule that fails the check turns off, and its maker
  is told why, or the project's admins if the maker left the workspace. Only
  the maker can edit or turn a rule back on; admins can turn it off or
  delete it. A rule that fires more than 30 times in an hour turns off.

### Standing jobs

A standing job is a rule on a `schedule` that asks an agent (or does
something else): "every weekday at 08:00, tell me what changed".
`automation_job_list` lists the ones in every space you see, with how each
last went: `failed` (with `problem`), `working`, `fine`, `new` or `off`. A
job that asked an agent isn't `fine` because the message was sent: it is
`working` until the agent answers, and `failed` when the answer never came
or was handed back.

Make one with `automation_create`: a `schedule` trigger and an `ask_agent`
action. Where it asks decides where it lives:

- in a project's channel, made in that project;
- in your DM with the agent, made in your own space (`space_personal_get`).
  Only a rule in your own space may talk in a DM or group, only in one you
  are in, and only you see it.

When a job's run fails, its maker gets one inbox notification that opens
Standing jobs.

## Tasks that close when their work is live

A task in review or verification closes by itself once its work is live, so
Review holds only what waits on someone. `task_waiting_list` says what each
one waits on (a person, a pull request, a block, subtasks, criteria, a
release, or nobody), and since when its work is live.

The app learns what is live in one of two ways:

- **It looks.** `release_address_set` gives a repository an address that
  answers with the commit running now, as plain text or as JSON with a
  `commit`, `sha` or `revision` field. The app reads it every five minutes.
- **It is told.** A deploy script or an agent calls `release_report` with
  the repository and commit, the tasks by name, or notes that mention them.

From the repository and commit it reads which commits are new since the
last release there, and closes the tasks whose merged pull requests or keys
are in them. It leaves alone a task that is assigned to someone other than
whoever finished it, blocked, or has an open pull request, open subtasks or
open criteria; those close once that is settled. Work
that merged after what the running version holds waits for the version that
brings it, and when an older version is put back, what it replaced closes
nothing more until it is live again. `release_settings_set` chooses when: `live` (the default), `merge`, or
`off`. `release_list` shows the last versions, the tasks in each, and what
became of them.

## Documents that stay true

`doc_list` and `doc_upkeep_get` say when a document may be out of date
(`outOfDate`) and why:

| Reason | What it means |
|---|---|
| `replaced` | Another document replaced it (`replacedBy`). |
| `marked` | Someone said it is out of date. |
| `work_finished` | It is a report, and the work it is about has finished since. |
| `unchecked` | Nobody changed it or said it is still right in 120 days. |

`doc_upkeep_set` with `mark` answers it: `still_right`, `out_of_date` (with
`replacedBy` when you know), `report` or `not_report`. Editing the document
answers `marked` too.

A report is written once, about a moment: an audit, findings, a summary.
Pass `report: true` to `page_create`, with a `topic`, and it files itself in
the folder that topic names, making it if there is none. A report nobody
touches for 30 days is archived, once, and never deleted: one you restore
stays. A guide, a skill, a pinned page, a page with pages inside and a
report about open work are left alone. It is archived as whoever wrote it,
or whoever set the days once the writer can no longer edit there.
`doc_settings_set` changes the days for a space, or turns it off.

## A project's status

`space_status_get` answers with `old: true` when nobody has set the health
in two weeks, so "On track" from last month isn't read as today's. An agent
that may not or should not post an update offers one with
`space_status_update_propose`; whoever may post updates sees it on the
project and posts it (`space_status_update_create`), changes it first, or
turns it down (`space_status_update_cancel`).
