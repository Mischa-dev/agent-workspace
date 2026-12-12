-- AWD-281 and AWD-282: an account can ask to be woken when the checks of a
-- linked pull request change, and when a workflow it names finishes.
--
-- 1. code_watches: who asked, in which space, for which repository, and
--    for what. A watch is its account's own: only that account is woken,
--    and only while it still sees code there (part 4).
-- 2. code_workflow_runs: each finished attempt of a watched workflow, kept
--    once however often the code host says so, so a repeat wakes nobody.
-- 3. The code host's intake takes its `workflow_run` event, and a job that
--    reads the attempt again before anybody is told.
-- 4. delivery_still_relevant: a watch's wake is delivered only while the
--    watch stands, its repository is connected and its account may still
--    see the code and the pull request.

-- 1. Watches.
CREATE TABLE code_watches (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    space_id UUID NOT NULL REFERENCES projects(id),
    account_id UUID NOT NULL REFERENCES actors(id),
    repository_id UUID NOT NULL REFERENCES repositories(id),
    -- pull_request_checks: the checks of an open pull request linked to a
    -- task or run here changed. workflow_run: one run of a workflow ended.
    kind TEXT NOT NULL CHECK (kind IN ('pull_request_checks', 'workflow_run')),
    -- The workflow's file in the repository, for a workflow_run watch.
    workflow_path TEXT CHECK (
        workflow_path IS NULL
        OR (char_length(workflow_path) BETWEEN 1 AND 255
            AND workflow_path !~ '[[:cntrl:]]')
    ),
    -- The task the watch is for. A pull_request_checks watch with one hears
    -- only pull requests linked to it; a workflow_run watch names the task
    -- that waits for the result.
    task_id UUID REFERENCES work_items(id) ON DELETE CASCADE,
    created_by_account_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((kind = 'workflow_run') = (workflow_path IS NOT NULL))
);
-- One watch for the same thing, however often it is asked for.
CREATE UNIQUE INDEX code_watches_one ON code_watches (
    account_id, repository_id, kind,
    COALESCE(workflow_path, ''),
    COALESCE(task_id, '00000000-0000-0000-0000-000000000000'::uuid)
);
CREATE INDEX code_watches_repository ON code_watches (repository_id, kind);
CREATE INDEX code_watches_space ON code_watches (space_id, account_id);
CREATE INDEX code_watches_workspace ON code_watches (workspace_id);
CREATE INDEX code_watches_task ON code_watches (task_id) WHERE task_id IS NOT NULL;
SELECT tenancy_protect('code_watches', 'workspace_id');

-- 2. Finished attempts of watched workflows.
CREATE TABLE code_workflow_runs (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    space_id UUID NOT NULL REFERENCES projects(id),
    repository_id UUID NOT NULL REFERENCES repositories(id),
    -- The code host's own number for the run, and which try of it this is.
    external_run_id BIGINT NOT NULL CHECK (external_run_id > 0),
    run_attempt INTEGER NOT NULL CHECK (run_attempt BETWEEN 1 AND 100000),
    workflow_path TEXT NOT NULL CHECK (
        char_length(workflow_path) BETWEEN 1 AND 255
        AND workflow_path !~ '[[:cntrl:]]'
    ),
    head_sha TEXT NOT NULL CHECK (head_sha ~ '^[0-9a-f]{40}$'),
    conclusion TEXT NOT NULL CHECK (conclusion IN (
        'success', 'failure', 'cancelled', 'timed_out', 'action_required',
        'neutral', 'skipped', 'stale', 'startup_failure'
    )),
    url TEXT NOT NULL CHECK (char_length(url) BETWEEN 1 AND 2048 AND url ~ '^https://'),
    -- A later attempt of the same run was already known when this one
    -- arrived: kept, and nobody was woken for it.
    superseded BOOLEAN NOT NULL DEFAULT false,
    finished_at TIMESTAMPTZ NOT NULL,
    verified_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (repository_id, external_run_id, run_attempt)
);
CREATE INDEX code_workflow_runs_space ON code_workflow_runs (space_id, finished_at DESC);
CREATE INDEX code_workflow_runs_workspace ON code_workflow_runs (workspace_id);
SELECT tenancy_protect('code_workflow_runs', 'workspace_id');

-- 3. The intake's lists.
ALTER TABLE github_webhook_deliveries
    DROP CONSTRAINT github_webhook_deliveries_event_check,
    ADD CONSTRAINT github_webhook_deliveries_event_check CHECK (event IN (
        'installation', 'installation_repositories', 'push', 'pull_request',
        'pull_request_review', 'check_suite', 'check_run', 'workflow_run'
    ));
ALTER TABLE github_jobs
    DROP CONSTRAINT github_jobs_kind_check,
    ADD CONSTRAINT github_jobs_kind_check CHECK (kind IN (
        'installation_sync', 'repository_access_sync', 'push_reconcile',
        'pull_request_sync', 'check_review_sync', 'workspace_publish',
        'pull_request_create', 'cleanup_reconcile', 'workflow_run_sync'
    ));
-- An installation may subscribe to `workflow_run` beside the events it
-- already may (it needs "Actions: read", which was already allowed).
ALTER TABLE github_installations
    DROP CONSTRAINT github_installations_subscribed_events_check,
    ADD CONSTRAINT github_installations_subscribed_events_check CHECK (
        cardinality(subscribed_events) BETWEEN 5 AND 7
        AND subscribed_events <@ ARRAY[
            'push', 'pull_request', 'pull_request_review', 'check_suite',
            'check_run', 'repository', 'workflow_run'
        ]::text[]
    );

-- 4. What an account's seat in a space allows, counting the roles given to
-- its groups there: the SQL twin of what `access::holding` loads, for a
-- check that has to be made in a query. A run's own worker seat takes
-- nothing from groups (the kernel's rule), and that is said here once, not
-- in each check that needs it.
CREATE FUNCTION space_seat_allows(account UUID, space UUID, permission TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1
        FROM project_memberships seat
        WHERE seat.project_id = space
          AND seat.actor_id = account
          AND seat.enabled
          AND (role_allows(seat.role, seat.role_id, permission)
               OR (seat.role <> 'worker'
                   AND permission = ANY (space_group_permissions(account, space))))
    )
    );
END$$;

-- A watch's wake is for its account alone (the event names it), and is
-- delivered only while what let the account set the watch is still true:
-- the watch is there, its repository is connected and still included in
-- the code host's installation, and the account's seat
-- in the space still lets it see code. A pull request from a private
-- thread stays as private as the thread. PL/pgSQL, as the other delivery
-- checks are, so its plan is kept (20261212015629).
CREATE OR REPLACE FUNCTION delivery_still_relevant(recipient UUID, ev events)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT CASE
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
        ELSE true
    END
    );
END$$;
