-- Opportunities: a light thing between an event and a task. Someone (most
-- often an agent) notices something that might be worth doing, checks it
-- cheaply, then drops it, keeps it to revisit, or looks into it, and in the
-- end suggests it or does it, and says how it went. Each can wait for
-- something (a time, an event, a thing) and expires. A person can teach an
-- account by writing one down for it ("I wish you'd suggested this"): its
-- origin is then 'taught'. One can be promoted into a task.
--
-- Who sees one: everyone who sees the space's tasks, or, when it is
-- private, only who recorded it, whose agenda it is on (holder) and who it
-- is for. Text stays here: events name ids and stages only.

CREATE TABLE opportunities (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK (
        char_length(title) BETWEEN 1 AND 240
        AND title = btrim(title)
        AND title !~ '[[:cntrl:]]'
    ),
    detail TEXT NOT NULL DEFAULT '' CHECK (char_length(detail) <= 8000),
    -- Why it might matter.
    why TEXT NOT NULL DEFAULT '' CHECK (char_length(why) <= 2000),
    -- An open category the recorder chooses ("fix", "follow_up", "idea").
    kind TEXT NOT NULL DEFAULT '' CHECK (
        char_length(kind) <= 40 AND kind !~ '[[:cntrl:]]'
    ),
    origin TEXT NOT NULL CHECK (origin IN ('noticed', 'taught')),
    stage TEXT NOT NULL DEFAULT 'noticed' CHECK (stage IN (
        'noticed', 'checked', 'dismissed', 'revisit', 'investigating',
        'suggested', 'done', 'promoted', 'expired'
    )),
    -- How sure the recorder is it is worth doing, 0 to 1.
    confidence REAL CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1)),
    -- Whose agenda it is on, and who it is for.
    holder_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    for_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    private BOOLEAN NOT NULL DEFAULT false,
    -- What it is about: a thing by kind and id (a message, a task, a page,
    -- an event), read live with the reader's access.
    about_kind TEXT CHECK (about_kind IS NULL OR (
        char_length(about_kind) BETWEEN 1 AND 40 AND about_kind ~ '^[a-z_]+$'
    )),
    about_id UUID,
    CHECK ((about_kind IS NULL) = (about_id IS NULL)),
    -- The wait: until a time (the server says when it comes), and what
    -- else it waits for, for the holder to watch.
    wait_until TIMESTAMPTZ,
    wait_event TEXT CHECK (wait_event IS NULL OR (
        char_length(wait_event) BETWEEN 1 AND 80 AND wait_event ~ '^[a-z_.]+$'
    )),
    wait_thing_id UUID,
    wait_note TEXT NOT NULL DEFAULT '' CHECK (char_length(wait_note) <= 500),
    expires_at TIMESTAMPTZ,
    -- How it went.
    outcome TEXT CHECK (outcome IS NULL OR outcome IN ('worked', 'partly', 'did_not_work', 'unknown')),
    outcome_note TEXT NOT NULL DEFAULT '' CHECK (char_length(outcome_note) <= 2000),
    -- The task it became.
    task_id UUID,
    -- Anything else the recorder keeps with it.
    data JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (
        jsonb_typeof(data) = 'object' AND octet_length(data::text) <= 8192
    ),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by_actor_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_at TIMESTAMPTZ
);

CREATE INDEX opportunities_by_space ON opportunities (space_id, updated_at DESC, id);
CREATE INDEX opportunities_by_holder ON opportunities (holder_account_id, stage)
    WHERE holder_account_id IS NOT NULL;
CREATE INDEX opportunities_by_workspace ON opportunities (workspace_id);
-- The sweep's due rows: open ones with a time to wake or to expire.
CREATE INDEX opportunities_wait_due ON opportunities (wait_until)
    WHERE wait_until IS NOT NULL AND closed_at IS NULL;
CREATE INDEX opportunities_expiry_due ON opportunities (expires_at)
    WHERE expires_at IS NOT NULL AND closed_at IS NULL;
SELECT tenancy_protect('opportunities', 'workspace_id');

-- Feedback in four parts, each optional, at least one given: was it
-- interesting, was the timing right, was it done well, and what may the
-- holder do with ones like it next time. Kept as history: newest counts.
CREATE TABLE opportunity_feedback (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    opportunity_id UUID NOT NULL REFERENCES opportunities(id) ON DELETE CASCADE,
    actor_id UUID NOT NULL REFERENCES actors(id),
    interest TEXT CHECK (interest IS NULL OR interest IN ('yes', 'maybe', 'no')),
    timing TEXT CHECK (timing IS NULL OR timing IN ('right', 'too_early', 'too_late')),
    execution TEXT CHECK (execution IS NULL OR execution IN ('good', 'okay', 'poor')),
    permission TEXT CHECK (permission IS NULL OR permission IN ('just_do', 'tell_me', 'ask_first', 'never')),
    note TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 2000),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (
        interest IS NOT NULL OR timing IS NOT NULL OR execution IS NOT NULL
        OR permission IS NOT NULL OR note <> ''
    )
);

CREATE INDEX opportunity_feedback_by_opportunity
    ON opportunity_feedback (opportunity_id, created_at DESC, id);
CREATE INDEX opportunity_feedback_by_workspace ON opportunity_feedback (workspace_id);
SELECT tenancy_protect('opportunity_feedback', 'workspace_id');

-- Who may see an opportunity, besides being able to see the space's tasks.
CREATE FUNCTION opportunity_open_to(opportunity opportunities, viewer UUID)
RETURNS BOOLEAN LANGUAGE sql STABLE AS $$
    SELECT NOT opportunity.private
        OR viewer = opportunity.created_by_actor_id
        OR viewer = opportunity.holder_account_id
        OR viewer = opportunity.for_account_id
$$;

-- Off until someone turns it on. A module without a switch counts as on, so
-- every workspace there is gets one that says off; a new workspace's shape
-- leaves it off too (modules/packages).
INSERT INTO module_installs (id, workspace_id, module_key, state)
SELECT gen_random_uuid(), workspace.id, 'opportunities', 'off'
FROM organizations workspace
ON CONFLICT DO NOTHING;
