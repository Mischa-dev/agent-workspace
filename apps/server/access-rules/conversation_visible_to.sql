-- The access rule `conversation_visible_to` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION conversation_visible_to(target uuid, viewer uuid)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT COALESCE(
        (SELECT subject_visible_to(
                    COALESCE(parent.subject_kind, conversation.subject_kind),
                    COALESCE(parent.subject_id, conversation.subject_id),
                    viewer)
         FROM conversations conversation
         LEFT JOIN conversations parent ON parent.id = conversation.parent_channel_id
         WHERE conversation.id = target
           AND COALESCE(parent.visibility, conversation.visibility) = 'subject'),
        conversation_member_visible(target, viewer))
    );
END$function$;
