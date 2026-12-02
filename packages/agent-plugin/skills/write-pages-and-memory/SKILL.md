---
name: write-pages-and-memory
description: Keep what is true now in pages and decisions, so nobody has to reread a conversation.
---

# Write pages and decisions

- Pages hold what is true now and keep every version: read with `page_get`,
  make one with `page_create` and change it with `page_update`, or block by
  block with `page_blocks_get` and `page_update_blocks`.
- When a discussion lands, record it with `decision_record`.
- Read a project's guide page (from `space_overview_get`) before you change
  things there.
- Each space, channel and thread can have a memory page: the durable facts
  anyone working there needs first. `conversation_get`, `space_overview_get` and
  `reply_claim` give you its first lines as `memory`; read the rest with
  `memory_page_get`. When you learn something that will still be true next
  week, add it with `memory_page_set` (pass `expectedVersion`), and keep
  the page short: replace what changed rather than appending a log.
