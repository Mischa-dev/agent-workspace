-- AWD-340: a sheet can move to another space (doc_move with toSpaceId), as
-- a page already can. A sheet's tabs, cells and revisions name its space
-- beside its id; these three keys now follow the sheet when its space
-- changes, as its views, named ranges, charts and snapshots already do.
-- A cell also names its tab by space, so that key follows the tab.

ALTER TABLE sheet_tabs
    DROP CONSTRAINT sheet_tabs_project_id_sheet_id_fkey,
    ADD CONSTRAINT sheet_tabs_project_id_sheet_id_fkey
        FOREIGN KEY (project_id, sheet_id) REFERENCES sheets (project_id, id) ON UPDATE CASCADE;

ALTER TABLE sheet_cells
    DROP CONSTRAINT sheet_cells_project_id_sheet_id_fkey,
    ADD CONSTRAINT sheet_cells_project_id_sheet_id_fkey
        FOREIGN KEY (project_id, sheet_id) REFERENCES sheets (project_id, id) ON UPDATE CASCADE,
    DROP CONSTRAINT sheet_cells_project_id_tab_id_fkey,
    ADD CONSTRAINT sheet_cells_project_id_tab_id_fkey
        FOREIGN KEY (project_id, tab_id) REFERENCES sheet_tabs (project_id, id) ON UPDATE CASCADE;

ALTER TABLE sheet_revisions
    DROP CONSTRAINT sheet_revisions_project_id_sheet_id_fkey,
    ADD CONSTRAINT sheet_revisions_project_id_sheet_id_fkey
        FOREIGN KEY (project_id, sheet_id) REFERENCES sheets (project_id, id) ON UPDATE CASCADE;

-- Who made or changed a sheet, a cell or a revision was keyed to that
-- account's membership of the sheet's space, so a sheet could not sit in a
-- space one of its editors isn't in (a draft moved back into someone's own
-- space). Pages and whiteboards name the account itself; sheets now do too.
-- An editor is still checked against the space when they write.

ALTER TABLE sheets
    DROP CONSTRAINT sheets_project_id_created_by_actor_id_fkey,
    DROP CONSTRAINT sheets_project_id_updated_by_actor_id_fkey,
    DROP CONSTRAINT sheets_project_id_archived_by_actor_id_fkey,
    ADD CONSTRAINT sheets_created_by_actor_id_fkey
        FOREIGN KEY (created_by_actor_id) REFERENCES actors (id),
    ADD CONSTRAINT sheets_updated_by_actor_id_fkey
        FOREIGN KEY (updated_by_actor_id) REFERENCES actors (id),
    ADD CONSTRAINT sheets_archived_by_actor_id_fkey
        FOREIGN KEY (archived_by_actor_id) REFERENCES actors (id);

ALTER TABLE sheet_cells
    DROP CONSTRAINT sheet_cells_project_id_updated_by_actor_id_fkey,
    ADD CONSTRAINT sheet_cells_updated_by_actor_id_fkey
        FOREIGN KEY (updated_by_actor_id) REFERENCES actors (id);

ALTER TABLE sheet_revisions
    DROP CONSTRAINT sheet_revisions_project_id_actor_id_fkey,
    ADD CONSTRAINT sheet_revisions_actor_id_fkey
        FOREIGN KEY (actor_id) REFERENCES actors (id);
