-- Gives the app a database role that row security binds, and hands it the
-- app's objects. Run as the database's administrator (a superuser), in the
-- app's database, with any psql:
--
--     psql -v ON_ERROR_STOP=1 -f deploy/redhat/app-role.sql
--
-- Why: PostgreSQL applies no row rules to a superuser or to a role with
-- BYPASSRLS, so a server connected as one has nothing in the database
-- keeping one workspace's rows from another's. The server refuses to start
-- as such a role outside development (docs/operations/database-role.md).
--
-- It is safe to run again, and safe while the server is running as the
-- administrator: each object changes owner in a moment, and the
-- administrator can still do everything afterwards. Nothing is copied,
-- dropped or rewritten.
--
-- It creates `aw_app` without a password. Set one next (`\password aw_app`
-- in psql, or deploy/redhat/agent-workspace-app-role), then put the role and
-- password in the server's AGENT_WORKSPACE_DATABASE_URL and restart it.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'aw_app') THEN
        CREATE ROLE aw_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
    END IF;
END
$$;
-- Also when it existed already with more than it should have.
ALTER ROLE aw_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;

DO $$
DECLARE
    item RECORD;
BEGIN
    -- What an extension made stays the administrator's (pg_trgm).
    -- Tables first: a sequence a column owns follows its table.
    FOR item IN
        SELECT class.oid::regclass AS name,
               CASE class.relkind
                   WHEN 'v' THEN 'VIEW' WHEN 'm' THEN 'MATERIALIZED VIEW'
                   WHEN 'f' THEN 'FOREIGN TABLE' ELSE 'TABLE'
               END AS kind
        FROM pg_class class
        JOIN pg_namespace space ON space.oid = class.relnamespace
        WHERE space.nspname = 'public' AND class.relkind IN ('r', 'p', 'v', 'm', 'f')
          AND pg_get_userbyid(class.relowner) <> 'aw_app'
          AND NOT EXISTS (SELECT 1 FROM pg_depend made
                          WHERE made.classid = 'pg_class'::regclass AND made.objid = class.oid
                            AND made.deptype = 'e')
        -- A partition takes its owner change on its own; parents first.
        ORDER BY (class.relkind = 'p') DESC, class.oid
    LOOP
        EXECUTE format('ALTER %s %s OWNER TO aw_app', item.kind, item.name);
    END LOOP;
    FOR item IN
        SELECT class.oid::regclass AS name
        FROM pg_class class
        JOIN pg_namespace space ON space.oid = class.relnamespace
        WHERE space.nspname = 'public' AND class.relkind = 'S'
          AND pg_get_userbyid(class.relowner) <> 'aw_app'
          AND NOT EXISTS (SELECT 1 FROM pg_depend made
                          WHERE made.classid = 'pg_class'::regclass AND made.objid = class.oid
                            AND made.deptype IN ('a', 'i', 'e'))
    LOOP
        EXECUTE format('ALTER SEQUENCE %s OWNER TO aw_app', item.name);
    END LOOP;
    FOR item IN
        SELECT routine.oid::regprocedure AS name,
               CASE routine.prokind
                   WHEN 'p' THEN 'PROCEDURE' WHEN 'a' THEN 'AGGREGATE' ELSE 'FUNCTION'
               END AS kind
        FROM pg_proc routine
        JOIN pg_namespace space ON space.oid = routine.pronamespace
        WHERE space.nspname = 'public'
          AND pg_get_userbyid(routine.proowner) <> 'aw_app'
          AND NOT EXISTS (SELECT 1 FROM pg_depend made
                          WHERE made.classid = 'pg_proc'::regclass AND made.objid = routine.oid
                            AND made.deptype = 'e')
    LOOP
        EXECUTE format('ALTER %s %s OWNER TO aw_app', item.kind, item.name);
    END LOOP;
    -- Enums, domains, ranges and types made with CREATE TYPE … AS; a
    -- table's own row type follows its table.
    FOR item IN
        SELECT kind.oid::regtype AS name,
               CASE kind.typtype WHEN 'd' THEN 'DOMAIN' ELSE 'TYPE' END AS kind
        FROM pg_type kind
        JOIN pg_namespace space ON space.oid = kind.typnamespace
        WHERE space.nspname = 'public'
          AND (kind.typtype IN ('e', 'd', 'r')
               OR (kind.typtype = 'c' AND EXISTS (
                   SELECT 1 FROM pg_class row_type
                   WHERE row_type.oid = kind.typrelid AND row_type.relkind = 'c')))
          AND pg_get_userbyid(kind.typowner) <> 'aw_app'
          AND NOT EXISTS (SELECT 1 FROM pg_depend made
                          WHERE made.classid = 'pg_type'::regclass AND made.objid = kind.oid
                            AND made.deptype = 'e')
    LOOP
        EXECUTE format('ALTER %s %s OWNER TO aw_app', item.kind, item.name);
    END LOOP;
    EXECUTE 'ALTER SCHEMA public OWNER TO aw_app';
    -- CREATE on the database is what a migration needs to add a trusted
    -- extension.
    EXECUTE format('GRANT CONNECT, CREATE, TEMPORARY ON DATABASE %I TO aw_app', current_database());
END
$$;

-- What is left that isn't aw_app's, for the operator to read: only what an
-- extension made should be listed.
SELECT 'still the administrator''s: ' || class.oid::regclass AS note
FROM pg_class class
JOIN pg_namespace space ON space.oid = class.relnamespace
WHERE space.nspname = 'public' AND class.relkind IN ('r', 'p', 'v', 'm', 'f', 'S')
  AND pg_get_userbyid(class.relowner) <> 'aw_app'
UNION ALL
SELECT 'still the administrator''s: ' || kind.oid::regtype
FROM pg_type kind
JOIN pg_namespace space ON space.oid = kind.typnamespace
LEFT JOIN pg_class row_type ON row_type.oid = kind.typrelid
WHERE space.nspname = 'public' AND pg_get_userbyid(kind.typowner) <> 'aw_app'
  AND (kind.typtype IN ('e', 'd', 'r') OR row_type.relkind = 'c')
  AND NOT EXISTS (SELECT 1 FROM pg_depend made
                  WHERE made.classid = 'pg_type'::regclass AND made.objid = kind.oid
                    AND made.deptype = 'e')
UNION ALL
SELECT 'still the administrator''s: ' || routine.oid::regprocedure
FROM pg_proc routine
JOIN pg_namespace space ON space.oid = routine.pronamespace
WHERE space.nspname = 'public' AND pg_get_userbyid(routine.proowner) <> 'aw_app'
  AND NOT EXISTS (SELECT 1 FROM pg_depend made
                  WHERE made.classid = 'pg_proc'::regclass AND made.objid = routine.oid
                    AND made.deptype = 'e');

-- Lets search use its full-text indexes under row security. PostgreSQL
-- only turns a condition into an index lookup on a table with row rules
-- when its function is marked LEAKPROOF, and the text match behind
-- `tsvector @@ tsquery` isn't marked, so every search read every row the
-- caller could see. The match returns true or false and raises no error
-- that depends on the row it reads (only on the query's own shape, or out
-- of memory, as `=` on text can), so marking it reveals nothing; every row
-- still passes the row rules before anyone sees it. It is kept in this
-- database's catalog, not in a dump: run this file again after a restore.
-- Settings > Workspace > Server says whether it is on.
ALTER FUNCTION pg_catalog.ts_match_vq(tsvector, tsquery) LEAKPROOF;
