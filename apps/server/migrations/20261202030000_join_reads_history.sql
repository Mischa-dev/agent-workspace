-- AWD-228 (3.9): someone who joins a space doesn't start with all of its
-- history unread. What was said before they joined stays there to read,
-- but their read mark in each of its conversations starts at the newest
-- message, so their first briefing shows what happens from now on, not
-- weeks of old news. A conversation they had already read keeps its mark.
-- An import brings read marks of its own, and a membership that starts
-- turned off reads nothing yet.

CREATE FUNCTION membership_starts_read() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    IF importing() OR NOT NEW.enabled THEN
        RETURN NULL;
    END IF;
    INSERT INTO conversation_read_states
        (project_id, workspace_id, conversation_id, actor_id, highest_seen_sequence)
    SELECT conversation.project_id, conversation.workspace_id, conversation.id,
           NEW.actor_id, conversation.last_message_sequence
    FROM conversations conversation
    WHERE conversation.project_id = NEW.project_id
      -- The space's own talk; a DM or group is joined by being in it.
      AND conversation.kind IN ('channel', 'thread')
      AND conversation.last_message_sequence > 0
    ON CONFLICT (conversation_id, actor_id) DO NOTHING;
    RETURN NULL;
END;
$$;

CREATE TRIGGER project_memberships_start_read
    AFTER INSERT ON project_memberships
    FOR EACH ROW
    EXECUTE FUNCTION membership_starts_read();
