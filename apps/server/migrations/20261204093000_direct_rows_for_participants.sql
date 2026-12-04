-- DMs and groups get a row rule of their own (ruling R20: participants only;
-- no role, admin, owner or server role reads one).
--
-- Their rows live in the direct scope, outside every workspace. The
-- workspace rule lets any signed-in scope read that scope (`tenancy_allows`'s
-- first arm), and the participants-only branch beside it,
-- `tenancy_direct_allows`, has answered `false` since 20261119212317: the
-- only thing between a DM and a query that forgot `conversation_visible_to`
-- was the query. The row-rule test hid that by redefining the helper.
--
-- Now every table that can hold direct-scope rows carries a second policy,
-- `direct_participants`, RESTRICTIVE (a row must pass it as well as the
-- workspace rule) and for reads and writes alike: a row in the direct scope
-- is there only for an account that is in its conversation (or, for a
-- thread, in the conversation the thread hangs off).
--
-- Who it binds: a scope with an account (`m:<account>|…`, `w:<account>|…`),
-- which is every request, tool call and run. Who it doesn't: work with no
-- account (a job's `w:|<workspace>`, a system scope, the realtime tail),
-- which reads on nobody's behalf and checks each reader itself, as before.
--
-- What it costs: nothing for a row outside the direct scope (the first
-- test). For a direct row, the account's own seats are read once per query
-- into a hash (`conversation IN (SELECT …)`, which PostgreSQL plans as a
-- hashed subplan and builds when the first direct row asks), then each row
-- is one probe. It is written as `IN`, not `EXISTS`, on purpose: the planner
-- prices an `EXISTS` in a row rule as a query per row, which multiplies the
-- estimate of every scan of these tables and turns the JIT compiler on for
-- queries it only slows down. Two places can't use it and ask a function
-- instead, which the planner prices as a function call:
-- `conversation_members`, because a policy can't read its own table
-- (`tenancy_direct_member`, called only for someone else's seat or a
-- write), and what hangs off a message, which follows its message
-- (`tenancy_direct_message`).
--
-- Not covered: a kept DM (R20), whose rows carry its workspace's id; those
-- stay behind `conversation_visible_to` alone.

-- The account a scope acts for, or NULL for work with no account. Not
-- `tenancy_account()`, which would read a system scope's reason as one.
CREATE FUNCTION tenancy_viewer() RETURNS UUID
LANGUAGE sql STABLE PARALLEL SAFE
AS $$
    SELECT CASE
        WHEN split_part(coalesce(current_setting('app.tenancy', true), ''), ':', 1) IN ('m', 'w')
        THEN NULLIF(
            split_part(split_part(current_setting('app.tenancy', true), ':', 2), '|', 1), '')::UUID
    END
$$;

-- Whether `viewer`, the account the scope acts for, is in `conversation` (or
-- in the conversation it is a thread of). It reads only that account's own
-- seats, which the rule below shows before it would ask this again, so the
-- two never chase each other. Its tables are schema-qualified because a
-- dump is restored with an empty search path.
DO $do$
BEGIN
    EXECUTE format($create$
        CREATE FUNCTION tenancy_direct_member(viewer UUID, conversation UUID) RETURNS BOOLEAN
        LANGUAGE sql STABLE PARALLEL SAFE
        AS $body$
            SELECT EXISTS (
                SELECT 1 FROM %1$I.conversation_members seat
                WHERE seat.conversation_id = conversation AND seat.actor_id = viewer)
            OR EXISTS (
                SELECT 1 FROM %1$I.conversations thread
                JOIN %1$I.conversation_members seat
                  ON seat.conversation_id = thread.parent_channel_id AND seat.actor_id = viewer
                WHERE thread.id = conversation)
        $body$
    $create$, current_schema());
    -- Whether the scope may see `message`: the message's own row rules
    -- answer, since this reads it as the caller.
    EXECUTE format($create$
        CREATE FUNCTION tenancy_direct_message(message UUID) RETURNS BOOLEAN
        LANGUAGE sql STABLE PARALLEL SAFE
        AS $body$
            SELECT EXISTS (SELECT 1 FROM %1$I.messages parent WHERE parent.id = message)
        $body$
    $create$, current_schema());
END
$do$;

-- Gives `target` the participants-only rule. `conversation` is an
-- expression over the table's own columns that names the row's
-- conversation; `message`, instead, the column that names the message the
-- row hangs off. With `unattached`, a row that names no conversation is
-- left to the workspace rule (a file not yet in a message).
CREATE FUNCTION tenancy_protect_direct(
    target REGCLASS, tenant_column TEXT, conversation TEXT,
    unattached BOOLEAN DEFAULT false, message TEXT DEFAULT NULL
) RETURNS void
LANGUAGE plpgsql
AS $$
DECLARE
    label TEXT := (SELECT relname FROM pg_class WHERE oid = target);
    viewer CONSTANT TEXT := '(SELECT tenancy_viewer())';
    -- Outside the direct scope, or on nobody's behalf.
    outside TEXT := format('%I <> direct_scope_id() OR %s IS NULL', tenant_column, viewer);
    -- The viewer's seats, and the threads of the conversations they sit in.
    seats CONSTANT TEXT := format(
        '(SELECT seat.conversation_id FROM conversation_members seat WHERE seat.actor_id = %s)',
        viewer);
    threads CONSTANT TEXT := format(
        '(SELECT thread.id FROM conversations thread '
        'JOIN conversation_members seat ON seat.conversation_id = thread.parent_channel_id '
        'WHERE seat.actor_id = %s)',
        viewer);
    reads TEXT;
    writes TEXT;
BEGIN
    IF label = 'conversation_members' THEN
        -- Your own seat, or a seat in a conversation you are in; writing
        -- one takes being in it already, so a seat never lets itself in.
        -- A CASE, because its order is kept: your own seat answers before
        -- `tenancy_direct_member` is asked, which reads only your own.
        writes := format(
            'CASE WHEN %1$I <> direct_scope_id() THEN true WHEN %2$s IS NULL THEN true '
            'ELSE tenancy_direct_member(%2$s, conversation_id) END',
            tenant_column, viewer);
        reads := format(
            'CASE WHEN %1$I <> direct_scope_id() THEN true WHEN %2$s IS NULL THEN true '
            'WHEN actor_id = %2$s THEN true '
            'ELSE tenancy_direct_member(%2$s, conversation_id) END',
            tenant_column, viewer);
    ELSIF label = 'conversations' THEN
        -- A thread's seats are its parent's.
        reads := outside || ' OR COALESCE(parent_channel_id, id) IN ' || seats;
        writes := reads;
    ELSIF message IS NOT NULL THEN
        reads := outside || format(' OR tenancy_direct_message(%I)', message);
        writes := reads;
    ELSE
        reads := outside || format(' OR (%1$s) IN %2$s OR (%1$s) IN %3$s', conversation, seats, threads);
        IF unattached THEN
            reads := format('(%s) IS NULL OR %s', conversation, reads);
        END IF;
        writes := reads;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_policy WHERE polrelid = target AND polname = 'direct_participants') THEN
        EXECUTE format('DROP POLICY direct_participants ON %s', target);
    END IF;
    EXECUTE format(
        'CREATE POLICY direct_participants ON %s AS RESTRICTIVE USING (%s) WITH CHECK (%s)',
        target, reads, writes);
