-- Reliability campaign (AWD-288): three triggers that planned a statement
-- for every row they handled.
--
-- Measured on a mixed load (messages and tasks), per call of the trigger:
-- `things_sync` 1.5 ms, the text links of a message 0.6 ms, the workspace
-- of a conversation entry 0.4 ms. Sending one message runs the first
-- twice and the other two once; loading 2,000 messages spent 4.3 of its
-- 7.2 seconds in the first two.
--
-- 1. `things_upsert_from` built its statement with EXECUTE, which
--    PostgreSQL plans on every call, under the source's row rules. For one
--    id (what every trigger passes) it now runs a statement written out
--    per source, whose plan the connection keeps. Several ids at once
--    (`things_convert_all`) still build the statement, where one plan for
--    the whole set is right. The statements are generated from the
--    `thing_source_*` views that exist now; a source added later takes the
--    built statement until this function is made again the same way.
-- 2. `links_message_holder` was an SQL function holding a query, called
--    from a trigger: planned on every call. PL/pgSQL with the same body,
--    as `20261212015629` did for the access checks.
-- 3. `fill_workspace_from_parent` also built its statement. Its two
--    busiest uses read a conversation (`conversation_entries`, once per
--    message, and `conversation_pins`); those take a written-out
--    statement and the rest stay as they were.

DO $build$
DECLARE
    upsert CONSTANT TEXT := $sql$
        INSERT INTO things (id, kind, workspace_id, space_id, parent_id, access_parent_id,
                            title, status, owner_account_id, created_by_account_id,
                            updated_by_account_id, version, created_at, updated_at,
                            archived_at, deleted_at)
        SELECT id, kind, workspace_id, space_id, parent_id, access_parent_id,
               title, status, owner_account_id, created_by_account_id,
               updated_by_account_id, version, created_at, updated_at,
               archived_at, deleted_at
        FROM %s
        ON CONFLICT (id) DO UPDATE SET
            kind = EXCLUDED.kind,
            workspace_id = EXCLUDED.workspace_id,
            space_id = EXCLUDED.space_id,
            parent_id = EXCLUDED.parent_id,
            access_parent_id = EXCLUDED.access_parent_id,
            title = EXCLUDED.title,
            status = EXCLUDED.status,
            owner_account_id = EXCLUDED.owner_account_id,
            created_by_account_id = EXCLUDED.created_by_account_id,
            updated_by_account_id = EXCLUDED.updated_by_account_id,
            version = EXCLUDED.version,
            updated_at = EXCLUDED.updated_at,
            archived_at = EXCLUDED.archived_at,
            deleted_at = EXCLUDED.deleted_at
        WHERE things.kind = EXCLUDED.kind
           OR EXCLUDED.kind = 'task'
           OR (things.kind IN ('channel', 'thread', 'conversation')
               AND EXCLUDED.kind IN ('channel', 'thread', 'conversation'))
    $sql$;
    written_out TEXT := '';
    source_view TEXT;
BEGIN
    FOR source_view IN
        SELECT viewname FROM pg_views
        WHERE schemaname = current_schema() AND viewname LIKE 'thing\_source\_%'
        ORDER BY viewname
    LOOP
        written_out := written_out || format(
            E'            WHEN %L THEN\n%s;\n                RETURN;\n',
            source_view,
            format(upsert, format('%I source_row WHERE source_row.id = only_id', source_view))
        );
    END LOOP;
    EXECUTE format($function$
        CREATE OR REPLACE FUNCTION things_upsert_from(source TEXT, ids UUID[]) RETURNS VOID
        LANGUAGE plpgsql AS $body$
        DECLARE
            only_id UUID;
        BEGIN
            IF cardinality(ids) = 1 THEN
                only_id := ids[array_lower(ids, 1)];
                CASE source
%s
                    ELSE NULL;
                END CASE;
            END IF;
            EXECUTE format(%L, format('%%I WHERE id = ANY($1)', source)) USING ids;
        END $body$
    $function$, written_out, upsert);
END $build$;

CREATE OR REPLACE FUNCTION links_message_holder(p_message UUID, p_conversation UUID)
RETURNS UUID LANGUAGE plpgsql STABLE AS $$
BEGIN
    RETURN (
        SELECT COALESCE(
            (SELECT COALESCE(parent.subject_id, place.subject_id)
             FROM conversations place
             LEFT JOIN conversations parent ON parent.id = place.parent_channel_id
             WHERE place.id = p_conversation
               AND COALESCE(parent.kind, place.kind) = 'comments'),
            p_message)
    );
END $$;

CREATE OR REPLACE FUNCTION fill_workspace_from_parent() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    at INTEGER := 0;
    found UUID;
BEGIN
    IF NEW.workspace_id IS NOT NULL THEN
        RETURN NEW;
    END IF;
    WHILE at + 2 < TG_NARGS LOOP
        IF TG_ARGV[at] = 'conversations' AND TG_ARGV[at + 2] = 'workspace_id' THEN
            SELECT parent.workspace_id INTO found
            FROM conversations parent
            WHERE parent.id = (to_jsonb(NEW) ->> TG_ARGV[at + 1])::UUID;
        ELSE
            EXECUTE format(
                'SELECT parent.%I FROM %I parent WHERE parent.id = ($1).%I',
                TG_ARGV[at + 2], TG_ARGV[at], TG_ARGV[at + 1]
            ) INTO found USING NEW;
        END IF;
        IF found IS NOT NULL THEN
            NEW.workspace_id := found;
            RETURN NEW;
        END IF;
        at := at + 3;
    END LOOP;
    RETURN NEW;
END;
$$;
