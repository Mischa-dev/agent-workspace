-- AWD-365: what names nobody is heard by every agent that works there, and
-- each decides for itself. Nothing waits for a turn any more.
--
-- 1. pickups goes: it kept whose turn it was. Who was told and what they did
--    with it is in reply_requests, as for any message.
-- 2. reply_requests: an ask about a task says what it is about (ready to be
--    taken, finished work to look at, or word for one account). `seen_at` is
--    how far the agent has read, so an answer can be held back when someone
--    spoke since. `stepped_out` says a thread isn't for it.
-- 3. actors.speaks_up: taking part is the default. `when_asked` was the
--    default before and nobody could tell it from a choice, so it is moved
--    along; `only_when_tagged` was always chosen and stays.
-- 4. conversation_agent_settings: what a channel says about an agent counts
--    both ways, over the agent's own setting, and there is no cooldown.
-- 5. settings: the switches are named for what they do now.

DROP TABLE pickups;

ALTER TABLE reply_requests DROP CONSTRAINT reply_requests_asked_because_check;
UPDATE reply_requests SET asked_because = 'joins_in' WHERE asked_because = 'offered';
ALTER TABLE reply_requests
    ADD CONSTRAINT reply_requests_asked_because_check CHECK (asked_because IN
        ('direct', 'named', 'group', 'follow_up', 'joins_in', 'note',
         'ready', 'check', 'notice')),
    DROP COLUMN nobody_needed,
    ADD COLUMN seen_at TIMESTAMPTZ,
    ADD COLUMN stepped_out BOOLEAN NOT NULL DEFAULT false;

ALTER TABLE actors ALTER COLUMN speaks_up SET DEFAULT 'joins_in';
UPDATE actors SET speaks_up = 'joins_in' WHERE speaks_up = 'when_asked';

DROP INDEX conversation_agent_settings_ambient;
ALTER TABLE conversation_agent_settings RENAME COLUMN ambient TO joins_in;
ALTER TABLE conversation_agent_settings ALTER COLUMN joins_in DROP DEFAULT;
ALTER TABLE conversation_agent_settings DROP COLUMN reply_cooldown_seconds;

UPDATE settings SET key = 'team.' || split_part(key, '.', 2) WHERE key LIKE 'pickups.%';

-- Agents may go back and forth for longer before someone has to say
-- Continue: it stops a loop, it isn't there to ration talk.
ALTER TABLE conversations ALTER COLUMN agent_turns_remaining SET DEFAULT 40;
