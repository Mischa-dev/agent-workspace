-- A channel in a space open to the workspace was readable by every enabled
-- workspace member, while the space itself is listed and opened only for
-- those whose role holds `spaces.browse` (`space_readable_by`,
-- `spaces_readable_by`): someone whose role has browsing unticked could not
-- see the space, yet could read its channels by id, in search and through
-- mentions. The channel rule now asks the same permission for an open team
-- or standard space, so a space's channels are never wider than the space.
--
-- The body is 20261122220000's with that one change. Members of a space
-- still read by their membership alone, and the workspace's own space is
-- unchanged (everyone in the workspace; guests by channel membership).

CREATE OR REPLACE FUNCTION conversation_member_visible(target UUID, viewer UUID)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT EXISTS (
        SELECT 1
        FROM conversations c
        LEFT JOIN conversations parent ON parent.id = c.parent_channel_id
        JOIN actors a ON a.id = viewer AND a.status = 'active'
        WHERE c.id = target
          AND CASE
              -- DMs, groups and their threads: participants only (ruling
              -- R20). No role, admin, owner or server role passes. A kept
              -- one also ends with workspace membership.
              WHEN COALESCE(parent.kind, c.kind) IN ('dm', 'group') THEN EXISTS (
                  SELECT 1 FROM conversation_members m
                  WHERE m.conversation_id = COALESCE(c.parent_channel_id, c.id)
                    AND m.actor_id = viewer)
                  AND (NOT COALESCE(parent.kept, c.kept) OR EXISTS (
                      SELECT 1 FROM organization_memberships w
                      WHERE w.organization_id = c.workspace_id
                        AND w.actor_id = viewer AND w.enabled))
              -- Channels and their threads: readers of the space (its
              -- members, everyone in the workspace for the workspace's own
              -- space, and for an open space everyone in the workspace
              -- whose role may browse spaces; never an archived one); private
              -- channels, their members only. An account whose workspace
              -- membership is disabled reads none; one that never had a
              -- workspace membership (a run's own worker account, until K1.8
              -- makes those accounts) reads by its space membership alone.
              ELSE EXISTS (
                  SELECT 1 FROM projects s
                  WHERE s.id = c.project_id AND s.archived_at IS NULL
                    AND (
                        (EXISTS (
                             SELECT 1 FROM project_memberships p
                             WHERE p.project_id = s.id AND p.actor_id = viewer
                               AND p.enabled)
                         AND NOT EXISTS (
                             SELECT 1 FROM organization_memberships w
                             WHERE w.organization_id = s.organization_id
                               AND w.actor_id = viewer AND NOT w.enabled))
                        OR EXISTS (
                            SELECT 1 FROM organization_memberships w
                            WHERE w.organization_id = s.organization_id
                              AND w.actor_id = viewer AND w.enabled
                              AND (s.kind = 'workspace'
                                   OR (s.visibility = 'workspace'
                                       AND s.kind IN ('team', 'standard')
                                       AND role_allows(w.role, w.role_id, 'spaces.browse'))))))
                  AND ((COALESCE(parent.visibility, c.visibility) = 'project'
                        AND NOT EXISTS (
                            SELECT 1 FROM organization_memberships g
                            WHERE g.organization_id = c.workspace_id
                              AND g.actor_id = viewer
                              AND role_is_guest(g.role_id)))
                       OR EXISTS (
                           SELECT 1 FROM conversation_members m
                           WHERE m.conversation_id = COALESCE(c.parent_channel_id, c.id)
                             AND m.actor_id = viewer))
          END
    )
$$;
