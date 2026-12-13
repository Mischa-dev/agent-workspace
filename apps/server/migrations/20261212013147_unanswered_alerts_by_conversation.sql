-- AWD-276: an unanswered-agent alert is grouped by agent and conversation
-- now, so that it opens the place it is about (before, a later alert for
-- another conversation was folded into the first and kept the first one's
-- conversation). Alerts written before carry the agent alone; give each the
-- conversation it was written for, so that a repeat there still finds its
-- row and the row keeps its snooze. Open rows stay unique per recipient and
-- key: there was at most one per recipient and agent.
UPDATE notifications
SET group_key = group_key || ':' || conversation_id::text
WHERE kind = 'agent_unresponsive'
  AND conversation_id IS NOT NULL
  AND actor_id IS NOT NULL
  AND group_key = 'agent_unresponsive:' || actor_id::text;
