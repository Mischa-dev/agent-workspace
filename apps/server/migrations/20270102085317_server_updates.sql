-- AWD-393: a new build of the app, from when the server's updater offers it
-- to when it runs or didn't (src/server_updates). All of it is the
-- server's, above every workspace.

-- One row is one exact build. Its commit and digest never change: another
-- build, even of the same commit, is another row, so a yes to this one says
-- nothing about that one.
CREATE TABLE server_updates (
    id UUID PRIMARY KEY,
    commit_id TEXT NOT NULL CHECK (commit_id ~ '^[0-9a-f]{40}$'),
    digest TEXT NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
    from_commit TEXT NOT NULL CHECK (from_commit ~ '^[0-9a-f]{40}$'),
    -- waiting: for someone's yes, or for the updater to start. working: the
    -- updater is on it. live: it runs. went_back: it didn't work, and the
    -- build before it runs. stopped: it was given up before anything
    -- changed. stuck: it isn't healthy, and a person has to look. replaced:
    -- a newer build was offered first.
    state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN (
        'waiting', 'working', 'live', 'went_back', 'stopped', 'stuck', 'replaced')),
    -- What the updater measured.
    checks TEXT NOT NULL CHECK (checks IN ('green', 'failed', 'unknown')),
    migrations INTEGER NOT NULL CHECK (migrations >= 0),
    free_bytes BIGINT NOT NULL CHECK (free_bytes >= 0),
    rehearsed BOOLEAN NOT NULL,
    -- Where the code of it can be read, when the updater knows.
    code_address TEXT CHECK (char_length(code_address) <= 500
        AND code_address ~ '^https://[^[:space:][:cntrl:]]+$'),
    -- Whose yes, when, and what the card said it was asking about.
    approved_by_account_id UUID REFERENCES actors(id),
    approved_at TIMESTAMPTZ,
    accepted TEXT[] NOT NULL DEFAULT '{}' CHECK (accepted <@ ARRAY[
        'changes_database', 'checks_not_green', 'little_room', 'always']::text[]),
    step TEXT CHECK (step IN ('backup', 'rehearse', 'switch', 'check', 'go_back')),
    -- The updater's own words on how it ended. Never anyone's content.
    detail TEXT CHECK (char_length(detail) BETWEEN 1 AND 1000),
    offered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at TIMESTAMPTZ,
    finished_at TIMESTAMPTZ,
    CHECK ((approved_by_account_id IS NULL) = (approved_at IS NULL)),
    CHECK (state <> 'working' OR started_at IS NOT NULL)
);

-- One build is open at a time.
CREATE UNIQUE INDEX server_updates_open ON server_updates ((true))
    WHERE state IN ('waiting', 'working');
CREATE INDEX server_updates_recent ON server_updates (offered_at DESC);

-- What is in it: each change since the build that was running, newest first,
-- by the title it was merged under.
CREATE TABLE server_update_changes (
    update_id UUID NOT NULL REFERENCES server_updates(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 199),
    commit_id TEXT NOT NULL CHECK (commit_id ~ '^[0-9a-f]{40}$'),
    title TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 300
        AND title !~ '[[:cntrl:]]'),
    PRIMARY KEY (update_id, position)
);

-- What a change means for the people using the app, in plain words and with
-- pictures, written by whoever merged it, often before any build has it.
CREATE TABLE server_change_notes (
    commit_id TEXT PRIMARY KEY CHECK (commit_id ~ '^[0-9a-f]{40}$'),
    words TEXT NOT NULL CHECK (char_length(words) BETWEEN 1 AND 500
        AND words !~ '[[:cntrl:]]'),
    -- Files in a workspace, read by each reader with their own access. No
    -- foreign key: one that is deleted is left out.
    pictures UUID[] NOT NULL DEFAULT '{}' CHECK (cardinality(pictures) <= 4),
    written_by_account_id UUID NOT NULL REFERENCES actors(id),
    written_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The updater itself: when it was last heard from, and whether its settings
-- let safe updates go without asking. One row, or none where there is none.
CREATE TABLE server_updater (
    only_row BOOLEAN PRIMARY KEY DEFAULT true CHECK (only_row),
    seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    safe_ones_go BOOLEAN NOT NULL
);
