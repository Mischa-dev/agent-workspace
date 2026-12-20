-- AWD-340: Artifacts, a first-party optional module.
--
-- An artifact is a versioned interactive resource: a small static bundle
-- (HTML, CSS, browser JavaScript and a few assets) that a person or an
-- agent makes in a space, previews in an isolated viewer, revises, keeps
-- or lets expire, and later shares or publishes. Nothing here runs on the
-- server: a bundle is files, loaded by a browser when someone opens it.
--
-- 1. `artifacts`: one row per artifact, in a space. It is read by whoever
--    reads its space (a private one lives in someone's personal space).
--    `created_by_actor_id` made it; `owner_actor_id` is who it is for (an
--    agent that makes one for the person who asked names that person).
--    `retention` says how long it lasts: a `scratch` one expires at
--    `expires_at` and is then archived, `kept` and `pinned` ones never
--    expire. An archived one is restored until `purge_after`, after which
--    the cleanup job deletes it, unless something still needs it.
-- 2. `artifact_revisions`: every saved design, immutable, numbered from 1.
--    `manifest` is the checked manifest (entry file, bindings, polls and
--    response channels); `source_*` say which commit a preview shows.
-- 3. `artifact_blobs` and `artifact_revision_files`: a revision's files by
--    path. Bytes are kept once per artifact by their SHA-256, so a revision
--    that changes one file stores one file. A file is at most 4 MiB and a
--    revision's files 8 MiB together; a bundle is a small static thing, and
--    large media stays in the file store where quotas count it.
-- 4. `artifact_state`: what a bundle keeps for one viewer (their own
--    settings or progress), read and written only as that viewer.
-- 5. `artifact_responses`: append-only submissions, read only by those who
--    manage responses. `artifact_votes`: one vote per account per poll.
--    Neither belongs to a revision, so restoring an older design keeps
--    every response.
-- 6. `artifact_view_tickets`: a short-lived pass that lets the content site
--    serve one revision's files to one viewer's frame. The content site
--    holds no sign-in, so the pass is all it checks (as a share link's
--    token is); only its digest is kept.
-- 7. Four permissions: edit artifacts, use them (submit and vote), read
--    responses, and publish.

INSERT INTO thing_kinds (kind, module) VALUES ('artifact', 'artifacts');

CREATE TABLE artifacts (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200 AND title !~ '[[:cntrl:]]'),
    summary TEXT CHECK (char_length(summary) BETWEEN 1 AND 500),
    created_by_actor_id UUID NOT NULL REFERENCES actors(id),
    owner_actor_id UUID NOT NULL REFERENCES actors(id),
    updated_by_actor_id UUID REFERENCES actors(id),
    retention TEXT NOT NULL DEFAULT 'scratch' CHECK (retention IN ('scratch', 'kept', 'pinned')),
    expires_at TIMESTAMPTZ,
    -- The current design. Revisions are never renumbered.
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
    revision_count INTEGER NOT NULL DEFAULT 1 CHECK (revision_count >= 1),
    -- Counts every change to the row, for the thing registry.
    version BIGINT NOT NULL DEFAULT 1,
    archived_at TIMESTAMPTZ,
    archived_by_actor_id UUID REFERENCES actors(id),
    -- 'expired': the cleanup job archived a scratch artifact. 'archived':
    -- someone did.
    archived_reason TEXT CHECK (archived_reason IN ('expired', 'archived')),
    purge_after TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (space_id, id),
    -- Only a scratch artifact expires.
    CONSTRAINT artifacts_expiry CHECK ((retention = 'scratch') = (expires_at IS NOT NULL)),
    CONSTRAINT artifacts_archived
        CHECK ((archived_at IS NULL) = (archived_reason IS NULL)
               AND (archived_at IS NULL) = (purge_after IS NULL))
);
CREATE INDEX artifacts_in_space ON artifacts (space_id, updated_at DESC) WHERE archived_at IS NULL;
CREATE INDEX artifacts_archived_in_space ON artifacts (space_id, archived_at DESC)
    WHERE archived_at IS NOT NULL;
-- What the cleanup job reads: scratch ones past their time, and archived
-- ones past their recovery window.
CREATE INDEX artifacts_expiring ON artifacts (expires_at)
    WHERE archived_at IS NULL AND expires_at IS NOT NULL;
