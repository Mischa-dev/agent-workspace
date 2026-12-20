-- AWD-340: a link can name parts of what it points at.
--
-- A page that shows a sheet's chart, a message that links a named range, an
-- artifact that reads a block of cells: each links to the sheet, and until
-- now that was all the link store knew. `links.parts` keeps the parts the
-- source names, so a sheet can say which of its charts and ranges are shown
-- elsewhere before someone removes one.
--
-- 1. `links.parts`: `<kind>:<key>` entries, the key as the address wrote it
--    (`chart:<id>`, `name:<range name>`, `cells:<tab id>!<A1:B9>`,
--    `tab:<id>`, `view:<id>`, `design:<n>`, `frame:<id>`, `block:<id>`).
-- 2. `text_link_parts`: the parts one address names, read from its query.
-- 3. `text_link_candidates` also gives the address each id was found in, and
--    `text_link_targets` the parts every address of a target names.
-- 4. `links_from_text` stores them.

ALTER TABLE links
    ADD COLUMN parts TEXT[] NOT NULL DEFAULT '{}',
    ADD CONSTRAINT links_parts_bounded CHECK (
        cardinality(parts) <= 24
        AND char_length(array_to_string(parts, '')) <= 4000
    );

-- One query value of an address, as written (still percent-encoded).
CREATE FUNCTION text_link_param(path TEXT, key TEXT) RETURNS TEXT
LANGUAGE sql IMMUTABLE AS $$
    SELECT (regexp_match(path, '[?&]' || key || '=([^&#\s]+)'))[1]
$$;

CREATE FUNCTION text_link_parts(path TEXT) RETURNS TEXT[]
LANGUAGE sql IMMUTABLE AS $$
    SELECT array_remove(ARRAY[
        'chart:' || lower(substring(text_link_param(path, 'chart') FROM '^[0-9a-fA-F-]{36}$')),
        'name:' || left(text_link_param(path, 'name'), 240),
        CASE WHEN text_link_param(path, 'name') IS NULL
                  AND text_link_param(path, 'chart') IS NULL THEN
            CASE WHEN text_link_param(path, 'range') IS NOT NULL THEN
                     'cells:'
                     || COALESCE(lower(substring(text_link_param(path, 'tab') FROM '^[0-9a-fA-F-]{36}$')), '')
                     || '!' || left(text_link_param(path, 'range'), 60)
                 ELSE 'tab:' || lower(substring(text_link_param(path, 'tab') FROM '^[0-9a-fA-F-]{36}$'))
            END
        END,
        'view:' || lower(substring(text_link_param(path, 'view') FROM '^[0-9a-fA-F-]{36}$')),
        'design:' || substring(text_link_param(path, 'design') FROM '^[0-9]{1,9}$'),
        'frame:' || substring(text_link_param(path, 'frame') FROM '^[A-Za-z0-9_-]{1,64}$'),
        'block:' || substring(text_link_param(path, 'block') FROM '^[A-Za-z0-9_-]{1,64}$')
    ], NULL)
$$;

DROP FUNCTION text_link_targets(TEXT);
DROP FUNCTION text_link_candidates(TEXT);

CREATE FUNCTION text_link_candidates(body TEXT)
RETURNS TABLE(path_no BIGINT, place BIGINT, id UUID, embed BOOLEAN, path TEXT)
LANGUAGE sql IMMUTABLE AS $$
    SELECT path.n, found.n, lower(found.m[1])::uuid, path.m[2] IS NOT NULL, path.m[1]
    FROM (
        SELECT m, row_number() OVER () AS n
        FROM regexp_matches(
            COALESCE(body, ''),
            '(/[^\s()<>"''\[\]]*[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}[^\s()<>"''\[\]]*)(\s+"embed"\))?',
            'g'
        ) AS m
        LIMIT 400
    ) path
    CROSS JOIN LATERAL (
        SELECT m, row_number() OVER () AS n
        FROM regexp_matches(
            path.m[1],
            '([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})',
            'g'
        ) AS m
    ) found
$$;

-- One row per target, as before: an embed wins over a mention, and the
-- parts are those of every address that names the target.
CREATE FUNCTION text_link_targets(body TEXT)
RETURNS TABLE(target_id UUID, kind TEXT, parts TEXT[])
LANGUAGE sql STABLE AS $$
    SELECT picked.id,
           CASE WHEN bool_or(picked.embed) THEN 'embeds' ELSE 'mentions' END,
           COALESCE((array_agg(DISTINCT part.part ORDER BY part.part)
                     FILTER (WHERE part.part IS NOT NULL))[1:24], '{}')
    FROM (
        SELECT DISTINCT ON (candidate.path_no)
               thing.id, candidate.embed, thing.deleted_at, candidate.path
        FROM text_link_candidates(body) candidate
        JOIN things thing ON thing.id = candidate.id
        ORDER BY candidate.path_no, candidate.place DESC
    ) picked
    LEFT JOIN LATERAL unnest(text_link_parts(picked.path)) AS part(part) ON true
    WHERE picked.deleted_at IS NULL
    GROUP BY picked.id
    ORDER BY picked.id
    LIMIT 100
$$;

CREATE OR REPLACE FUNCTION links_from_text(
    p_source_kind TEXT, p_source_id UUID, p_holder UUID, p_body TEXT, p_by UUID
) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    found RECORD;
BEGIN
    DELETE FROM links link
    WHERE link.origin = 'text' AND link.source_kind = p_source_kind
      AND link.source_id = p_source_id
      AND NOT (link.kind = 'mentions'
               AND links_chip_held(p_source_kind, p_source_id, link.to_thing_id));
    IF p_holder IS NULL OR p_body IS NULL
       OR p_body !~ '/[^\s]*[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-' THEN
        RETURN;
    END IF;
    FOR found IN SELECT * FROM text_link_targets(p_body) LOOP
        PERFORM links_put(p_holder, found.target_id, found.kind, 'text',
                          p_source_kind, p_source_id, NULL, p_by);
        IF cardinality(found.parts) > 0 THEN
            UPDATE links link SET parts = found.parts
            WHERE link.origin = 'text' AND link.source_kind = p_source_kind
              AND link.source_id = p_source_id AND link.kind = found.kind
              AND link.to_thing_id = found.target_id;
        END IF;
    END LOOP;
END $$;

-- What is on file already: the embeds people made before this say which
-- chart or range they show. Only a page whose text holds an address with a
-- query can name a part, and the links themselves stay as they are.
UPDATE links link SET parts = found.parts
FROM project_pages page
CROSS JOIN LATERAL text_link_targets(page.body) found
WHERE page.archived_at IS NULL
  AND page.body ~ '/[^\s]*[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[^\s]*\?[a-z]+='
  AND link.origin = 'text' AND link.source_kind = 'page' AND link.source_id = page.id
  AND link.to_thing_id = found.target_id AND link.kind = found.kind
  AND cardinality(found.parts) > 0;
