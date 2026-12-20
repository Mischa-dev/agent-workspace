-- AWD-340: a sheet, a whiteboard and an artifact are shared by link, as a
-- page is.
--
-- 1. `thing_grants` takes an artifact (it took the Docs kinds already).
-- 2. A ticket to load an artifact's design can belong to nobody: a public
--    link opens the design for someone who isn't signed in. A ticket made
--    through a link names it, and stops working when the link does.

ALTER TABLE thing_grants DROP CONSTRAINT thing_grants_thing_kind_check;
ALTER TABLE thing_grants ADD CONSTRAINT thing_grants_thing_kind_check
    CHECK (thing_kind IN ('page', 'folder', 'sheet', 'whiteboard', 'collection', 'dashboard',
                          'artifact'));

ALTER TABLE artifact_view_tickets ALTER COLUMN actor_id DROP NOT NULL;
ALTER TABLE artifact_view_tickets
    ADD COLUMN shared_by UUID REFERENCES thing_grants (id) ON DELETE CASCADE;
CREATE INDEX artifact_view_tickets_shared_by ON artifact_view_tickets (shared_by)
    WHERE shared_by IS NOT NULL;
ALTER TABLE artifact_view_tickets ADD CONSTRAINT artifact_view_tickets_someone
    CHECK (num_nonnulls(actor_id, shared_by) >= 1);
