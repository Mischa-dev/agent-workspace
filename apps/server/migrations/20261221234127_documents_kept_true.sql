-- AWD-353 Documents that say when they are out of date.

-- What is known about a document beside its text: whether it is a report
-- (written once, about a moment), when someone last found it still right,
-- and whether someone said it no longer is. A document with no row is an
-- ordinary one nobody has judged.
CREATE TABLE doc_upkeep (
    thing_id UUID PRIMARY KEY,
    thing_kind TEXT NOT NULL
        CHECK (thing_kind IN ('page', 'sheet', 'whiteboard', 'collection', 'dashboard')),
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    -- Who called it a report; the app puts it away as them.
    report_by_account_id UUID REFERENCES actors (id),
    checked_at TIMESTAMPTZ,
    checked_by_account_id UUID REFERENCES actors (id),
    outdated_at TIMESTAMPTZ,
    outdated_by_account_id UUID REFERENCES actors (id),
    -- The document to read instead.
    replaced_by_id UUID,
    -- When the app archived it. It does so once: brought back, it stays.
    put_away_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (thing_id) REFERENCES things (id) ON DELETE CASCADE,
    FOREIGN KEY (replaced_by_id) REFERENCES things (id) ON DELETE SET NULL,
    CHECK (replaced_by_id <> thing_id),
    CHECK ((checked_at IS NULL) = (checked_by_account_id IS NULL)),
    CHECK ((outdated_at IS NULL) = (outdated_by_account_id IS NULL))
);
CREATE INDEX doc_upkeep_space ON doc_upkeep (space_id);
CREATE INDEX doc_upkeep_workspace ON doc_upkeep (workspace_id);
CREATE INDEX doc_upkeep_reports ON doc_upkeep (space_id)
    WHERE report_by_account_id IS NOT NULL AND put_away_at IS NULL;
SELECT tenancy_protect('doc_upkeep', 'workspace_id');

-- How long an untouched report stays before it is archived, in a space that
-- chose. A space with no row keeps them 30 days; NULL keeps them for good.
CREATE TABLE doc_settings (
    space_id UUID PRIMARY KEY REFERENCES projects (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    reports_kept_days INTEGER CHECK (reports_kept_days BETWEEN 7 AND 365),
    updated_by_account_id UUID NOT NULL REFERENCES actors (id),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX doc_settings_workspace ON doc_settings (workspace_id);
SELECT tenancy_protect('doc_settings', 'workspace_id');

-- Why a document may be out of date, or NULL. An edit after a mark answers
-- the mark, except that a replaced document stays replaced until someone
-- says it is still right.
CREATE FUNCTION doc_out_of_date(target UUID, changed_at TIMESTAMPTZ) RETURNS TEXT
LANGUAGE plpgsql STABLE AS $$
DECLARE
    known doc_upkeep%ROWTYPE;
    touched TIMESTAMPTZ;
BEGIN
    SELECT * INTO known FROM doc_upkeep upkeep WHERE upkeep.thing_id = target;
    IF known.replaced_by_id IS NOT NULL THEN
        RETURN 'replaced';
    END IF;
    IF known.outdated_at > changed_at THEN
        RETURN 'marked';
    END IF;
    touched := GREATEST(changed_at, known.checked_at);
    -- A report about work that has since finished.
    IF known.report_by_account_id IS NOT NULL AND EXISTS (
        SELECT 1
        FROM links link
        JOIN task_rows task ON task.id = link.to_thing_id
        JOIN work_item_statuses status
          ON status.project_id = task.project_id AND status.id = task.status_id
        WHERE link.from_thing_id = target
        HAVING bool_and(status.semantic_category IN ('completed', 'canceled'))
           AND max(task.updated_at) > touched
    ) THEN
        RETURN 'work_finished';
    END IF;
    IF touched < now() - interval '120 days' THEN
        RETURN 'unchecked';
    END IF;
    RETURN NULL;
END $$;
