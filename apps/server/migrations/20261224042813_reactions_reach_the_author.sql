-- The author of a message hears of a reaction to it (AWD-335), an event of
-- its own (`message.reacted`). Delivered only while the reaction is there.
-- The rest of the function is as 20261212153347 left it.
CREATE OR REPLACE FUNCTION delivery_still_relevant(recipient UUID, ev events)
RETURNS BOOLEAN
LANGUAGE plpgsql
STABLE
AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT CASE
        WHEN ev.type IN ('reply.requested', 'reply.followup') THEN EXISTS (
            SELECT 1 FROM reply_requests r
            WHERE r.id = ev.thing_id AND r.agent_actor_id = recipient AND r.status = 'pending')
        WHEN ev.type = 'reply.cancelled' THEN EXISTS (
            SELECT 1 FROM reply_requests r
            WHERE r.id = ev.thing_id AND r.agent_actor_id = recipient AND r.status = 'cancelled')
        WHEN ev.type = 'schedule.due' AND ev.thing_kind::text = 'schedule' THEN EXISTS (
            SELECT 1 FROM agent_schedules s
            WHERE s.id = ev.thing_id AND s.account_id = recipient AND s.state <> 'cancelled')
        WHEN ev.type IN ('pull_request.checks_changed', 'workflow_run.completed') THEN EXISTS (
            SELECT 1
            FROM code_watches watch
            JOIN repositories repository ON repository.id = watch.repository_id
            -- Still connected through the code host: the installation is
            -- available and still includes the repository, as a watch's
            -- readiness says (`watches::WATCH_SELECT`).
            JOIN github_installations installation
              ON installation.project_id = repository.project_id
             AND installation.installation_id = repository.github_app_installation_id
             AND installation.enabled AND installation.state = 'available'
            JOIN github_installation_repositories selected
              ON selected.github_installation_id = installation.id
             AND selected.repository_id = repository.id
             AND selected.access_state = 'selected'
            WHERE watch.id = CASE
                      WHEN ev.payload ->> 'watchId' ~ '^[0-9a-fA-F-]{36}$'
                      THEN (ev.payload ->> 'watchId')::uuid END
              AND watch.account_id = recipient
              AND watch.space_id = ev.space_id
              AND repository.enabled AND repository.archived_at IS NULL
              AND space_seat_allows(recipient, watch.space_id, 'code.view')
              AND (ev.type <> 'pull_request.checks_changed'
                   OR pull_request_visible_to(ev.thing_id, recipient)))
        -- A reaction taken back, or on a message since removed, is no news.
        WHEN ev.type = 'message.reacted' THEN EXISTS (
            SELECT 1 FROM message_reactions reaction
            JOIN messages message ON message.id = reaction.message_id
            WHERE reaction.message_id = ev.thing_id
              AND reaction.actor_id = ev.actor_account_id
              AND message.author_actor_id = recipient
              AND message.removed_at IS NULL)
        ELSE true
    END
    );
END$$;
