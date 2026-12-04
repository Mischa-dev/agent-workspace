-- The access rule `spaces_readable_by` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION spaces_readable_by(account uuid, workspace uuid)
RETURNS SETOF uuid
LANGUAGE sql STABLE
AS $function$
    SELECT space.id
    FROM projects space
    JOIN organization_memberships workspace_membership
      ON workspace_membership.organization_id = space.organization_id
     AND workspace_membership.actor_id = account AND workspace_membership.enabled
    JOIN actors actor ON actor.id = account AND actor.status = 'active'
    WHERE space.organization_id = workspace
      AND space.archived_at IS NULL
      AND (
          (space.kind = 'workspace' AND NOT role_is_guest(workspace_membership.role_id))
          OR (space.visibility = 'workspace' AND space.kind IN ('team', 'standard')
              AND role_allows(workspace_membership.role, workspace_membership.role_id, 'spaces.browse'))
          OR EXISTS (
              SELECT 1 FROM project_memberships membership
              WHERE membership.project_id = space.id AND membership.actor_id = account
                AND membership.enabled)
      )
$function$;
