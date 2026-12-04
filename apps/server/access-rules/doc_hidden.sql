-- The access rule `doc_hidden` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION doc_hidden(viewer uuid)
RETURNS SETOF uuid
LANGUAGE sql STABLE
AS $function$
            WITH RECURSIVE named AS (
                SELECT DISTINCT granted.thing_id
                FROM public.thing_grants granted
                WHERE granted.grantee_account_id = viewer
                  AND granted.revoked_at IS NULL
                  AND (granted.expires_at IS NULL OR granted.expires_at > now())
            ),
            walk(thing_id, open, depth) AS (
                SELECT place.thing_id, NOT place.restricted OR named.thing_id IS NOT NULL, 1
                FROM public.doc_places place
                LEFT JOIN named ON named.thing_id = place.thing_id
                WHERE place.parent_id IS NULL
                   OR NOT EXISTS (
                       SELECT 1 FROM public.doc_places above WHERE above.thing_id = place.parent_id)
                UNION ALL
                SELECT place.thing_id,
                       CASE WHEN place.restricted THEN named.thing_id IS NOT NULL
                            ELSE named.thing_id IS NOT NULL OR walk.open END,
                       walk.depth + 1
                FROM walk
                JOIN public.doc_places place ON place.parent_id = walk.thing_id
                LEFT JOIN named ON named.thing_id = place.thing_id
                WHERE walk.depth < 64
            )
            -- Whatever the walk didn't reach and find open is hidden, so a
            -- loop or a tree deeper than the app makes stays closed.
            SELECT place.thing_id
            FROM public.doc_places place
            WHERE NOT EXISTS (
                SELECT 1 FROM walk WHERE walk.thing_id = place.thing_id AND walk.open)
        $function$;