CREATE INDEX artifacts_purging ON artifacts (purge_after) WHERE archived_at IS NOT NULL;
SELECT tenancy_protect('artifacts', 'workspace_id');

CREATE TABLE artifact_revisions (
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    manifest JSONB NOT NULL CHECK (jsonb_typeof(manifest) = 'object'
                                  AND pg_column_size(manifest) <= 65536),
    -- Made from a template: which one, its version, and what filled it.
    template_key TEXT CHECK (template_key ~ '^[a-z][a-z0-9_-]{0,63}$'),
    template_version INTEGER,
    template_inputs JSONB CHECK (template_inputs IS NULL
                                 OR pg_column_size(template_inputs) <= 65536),
    note TEXT CHECK (char_length(note) BETWEEN 1 AND 500),
    -- The design this one brought back, when it was a restore.
    restored_from INTEGER,
    -- What a preview of code shows: the repository and the exact commit.
    source_repository_id UUID REFERENCES repositories(id) ON DELETE SET NULL,
    source_commit TEXT CHECK (source_commit ~ '^[0-9a-f]{7,64}$'),
    source_label TEXT CHECK (char_length(source_label) BETWEEN 1 AND 200
                             AND source_label !~ '[[:cntrl:]]'),
    file_count INTEGER NOT NULL CHECK (file_count BETWEEN 1 AND 200),
    byte_size BIGINT NOT NULL CHECK (byte_size >= 0),
    created_by_actor_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (artifact_id, revision),
    CONSTRAINT artifact_revisions_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE,
    CONSTRAINT artifact_revisions_template
        CHECK ((template_key IS NULL) = (template_version IS NULL))
);
SELECT tenancy_protect('artifact_revisions', 'workspace_id');

