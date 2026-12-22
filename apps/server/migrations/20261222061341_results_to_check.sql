-- AWD-350: work handed in to be checked. A request of the kind "result"
-- says what changed and names the message (or task comment) that holds the
-- work, whose files and links are its preview. Approving or sending it back
-- is its answer.
ALTER TABLE requests DROP CONSTRAINT requests_kind_check;
ALTER TABLE requests
    ADD CONSTRAINT requests_kind_check
        CHECK (kind IN ('approval', 'question', 'proposal', 'result')),
    -- What changed, one short line each.
    ADD COLUMN changes JSONB NOT NULL DEFAULT '[]'::jsonb CHECK (
        jsonb_typeof(changes) = 'array' AND jsonb_array_length(changes) <= 20
        AND octet_length(changes::text) <= 65536),
    -- Its text is read there, by whoever sees that conversation.
    ADD COLUMN message_id UUID REFERENCES messages (id) ON DELETE SET NULL;

CREATE INDEX requests_by_message ON requests (message_id) WHERE message_id IS NOT NULL;
-- Results waiting on a task, let go when the task is finished another way.
CREATE INDEX requests_open_results_by_task ON requests (work_item_id)
    WHERE status = 'open' AND kind = 'result' AND work_item_id IS NOT NULL;
