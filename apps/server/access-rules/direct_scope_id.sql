-- The access rule `direct_scope_id` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION direct_scope_id()
RETURNS uuid
LANGUAGE sql IMMUTABLE
AS $function$
    SELECT '00000000-0000-7000-8000-00000000d1ec'::UUID
$function$;
