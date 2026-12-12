-- AWD-283, AWD-285 and AWD-284: what became of a task's wake, and what a
-- project agent's setup was checked against.
--
-- 1. wake_receipts: one row for each account a task was assigned or handed
--    to, per event. It keeps the three things that are easy to mistake for
--    one another apart: the wake was delivered (the receiver answered),
--    the account claimed the task for that wake, and a result or a blocker
--    was left on the task. A retry or a replay changes this row; it never
--    adds one.
-- 2. A delivery's state is copied onto its receipt as it changes, wherever
--    the delivery is written.
-- 3. agent_setup_repositories: the repositories an agent's setup in a
--    space is meant to work in, and what the agent itself reported it can
--    do with each. A setup is not called ready on a connectivity check.

-- 1. Receipts.
CREATE TABLE wake_receipts (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    space_id UUID NOT NULL REFERENCES projects(id),
    task_id UUID NOT NULL REFERENCES work_items(id) ON DELETE CASCADE,
    -- The event that told the account (task.assigned or task.delegated).
    event_id UUID NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('assigned', 'delegated')),
    account_id UUID NOT NULL REFERENCES actors(id),
    asked_by_account_id UUID REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Whether the account had somewhere a wake is pushed to when it was
    -- told. Without one there is no delivery to wait for.
    delivery_expected BOOLEAN NOT NULL DEFAULT false,
    -- none: nothing sent. queued: waiting to be sent. skipped: not sent,
    -- the account may no longer hear it. retrying: sent and not accepted
    -- yet. failed: given up. accepted: the receiver answered that it took
    -- the call, which says nothing about work having started.
    delivery_state TEXT NOT NULL DEFAULT 'none' CHECK (
        delivery_state IN ('none', 'queued', 'skipped', 'retrying', 'failed', 'accepted')
    ),
    delivery_attempts INTEGER NOT NULL DEFAULT 0 CHECK (delivery_attempts >= 0),
    delivery_status INTEGER,
    delivery_at TIMESTAMPTZ,
    -- Set once, by the one claim that named this wake.
    claimed_at TIMESTAMPTZ,
    -- result: the account moved the task on for review or finished it.
    -- blocker: it marked the task blocked. handed_off: it let the task go
    -- with a note. released: it let the task go without one.
    outcome TEXT CHECK (outcome IN ('result', 'blocker', 'handed_off', 'released')),
    outcome_at TIMESTAMPTZ,
    UNIQUE (event_id, account_id),
    CHECK ((outcome IS NULL) = (outcome_at IS NULL))
);
CREATE INDEX wake_receipts_task ON wake_receipts (task_id, created_at DESC, id DESC);
CREATE INDEX wake_receipts_workspace ON wake_receipts (workspace_id);
SELECT tenancy_protect('wake_receipts', 'workspace_id');

-- 2. A receipt follows its deliveries. An account can have several
-- connections: the receipt keeps the furthest any of them got, so one
-- accepted delivery is not hidden by another connection's retry.
CREATE FUNCTION wake_receipt_follows_delivery()
RETURNS trigger
LANGUAGE plpgsql
AS $$
DECLARE
    states CONSTANT TEXT[] :=
        ARRAY['none', 'queued', 'skipped', 'retrying', 'failed', 'accepted'];
    told TEXT := CASE NEW.state
        WHEN 'delivered' THEN 'accepted'
        WHEN 'failed' THEN 'failed'
        WHEN 'skipped' THEN 'skipped'
        ELSE CASE WHEN NEW.attempts > 0 THEN 'retrying' ELSE 'queued' END
    END;
BEGIN
    UPDATE wake_receipts receipt
    SET delivery_state = told,
        delivery_attempts = NEW.attempts,
        delivery_status = NEW.last_status,
        delivery_at = now(),
        delivery_expected = true
    FROM agent_connections connection
    WHERE connection.id = NEW.connection_id
      AND receipt.event_id = NEW.event_id
      AND receipt.account_id = connection.account_id
      AND array_position(states, told) >= array_position(states, receipt.delivery_state);
    RETURN NULL;
END $$;

CREATE TRIGGER deliveries_stamp_wake_receipt
AFTER INSERT OR UPDATE OF state, attempts ON deliveries
FOR EACH ROW
WHEN (NEW.event_type IN ('task.assigned', 'task.delegated'))
EXECUTE FUNCTION wake_receipt_follows_delivery();

-- 3. What an agent's setup in a space was checked against.
CREATE TABLE agent_setup_repositories (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    space_id UUID NOT NULL REFERENCES projects(id),
    account_id UUID NOT NULL REFERENCES actors(id),
    -- The repository as its code host names it: owner/name.
    repository TEXT NOT NULL CHECK (
        char_length(repository) BETWEEN 3 AND 200
        AND repository ~ '^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$'
    ),
    -- What the agent itself reported from where it runs. not_tested until
    -- it says otherwise: nobody else's word counts.
    read_access TEXT NOT NULL DEFAULT 'not_tested'
        CHECK (read_access IN ('verified', 'refused', 'not_tested')),
    write_access TEXT NOT NULL DEFAULT 'not_tested'
        CHECK (write_access IN ('verified', 'refused', 'not_tested')),
    reported_at TIMESTAMPTZ,
    selected_by_account_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX agent_setup_repositories_one
    ON agent_setup_repositories (space_id, account_id, lower(repository));
CREATE INDEX agent_setup_repositories_workspace ON agent_setup_repositories (workspace_id);
SELECT tenancy_protect('agent_setup_repositories', 'workspace_id');

-- 4. Start calls are no longer started by assigned tasks unless a space
-- turns that on. The rows the server wrote for a start call saved without
-- its own subscriptions (every kind, no filters, DMs included, no echoes,
-- addressed, reasons reply, mention and assignment) lose the assignment reason, as the new default
-- has. A row someone wrote by hand with exactly those settings can't be
-- told apart from one the server wrote, and is changed the same way.
UPDATE event_subscriptions subscription
SET reasons = ARRAY['reply_required', 'mentioned']::TEXT[]
FROM agent_connections connection
WHERE connection.id = subscription.connection_id
  AND connection.push_shape = 'call'
  AND subscription.reasons = ARRAY['reply_required', 'mentioned', 'assigned']::TEXT[]
  AND subscription.kinds = ARRAY['*']::TEXT[]
  AND subscription.workspace_ids IS NULL
  AND subscription.space_ids IS NULL
  AND subscription.conversation_ids IS NULL
  AND subscription.min_reason = 'addressed'
  AND subscription.includes_dms
  AND NOT subscription.echoes;
