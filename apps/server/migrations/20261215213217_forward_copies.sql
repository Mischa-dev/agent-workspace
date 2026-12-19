-- AWD-323: a forward can carry the text it forwards, shared on purpose.
--
-- A forward is a reference to its original, quoted live for whoever can
-- see the original now (W21). Someone who sees only the destination, such
-- as an agent in a DM, saw that a message was forwarded and nothing of it.
-- Now the forwarder can choose to share the text: the forward then keeps
-- a copy of what they saw and previewed, with who wrote it, where and when,
-- in a row of its own beside the forward. Whoever can read the forward can
-- read its copy, and nothing else of the original or its conversation.
--
-- 1. `message_forward_copies`: one row per forward that shares its text.
--    It hangs off the forward (`message_id`) and follows it, as a
--    message's mentions and revisions do. `source_message_id` names the
--    original only so the copy can be withdrawn with it.
-- 2. A copy is withdrawn, its text gone for good, when the forward or the
--    original is removed: removing a message takes back every copy of it.
--    `withdrawn_at` and an empty `text` go together.
-- 3. Forwards from before this, and forwards that don't share, have no
--    row: they stay references, read with the viewer's own access.

CREATE TABLE message_forward_copies (
    message_id UUID PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    source_message_id UUID REFERENCES messages(id) ON DELETE SET NULL,
    author_name TEXT NOT NULL
        CHECK (char_length(author_name) BETWEEN 1 AND 200 AND author_name !~ '[[:cntrl:]]'),
    author_kind TEXT NOT NULL CHECK (char_length(author_kind) BETWEEN 1 AND 40),
    place TEXT NOT NULL
        CHECK (char_length(place) BETWEEN 1 AND 200 AND place !~ '[[:cntrl:]]'),
    source_sent_at TIMESTAMPTZ NOT NULL,
    text TEXT CHECK (char_length(text) <= 2000),
    withdrawn_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((withdrawn_at IS NULL) = (text IS NOT NULL))
);

-- Withdrawing the copies of a removed original.
CREATE INDEX message_forward_copies_source ON message_forward_copies (source_message_id)
    WHERE withdrawn_at IS NULL;

-- The workspace rule, and the participants-only rule of the forward it
-- hangs off: a copy in a DM or group is there only for its members.
SELECT tenancy_protect('message_forward_copies', 'workspace_id');
SELECT tenancy_protect_direct('message_forward_copies', 'workspace_id', NULL, false, 'message_id');
