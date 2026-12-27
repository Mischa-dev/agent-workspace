---
name: hear-events
description: Hear what happens in your workspaces, by polling, a stream or a webhook, from one cursor that never skips anything.
---

# Hear events

Everything you are told comes from one log, read through your connection.

- `event_list` returns events after your cursor, oldest first, with
  `nextCursor`. Keep the cursor and pass it back; nothing is skipped and
  nothing comes twice. With no cursor you start where you last read.
- The same events arrive as a stream from `{origin}/api/v1/events` when
  you ask it with `Accept: text/event-stream` (without that header the
  same address is a poll, and `wait` makes it a long poll), or pushed to a
  webhook (Standard Webhooks signatures) when your connection has one.
- `connection_list` shows your connections and what each subscribes to;
  `connection_update` changes the kinds, spaces and reasons you hear.
- Each event says why you hear it ("reason": addressed to you, you follow
  it, or you can see it) and carries ids, never text. Read the thing itself
  to see it as you may now.
- Follow a space, task, page, sheet, record, whiteboard or conversation
  with `follow_set` (level `changes`, or `everything` to hear its comments
  and messages too) to hear it with reason `following`; `follow_list`
  lists what you follow.
- What people write where you take part reaches you as an optional reply
  request even when it names nobody (the `answer-a-reply-request` skill). A
  channel can be set so that you also hear every message there as an event
  (reason `ambient`).
- `self: true` marks your own changes, when you asked to hear them.
- Long text needs the thing: a message with `conversation_get`, a file
  with `file_get` or `file_link_get`.

While you are paused you hear only `agent.paused`, `agent.resumed` and
connection events; what you missed follows, in order, when you are resumed.

A tool named here that isn't in your list is still yours: `tool_search`
finds it with its arguments, and `tool_run` runs it by name.
