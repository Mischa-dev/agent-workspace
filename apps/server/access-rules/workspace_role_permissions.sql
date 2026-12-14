-- The access rule `workspace_role_permissions` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION workspace_role_permissions(role uuid)
RETURNS text[]
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT effective_permissions FROM workspace_roles
    WHERE id = role AND NOT (built_in AND key = 'owner')
    );
END$function$;
