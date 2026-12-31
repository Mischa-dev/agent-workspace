# The live contract

The server's live role holds the connections that hear things as they
happen. It is a small published contract, so a separate live service (one
that sleeps idle connections, or runs at the edge) can take its place
without the server changing. The server runs its own implementation in
process by default.

There are two sides:

- The **database side** (`api` and `work`) decides what each connection may
  hear, signs that into a ticket, and publishes every frame with the
  audiences it is for.
- The **live side** holds connections. It needs no database: it checks
  tickets with a public key and routes each frame to the connections whose
  ticket names one of its audiences.

The conformance suite (`apps/server/tests/integration/live_contract.rs`)
checks an implementation. It runs in CI against the in-process live role and
against a separate `live`-only instance. Set
`AGENT_WORKSPACE_LIVE_CONTRACT_URL` to run it against another service.

## Audiences

An audience is written `<kind>:<id>`:

| Audience | Who is in it |
| --- | --- |
| `workspace:<id>` | Everyone in the workspace |
| `space:<id>` | Everyone who reads the space |
| `conversation:<id>` | The members of a restricted conversation (a DM, a group or a private channel), by its root |
| `account:<id>` | One account |
| `document:<kind>.<id>` | The connections watching a page, sheet or whiteboard (see Document rooms) |

