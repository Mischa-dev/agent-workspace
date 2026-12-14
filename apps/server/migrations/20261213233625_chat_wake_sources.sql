-- AWD-316. Persist the source at send time, including when a workspace
-- automation acts as a person. Existing messages predate managed opt-in.
ALTER TABLE messages ADD COLUMN automated BOOLEAN NOT NULL DEFAULT false;

-- Only explicitly selected channels need their own start times. A change
-- in one channel must not discard work already invited in another.
ALTER TABLE agent_chat_wakes ADD COLUMN channel_since JSONB NOT NULL DEFAULT '{}'
    CHECK (jsonb_typeof(channel_since) = 'object');

-- Working-note tags reuse their existing optional reply request.
ALTER TABLE deliveries DROP CONSTRAINT deliveries_chat_attention_check,
    ADD CONSTRAINT deliveries_chat_attention_check
        CHECK (chat_attention IN ('observe','optional','followup','required','optional_tag'));
