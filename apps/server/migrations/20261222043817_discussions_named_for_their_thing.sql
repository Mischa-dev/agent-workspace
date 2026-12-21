-- A task's or page's discussion is stored as "Comments", like every other
-- one, so a list of conversations read as a column of the same word. What
-- people and agents see is its thing, read live: a rename shows at once and
-- nothing about the thing is copied.

-- The name a conversation goes by. A discussion's is the thing it is about;
-- any other conversation's is its own. The caller has checked the reader may
-- see the conversation, which for a discussion means seeing its thing.
CREATE FUNCTION conversation_title(conversation conversations)
RETURNS TEXT
LANGUAGE sql
STABLE
AS $$
    SELECT CASE WHEN (conversation).kind <> 'comments' THEN (conversation).name
    ELSE COALESCE(NULLIF(CASE (conversation).subject_kind
        WHEN 'task' THEN (
            SELECT space.project_key || '-' || item.number::text || ' ' || item.title
            FROM task_rows item
            JOIN projects space ON space.id = item.project_id
            WHERE item.id = (conversation).subject_id)
        WHEN 'page' THEN (
            SELECT page.title FROM project_pages page
            WHERE page.id = (conversation).subject_id)
        WHEN 'whiteboard' THEN (
            SELECT board.title FROM whiteboards board
            WHERE board.id = (conversation).subject_id)
        WHEN 'sheet' THEN (
            SELECT sheet.name FROM sheets sheet
            WHERE sheet.id = (conversation).subject_id)
        WHEN 'record' THEN (
            SELECT record.title FROM collection_records record
            WHERE record.id = (conversation).subject_id)
    END, ''), (conversation).name) END
$$;
