-- The access rule `tenancy_allows` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION tenancy_allows(workspace uuid)
RETURNS boolean
LANGUAGE sql STABLE
AS $function$
            SELECT (
                workspace = '00000000-0000-7000-8000-00000000d1ec'::UUID
                AND split_part(coalesce(current_setting('app.tenancy', true), ''), ':', 1) IN ('m', 'w')
            ) OR CASE split_part(coalesce(current_setting('app.tenancy', true), ''), ':', 1)
                WHEN 's' THEN true
                WHEN 'w' THEN
                    workspace = NULLIF(split_part(current_setting('app.tenancy', true), '|', 2), '')::UUID
                    OR public.tenancy_refused(workspace)
                WHEN 'm' THEN
                    workspace = ANY (string_to_array(
                        NULLIF(split_part(current_setting('app.tenancy', true), '|', 2), ''), ','
                    )::UUID[])
                    OR public.tenancy_refused(workspace)
                WHEN 'a' THEN public.tenancy_refused(workspace)
                -- No scope: allowed while observing (the server logs the call site).
                ELSE coalesce(current_setting('app.tenancy_strict', true), '') <> 'on'
            END
        $function$;
