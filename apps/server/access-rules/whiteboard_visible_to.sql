-- The access rule `whiteboard_visible_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION whiteboard_visible_to(target_whiteboard_id uuid, viewer_actor_id uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1
        FROM whiteboards board
        JOIN organization_memberships organization_membership
          ON organization_membership.organization_id = board.organization_id
         AND organization_membership.actor_id = viewer_actor_id
         AND organization_membership.enabled
        JOIN actors actor ON actor.id = viewer_actor_id AND actor.status = 'active'
        WHERE board.id = target_whiteboard_id
          AND (
              board.project_id IS NULL
              OR EXISTS (
                  SELECT 1
                  FROM project_memberships membership
                  JOIN projects project ON project.id = membership.project_id
                  WHERE membership.project_id = board.project_id
                    AND membership.actor_id = viewer_actor_id
                    AND membership.enabled
                    AND project.archived_at IS NULL
              )
          )
          AND doc_open_to(board.id, viewer_actor_id)
    )
    );
END$function$;
