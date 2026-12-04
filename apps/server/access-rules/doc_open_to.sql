-- The access rule `doc_open_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION doc_open_to(target uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$
DECLARE
    current_id UUID := target;
    passed UUID[] := ARRAY[]::UUID[];
    place RECORD;
BEGIN
    FOR step IN 1..64 LOOP
        SELECT parent_id, restricted INTO place FROM doc_places WHERE thing_id = current_id;
        IF NOT FOUND THEN
            RETURN true;
        END IF;
        passed := passed || current_id;
        IF place.restricted THEN
            RETURN viewer IS NOT NULL AND EXISTS (
                SELECT 1 FROM thing_grants named
                WHERE named.thing_id = ANY(passed)
                  AND named.grantee_account_id = viewer
                  AND named.revoked_at IS NULL
                  AND (named.expires_at IS NULL OR named.expires_at > now()));
        END IF;
        IF place.parent_id IS NULL THEN
            RETURN true;
        END IF;
        current_id := place.parent_id;
    END LOOP;
    -- Deeper than any tree the app makes: closed.
    RETURN false;
END $function$;
