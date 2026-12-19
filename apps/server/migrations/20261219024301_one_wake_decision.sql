-- AWD-338. One decision says who a message asks to answer, from two
-- settings on the account; every transport only carries the requests it
-- makes.
--
-- 1. actors.speaks_up: when_asked (DMs, names, group messages for
--    everyone, follow-ups in its threads), joins_in (also new posts in the
--    channels of its spaces) or only_when_tagged (DMs and names only).
--    actors.who_can_ask: anyone, people (accounts that don't answer
--    requests themselves) or owner (its owner and managers).
--    actors.wake_version becomes settings_version, the version both are
--    edited against.
-- 2. reply_requests.asked_because: why the request was made, so "Why
--    didn't it answer?" can say. Older rows have none.
-- 3. The start-call rules (AWD-316) are replaced: their per-space table,
--    the sender ceiling and the delivery columns only they used go. What
--    they kept narrow carries over once: an account whose start call had
--    rules, or whose ceiling wasn't "everyone", speaks only when tagged;
--    a ceiling other than "everyone", or a rule that named its senders,
--    becomes "only its owner".
-- 4. A start call hears every request its account is asked, so the
--    subscriptions saved on start calls go and the built-in default
--    applies (a request, required or not, and an assigned task).
-- 5. Requests nobody picked up lapse: required ones after a day, others
--    after an hour. Those already that old lapse now.

-- 1.
ALTER TABLE actors
    ADD COLUMN speaks_up TEXT NOT NULL DEFAULT 'when_asked'
        CHECK (speaks_up IN ('when_asked', 'joins_in', 'only_when_tagged')),
    ADD COLUMN who_can_ask TEXT NOT NULL DEFAULT 'anyone'
        CHECK (who_can_ask IN ('anyone', 'people', 'owner'));
ALTER TABLE actors RENAME COLUMN wake_version TO settings_version;

-- 3. Carried over before the columns go.
UPDATE actors
SET who_can_ask = 'owner'
WHERE wake_mode <> 'everyone'
   -- A space's rule that named its senders kept everyone else out there:
   -- the nearest account-wide rule that keeps them out is "only its owner".
   OR id IN (
       SELECT connection.account_id
       FROM agent_chat_wakes rule
       JOIN agent_connections connection ON connection.id = rule.connection_id
       WHERE rule.senders IS NOT NULL
         -- Only a start call still set up: a removed one keeps its rows
         -- but limited nothing.
         AND connection.state <> 'removed'
         AND connection.webhook_url IS NOT NULL
         AND connection.push_shape = 'call'
   );

UPDATE actors
SET speaks_up = 'only_when_tagged'
WHERE wake_mode <> 'everyone'
   OR id IN (
       SELECT connection.account_id
       FROM agent_chat_wakes rule
       JOIN agent_connections connection ON connection.id = rule.connection_id
       WHERE connection.state <> 'removed'
         AND connection.webhook_url IS NOT NULL
         AND connection.push_shape = 'call'
   );

DROP TABLE agent_chat_wakes;
DROP FUNCTION chat_sender_allowed(actors, actors);
ALTER TABLE actors
    DROP COLUMN wake_mode,
    DROP COLUMN wake_owner,
    DROP COLUMN wake_senders;
DROP INDEX IF EXISTS deliveries_chat_event;
ALTER TABLE deliveries
    DROP COLUMN wake_taken_at,
    DROP COLUMN chat_attention;

-- 2.
ALTER TABLE reply_requests
    ADD COLUMN asked_because TEXT
        CHECK (asked_because IN ('direct', 'named', 'group', 'follow_up', 'joins_in', 'note'));

-- 4.
DELETE FROM event_subscriptions subscription
USING agent_connections connection
WHERE connection.id = subscription.connection_id
  AND connection.push_shape = 'call';

-- 5. The sweep finds them by status and by when they were last asked:
-- asking again (retry) starts a new wait, so it is not the creation time.
ALTER TABLE reply_requests ADD COLUMN asked_at TIMESTAMPTZ;
UPDATE reply_requests SET asked_at = created_at;
ALTER TABLE reply_requests
    ALTER COLUMN asked_at SET DEFAULT now(),
    ALTER COLUMN asked_at SET NOT NULL;

-- When the agent was last told of the request. One queued behind an open
-- request isn't told at once; it is told when that one ends unanswered.
-- Older rows were all told.
ALTER TABLE reply_requests ADD COLUMN woken_at TIMESTAMPTZ;
UPDATE reply_requests SET woken_at = created_at;

CREATE INDEX reply_requests_pending_age
    ON reply_requests (asked_at)
    WHERE status = 'pending';

UPDATE reply_requests
SET status = 'expired',
    lease_expires_at = NULL,
    reason = CASE WHEN required
        THEN 'Nobody picked this up within a day.'
        ELSE 'Nobody picked this up within an hour.' END,
    updated_at = now()
WHERE status = 'pending'
  AND asked_at < now() - CASE WHEN required THEN interval '1 day' ELSE interval '1 hour' END;

-- 6. A message that tags several agents starts each of them once: a tag
-- launch is one per message and agent (its profile, or the account a host
-- runs), not one per message.
DROP INDEX launches_one_per_tag;
CREATE UNIQUE INDEX launches_one_per_tag
    ON launches (source_message_id, (COALESCE(agent_profile_id, agent_account_id)))
    WHERE source = 'tag';

-- An agent's interim messages while it works on a reply are kept as they
-- are and shown folded with the rest of its work. Adding a column with a
-- constant default rewrites nothing.
ALTER TABLE messages ADD COLUMN interim BOOLEAN NOT NULL DEFAULT false;
