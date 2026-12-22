-- AWD-353 Work that is live. The app learns which commit of a repository is
-- running, finds the tasks whose commits it holds, and moves each one on:
-- done, or on hold for a reason someone can read.

-- When a finished task closes by itself: once its work is live, once its
-- pull request merges, or never.
ALTER TABLE project_github_automation_settings
    ADD COLUMN finish_on TEXT NOT NULL DEFAULT 'live'
        CHECK (finish_on IN ('live', 'merge', 'off'));

-- Where a repository's running version can be read: an address that answers
-- with the commit it was built from. Checked by a job when `next_check_at`
-- comes.
CREATE TABLE code_live_sources (
    repository_id UUID PRIMARY KEY REFERENCES repositories (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    address TEXT NOT NULL CHECK (char_length(address) BETWEEN 1 AND 500 AND address !~ '[[:cntrl:]]'),
    set_by_account_id UUID NOT NULL REFERENCES actors (id),
    checked_at TIMESTAMPTZ,
    next_check_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    failure TEXT CHECK (failure IN ('unreachable', 'refused', 'no_commit')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX code_live_sources_due ON code_live_sources (next_check_at);
CREATE INDEX code_live_sources_space ON code_live_sources (space_id);
CREATE INDEX code_live_sources_workspace ON code_live_sources (workspace_id);
SELECT tenancy_protect('code_live_sources', 'workspace_id');

-- One time a version went live. The commits it brought are read from the
-- code host after it is recorded, and only the tasks they name are kept.
CREATE TABLE code_releases (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    repository_id UUID REFERENCES repositories (id) ON DELETE CASCADE,
    commit_sha TEXT CHECK (commit_sha ~ '^[0-9a-f]{7,40}$'),
    -- What was live before it, which its commits are counted from.
    previous_sha TEXT CHECK (previous_sha ~ '^[0-9a-f]{7,40}$'),
    name TEXT CHECK (char_length(name) BETWEEN 1 AND 80 AND name !~ '[[:cntrl:]]'),
    source TEXT NOT NULL CHECK (source IN ('address', 'report')),
    -- Who said so: the account that reported it, or that set the address.
    account_id UUID NOT NULL REFERENCES actors (id),
    live_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    commits TEXT NOT NULL DEFAULT 'reading'
        CHECK (commits IN ('reading', 'read', 'unread')),
    commit_count INTEGER CHECK (commit_count >= 0),
    -- Why its commits weren't read.
    unread_because TEXT CHECK (unread_because IN
        ('not_connected', 'no_answer', 'older')),
    -- When an older version took its place: what it brought is no longer
    -- live, until a later version brings it again.
    undone_at TIMESTAMPTZ,
    CHECK (repository_id IS NOT NULL OR commit_sha IS NULL),
    CHECK ((commits = 'unread') = (unread_because IS NOT NULL))
);
CREATE INDEX code_releases_repository ON code_releases (repository_id, live_at DESC);
CREATE INDEX code_releases_space ON code_releases (space_id, live_at DESC);
CREATE INDEX code_releases_workspace ON code_releases (workspace_id);
SELECT tenancy_protect('code_releases', 'workspace_id');

-- A task whose work a release holds, and what became of it. Looked at again
-- while something holds it.
CREATE TABLE code_release_tasks (
    release_id UUID NOT NULL REFERENCES code_releases (id) ON DELETE CASCADE,
    task_id UUID NOT NULL REFERENCES work_items (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    -- When the newest of its commits landed; none when a report named it.
    landed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    outcome TEXT NOT NULL DEFAULT 'waiting'
        CHECK (outcome IN ('waiting', 'closed', 'left')),
    held_by TEXT CHECK (held_by IN
        ('person', 'pull_request', 'blocked', 'subtasks', 'criteria', 'workflow', 'access')),
    -- When the app itself last moved it on for this release, so that move
    -- isn't taken for someone picking the task up again.
    moved_at TIMESTAMPTZ,
    look_again_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    PRIMARY KEY (release_id, task_id),
    CHECK ((outcome = 'waiting') = (look_again_at IS NOT NULL)),
    CHECK ((outcome = 'waiting') = (settled_at IS NULL))
);
CREATE INDEX code_release_tasks_due ON code_release_tasks (look_again_at)
    WHERE outcome = 'waiting';
CREATE INDEX code_release_tasks_task ON code_release_tasks (task_id);
CREATE INDEX code_release_tasks_space ON code_release_tasks (space_id);
CREATE INDEX code_release_tasks_workspace ON code_release_tasks (workspace_id);
SELECT tenancy_protect('code_release_tasks', 'workspace_id');
