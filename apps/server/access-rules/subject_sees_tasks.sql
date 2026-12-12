-- The access rule `subject_sees_tasks` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION subject_sees_tasks(viewer uuid, space uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1 FROM project_memberships membership
        WHERE membership.project_id = space
          AND membership.actor_id = viewer
          AND membership.enabled
          AND role_allows(membership.role, membership.role_id, 'tasks.view')
    )
    );
END$function$;
