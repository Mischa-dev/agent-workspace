-- The access rule `space_readable_by` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION space_readable_by(target uuid, account uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (SELECT 1 FROM space_membership(target, account))
        OR EXISTS (
            SELECT 1
            FROM projects space
            JOIN organization_memberships workspace_membership
              ON workspace_membership.organization_id = space.organization_id
             AND workspace_membership.actor_id = account AND workspace_membership.enabled
            JOIN actors actor ON actor.id = account AND actor.status = 'active'
            WHERE space.id = target AND space.archived_at IS NULL
              AND space.visibility = 'workspace'
              AND space.kind IN ('team', 'standard')
              AND role_allows(workspace_membership.role, workspace_membership.role_id, 'spaces.browse'))
    );
END$function$;
