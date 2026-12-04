-- The access rule `space_membership` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION space_membership(target uuid, account uuid)
RETURNS TABLE(role text, role_id uuid, implicit boolean)
LANGUAGE sql STABLE
AS $function$
    SELECT membership.role, membership.role_id, false
    FROM projects space
    JOIN project_memberships membership
      ON membership.project_id = space.id AND membership.actor_id = account
     AND membership.enabled
    JOIN organization_memberships workspace_membership
      ON workspace_membership.organization_id = space.organization_id
     AND workspace_membership.actor_id = account AND workspace_membership.enabled
    JOIN actors actor ON actor.id = account AND actor.status = 'active'
    WHERE space.id = target AND space.archived_at IS NULL
    UNION ALL
    SELECT CASE workspace_membership.role
               WHEN 'owner' THEN 'owner' WHEN 'admin' THEN 'admin' ELSE 'member' END,
           workspace_membership.role_id, true
    FROM projects space
    JOIN organization_memberships workspace_membership
      ON workspace_membership.organization_id = space.organization_id
     AND workspace_membership.actor_id = account AND workspace_membership.enabled
    JOIN actors actor ON actor.id = account AND actor.status = 'active'
    WHERE space.id = target AND space.kind = 'workspace' AND space.archived_at IS NULL
      AND NOT role_is_guest(workspace_membership.role_id)
      AND NOT EXISTS (
          SELECT 1 FROM project_memberships explicit
          WHERE explicit.project_id = space.id AND explicit.actor_id = account
            AND explicit.enabled)
$function$;
