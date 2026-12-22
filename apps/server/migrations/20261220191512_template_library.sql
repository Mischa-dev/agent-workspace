-- AWD-340 part three: one template library for pages, sheets, whiteboards
-- and artifacts. A page and a whiteboard could already be a template
-- (20261115012800); a sheet and an artifact can be one too. A template is
-- an ordinary one of its kind with this flag: it opens and is edited like
-- any other, new ones start from a copy of it, and it is in no list of
-- working sheets or artifacts (`template_list` has it).

ALTER TABLE sheets ADD COLUMN is_template BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE artifacts ADD COLUMN is_template BOOLEAN NOT NULL DEFAULT false;
-- A template is meant to stay: it never expires as scratch does.
ALTER TABLE artifacts
    ADD CONSTRAINT artifacts_template_kept CHECK (NOT is_template OR retention <> 'scratch');

-- A library lists the templates of a space.
CREATE INDEX sheets_templates ON sheets (project_id) WHERE is_template AND archived_at IS NULL;
CREATE INDEX artifacts_templates ON artifacts (space_id) WHERE is_template AND archived_at IS NULL;
