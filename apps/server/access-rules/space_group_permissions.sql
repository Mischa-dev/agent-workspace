-- The access rule `space_group_permissions` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION space_group_permissions(account uuid, space uuid)
RETURNS text[]
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT COALESCE(array_agg(DISTINCT granted.key), ARRAY[]::TEXT[])
    FROM role_grants grant_row
    JOIN account_groups grp
      ON grp.id = grant_row.group_id AND grp.archived_at IS NULL
    JOIN account_group_members member
      ON member.group_id = grant_row.group_id AND member.account_id = account
    CROSS JOIN LATERAL unnest(workspace_role_permissions(grant_row.role_id)) AS granted(key)
    WHERE grant_row.space_id = space
    );
END$function$;
