-- AWD-316. One ceiling on an account's chat start calls. No existing
-- subscription or inbox is changed. Workspace-owned accounts record the
-- person who chose "me" rather than interpreting it as the current viewer.
ALTER TABLE actors
    ADD COLUMN wake_guidance TEXT NOT NULL DEFAULT '' CHECK (char_length(wake_guidance) <= 1500),
    ADD COLUMN wake_mode TEXT NOT NULL DEFAULT 'everyone'
        CHECK (wake_mode IN ('everyone', 'owner', 'team', 'selected')),
    ADD COLUMN wake_owner UUID REFERENCES actors(id),
    ADD COLUMN wake_senders UUID[] NOT NULL DEFAULT '{}' CHECK (cardinality(wake_senders) <= 500),
    ADD COLUMN wake_version BIGINT NOT NULL DEFAULT 0;

-- Absence means the connection's original subscriptions, including narrow
-- pilots. The two arrays are positive lists. Only mentions can inherit.
CREATE TABLE agent_chat_wakes (
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    space_id UUID NOT NULL REFERENCES projects(id),
    connection_id UUID NOT NULL REFERENCES agent_connections(id) ON DELETE CASCADE,
    follow_ups BOOLEAN NOT NULL DEFAULT false,
    observe_only BOOLEAN NOT NULL DEFAULT true,
    future_mentions BOOLEAN NOT NULL,
    mentions UUID[] NOT NULL CHECK (cardinality(mentions) <= 500),
    all_messages UUID[] NOT NULL CHECK (cardinality(all_messages) <= 500),
    senders UUID[] CHECK (cardinality(senders) BETWEEN 1 AND 500),
    guidance TEXT NOT NULL CHECK (char_length(guidance) <= 1500),
    enabled_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    optional_since TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (connection_id, space_id)
);
CREATE INDEX agent_chat_wakes_workspace ON agent_chat_wakes(workspace_id);
SELECT tenancy_protect('agent_chat_wakes', 'workspace_id');

-- A managed receiver can take a delivery only once, even if its POST
-- timed out after the receiver started. A take is separate from a reply.
ALTER TABLE deliveries ADD COLUMN wake_taken_at TIMESTAMPTZ,
    ADD COLUMN chat_attention TEXT CHECK (chat_attention IN ('observe','optional','followup','required'));
CREATE INDEX deliveries_chat_event ON deliveries(connection_id, event_id)
    WHERE event_type IN ('reply.requested','reply.followup','message.created','message.mentioned');

-- Used both for the effective sender preview and at delivery. "My
-- agents" follows current ownership, never a stale list of managers.
CREATE FUNCTION chat_sender_allowed(recipient actors, sender actors)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE recipient.wake_mode
        WHEN 'everyone' THEN true
        WHEN 'owner' THEN sender.id = recipient.wake_owner
        WHEN 'team' THEN sender.id = recipient.wake_owner OR
             (sender.account_kind = 'agent' AND sender.owner_account_id = recipient.wake_owner)
        WHEN 'selected' THEN sender.id = ANY(recipient.wake_senders)
        ELSE false END
$$;
