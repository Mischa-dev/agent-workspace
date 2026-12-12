-- Reliability campaign (AWD-288): what an account may do in a DM, read once.
--
-- `direct_permissions` asked `direct_allows` once for every permission key
-- (74 today), and each ask ran the whole question again: which workspaces
-- does the account share with everyone else in the DM, and what is its
-- role there. One call took about 125 ms on an idle server, and sending
-- one message in a DM makes three.
--
-- That question doesn't depend on the key. It is now one function,
-- `direct_roles`, and both `direct_allows` and `direct_permissions` ask
-- it. The rule is the one from 20261117173117, word for word; only where
-- it is written changes.

-- The roles `account` holds in the DM or group `target` (or a thread
-- under one): its role in each workspace it shares with every other
-- active participant. A kept DM is its workspace's: only that workspace's
-- role counts. Agents and people alike; an archived or left participant
-- doesn't count, so a DM whose other side left every shared workspace
-- gives no role (it refuses sending but stays readable: visibility is
-- participation alone).
CREATE FUNCTION direct_roles(target UUID, account UUID)
RETURNS TABLE (role TEXT, role_id UUID)
LANGUAGE sql
STABLE
AS $$
    SELECT mine.role, mine.role_id
    FROM conversations c
    LEFT JOIN conversations parent ON parent.id = c.parent_channel_id
    JOIN actors me ON me.id = account AND me.status = 'active'
    JOIN organization_memberships mine
      ON mine.actor_id = account AND mine.enabled
    JOIN organizations workspace
      ON workspace.id = mine.organization_id AND workspace.lifecycle = 'active'
    WHERE c.id = target
      AND COALESCE(parent.kind, c.kind) IN ('dm', 'group')
      AND (NOT COALESCE(parent.kept, c.kept) OR mine.organization_id = c.workspace_id)
      AND NOT EXISTS (
          SELECT 1
          FROM conversation_members other
          JOIN actors other_actor ON other_actor.id = other.actor_id
                                 AND other_actor.status = 'active'
          WHERE other.conversation_id = COALESCE(c.parent_channel_id, c.id)
            AND other.actor_id <> account
            AND NOT EXISTS (
                SELECT 1 FROM organization_memberships theirs
                WHERE theirs.organization_id = mine.organization_id
                  AND theirs.actor_id = other.actor_id
                  AND theirs.enabled))
$$;

-- Whether `account` may do what `permission` covers in the DM or group
-- `target`: one of its roles there allows it.
CREATE OR REPLACE FUNCTION direct_allows(target UUID, account UUID, permission TEXT)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT EXISTS (
        SELECT 1 FROM direct_roles(target, account) held
        WHERE role_allows(held.role, held.role_id, permission))
$$;

-- The permission keys `account` holds in the DM or group `target`, for the
-- server's one row read (`ConversationAccessRow`).
CREATE OR REPLACE FUNCTION direct_permissions(target UUID, account UUID)
RETURNS TEXT[]
LANGUAGE sql
STABLE
AS $$
    SELECT COALESCE(array_agg(catalogue.key ORDER BY catalogue.key), '{}')
    FROM permission_catalogue catalogue
    WHERE EXISTS (
        SELECT 1 FROM direct_roles(target, account) held
        WHERE role_allows(held.role, held.role_id, catalogue.key))
$$;
