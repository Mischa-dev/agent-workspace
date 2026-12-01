-- AWD-100: a cap on someone's apps set by whoever manages them sticks.
--
-- * organization_memberships.managed_agent_limit: what apps and agents
--   acting for this person may do in the workspace, set by an owner or
--   admin who manages them. The person can't lift or widen it; they narrow
--   their apps further with their own cap (organization_memberships.
--   agent_limit), which stays theirs to set and lift. NULL: no such cap.
--   What their apps may do is their role's limit, this one and their own,
--   all at once.
--
-- Until now one column held both, and the person could lift a cap someone
-- else had set. A cap that the audit log says someone else set last moves
-- to the new column, so it sticks from now on; one the person set
-- themselves (or with no record) stays theirs.

ALTER TABLE organization_memberships
    ADD COLUMN managed_agent_limit TEXT[] CHECK (
        managed_agent_limit IS NULL
        OR (
            cardinality(managed_agent_limit) <= 100
            AND array_position(managed_agent_limit, NULL) IS NULL
        )
    );

WITH last_change AS (
    SELECT DISTINCT ON (event.organization_id, event.target_id)
           event.organization_id, event.target_id, event.actor_id
    FROM audit_events event
    WHERE event.action = 'workspace_membership.agent_limit_changed'
      AND event.target_kind = 'actor'
      AND event.outcome = 'succeeded'
    ORDER BY event.organization_id, event.target_id, event.occurred_at DESC, event.id DESC
)
UPDATE organization_memberships membership
SET managed_agent_limit = membership.agent_limit, agent_limit = NULL
FROM last_change
WHERE last_change.organization_id = membership.organization_id
  AND last_change.target_id = membership.actor_id
  AND last_change.actor_id IS DISTINCT FROM membership.actor_id
  AND membership.agent_limit IS NOT NULL;
