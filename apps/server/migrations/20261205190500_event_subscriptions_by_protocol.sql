-- AWD-251: an app that connects over MCP can ask to be told when something
-- happens (the MCP Events draft: `events/subscribe` on the MCP endpoint,
-- with a callback address and a signing secret the app supplies). Such a
-- subscription is a connection like any other: the one read path decides
-- what it hears, the pusher posts to it, its deliveries are kept in the same
-- log, and its owner sees it beside their webhooks. It differs in four
-- facts, kept on the connection:
--
-- * subscription_key: the id the app knows it by (`sub_…`), worked out from
--   who subscribed, the callback address, the event and its arguments, so
--   asking again finds the same one. Only one live connection has a key.
-- * expires_at: when it lapses unless the app renews it. A lapsed one is
--   removed by the delivery sweep.
-- * via_credential_id: the secret it was set up through, when that was not
--   an app's grant (`via_grant_id`). Pushes stop once the grant or the
--   secret is gone. No foreign key: it is checked as it is at each push, and
--   a secret that no longer exists counts as gone.
-- * callback_verified_at: when its callback last proved it wants these
--   posts (it echoed a challenge). Kept for a day per account, credential and
--   address, so renewing or subscribing to another event doesn't challenge
--   the same address again.
--
-- event_subscriptions.exact: such a subscription hears only the kind it
-- names where it names it. Any other connection always hears what is
-- addressed to its account, whatever it subscribes to.

ALTER TABLE agent_connections
    ADD COLUMN subscription_key TEXT
        CHECK (subscription_key IS NULL OR subscription_key ~ '^sub_[0-9a-f]{32}$'),
    ADD COLUMN expires_at TIMESTAMPTZ,
    ADD COLUMN via_credential_id UUID,
    ADD COLUMN callback_verified_at TIMESTAMPTZ,
    ADD CONSTRAINT agent_connections_subscription_is_its_own CHECK (
        subscription_key IS NULL OR (NOT is_default AND source_connection_id IS NULL)
    );

CREATE UNIQUE INDEX agent_connections_subscription_key
    ON agent_connections (subscription_key)
    WHERE subscription_key IS NOT NULL AND state <> 'removed';
CREATE INDEX agent_connections_expiring
    ON agent_connections (expires_at)
    WHERE expires_at IS NOT NULL AND state <> 'removed';
CREATE INDEX agent_connections_verified_callbacks
    ON agent_connections (account_id, callback_verified_at)
    WHERE callback_verified_at IS NOT NULL;

ALTER TABLE event_subscriptions
    ADD COLUMN exact BOOLEAN NOT NULL DEFAULT false;
