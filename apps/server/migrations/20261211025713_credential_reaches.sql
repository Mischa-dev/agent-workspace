-- K1 follow-up (Lane A): one rule for how far a credential reaches, for
-- every list and by-id read that doesn't go through `access::holding`.
--
-- A credential held to some workspaces (a token, an app's delegation limit,
-- an older credential confined to one space) reaches:
-- - a space when the space is one of `reach_spaces`;
-- - a DM or group (no space) when the workspace it is kept in is one of
--   `reach_direct`. A personal one is kept in the direct scope, which is in
--   `reach_direct` only when the credential reaches some workspace.
-- Both lists NULL: no credential limit applies (the browser, or an agent's
-- own connection, which `actor_can_access_project` and
-- `agent_connection_can_reach_direct` bound).
--
-- `access::Bounds` builds the two lists from the caller, the same way
-- `access::holding` decides one scope at a time, so a list and opening one
-- of its rows can't disagree. A row is placed by its own space, else by its
-- conversation's workspace; a row with neither is reached only without a
-- limit.
CREATE FUNCTION credential_reaches(
    target_space UUID,
    target_conversation UUID,
    reach_spaces UUID[],
    reach_direct UUID[]
)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT CASE
        WHEN reach_spaces IS NULL AND reach_direct IS NULL THEN true
        -- The direct scope stands for "no space" in lists (`direct_scope_id`).
        WHEN target_space IS NOT NULL AND target_space <> direct_scope_id()
            THEN target_space = ANY(COALESCE(reach_spaces, ARRAY[]::UUID[]))
        WHEN target_conversation IS NOT NULL THEN EXISTS (
            SELECT 1 FROM conversations kept
            WHERE kept.id = target_conversation
              AND kept.workspace_id = ANY(COALESCE(reach_direct, ARRAY[]::UUID[])))
        ELSE false
    END
$$;
