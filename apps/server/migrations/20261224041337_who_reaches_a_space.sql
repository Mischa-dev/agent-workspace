-- Two rules about who sees what, each now said the same for everyone
-- (AWD-266, AWD-267). The kernel's visibility model says the second with it.

-- 1. Asked without a connection, `actor_can_access_project` answered only
-- for accounts with a person's sign-in or an app's row, so an agent with a
-- seat in the space read as a stranger to it: lists came back empty and it
-- was never told of a task it was given. An account reaches a space when it
-- has its seats and one live way to act: a person's sign-in, an app in the
-- workspace, an agent's connection, or a worker the built-in host runs.
-- Asked with a connection it still answers for that connection alone.
CREATE OR REPLACE FUNCTION actor_can_access_project(viewer UUID, connection UUID, target UUID)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$#variable_conflict use_column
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
END$$;

-- 2. A role given to a group in a space counts for seeing its tasks'
-- discussions, as it already does for everything `space_seat_allows` answers.
CREATE OR REPLACE FUNCTION subject_sees_tasks(viewer UUID, space UUID)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT space_seat_allows(viewer, space, 'tasks.view')
    );
END$$;
