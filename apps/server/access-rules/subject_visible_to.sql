-- The access rule `subject_visible_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION subject_visible_to(target_kind text, target_id uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT CASE target_kind
        WHEN 'whiteboard' THEN whiteboard_visible_to(target_id, viewer)
        WHEN 'task' THEN EXISTS (
            SELECT 1 FROM work_items item
            WHERE item.id = target_id
              AND subject_space_member(viewer, item.project_id)
              AND subject_sees_tasks(viewer, item.project_id))
        WHEN 'page' THEN EXISTS (
            SELECT 1 FROM project_pages page
            WHERE page.id = target_id
              AND ((subject_space_member(viewer, page.project_id)
                    AND (page.memory_for_kind IS DISTINCT FROM 'conversation'
                         OR COALESCE(conversation_visible_to(page.memory_for_id, viewer), false)))
                   OR (page.memory_for_kind IS DISTINCT FROM 'conversation'
                       AND page_shared_for_comment(page.id, viewer)))
              AND doc_open_to(page.id, viewer))
        WHEN 'sheet' THEN EXISTS (
            SELECT 1 FROM sheets sheet
            WHERE sheet.id = target_id
              AND subject_space_member(viewer, sheet.project_id)
              AND doc_open_to(sheet.id, viewer))
        WHEN 'record' THEN EXISTS (
            SELECT 1 FROM collection_records record
            JOIN collections collection ON collection.id = record.collection_id
            WHERE record.id = target_id
              AND subject_space_member(viewer, record.project_id)
              AND (NOT collection.acts_like_task
                   OR subject_sees_tasks(viewer, record.project_id))
              AND doc_open_to(collection.id, viewer)
              AND doc_open_to(record.id, viewer))
        ELSE false
    END
    );
END$function$;
