-- The access rule `actor_can_access_project` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION actor_can_access_project(viewer uuid, connection uuid, target uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT CASE
        WHEN connection IS NOT NULL THEN agent_connection_can_access(connection, target)
        ELSE EXISTS (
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
            WHERE project.id = target AND project.archived_at IS NULL
              AND (EXISTS (SELECT 1 FROM users user_account
                           WHERE user_account.actor_id = viewer
                             AND user_account.status = 'active')
                   OR EXISTS (SELECT 1 FROM module_apps app
                              WHERE app.account_id = viewer
                                AND app.workspace_id = project.organization_id
                                AND app.state = 'active')
                   OR EXISTS (SELECT 1 FROM external_agent_connections agent_connection
                              WHERE agent_connection.actor_id = viewer
                                AND agent_connection.status = 'active')
                   OR EXISTS (SELECT 1 FROM execution_workers worker
                              WHERE worker.actor_id = viewer
                                AND worker.project_id = project.id
                                AND worker.enabled))
        )
    END
    );
END$function$;
