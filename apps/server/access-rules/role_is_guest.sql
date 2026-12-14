-- The access rule `role_is_guest` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION role_is_guest(role uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT COALESCE((SELECT tier = 'guest' FROM workspace_roles WHERE id = role), false)
    );
END$function$;
