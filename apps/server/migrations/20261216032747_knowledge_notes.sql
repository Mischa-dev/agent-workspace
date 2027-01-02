-- Knowledge (the reshape plan's piece 4): notes an account keeps about
-- itself, as private as a DM. A person's notes are their personal memory
-- (what they like, how they work, what is going on in their life); an
-- agent's notes are its own working memory. Project memory pages stay as
-- they are: these are the other two scopes beside them.
--
-- Who may read an account's notes in a workspace (`knowledge_open_to`):
-- the account itself, the person who owns it when it is an agent or app,
-- and the accounts it let in (`knowledge_readers`). Never a role: no owner,
-- admin or server path reads another account's notes. Everyone involved
-- must be able to sign in and be in the workspace now.
--
-- - `knowledge_notes`: one note, a topic and what is known, edited in
--   place. Forgetting one deletes the row: nothing of it is kept.
-- - `knowledge_readers`: who an account let read (or also write) its
--   notes in a workspace.
--
-- Each table's row rules add a restrictive policy (`knowledge_holder`) to
-- the workspace rule, so a query run for an account never sees a note that
-- isn't open to it, whatever the query says.

CREATE TABLE knowledge_notes (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    -- Whose notes these are: the person or agent they are about.
    owner_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    topic TEXT NOT NULL CHECK (
        char_length(topic) BETWEEN 1 AND 200 AND topic !~ '[[:cntrl:]]'),
    body TEXT NOT NULL CHECK (char_length(body) BETWEEN 1 AND 20000),
    -- Where it was learned (a link, or a few words), if anyone said.
    source TEXT CHECK (
        source IS NULL OR (char_length(source) BETWEEN 1 AND 500 AND source !~ '[[:cntrl:]]')),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    updated_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX knowledge_notes_by_owner
    ON knowledge_notes (workspace_id, owner_id, updated_at DESC);

CREATE TABLE knowledge_readers (
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    owner_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    reader_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    -- Also add, correct and forget notes, not only read them.
    can_write BOOLEAN NOT NULL DEFAULT false,
    granted_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, owner_id, reader_id),
    CHECK (owner_id <> reader_id)
);

CREATE INDEX knowledge_readers_by_reader ON knowledge_readers (reader_id, workspace_id);

-- Whether `viewer` may read the notes `owner` keeps in `workspace`.
CREATE FUNCTION knowledge_open_to(owner uuid, workspace uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT viewer IS NOT NULL
       AND EXISTS (
           SELECT 1 FROM actors account
           JOIN organization_memberships membership
             ON membership.actor_id = account.id
            AND membership.organization_id = workspace AND membership.enabled
           WHERE account.id = viewer AND account.status = 'active')
       AND EXISTS (
           SELECT 1 FROM actors account
           JOIN organization_memberships membership
             ON membership.actor_id = account.id
            AND membership.organization_id = workspace AND membership.enabled
           WHERE account.id = owner AND account.status = 'active'
             AND (account.id = viewer
                  OR account.owner_account_id = viewer
                  OR EXISTS (
                      SELECT 1 FROM knowledge_readers reader
                      WHERE reader.workspace_id = workspace
                        AND reader.owner_id = owner
                        AND reader.reader_id = viewer)))
    );
END$function$;

SELECT tenancy_protect('knowledge_notes', 'workspace_id');
SELECT tenancy_protect('knowledge_readers', 'workspace_id');

-- On nobody's behalf (a job, server-wide work) the workspace rule alone
-- decides, as for a DM's rows. On an account's behalf a note shows only
-- where it is open to that account.
CREATE POLICY knowledge_holder ON knowledge_notes AS RESTRICTIVE
    USING ((SELECT tenancy_viewer()) IS NULL
           OR knowledge_open_to(owner_id, workspace_id, (SELECT tenancy_viewer())))
    WITH CHECK ((SELECT tenancy_viewer()) IS NULL
                OR knowledge_open_to(owner_id, workspace_id, (SELECT tenancy_viewer())));

-- A reader row shows to the reader, the account whose notes it opens, and
-- that account's owner: never by way of `knowledge_open_to`, which reads
-- this table.
CREATE POLICY knowledge_holder ON knowledge_readers AS RESTRICTIVE
    USING ((SELECT tenancy_viewer()) IS NULL
           OR reader_id = (SELECT tenancy_viewer())
           OR owner_id = (SELECT tenancy_viewer())
           OR EXISTS (
               SELECT 1 FROM actors account
               WHERE account.id = owner_id
                 AND account.owner_account_id = (SELECT tenancy_viewer())))
    WITH CHECK ((SELECT tenancy_viewer()) IS NULL
                OR owner_id = (SELECT tenancy_viewer())
                OR EXISTS (
                    SELECT 1 FROM actors account
                    WHERE account.id = owner_id
                      AND account.owner_account_id = (SELECT tenancy_viewer())));

-- Off to begin with: a module with no row of its own counts as on, so every
-- workspace there is gets a row that says off, and someone who manages it
-- turns Private notes on.
INSERT INTO module_installs (id, workspace_id, module_key, state)
SELECT gen_random_uuid(), organization.id, 'knowledge', 'off'
FROM organizations organization
WHERE organization.id <> direct_scope_id()
ON CONFLICT (workspace_id, module_key) WHERE space_id IS NULL DO NOTHING;
