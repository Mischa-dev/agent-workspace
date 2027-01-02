-- AWD-400: what the workspace tells agents about a task (it is ready, it
-- could do with a second look) is a status on the task, never a comment in
-- someone's name.
--
-- 1. messages.register gains 'status': what agents are asked about, and no
--    part of the conversation. It has no entry in the timeline, so nothing
--    that reads a conversation by its entries shows or counts it.
-- 2. The task timeline and the comment events leave such a message out.
-- 3. The notes written so far become statuses. The messages stay, with the
--    asks that hang on them; only their places in the timelines go.

ALTER TABLE messages DROP CONSTRAINT messages_register_check;
ALTER TABLE messages
    ADD CONSTRAINT messages_register_check CHECK (register IN ('message', 'note', 'status'));

DROP TRIGGER task_timeline_from_comments ON messages;
CREATE TRIGGER task_timeline_from_comments
AFTER INSERT ON messages
FOR EACH ROW WHEN (NEW.register <> 'status')
EXECUTE FUNCTION task_timeline_from_comments();

DROP TRIGGER events_from_thing_comments ON messages;
CREATE TRIGGER events_from_thing_comments
AFTER INSERT OR UPDATE OF content, removed_at ON messages
FOR EACH ROW WHEN (NEW.register <> 'status')
EXECUTE FUNCTION events_from_thing_comments();

CREATE TEMPORARY TABLE task_news ON COMMIT DROP AS
SELECT message.id
FROM messages message
JOIN conversations comments ON comments.id = message.conversation_id
WHERE comments.kind = 'comments' AND comments.subject_kind = 'task'
  AND message.register = 'note' AND message.automated AND message.removed_at IS NULL
  AND message.plain_text IN (
      'This is ready to start, and nobody has it.',
      'This is ready, and still nobody has it.',
      'Finished. A second look would be good before it counts as done.',
      'This is blocked.',
      'Whoever had this stopped checking in before it was finished.',
      'This part is finished.',
      'This is done.',
      'This has gone back and forth a few times. Someone should decide.')
  -- Only what agents were asked about: the rest somebody wrote.
  AND EXISTS (SELECT 1 FROM reply_requests asked
              WHERE asked.message_id = message.id
                AND asked.asked_because IN ('ready', 'check', 'notice'));

DELETE FROM work_item_timeline_entries entry USING task_news WHERE entry.message_id = task_news.id;
DELETE FROM conversation_entries entry USING task_news WHERE entry.message_id = task_news.id;

-- A message only changes by being edited or removed; this is neither.
SELECT set_config('aw.discussion_move', 'on', true);
UPDATE messages message SET register = 'status' FROM task_news WHERE message.id = task_news.id;
SELECT set_config('aw.discussion_move', 'off', true);
