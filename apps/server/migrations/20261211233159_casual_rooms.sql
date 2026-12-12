-- AWD-269: casual rooms. A group can be a room where a few of its agents
-- join in after a person speaks, instead of every agent being asked on
-- every message.
--
-- `conversations.room`: NULL for an ordinary conversation. For a room, its
-- settings ({"mood": "quiet" | "normal" | "lively", "chattiness": {account:
-- 0..100}}) and, under "round", the round a person's last burst of messages
-- set going, as the kernel's `room::Round` writes it.
--
-- `conversations.room_due_at`: when the room next needs looking at (a burst
-- settles, a wait for someone runs out, the round expires). The reply sweep
-- reads the rooms that are due.
--
-- `reply_requests.room_round`: set on a request a room handed out, to the
-- round it belongs to.

ALTER TABLE conversations
    ADD COLUMN room JSONB,
    ADD COLUMN room_due_at TIMESTAMPTZ,
    ADD CONSTRAINT conversations_room_shape CHECK (
        room IS NULL
        OR (jsonb_typeof(room) = 'object' AND octet_length(room::text) <= 16384)
    ),
    ADD CONSTRAINT conversations_room_is_a_group CHECK (room IS NULL OR kind = 'group'),
    ADD CONSTRAINT conversations_room_due_has_room CHECK (
        room_due_at IS NULL OR room IS NOT NULL
    );

CREATE INDEX conversations_room_due
    ON conversations (room_due_at)
    WHERE room_due_at IS NOT NULL;

ALTER TABLE reply_requests
    ADD COLUMN room_round INTEGER CHECK (room_round > 0);

CREATE INDEX reply_requests_room_round
    ON reply_requests (conversation_id, room_round)
    WHERE room_round IS NOT NULL;