A frame about a thing that is restricted in the Docs tree (a page, sheet,
whiteboard, collection, dashboard or folder kept to the people it names,
or anything under one) is not published to its space. The database side
publishes it to `account:<id>` for each member of the space who may open
the thing, and to nobody when there is none. A resume leaves the same
frames out for an account that may not open the thing. A frame that names
nothing (the Docs tree's `doc.tree_changed`) still goes to the space.

Who may open the thing is asked when the frame is published. The frames
the live side holds for a connection that starts further back (see The
connection) keep the accounts they were published to, so an account that
could open the thing then and can't now may be sent, from that window,
frames from when it could. A resume through `api` asks as of now.

## Tickets

`GET /api/v2/live/ticket[?after=N]`, signed in, answers:

```json
{
  "ticket": "<payload>.<ed25519>.<ml-dsa-87>",
  "url": "wss://workspace.example.com/live/v1/socket",
  "position": "18342",
  "expiresAt": 1763395200,
  "expiresIn": 300,
  "documents": [],
  "connection": "0193…",
  "online": ["0192…"],
  "hears": {"workspaces": ["0193…"], "spaces": ["0193…"], "conversations": ["0193…"]}
}
```

- `expiresIn` is the ticket's life in seconds, for a client whose clock may
  be off.
- `hears` lists what the ticket names. A client keeps the last one and
  compares: what is gone from it, the account may no longer see, so the
  client drops what it holds of it.
- `connection` and `online` are presence (see What `api` keeps for the live
  side), and `documents` the rooms the ticket names (see Document rooms).
- `url` is where the server believes its live side is reached. A browser
  the app was loaded into opens `/live/v1/socket` at the live origin its
  client configuration names, or at the origin it was loaded from.

Each part is base64url without padding. The signature is hybrid: an
Ed25519 signature and an ML-DSA-87 signature (FIPS 204), each over the same
message, and a ticket holds only when **both** verify. That message is the
bytes `agent-workspace signature`, a zero byte, `live-ticket/v2`, a zero
byte, then the payload's base64url text. The Ed25519 half is 64 bytes and
the ML-DSA-87 half 4,627; anything else is refused. The payload is JSON:

```json
{
  "v": 2,
  "kid": "k1",
  "account": "0193…",
  "session": "0193…",
  "kind": "web",
  "audiences": ["workspace:0193…", "space:0193…", "conversation:0193…", "account:0193…"],
  "from": "18342",
  "expires": 1763395200
}
```

- `from` is a log position, written as a string because positions can pass
  JavaScript's safe integers. Durable frames after it come over the
  connection.
- `expires` is in Unix seconds. A ticket lasts five minutes, and the client
  fetches a new one before then.
- `kid` names the signing key. The keys are at `GET /api/v2/live/key`
  (public):
  `{"keys": [{"kid": "k1", "alg": "Ed25519+ML-DSA-87", "key": "<ed25519>.<ml-dsa-87>"}]}`.
  The key's halves are the raw 32-byte Ed25519 key and the raw 2,592-byte
  ML-DSA-87 key, each base64url.

A live service must refuse a ticket that fails either half of its signature,
names an unknown key, has expired, is not version 2, or is over 1 MiB (a
ticket names every private conversation its account is in; `api` issues none
larger).
Version 1 (Ed25519 alone) is no longer issued or accepted. Why the signature
is hybrid: [cryptography.md](../operations/cryptography.md).

## The connection

The client opens `GET /live/v1/socket` as a WebSocket and sends, within five
seconds:

```json
{"type": "hello", "ticket": "<ticket>"}
```

The live side answers with one of these:

- An error, then a close with code 4401, when the ticket is refused:
  `{"type": "error", "reason": "ticket"}`.
- A resync, then a close with 1012, when it can't vouch for every durable
  frame after the ticket's `from`. The client resumes through `api` first:
  `{"type": "resync", "reason": "resume_through_api", "position": "18342"}`.
- Otherwise, the durable frames it holds after `from` that the ticket may
  hear, then
  `{"type": "ready", "contract": "live.1", "position": "18350", "connection": "0193…"}`.
  `connection` is what the live side calls this connection in the cursors
  it relays (see Document rooms).

After `ready`, the connection hears:

- Durable frames, in position order and each at most once. These are
  protocol 2's `event` frames: `{"type": "event", "position": "18351", "event": {…}}`.
  A frame whose position is at or below what the connection has already
  passed is never sent.
- Ephemeral frames (presence, typing, streamed text), which may be lost.
- `{"type": "ticket.stale"}` when what it may hear may have changed. The
  client resumes through `api` with its position, then sends the new ticket.
  A connection that hasn't sent one 15 seconds later is closed with 4401.
  Until the new ticket is in, the connection is sent no frame that carries
  content (streamed text, a document's changes, cursors), only durable
  frames, which carry ids. The live side learns of a change when it reaches
  the log, so someone removed from a conversation may be sent a reply's
  streamed text for that long after the removal: well under a second (the
  sequencer and the live side's reader are woken at once, and each looks
  every 250 ms regardless).
- `{"type": "ticket.expired"}`, then a close with 4401, when the ticket runs
  out.
- `{"type": "reconnect", "afterMs": 1000, "reason": "server_draining"}`, then
  a close with 1012, when the live side is stopping.
- `{"type": "resync", "reason": "too_far_behind", "position": "…"}`, then a
  close with 1012, when the connection fell too far behind.
- `{"type": "resync", "reason": "resume_through_api", "position": "…"}`,
  then a close with 1012, when the live side's own feed skipped ahead and
  it can no longer vouch for every durable frame. `position` is the last
  one this connection was sent. The client resumes through `api` from it.

The client sends a new ticket on the open connection with
`{"type": "ticket", "ticket": "<ticket>"}`. It must be for the same account
and session, or the connection closes with 4401. Its audiences replace the
old ones from the next frame on, and the live side answers
`{"type": "ticket.accepted", "position": "…"}`. A ticket cut before the
latest change to what the connection may hear, or before the ticket in
force (its `head` is lower), is refused with `{"type": "ticket.stale"}`
again, and the client fetches another: an older ticket never brings back
what a newer one took away.

## Document rooms

A ticket can name rooms: `document:page.<id>`, `document:sheet.<id>` or
`document:whiteboard.<id>`. The client asks for them when it fetches a
ticket or resumes, with `documents=page.<id>,sheet.<id>` (at most 20). The
server checks that the caller may see each one now, and the answer's
`documents` lists the rooms the ticket names. A document's changes are
published to its room. When access changes, the ticket goes stale, and the
new ticket leaves out the rooms the caller lost. A client that opens or
closes a document asks for a new ticket and sends it on the open
connection.

A watcher says where its cursor is on the connection itself:

```json
{"type": "awareness", "document": {"kind": "page", "id": "0193…"}, "state": {"anchor": 120, "head": 131}}
```

The live side relays it to the document's room as it is, naming the
connection and the ticket's account:

```json
{"type": "ephemeral", "kind": "awareness", "document": {"kind": "page", "id": "0193…"}, "connection": "0193…", "accountId": "0192…", "state": {"anchor": 120, "head": 131}}
```

It relays one only when the connection's ticket names that room, the state
is at most 1,024 bytes, the connection's last one was at least 50 ms ago,
and the ticket is not stale. Any other is dropped without an answer. The
room includes the sender, so each watcher ignores cursor frames whose
`connection` is the one its `ready` named. A separate live service relays
cursors itself; nothing is published for them.

When a session signs out, its connections close with 4401.

## Resume through `api`

`GET /api/v2/live/resume?after=N`, signed in, answers with what the caller
missed after `N`, checked against what they may hear now, and a ticket that
starts where that ends (with every field a ticket's answer has):

```json
{
  "events": [{"type": "event", "position": "18343", "event": {}}],
  "position": "18350",
  "more": false,
  "resync": false,
  "ticket": "…",
  "url": "…",
  "expiresAt": 1763395200
}
```

`position` is the log's head once nothing is left to read (`more` false),
even when the last events before it weren't the caller's to hear: a client
whose own spaces were quiet still moves on, and stays inside the live
side's window.

A client resumes whenever it has a position: when its connection dropped,
when the live side said `resync` or `ticket.stale`, and before its ticket
runs out. An event that also came over the connection meanwhile is the
same event: the client drops the repeat by its id.

- When `more` is true, the client asks again from `position`.
- When `resync` is true, `N` is too far back to replay (more than 5,000
  positions). The client refetches what it shows, then follows from
  `position`.

The live side keeps no history. It keeps a short window of recent durable
frames, so a ticket that starts a little behind the newest frame catches up
without a gap.

## What `api` keeps for the live side

The live side reads no database, so two things a connection would say are
said to `api` instead. Both posts are a session's writes like any other:
they carry its request token and spend its write allowance.

**Presence.** A connection counts as online while it holds a ticket that
works. The client names its connection with `connection=<id>` (a UUID it
chose, or the one its first answer gave in `connection`) each time it asks
for a ticket or resumes, so the same connection keeps counting. An id that
is another account's counts for nothing. The answer's `online`
lists the accounts online now in the caller's workspaces, and after that
`presence` frames say who came and went. `POST /api/v2/live/leave` with
`{"connection": "<id>"}` says the page closed. A connection that vanishes
without saying so stops counting when its last ticket has run out, and a
sweep (every two minutes) tells its workspaces it went offline.

**Typing.** `POST /api/v2/live/typing` with `{"conversationId": "<id>"}`
says the caller is typing. Everyone else who may see the conversation gets
a `typing` frame that holds for six seconds. A conversation the caller
can't see is `404 not_found`, as one that doesn't exist is, and tells nobody.

**An answer as it is written.** While an agent works on a reply request,
`reply.live` frames go to people who may see the conversation named by
`conversationId`. For a DM, a group or a question in a thread, that's where
the person asked. In a channel the work appears beside the question until
its thread is in use. Once someone posts there, asks for a decision there
or starts a run there, the work appears in that thread.

```json
{"type": "ephemeral", "kind": "reply.live", "conversationId": "0193…", "requestId": "0193…", "agentId": "0192…", "generation": 1, "text": {"at": 12, "words": "next words"}}
{"type": "ephemeral", "kind": "reply.live", "conversationId": "0193…", "requestId": "0193…", "agentId": "0192…", "generation": 1, "progress": "Running the tests", "stepCount": 3, "steps": [{"id": "tool-3", "title": "Running the tests", "kind": "run", "state": "running", "at": "2026-11-14T10:02:03Z"}]}
```

`text.words` stand from `at` (in UTF-16 units) to the end; what was there is
gone. `steps` are those that changed, and `stepCount` how many there are.
`generation` is the claim: a higher one starts over. A client that has fewer
than `at` units missed a frame, and reads the whole with `reply_work_get`.

Even a successful resume only replays durable events. If a writer paused
while the socket was down, there may be no next frame to reveal the gap.
Read the timelines or work records for unfinished answers again after the
socket is ready. Discard reads started on the old connection and keep any
newer words that arrived during a read. The final message replaces the
draft for that request. Neither draft words nor progress create messages
or ask for another reply.

## Publishing

In process, publishing is a function call. A separate live service takes
`POST /live/v1/publish`. The body is JSON:

```json
{
  "sentAt": 1763394900,
  "items": [
    {"type": "frame", "audiences": ["space:0193…"], "position": "18351", "frame": "{\"type\":\"event\",…}"},
    {"type": "frame", "audiences": ["conversation:0193…"], "exceptAccount": "0193…", "frame": "{\"type\":\"ephemeral\",\"kind\":\"typing\",…}"},
    {"type": "ticket.stale", "audiences": ["workspace:0193…"]},
    {"type": "revoke", "session": "0193…"}
  ]
}
```

- The `x-live-signature` header is `<kid>.<ed25519>.<ml-dsa-87>`: the
  same hybrid signature with the same keys as tickets, over the bytes
  `agent-workspace signature`, a zero byte, `live-publish/v2`, a zero
  byte, then the body's bytes. The different label means a ticket's
  signature never passes for a publish's.
- A publish whose signature fails, or whose `sentAt` is more than 60 seconds
  from now, is refused with 401.
- `frame` is sent to connections as it is.
- `position` marks a durable frame. Durable frames arrive in position order,
  and a repeat (a publish sent twice) is dropped.
- `exceptAccount` keeps a frame from the account's own connections.
- `kept` marks a durable frame that was cut to the accounts able to open
  what it names when it was published (a restricted page, folder or
  collection). It is sent to open connections as it happens and never
  replayed: a connection whose ticket starts before one is answered
  `resync` and resumes through `api`, which asks who may see it as of now.

The server sends durable frames from one `work` process holding the
`live.publisher` lease. Its cursor is stored, so a new holder carries on
without a gap. It cuts what it read into bodies of at most 128 KiB of
items, in order, and moves the cursor after each one the live service
took; an event's items stay in one body, so a body is larger only when
one event is (a frame for a great many accounts). The live side takes a
body of up to 4 MiB, reading it only when the request carries a
signature, and the publisher leaves out an item that would not fit in
one. Each `api` process sends the
ephemeral frames it makes. Set
`AGENT_WORKSPACE_LIVE_URL` on every process to the live service's address.
A `live` process of this server then takes its frames only from publishes.
