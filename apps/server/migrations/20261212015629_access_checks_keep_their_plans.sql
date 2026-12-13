-- Reliability campaign (AWD-288): access checks keep their plans.
--
-- An SQL-language function whose body holds a query (an EXISTS, a FROM) is
-- never folded into the query that calls it. PostgreSQL (before 18) plans
-- such a body when the calling statement first reaches it, and when the
-- caller is itself such a function, that is once for every call of the
-- caller. `conversation_visible_to` asks `conversation_member_visible`,
-- which asks `role_allows`, which asks `workspace_role_permissions`: each
-- check planned four queries, under row rules, to read a handful of rows.
-- One check took 3 ms, a list that checks 20,000 rows a minute, and
-- sending one message runs about ten of them.
--
-- A PL/pgSQL function keeps the plan of its statements for the life of the
-- connection. So the checks below become PL/pgSQL with the body they have:
-- `RETURN (<the same query>)`, nothing else. What each one answers does
-- not change, and neither does anything a row rule folds in
-- (`tenancy_allows`, `tenancy_viewer`) or a query joins as a set
-- (`spaces_readable_by`, `doc_hidden`, `direct_roles`): those are folded
-- into their caller's plan already and stay SQL.
--
-- Measured on 404,000 messages: a channel message 56 ms to 29 ms, a DM
-- message 91 ms to 45 ms, `conversation_visible_to` over 20,000 rows 57 s
-- to 4 s.
--
-- The body is taken from the catalogue, so a function a later migration
-- has already changed keeps that change. `#variable_conflict use_column`
-- keeps SQL's rule for a name that is both an argument and a column: the
-- column. A function this list names that isn't there, or isn't a plain
-- STABLE SQL function any more, is left as it is.
DO $convert$
DECLARE
    rule record;
BEGIN
    FOR rule IN
        SELECT function.proname AS name,
               pg_get_function_arguments(function.oid) AS arguments,
               pg_get_function_result(function.oid) AS result,
               CASE function.proparallel
                   WHEN 's' THEN 'PARALLEL SAFE'
                   WHEN 'r' THEN 'PARALLEL RESTRICTED'
                   ELSE 'PARALLEL UNSAFE'
               END AS parallel,
               regexp_replace(regexp_replace(function.prosrc, ';?\s*$', ''), '^\s*\n', '') AS body
        FROM pg_proc function
        JOIN pg_language language ON language.oid = function.prolang
        WHERE function.pronamespace = current_schema()::regnamespace
          AND language.lanname = 'sql'
          AND function.prokind = 'f'
          AND NOT function.proretset
          AND function.provolatile = 's'
          AND NOT function.proisstrict
          AND NOT function.prosecdef
          AND function.proconfig IS NULL
          AND function.proname = ANY (ARRAY[
              -- Who sees a conversation, a space, a thing with comments.
              'actor_can_access_project',
              'agent_connection_can_access',
              'agent_connection_can_reach_direct',
              'conversation_member_visible',
              'conversation_visible_to',
              'page_discussion_shared',
              'page_shared_for_comment',
              'page_visible_to',
              'space_readable_by',
              'subject_sees_tasks',
              'subject_space_member',
              'subject_visible_to',
              'whiteboard_visible_to',
              -- What a role allows.
              'custom_role_allows',
              'custom_role_id',
              'role_allows',
              'role_is_guest',
              'space_group_permissions',
              'workspace_role_permissions',
              -- DMs and groups.
              'direct_allows',
              'direct_hidden_for',
              'direct_may_start',
              'direct_permissions',
              'tenancy_direct_member',
              'tenancy_direct_message',
              -- Who sees a request, a run, a pull request, a suggestion.
              'ai_suggestion_visible_to',
              'pull_request_visible_to',
              'request_answerable_by',
              'request_visible_to',
              'run_visible_to',
              -- Who an event is delivered to, and how loudly.
              'app_may_read',
              'conversation_notification_level',
              'delivery_still_relevant',
              'delivery_thing_visible',
              'delivery_visible',
              'module_part_on',
              -- The registry's lookup, asked for every row a write syncs.
              'thing_if_registered'
          ])
    LOOP
        EXECUTE format(
            'CREATE OR REPLACE FUNCTION %I(%s) RETURNS %s LANGUAGE plpgsql STABLE %s AS %L',
            rule.name,
            rule.arguments,
            rule.result,
            rule.parallel,
            E'#variable_conflict use_column\nBEGIN\n    RETURN (\n' || rule.body || E'\n    );\nEND'
        );
    END LOOP;
END
$convert$;
