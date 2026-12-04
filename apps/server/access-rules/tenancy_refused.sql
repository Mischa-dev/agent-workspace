-- The access rule `tenancy_refused` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION tenancy_refused(workspace uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$
BEGIN
    IF coalesce(current_setting('app.tenancy_strict', true), '') = 'on' THEN
        RETURN false;
    END IF;
    IF coalesce(current_setting('app.tenancy_noted', true), '') = '' THEN
        PERFORM pg_catalog.set_config('app.tenancy_noted', 'on', true);
        RAISE LOG 'tenancy: a row of workspace % outside a % scope (noted once per transaction)',
            workspace, split_part(coalesce(current_setting('app.tenancy', true), ''), ':', 1);
    END IF;
    RETURN true;
END;
$function$;
