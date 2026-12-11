-- AWD-273: a connection can wake what it tells with a start call.
--
-- Until now a connection's pushes had one shape: a Standard Webhooks post,
-- signed with a secret the receiver checks. Some receivers are not ours to
-- program: a service that starts work when it gets an authenticated POST
-- (a job runner, a build, a hosted agent session). They want their own
-- header with their own secret, and a small body. A connection's push now
-- has a shape:
--
-- * push_shape 'signed' (the default, as before), or 'call': a POST of
--   `{"text": "<the events, as JSON>"}` with one secret header and any plain
--   headers the receiver asks for.
-- * call_auth_header: the header that carries the secret (lower case). The
--   secret's value is kept with the connection's other secrets
--   (connection_signing_secrets), never in a column.
-- * call_headers: the plain headers, by name. They hold no secret: they are
--   shown to whoever manages the connection.
--
-- event_subscriptions.reasons: a subscription can name the reasons it wants
-- to hear an event for (reply_required, mentioned, assigned and so on). A
-- start call usually costs something each time, so it hears only what
-- names the account outright and not, say, every optional reply in a group.
-- NULL keeps the old meaning: any reason.

ALTER TABLE agent_connections
    ADD COLUMN push_shape TEXT NOT NULL DEFAULT 'signed'
        CHECK (push_shape IN ('signed', 'call')),
    ADD COLUMN call_auth_header TEXT
        CHECK (call_auth_header IS NULL OR call_auth_header ~ '^[a-z0-9-]{1,64}$'),
    ADD COLUMN call_headers JSONB NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(call_headers) = 'object'),
    ADD CONSTRAINT agent_connections_call_has_its_header CHECK (
        (push_shape = 'call') = (call_auth_header IS NOT NULL)
    ),
    -- An app's own event subscription keeps the protocol's signed shape.
    ADD CONSTRAINT agent_connections_subscription_is_signed CHECK (
        subscription_key IS NULL OR push_shape = 'signed'
    );

ALTER TABLE event_subscriptions
    ADD COLUMN reasons TEXT[]
        CHECK (reasons IS NULL OR cardinality(reasons) BETWEEN 1 AND 12);
