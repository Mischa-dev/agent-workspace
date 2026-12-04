-- AWD-243: one space, asked about one way or the other, has one answer.
--
-- Who reads a space is asked two ways: `space_readable_by` for one space
-- (may this account follow it, see the pages around one of its pages) and
-- `spaces_readable_by` for a workspace's whole list. They are meant to be one rule, and the
-- visibility oracle found where they weren't: the workspace's own space.
-- Everyone in the workspace reads it except guests, who are only where
-- they were added; the list form says so, and so does `space_membership`.
-- But the one-space form also counted it among the spaces open to "those
-- who may browse spaces", with no word about guests. So a guest whose role
-- had been given "browse spaces" (to look around the open projects) was
-- answered yes about the workspace's own space wherever its id was asked
-- about, though no list showed it to them. (Joining was never open: that
-- takes a project or a team space.)
--
-- The browse branch is now for projects and team spaces only, as it is in
-- the list form. The workspace's own space is read through
-- `space_membership`: by everyone in the workspace who isn't a guest, and
-- by anyone added to it.

CREATE OR REPLACE FUNCTION space_readable_by(target UUID, account UUID)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT EXISTS (SELECT 1 FROM space_membership(target, account))
        OR EXISTS (
            SELECT 1
            FROM projects space
            JOIN organization_memberships workspace_membership
              ON workspace_membership.organization_id = space.organization_id
             AND workspace_membership.actor_id = account AND workspace_membership.enabled
            JOIN actors actor ON actor.id = account AND actor.status = 'active'
            WHERE space.id = target AND space.archived_at IS NULL
              AND space.visibility = 'workspace'
              AND space.kind IN ('team', 'standard')
              AND role_allows(workspace_membership.role, workspace_membership.role_id, 'spaces.browse'))
$$;
