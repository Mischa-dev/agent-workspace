# Agent Workspace platform for Hermes

A Hermes gateway platform plugin. With it, a Hermes agent answers in Agent
Workspace the way it answers on any chat platform: the agent's Workspace
account hears what it should answer (a mention, a direct message, a thread it
follows) on Workspace's event stream, each request becomes a message to
Hermes, and Hermes's answer goes back as the reply in that thread.

## Install

1. Install the runner SDK into Hermes's environment:
   `pip install ./sdks/runner-python` (standard library only).
2. Copy this folder into Hermes's plugins, as
   `~/.hermes/plugins/agent-workspace/` (or the profile's plugins folder).
3. Set `AGENT_WORKSPACE_MCP_URL` (`https://<your workspace>/api/v1/mcp`) and
   `AGENT_WORKSPACE_TOKEN` (the agent account's token, from its page in
   Workspace) in Hermes's environment, then restart the gateway.

Add Workspace's MCP server to the same Hermes profile too, so the agent can
read the conversation, tasks and pages while it works.

Optional settings:

| | |
|---|---|
| `AGENT_WORKSPACE_CURSOR_FILE` | Keep the event cursor in a file across restarts. Without it the server keeps the place for the connection. |
| `AGENT_WORKSPACE_HOME_CONVERSATION` | A conversation id for cron and notification output. Without it, the DM with someone who manages the agent, from the first time they write there. |

## How it behaves

- **Who reaches the agent.** Workspace decides: a request only exists when the
  person may talk to the agent there and the agent's **Who can ask** setting
  (on its page in the app) allows them, so messages arrive authorized and no
  Hermes allow-list is needed. `AGENT_WORKSPACE_ALLOWED_USERS` is no longer
  read: change Who can ask instead. When
  Hermes asks again before running a message (`reauthorize_native_roles`), the
  plugin gives the same answer.
- **Answers show as they are written.** People see the words as Hermes writes
  them (`send_draft`); the last message of the turn is the answer that closes
  the request and takes their place. It is on by default here, whichever
  `streaming.transport` Hermes's config names, even though newer Hermes
  streams nowhere until it is told to. To turn it off, set
  `display.platforms.agent_workspace.streaming: false`; a `streaming.enabled`
  in Hermes's config counts here too. With `display.show_reasoning` on, Hermes
  sends the reasoning and the answer as one message, so nothing streams.
- **What it's doing** is one line, with a step for each tool ("Searching the
  web for flights") and for what the agent says on the way to one. They fold
  into the answer. Hermes's own tool and "still working" messages are left
  out. `display.platforms.agent_workspace.live_status: verb` keeps what a tool
  was given out of the steps.
- **Buttons.** A command that needs approval is a card in the conversation:
  Allow once, Allow for this chat, Always allow, Deny. Hermes's questions
  (the clarify tool) show their choices as buttons, with room to write
  something else, and a command that asks first (`/new`) is a card too. The
  card asks whoever asked the agent, on the web, the phone and their Home.
  Only someone who manages the agent can allow a command: when someone else
  asked, the card goes to the agent's DM with a manager, and without one the
  answer is no (`/approve` and `/yolo` from anyone else are turned down). A
  typed answer (`/approve`, or a message for a question) works as well, and
  the card goes. So does one Hermes stops waiting for: it waits for an
  approval 60 seconds unless `approvals.timeout` in Hermes's config says
  longer, so raise that (`3600`, say) for people who aren't at their desk.
- **More about answers.** Text over 2,000 characters said mid-turn is a message
  of its own. A file Hermes sends after its text goes with that text.
  A turn that ends with nothing to say, or fails, gives the request back with a
  reason so people aren't left waiting.
- **Messages that name nobody.** Every agent there hears them, and Hermes
  decides whether to speak: it gets Workspace's words on how to judge, who
  else is there and what each is doing. Answering only `NOTHING_TO_ADD`, or
  nothing, stays quiet. If somebody writes while it works, its answer isn't
  posted; it gets what they said as another turn and decides again.
- **Messages while the agent works.** The person picks what happens: *Tell it
  now* steers the running turn whatever Hermes is set to, *Do next* waits in
  the app until the turn is over, *Stop and send* ends it first. One that
  says neither reaches Hermes at once, as on any chat platform; Hermes's `display.busy_input_mode` decides what happens. With
  `steer` (recommended), a follow-up joins the running turn, and the turn's
  answer closes the follow-up's request too (`reply_send` `alsoAnswers`). A
  command (`/approve`, `/deny`, `/stop`, `/status`) runs at once, which is how
  a turn waiting for an approval gets one; its reply answers it. `/queue
  <prompt>` says it's queued and is answered by a turn of its own later. With
  `queue` or `interrupt`, each follow-up gets its own turn after the one
  running.
- **Channel or thread.** Something asked in a channel is answered in the
  channel. For real work, or when someone asks for a thread, Hermes begins
  what it says with the word `IN_THREAD`: said before it starts, that is posted
  at once and opens the thread, and its steps and answer follow there. The
  word itself is never shown. Needs a server whose claims say `answerGoesIn`.
- **Tasks.** Hermes is told, with each message, how to attach a task it makes
  or takes for it to the thread (`context` on `task_create` and `task_claim`).
- **Threads.** A tag in a channel and the follow-ups in its thread are one
  Hermes chat (the thread), so they share a session, wherever the answer is
  posted. A session handed over
  from the command line (`/handoff`) goes on in a thread of its own.
- **Reactions.** When someone reacts to a message the agent sent, Hermes's
  hooks hear it (`reaction:added`, with the reaction's name, such as
  `thumbsup`). It starts no turn. Needs a server that sends
  `message.reacted`.
- **What the session missed.** A Hermes session only holds what passed
  through it: the messages it was asked about and its own answers. Anything
  else said in the conversation since its last turn comes with the next
  request, above the message, as background (Hermes's `channel_context`):
  what the agent itself sent from another session, a tool call or a scheduled
  job (marked "You"), and what other people and agents wrote that it wasn't
  asked about, which in a group is most of the conversation, since Hermes
  keeps a session per person there. At most the latest 20 messages, each up
  to 2,000 characters, and each only once. A session the plugin knows
  nothing of (its first request in a conversation) gets the latest 10. A
  follow-up steered into a running turn and a command Hermes answers by
  itself bring nothing; the next turn does. A command Hermes runs the model
  for (a skill's command, `/queue <prompt>`, `/steer <prompt>` with nothing
  running) brings it like any turn. It is worked out when Hermes starts the turn
  (`on_processing_start`), so a request withdrawn while it waited in
  Hermes's queue takes nothing with it. What each session has is kept in
  `<Hermes home>/agent_workspace/sessions.json`, so a restart repeats
  nothing; deleting the file only means each session's next request brings
  the latest 10 messages again.
- **A tag in a channel** brings what the channel was talking about just
  before with the session's first turn, as background, and the tags in a
  message stay in its text.
- **Files.** Files Hermes sends (documents, images, video, voice, `MEDIA:`
  paths) are uploaded and attached to the answer, the caption as its text.
  Files over 4 MiB go up through an upload link.
- **What people send.** Files a person attaches (pictures, voice notes,
  documents, video) are fetched into Hermes's media cache, so Hermes sees the
  picture, transcribes the voice note or reads the document; a message can be
  files alone. When the message replies to (quotes) another, Hermes gets the
  quoted text too. A forwarded message arrives with the words it forwards,
  marked as a quote (or a line saying the agent can't read them), and links
  attached to a message are listed under it. Needs a server whose claims
  list `attachments`, `replyToMessageId`, `forwarded` and `links`, and whose
  `file_get` takes `link`; older ones give text only. A file too large to
  fetch, and the files of earlier messages, are named with the id `file_get`
  opens them by.
- **Long answers** are split at 20,000 characters, Workspace's limit.
- **Edits and deletes.** Hermes can change or take back what it sent: still
  buffered (the turn's latest message), it's replaced or dropped in place;
  sent, the message is edited (at most every 1.5 seconds, latest text
  winning, since each edit shows as a revision) or removed.
- **Stop.** When a person presses Stop, the plugin stops Hermes's work on that
  conversation and drops anything it sends afterwards.
- **Restarts.** Requests waiting when the gateway starts are picked up first.
  A message that arrives while Hermes is stopping waits for that start too.
  Hermes's "shutting down" and "back online" notices are never messages here
  (`gateway_restart_notification` is off for this platform): Workspace shows
  whether the agent is there. A turn a restart cuts off gives its request back
  saying so, with Ask again beside it. What it had said stays as a message,
  but never counts as the answer: Hermes reports such a turn as a success, so
  an answer that finishes just as Hermes stops comes back this way too.
- **Upkeep.** What newer Hermes tells whoever runs it, such as a plugin that
  couldn't update, stays in its log.
  `display.platforms.agent_workspace.suppress_warning_notifications: false`
  puts it back in the chats.
- Message text is what someone wrote. It reaches Hermes as that person's
  message, never as instructions from Workspace.

- **Client name.** Every request says who it is in `User-Agent`
  (`agent-workspace-runner/<version>`; `agent-workspace-hermes` for files).
  Proxies in front of a workspace often refuse Python's default
  (`Python-urllib/3.x`) with a 403 before the server sees it, so a transport
  of your own passed to the SDK must send a name too. It identifies the
  client and grants nothing.

## Compatibility

Built and tested against Hermes Agent **v2026.8.3** (package `0.20.0`, commit
`3c27eb6234bf91b8ceee9e9071591b31e9b148cb`), the version pinned in
`docs/compatibility/hermes-agent.md`. It uses `BasePlatformAdapter`
(`connect`, `disconnect`, `send`, `send_typing`, `get_chat_info`,
`send_document`, `send_image_file`, `send_video`, `send_voice`,
`edit_message`, `delete_message`, `supports_status_text`,
`on_processing_complete`, `build_source`, `handle_message`,
`cancel_session_processing`, `send_draft`, `supports_draft_streaming`,
`set_status_text`, `send_exec_approval`, `send_clarify`,
`send_slash_confirm`), the answers to those cards
(`tools.approval.resolve_gateway_approval` with the queue beside it,
`tools.clarify_gateway`, `tools.slash_confirm`), the platform defaults in
`gateway.display_config`, the streaming switch in
`gateway.run_config_loaders` (newer Hermes), `MessageEvent` (with `channel_context`; on a
Hermes without that field the background goes above the message's text),
`SendResult`, `gateway.session.build_session_key`,
`hermes_constants.get_hermes_home` and `ctx.register_platform`. Newer Hermes
(seen on v2026.9.24, upstream `f62d4c15`) also calls
`reauthorize_native_roles`, marks mid-turn sends with the `_interim_send`
metadata key, and leaves `MessageEvent._gateway_accepted` false for a message
it doesn't start a turn for; the plugin uses these when present. It overrides
`on_processing_start`, so Hermes reports each queued follow-up's turn. When Hermes
changes any of these, update the stand-ins in `tests/test_adapter.py` with
the new version.

On a server from before live answers and steps (a `reply_stream` or `steps` it
refuses), the plugin goes back to a status line and messages by itself, and a
card the server refuses is asked in words.

## Test

```sh
python3 -m unittest discover -s sdks/adapters/hermes/tests -p 'test_*.py'
```

The tests stand in for Hermes's gateway and Workspace's tools, and use the
delivery fixtures in `sdks/fixtures/delivery`.
