-- The access rule `agent_connection_can_access` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION agent_connection_can_access(connection_uuid uuid, target_project uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1 FROM external_agent_connections c
        JOIN projects target ON target.id = target_project AND target.archived_at IS NULL
        JOIN actors a ON a.id = c.actor_id AND a.status = 'active'
        JOIN organization_memberships om ON om.organization_id = target.organization_id
          AND om.actor_id = a.id AND om.enabled
        JOIN project_memberships member ON member.project_id = target.id
          AND member.actor_id = a.id AND member.enabled
        WHERE c.id = connection_uuid AND c.status = 'active'
    )
    );
END$function$;
