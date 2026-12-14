-- The access rule `tenancy_direct_member` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION tenancy_direct_member(viewer uuid, conversation uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
            SELECT EXISTS (
                SELECT 1 FROM public.conversation_members seat
                WHERE seat.conversation_id = conversation AND seat.actor_id = viewer)
            OR EXISTS (
                SELECT 1 FROM public.conversations thread
                JOIN public.conversation_members seat
                  ON seat.conversation_id = thread.parent_channel_id AND seat.actor_id = viewer
                WHERE thread.id = conversation)
    );
END$function$;
