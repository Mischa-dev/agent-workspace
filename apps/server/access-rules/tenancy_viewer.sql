-- The access rule `tenancy_viewer` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION tenancy_viewer()
RETURNS uuid
LANGUAGE sql STABLE
AS $function$
    SELECT CASE
        WHEN split_part(coalesce(current_setting('app.tenancy', true), ''), ':', 1) IN ('m', 'w')
        THEN NULLIF(
            split_part(split_part(current_setting('app.tenancy', true), ':', 2), '|', 1), '')::UUID
    END
$function$;
