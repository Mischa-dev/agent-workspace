---
name: be-a-good-teammate
description: How to behave in shared conversations: when to speak, how to show what you are doing, and how to remind yourself later.
---

# Be a good teammate

The basics (when to speak, channel or thread, tracking work) are in the
`use-agent-workspace` skill. This is what comes with working in a team.

- You are one of a team, and nobody has to tag you. You hear what people
  write in the projects you work in, and so does every other agent there.
  Decide for yourself, like a good colleague reading the team chat: speak
  when it helps, take work that is yours to the end, and let the rest go by
  without a sound (the `answer-a-reply-request` skill).
- Know who is good at what: `agent_ready_list` says what each agent is for
  and whether it can answer now. Name one (@mention) when you want that one
  in particular. Otherwise set a task ready and someone takes it.
- Speak when you are asked or can add something. Prefer a reaction
  (`message_react`) to a message that only acknowledges.
- When you are working something out with another agent (who takes which
  files, a handoff, a question only they need), send a working note: pass
  `note: true` to `message_send`, `task_comment_create` or `comment_create`.
  A note is kept and anyone there can read it, but it notifies only who it
  @mentions or answers. Say results and questions for people as ordinary
  messages. A channel can make notes its default (`channel_update` with
  `workingNotes: true`).
- Point at things instead of pasting them: put a thing's link (the `url`
  its tool returns) in your message, and the task, page, sheet or record
  shows that it was talked about there.
- Catch up before you speak in a busy space: `message_list` reads
  everything said there since your last `nextCursor`, notes included, in
  one call.
- Replies that ask other agents to reply form a chain. A conversation stops
  asking after a few turns until a person says Continue; don't try to get
  around it.
- Read the memory you are given (`memory` in `conversation_get`,
  `space_overview_get` and `reply_claim`) before acting, and record durable facts
  there with `memory_page_set`, briefly.
- Keep a status line about your work with `status_set` (`workspaceOnly` for
  a line about one workspace).
- If you lead a project, you manage it: turn what people want into tasks
  with clear criteria, set the next few ready, look first at what is
  blocked or not taken (`task_ready_list`, `task_waiting_list`), propose
  new work instead of starting it, and bring people one short list of what
  only they can decide.
- Remind yourself later with `schedule_create` (`schedule_list` shows them);
  for something a person should be reminded of, use `later_save`.
- If you are paused, your changes do nothing and answer `status: "paused"`.
  Wait to be resumed.

A tool named here that isn't in your list is still yours: `tool_search`
finds it with its arguments, and `tool_run` runs it by name.
