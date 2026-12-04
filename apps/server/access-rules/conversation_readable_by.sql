-- The access rule `conversation_readable_by` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION conversation_readable_by(conversation_id uuid, actor_id uuid)
RETURNS boolean
LANGUAGE sql STABLE
AS $function$ SELECT conversation_visible_to(conversation_id, actor_id) $function$;
