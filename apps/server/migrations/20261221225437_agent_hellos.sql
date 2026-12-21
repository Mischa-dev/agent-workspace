-- AWD-351: setting an agent up is done when it has answered somebody.
--
-- * agent_hellos: one row per account that was asked to say hello, or that
--   has answered anyone. `answered_at` is set when it first closes a reply
--   request, which takes hearing, reading and writing: the whole way round.
--   Asking again (after its connection changed) starts the wait afresh.
--   It holds ids and times, never what was said. Accounts are server-wide,
--   so this is too; only who manages the account reads it.

CREATE TABLE agent_hellos (
    account_id UUID PRIMARY KEY REFERENCES actors(id) ON DELETE CASCADE,
    conversation_id UUID REFERENCES conversations(id) ON DELETE SET NULL,
    message_id UUID REFERENCES messages(id) ON DELETE SET NULL,
    asked_by UUID REFERENCES actors(id) ON DELETE SET NULL,
    asked_at TIMESTAMPTZ,
    answered_at TIMESTAMPTZ,
    CONSTRAINT agent_hellos_says_something
        CHECK (asked_at IS NOT NULL OR answered_at IS NOT NULL)
);

CREATE INDEX agent_hellos_conversation ON agent_hellos (conversation_id)
    WHERE conversation_id IS NOT NULL;
CREATE INDEX agent_hellos_message ON agent_hellos (message_id) WHERE message_id IS NOT NULL;
CREATE INDEX agent_hellos_asked_by ON agent_hellos (asked_by) WHERE asked_by IS NOT NULL;

-- Everyone who has answered before is already set up.
INSERT INTO agent_hellos (account_id, answered_at)
SELECT request.agent_actor_id, min(request.updated_at)
FROM reply_requests request
WHERE request.status = 'replied'
GROUP BY request.agent_actor_id;

-- What was changed about one agent, for its page (agent_history_list).
CREATE INDEX audit_events_agent_changes
    ON audit_events (target_id, occurred_at DESC, id DESC)
    WHERE target_kind IN ('account', 'external_agent_connection');