CREATE TABLE artifact_blobs (
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    byte_size INTEGER NOT NULL CHECK (byte_size BETWEEN 0 AND 4194304),
    bytes BYTEA NOT NULL CHECK (octet_length(bytes) = byte_size),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (artifact_id, sha256),
    CONSTRAINT artifact_blobs_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
SELECT tenancy_protect('artifact_blobs', 'workspace_id');

CREATE TABLE artifact_revision_files (
    artifact_id UUID NOT NULL,
    revision INTEGER NOT NULL,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path TEXT NOT NULL CHECK (
        char_length(path) BETWEEN 1 AND 200
        AND path ~ '^[A-Za-z0-9_][A-Za-z0-9._-]*(/[A-Za-z0-9_][A-Za-z0-9._-]*)*$'
    ),
    content_type TEXT NOT NULL CHECK (char_length(content_type) BETWEEN 3 AND 100),
    byte_size BIGINT NOT NULL CHECK (byte_size >= 0),
    -- The bytes, by content.
    sha256 TEXT NOT NULL,
    PRIMARY KEY (artifact_id, revision, path),
    FOREIGN KEY (artifact_id, revision)
        REFERENCES artifact_revisions(artifact_id, revision) ON DELETE CASCADE,
    FOREIGN KEY (artifact_id, sha256) REFERENCES artifact_blobs(artifact_id, sha256),
    CONSTRAINT artifact_revision_files_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX artifact_revision_files_by_blob ON artifact_revision_files (artifact_id, sha256);
SELECT tenancy_protect('artifact_revision_files', 'workspace_id');

CREATE TABLE artifact_state (
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    actor_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    key TEXT NOT NULL CHECK (key ~ '^[A-Za-z0-9_.:-]{1,100}$'),
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    value JSONB NOT NULL CHECK (pg_column_size(value) <= 32768),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (artifact_id, actor_id, key),
    CONSTRAINT artifact_state_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
SELECT tenancy_protect('artifact_state', 'workspace_id');

CREATE TABLE artifact_responses (
    id UUID PRIMARY KEY,
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    -- The design that was on screen when it was sent.
    revision INTEGER NOT NULL,
    channel TEXT NOT NULL CHECK (channel ~ '^[a-z][a-z0-9_-]{0,39}$'),
    actor_id UUID NOT NULL REFERENCES actors(id),
    payload JSONB NOT NULL CHECK (jsonb_typeof(payload) = 'object'
                                 AND pg_column_size(payload) <= 16384),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT artifact_responses_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX artifact_responses_by_artifact
    ON artifact_responses (artifact_id, channel, created_at, id);
SELECT tenancy_protect('artifact_responses', 'workspace_id');

CREATE TABLE artifact_votes (
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    poll TEXT NOT NULL CHECK (poll ~ '^[a-z][a-z0-9_-]{0,39}$'),
    actor_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    choice TEXT NOT NULL CHECK (choice ~ '^[A-Za-z0-9_.-]{1,60}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (artifact_id, poll, actor_id),
    CONSTRAINT artifact_votes_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX artifact_votes_tally ON artifact_votes (artifact_id, poll, choice);
SELECT tenancy_protect('artifact_votes', 'workspace_id');

CREATE TABLE artifact_view_tickets (
    -- SHA-256 of the pass; the pass itself is never kept.
    digest BYTEA PRIMARY KEY CHECK (octet_length(digest) = 32),
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    artifact_id UUID NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    actor_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT artifact_view_tickets_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX artifact_view_tickets_expiring ON artifact_view_tickets (expires_at);
CREATE INDEX artifact_view_tickets_by_artifact ON artifact_view_tickets (artifact_id);
SELECT tenancy_protect('artifact_view_tickets', 'workspace_id');

-- An artifact in the thing registry.
CREATE VIEW thing_source_artifacts AS
SELECT artifact.id, 'artifact'::text AS kind, artifact.workspace_id,
       artifact.space_id, NULL::uuid AS parent_id, NULL::uuid AS access_parent_id,
       left(artifact.title, 300) AS title, artifact.retention AS status,
       artifact.owner_actor_id AS owner_account_id,
       artifact.created_by_actor_id AS created_by_account_id,
       artifact.updated_by_actor_id AS updated_by_account_id, artifact.version,
       artifact.created_at, artifact.updated_at, artifact.archived_at,
       NULL::timestamptz AS deleted_at
FROM artifacts artifact;
CREATE TRIGGER things_sync AFTER INSERT OR DELETE OR UPDATE OF
    space_id, title, retention, owner_actor_id, version, updated_at, archived_at
    ON artifacts FOR EACH ROW EXECUTE FUNCTION things_sync('thing_source_artifacts', '{artifact}');

-- Permissions. Reading an artifact needs nothing beyond reading its space.
INSERT INTO permission_catalogue (key, module, thing_kind, level, scope, required, default_for)
VALUES
    ('artifacts.edit', 'artifacts', 'artifact', 'edit', 'space', false,
     ARRAY['owner', 'admin', 'member']::text[]),
    ('artifacts.use', 'artifacts', NULL, NULL, 'space', false,
     ARRAY['owner', 'admin', 'member']::text[]),
    ('artifacts.responses', 'artifacts', NULL, NULL, 'space', false,
     ARRAY['owner', 'admin']::text[]),
    ('artifacts.publish', 'artifacts', NULL, NULL, 'space', false,
     ARRAY['owner', 'admin']::text[])
ON CONFLICT (key) DO UPDATE
SET module = EXCLUDED.module, thing_kind = EXCLUDED.thing_kind, level = EXCLUDED.level,
    scope = EXCLUDED.scope, required = EXCLUDED.required, default_for = EXCLUDED.default_for;

-- A custom role that already edits pages can edit artifacts and use them;
-- one that manages projects reads responses and publishes.
UPDATE workspace_roles AS role
SET permissions = role.permissions || ARRAY(
        SELECT backfill.key
        FROM (VALUES
            ('artifacts.edit', 'pages.edit'),
            ('artifacts.use', 'pages.comment'),
            ('artifacts.responses', 'projects.manage'),
            ('artifacts.publish', 'projects.manage')
        ) AS backfill (key, parent)
        WHERE backfill.parent = ANY(role.permissions)
          AND NOT (backfill.key = ANY(role.permissions))
        ORDER BY backfill.key)
WHERE NOT role.built_in OR role.customized;

-- Starting roles nobody edited follow the catalogue again.
UPDATE workspace_roles SET version = version WHERE built_in AND NOT customized;
