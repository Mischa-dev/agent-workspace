-- The access rule `knowledge_open_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION knowledge_open_to(owner uuid, workspace uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT viewer IS NOT NULL
       AND EXISTS (
           SELECT 1 FROM actors account
           JOIN organization_memberships membership
             ON membership.actor_id = account.id
            AND membership.organization_id = workspace AND membership.enabled
           WHERE account.id = viewer AND account.status = 'active')
       AND EXISTS (
           SELECT 1 FROM actors account
           JOIN organization_memberships membership
             ON membership.actor_id = account.id
            AND membership.organization_id = workspace AND membership.enabled
           WHERE account.id = owner AND account.status = 'active'
             AND (account.id = viewer
                  OR account.owner_account_id = viewer
                  OR EXISTS (
                      SELECT 1 FROM knowledge_readers reader
                      WHERE reader.workspace_id = workspace
                        AND reader.owner_id = owner
                        AND reader.reader_id = viewer)))
    );
END$function$;
