-- AWD-339: links as attachments, beside files.
--
-- A link attachment is an external address (http or https) kept on a
-- message, a task or a page, with an optional title, the way a file is. It
-- is not a link preview: nothing here is ever fetched, so it works for a
-- page behind a sign-in, a private address, or a workspace with previews
-- off, and attaching one changes nothing at the destination.
--
-- 1. `link_attachments`: one row per link, on exactly one of a message
--    (sent with it, so in its conversation), a task, or a page. Whoever
--    can read the message, see tasks in the space, or see the page reads
--    it; nobody else learns it exists.
-- 2. `host` is the destination's host name as the address says it (IDN
--    names in their ASCII form), kept so a card always shows where the
--    link really goes, whatever its title says.
-- 3. A removed link keeps its row (`removed_at`), as a removed file does;
--    a removed message takes its links with it.
-- 4. `space_id` follows a moved message or page through the composite keys
--    below; a moved task hands its links to the task made in its new space.

CREATE TABLE link_attachments (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    -- NULL for a message in a DM or group, which is in no space.
    space_id UUID REFERENCES projects(id) ON DELETE CASCADE,
    conversation_id UUID REFERENCES conversations(id) ON DELETE CASCADE,
    message_id UUID REFERENCES messages(id) ON DELETE CASCADE,
    work_item_id UUID REFERENCES work_items(id) ON DELETE CASCADE,
    page_id UUID REFERENCES project_pages(id) ON DELETE CASCADE,
    url TEXT NOT NULL CHECK (
        char_length(url) BETWEEN 10 AND 2048
        AND url ~* '^https?://[^/?#[:space:]]'
        AND url !~ '[[:space:][:cntrl:]]'
    ),
    host TEXT NOT NULL CHECK (
        char_length(host) BETWEEN 1 AND 260 AND host !~ '[[:space:][:cntrl:]/]'
    ),
    title TEXT CHECK (char_length(title) BETWEEN 1 AND 300 AND title !~ '[[:cntrl:]]'),
    position SMALLINT NOT NULL DEFAULT 0 CHECK (position BETWEEN 0 AND 99),
    added_by_actor_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    removed_at TIMESTAMPTZ,
    removed_by_actor_id UUID REFERENCES actors(id),
    search_vector TSVECTOR GENERATED ALWAYS AS (
        to_tsvector('simple',
            COALESCE(title, '') || ' ' || host || ' ' ||
            regexp_replace(url, '[/:?#=&+%._~-]+', ' ', 'g'))
    ) STORED,
    -- On exactly one thing; a message's link is in its conversation.
    CONSTRAINT link_attachments_one_owner
        CHECK (num_nonnulls(message_id, work_item_id, page_id) = 1),
    CONSTRAINT link_attachments_message_place
        CHECK ((message_id IS NULL) = (conversation_id IS NULL)),
    -- A task's or page's link is in its space; only a message's may not be.
    CONSTRAINT link_attachments_space
        CHECK (message_id IS NOT NULL OR space_id IS NOT NULL),
    CONSTRAINT link_attachments_removed
        CHECK ((removed_at IS NULL) = (removed_by_actor_id IS NULL)),
    -- A link follows its message or page to another space, as files and
    -- discussions do: a moved discussion moves its messages, and a moved
    -- page its row. (A DM's message is in no space, so nothing is checked.)
    CONSTRAINT link_attachments_message_space
        FOREIGN KEY (space_id, message_id) REFERENCES messages(project_id, id) ON UPDATE CASCADE,
    CONSTRAINT link_attachments_page_space
        FOREIGN KEY (space_id, page_id) REFERENCES project_pages(project_id, id) ON UPDATE CASCADE
);

CREATE INDEX link_attachments_message ON link_attachments (message_id, position)
    WHERE message_id IS NOT NULL AND removed_at IS NULL;
-- A task or page keeps an address once; adding it again finds the one kept.
CREATE UNIQUE INDEX link_attachments_task ON link_attachments (work_item_id, md5(url))
    WHERE work_item_id IS NOT NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX link_attachments_page ON link_attachments (page_id, md5(url))
    WHERE page_id IS NOT NULL AND removed_at IS NULL;
CREATE INDEX link_attachments_conversation ON link_attachments (conversation_id, created_at)
    WHERE conversation_id IS NOT NULL AND removed_at IS NULL;
CREATE INDEX link_attachments_search ON link_attachments USING gin (search_vector)
    WHERE removed_at IS NULL;

-- The workspace rule, and a DM's or group's links for its members only, as
-- the message they are on.
SELECT tenancy_protect('link_attachments', 'workspace_id', 'conversation_id');
