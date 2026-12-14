-- The access rule `subject_space_member` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION subject_space_member(viewer uuid, space uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1
        FROM projects project
        JOIN project_memberships membership
          ON membership.project_id = project.id
         AND membership.actor_id = viewer
         AND membership.enabled
        JOIN organization_memberships organization_membership
          ON organization_membership.organization_id = project.organization_id
         AND organization_membership.actor_id = viewer
         AND organization_membership.enabled
        JOIN actors actor ON actor.id = viewer AND actor.status = 'active'
        WHERE project.id = space AND project.archived_at IS NULL
    )
    );
END$function$;
