-- The access rule `role_allows` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION role_allows(role text, role_id uuid, permission text)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT COALESCE((
        SELECT role = ANY(catalogue.default_for)
           AND (role_id IS NULL
                OR role = 'owner'
                OR catalogue.required
                OR COALESCE(permission = ANY(workspace_role_permissions(role_id)), false))
        FROM permission_catalogue catalogue
        WHERE catalogue.key = permission
    ), false)
    );
END$function$;
