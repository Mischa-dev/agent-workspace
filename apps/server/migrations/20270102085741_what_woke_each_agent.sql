-- AWD-394: what woke each account, kept with everything it then did.
--
-- 1. Every event says which event its actor was acting on (the wake it
--    answers), the chain that belongs to, and how many wakes deep it is. A
--    call stands in its transaction as `aw.cause`, written by
--    `db::scoped_tx` from `events::chain`: '<event or empty>:<chain>:<depth>
--    :<t when worked out, not said>'. The columns read it themselves, so
--    every writer of an event carries it, in Rust and in triggers. What a
--    person writes starts a chain of its own.
-- 2. A reply request keeps the same for the message that made it: its wake
--    can go out later, inside somebody else's transaction.
-- 3. chain_stops: a person stopped the accounts in a chain from waking each
--    other. Nothing in a stopped chain wakes anyone, until someone lets it
--    go on.
-- 4. delivery_still_relevant leaves out what was addressed in a stopped
--    chain.

-- 1. The log. Nullable, and empty on what was written before.
ALTER TABLE event_staging
    ADD COLUMN cause_event_id UUID,
    ADD COLUMN chain_id UUID,
    ADD COLUMN chain_depth SMALLINT,
    ADD COLUMN cause_guessed BOOLEAN;
ALTER TABLE event_staging
    ALTER COLUMN cause_event_id SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 1), '')::uuid,
    ALTER COLUMN chain_id SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 2), '')::uuid,
    ALTER COLUMN chain_depth SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 3), '')::smallint,
    ALTER COLUMN cause_guessed SET DEFAULT
        (split_part(current_setting('aw.cause', true), ':', 4) = 't');
ALTER TABLE events
    ADD COLUMN cause_event_id UUID,
    ADD COLUMN chain_id UUID,
    ADD COLUMN chain_depth SMALLINT,
    ADD COLUMN cause_guessed BOOLEAN;
-- A chain is read by its wakes and by what was done about them. Most of the
-- log is neither, and isn't in the index.
CREATE INDEX events_chain ON events (chain_id, position)
    WHERE chain_id IS NOT NULL
      AND (cause_event_id IS NOT NULL OR audience_account_id IS NOT NULL);

-- 2. Reply requests.
ALTER TABLE reply_requests
    ADD COLUMN cause_event_id UUID,
    ADD COLUMN cause_chain_id UUID,
    ADD COLUMN cause_depth SMALLINT,
    ADD COLUMN cause_guessed BOOLEAN;
ALTER TABLE reply_requests
    ALTER COLUMN cause_event_id SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 1), '')::uuid,
    ALTER COLUMN cause_chain_id SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 2), '')::uuid,
    ALTER COLUMN cause_depth SET DEFAULT
        NULLIF(split_part(current_setting('aw.cause', true), ':', 3), '')::smallint,
    ALTER COLUMN cause_guessed SET DEFAULT
        (split_part(current_setting('aw.cause', true), ':', 4) = 't');
CREATE INDEX reply_requests_chain ON reply_requests (cause_chain_id)
    WHERE cause_chain_id IS NOT NULL;

-- 3. Stops. A chain can pass through a DM and a channel, so a stop is
-- found by the chain's id alone. It carries no content: only who pressed
-- it, and in which conversation or on which task.
CREATE TABLE chain_stops (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    chain_id UUID NOT NULL,
    conversation_id UUID REFERENCES conversations(id) ON DELETE CASCADE,
    task_id UUID REFERENCES work_items(id) ON DELETE CASCADE,
    stopped_by UUID NOT NULL REFERENCES actors(id),
    stopped_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- The reply requests the stop ended, asked again when it is taken back.
    request_ids UUID[] NOT NULL DEFAULT '{}' CHECK (cardinality(request_ids) <= 1000),
    resumed_by UUID REFERENCES actors(id),
    resumed_at TIMESTAMPTZ,
    CHECK ((resumed_by IS NULL) = (resumed_at IS NULL)),
    CHECK (num_nonnulls(conversation_id, task_id) = 1)
);
CREATE UNIQUE INDEX chain_stops_standing ON chain_stops (chain_id) WHERE resumed_at IS NULL;
CREATE INDEX chain_stops_conversation ON chain_stops (conversation_id, stopped_at DESC);
CREATE INDEX chain_stops_workspace ON chain_stops (workspace_id);
SELECT tenancy_protect('chain_stops', 'workspace_id');

CREATE FUNCTION chain_stopped(chain UUID)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT chain IS NOT NULL AND EXISTS (
        SELECT 1 FROM chain_stops stop
        WHERE stop.chain_id = chain AND stop.resumed_at IS NULL)
$$;

-- 4. Deliveries.
CREATE OR REPLACE FUNCTION delivery_still_relevant(recipient UUID, ev events)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $_$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT CASE
        -- Someone stopped the chain it is in: what would wake an account
        -- isn't sent. Word about the account itself (a request stopped, a
        -- pause) still is.
        WHEN ev.type IN ('reply.requested', 'reply.followup', 'message.mentioned',
                         'comment.mentioned', 'task.assigned', 'task.delegated', 'run.start')
             AND chain_stopped(ev.chain_id) THEN false
        WHEN ev.type IN ('reply.requested', 'reply.followup') THEN EXISTS (
            SELECT 1 FROM reply_requests r
            WHERE r.id = ev.thing_id AND r.agent_actor_id = recipient AND r.status = 'pending')
        WHEN ev.type = 'reply.cancelled' THEN EXISTS (
            SELECT 1 FROM reply_requests r
            WHERE r.id = ev.thing_id AND r.agent_actor_id = recipient AND r.status = 'cancelled')
        WHEN ev.type = 'schedule.due' AND ev.thing_kind::text = 'schedule' THEN EXISTS (
            SELECT 1 FROM agent_schedules s
            WHERE s.id = ev.thing_id AND s.account_id = recipient AND s.state <> 'cancelled')
        WHEN ev.type IN ('pull_request.checks_changed', 'workflow_run.completed') THEN EXISTS (
            SELECT 1
            FROM code_watches watch
            JOIN repositories repository ON repository.id = watch.repository_id
            -- Still connected through the code host: the installation is
            -- available and still includes the repository, as a watch's
            -- readiness says (`watches::WATCH_SELECT`).
            JOIN github_installations installation
              ON installation.project_id = repository.project_id
             AND installation.installation_id = repository.github_app_installation_id
             AND installation.enabled AND installation.state = 'available'
            JOIN github_installation_repositories selected
              ON selected.github_installation_id = installation.id
             AND selected.repository_id = repository.id
             AND selected.access_state = 'selected'
            WHERE watch.id = CASE
                      WHEN ev.payload ->> 'watchId' ~ '^[0-9a-fA-F-]{36}$'
                      THEN (ev.payload ->> 'watchId')::uuid END
              AND watch.account_id = recipient
              AND watch.space_id = ev.space_id
              AND repository.enabled AND repository.archived_at IS NULL
              AND space_seat_allows(recipient, watch.space_id, 'code.view')
              AND (ev.type <> 'pull_request.checks_changed'
                   OR pull_request_visible_to(ev.thing_id, recipient)))
        -- A reaction taken back, or on a message since removed, is no news.
        WHEN ev.type = 'message.reacted' THEN EXISTS (
            SELECT 1 FROM message_reactions reaction
            JOIN messages message ON message.id = reaction.message_id
            WHERE reaction.message_id = ev.thing_id
              AND reaction.actor_id = ev.actor_account_id
              AND message.author_actor_id = recipient
              AND message.removed_at IS NULL)
        ELSE true
    END
    );
END$_$;
