-- The access rule `page_visible_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION page_visible_to(page_id uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT subject_visible_to('page', page_id, viewer)
       AND COALESCE((
           SELECT page.memory_for_kind IS DISTINCT FROM 'conversation'
               OR COALESCE(conversation_visible_to(page.memory_for_id, viewer), false)
           FROM project_pages page
           WHERE page.id = page_id
       ), false)
    );
END$function$;