END;
$$;

-- The workspace rule is `tenancy_allows` alone again, and a table protected
-- with a conversation gets the participants-only rule beside it.
CREATE OR REPLACE FUNCTION tenancy_protect(target REGCLASS, tenant_column TEXT, conversation TEXT DEFAULT NULL)
RETURNS void
LANGUAGE plpgsql
AS $$
DECLARE
    rule TEXT := format('tenancy_allows(%I)', tenant_column);
BEGIN
    EXECUTE format('ALTER TABLE %s ENABLE ROW LEVEL SECURITY', target);
    EXECUTE format('ALTER TABLE %s FORCE ROW LEVEL SECURITY', target);
    IF EXISTS (SELECT 1 FROM pg_policy WHERE polrelid = target AND polname = 'tenancy') THEN
        EXECUTE format('DROP POLICY tenancy ON %s', target);
    END IF;
    EXECUTE format('CREATE POLICY tenancy ON %s USING (%s) WITH CHECK (%s)', target, rule, rule);
    IF conversation IS NOT NULL THEN
        PERFORM tenancy_protect_direct(target, tenant_column, conversation);
    END IF;
END;
$$;

SELECT tenancy_protect('conversations', 'workspace_id', 'id');
SELECT tenancy_protect('conversation_members', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_agent_settings', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_app_consents', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_entries', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_notification_levels', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_pins', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_read_states', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('conversation_tabs', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('message_drafts', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('message_reactions', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('messages', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('reply_requests', 'workspace_id', 'conversation_id');
SELECT tenancy_protect('sidebar_items', 'workspace_id', 'conversation_id');
-- What hangs off a message follows its message.
SELECT tenancy_protect(child::regclass, 'workspace_id'),
       tenancy_protect_direct(child::regclass, 'workspace_id', NULL, false, 'message_id')
FROM unnest(ARRAY[
    'message_link_previews', 'message_mentions', 'message_revisions',
    'message_work_item_references'
]) AS child;
-- A file not yet in a conversation is its workspace's.
SELECT tenancy_protect('files', 'organization_id');
SELECT tenancy_protect_direct('files', 'organization_id', 'conversation_id', true);

-- A seat's own row says which workspace it is in. The signal that tells an
-- account its access changed looked the conversation up instead, which
-- someone who has just left a DM or group can no longer see, so they were
-- never told. A workspace that is itself going (its deletion takes its
-- seats in the same statement) gets no signal, as before: nothing may name
-- it afterwards.
CREATE OR REPLACE FUNCTION access_changed_conversation_member() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    row_ conversation_members%ROWTYPE;
BEGIN
    IF TG_OP = 'DELETE' THEN row_ := OLD; ELSE row_ := NEW; END IF;
    PERFORM stage_access_changed(
        CASE WHEN EXISTS (SELECT 1 FROM organizations WHERE id = row_.workspace_id)
             THEN row_.workspace_id END,
        CASE WHEN EXISTS (SELECT 1 FROM projects WHERE id = row_.project_id)
             THEN row_.project_id END,
        row_.actor_id);
    RETURN NULL;
END $$;

-- Nothing calls the old branch any more.
DROP FUNCTION tenancy_direct_allows(UUID, UUID);
