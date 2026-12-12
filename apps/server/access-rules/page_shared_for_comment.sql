-- The access rule `page_shared_for_comment` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION page_shared_for_comment(target_page uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1 FROM thing_grants grant_row
        JOIN organization_memberships membership
          ON membership.organization_id = grant_row.workspace_id
         AND membership.actor_id = grant_row.grantee_account_id
         AND membership.enabled
        JOIN actors account ON account.id = membership.actor_id AND account.status = 'active'
        WHERE grant_row.thing_kind = 'page' AND grant_row.thing_id = target_page
          AND grant_row.grantee_account_id = viewer
          AND grant_row.level IN ('comment', 'edit')
          AND grant_row.revoked_at IS NULL
          AND (grant_row.expires_at IS NULL OR grant_row.expires_at > now()))
    );
END$function$;
