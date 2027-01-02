-- AWD-365: work that names nobody is put to one agent at a time.
--
-- 1. pickups: something waiting for someone to take it. A message that tags
--    nobody, a task that is ready with nobody on it, finished work for
--    someone else to check, or a word to one account about a task. Who was
--    asked, and what they did with it, is in reply_requests under the
--    pickup's message, so an agent takes part with the tools it has. A task
--    gets a working note in its comments to be asked under. Rows carry ids,
--    never text.
-- 2. reply_requests: "it was your turn to look" is a reason to be asked,
--    and passing can say that nobody is needed at all.
-- 3. work_item_claims.lapse_noted_at: a claim that ran out is noticed once.
--    Those that ran out before this migration are left as they are.
-- 4. space_statuses.manager_rule_id: the standing job that has an agent look
--    over the project it leads.

CREATE TABLE pickups (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('message', 'task', 'check', 'notice')),
    -- Why a notice is sent; what the others are for is their kind.
    reason TEXT CHECK (reason IN ('blocked', 'lapsed', 'nobody', 'part_done', 'done', 'rounds')),
    task_id UUID REFERENCES work_items(id) ON DELETE CASCADE,
    -- What the accounts are asked about. A task's is written when the first
    -- one is asked.
    message_id UUID REFERENCES messages(id) ON DELETE CASCADE,
    conversation_id UUID REFERENCES conversations(id) ON DELETE CASCADE,
    -- Who wrote the message, made the task ready or finished it.
    opened_by_account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    -- The one account a notice is for.
    for_account_id UUID REFERENCES actors(id) ON DELETE CASCADE,
    -- Who it is never put to: whoever did the work a check is of, or let
    -- the task go.
    except_account_id UUID REFERENCES actors(id) ON DELETE CASCADE,
    -- open: waiting, or someone is looking. taken: someone has it. quiet:
    -- those who looked had nothing to add. nobody: nobody who could take it
    -- did. withdrawn: it stopped needing anyone.
    state TEXT NOT NULL DEFAULT 'open'
        CHECK (state IN ('open', 'taken', 'quiet', 'nobody', 'withdrawn')),
    taken_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    -- When to look at it next, and until when whoever was asked last has to
    -- come for it.
    due_at TIMESTAMPTZ,
    wait_until TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((kind = 'message') = (task_id IS NULL)),
    CHECK (kind <> 'message' OR message_id IS NOT NULL),
    CHECK ((kind = 'notice') = (reason IS NOT NULL)),
    CHECK ((kind = 'notice') = (for_account_id IS NOT NULL)),
    CHECK ((state = 'open') = (due_at IS NOT NULL))
);
CREATE UNIQUE INDEX pickups_message ON pickups (message_id) WHERE message_id IS NOT NULL;
-- One of each kind at a time for a task, and one notice of each reason to
-- an account.
CREATE UNIQUE INDEX pickups_task_open ON pickups (task_id, kind)
    WHERE state = 'open' AND kind IN ('task', 'check');
CREATE UNIQUE INDEX pickups_notice_open ON pickups (task_id, for_account_id, reason)
    WHERE state = 'open' AND kind = 'notice';
CREATE INDEX pickups_due ON pickups (due_at) WHERE state = 'open';
CREATE INDEX pickups_task ON pickups (task_id, created_at DESC) WHERE task_id IS NOT NULL;
CREATE INDEX pickups_conversation ON pickups (conversation_id, created_at DESC);
CREATE INDEX pickups_space ON pickups (space_id, state);
CREATE INDEX pickups_workspace ON pickups (workspace_id);
SELECT tenancy_protect('pickups', 'workspace_id');

ALTER TABLE reply_requests
    DROP CONSTRAINT reply_requests_asked_because_check,
    ADD CONSTRAINT reply_requests_asked_because_check CHECK (asked_because IN
        ('direct', 'named', 'group', 'follow_up', 'joins_in', 'note', 'offered')),
    ADD COLUMN nobody_needed BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE work_item_claims ADD COLUMN lapse_noted_at TIMESTAMPTZ;
UPDATE work_item_claims SET lapse_noted_at = now() WHERE expires_at <= now();
CREATE INDEX work_item_claims_lapsing ON work_item_claims (expires_at)
    WHERE lapse_noted_at IS NULL;

ALTER TABLE space_statuses
    ADD COLUMN manager_rule_id UUID REFERENCES automation_rules(id) ON DELETE SET NULL;
