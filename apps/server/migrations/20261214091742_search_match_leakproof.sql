-- Search's full-text indexes under row security. PostgreSQL turns a
-- condition into an index lookup on a table with row rules only when its
-- function is marked LEAKPROOF, and the text match behind
-- `tsvector @@ tsquery` (ts_match_vq) isn't, so every search read every
-- row the caller could see and matched afterwards. The match returns true
-- or false and raises no error that depends on the row it reads (only on
-- the query's own shape, or out of memory, as `=` on text can), so marking
-- it reveals nothing: every row still passes the row rules before anyone
-- sees it.
--
-- Only a superuser can mark a function, and the server's own role is never
-- one, so this does it only where the migration runs as one (a development
-- or test database). On a host the administrator's deploy/redhat/app-role.sql
-- does it; Settings > Workspace > Server says whether it is on.
DO $$
BEGIN
    IF (SELECT rolsuper FROM pg_roles WHERE rolname = current_user) THEN
        ALTER FUNCTION pg_catalog.ts_match_vq(tsvector, tsquery) LEAKPROOF;
    END IF;
END
$$;
