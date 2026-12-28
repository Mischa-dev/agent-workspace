-- AWD-370: an artifact is kept unless whoever makes it asks for a temporary
-- one. Until now every new one was temporary ('scratch') by default: it was
-- archived after a week and deleted a month later without anyone choosing
-- that.
--
-- 1. New rows are kept unless they say otherwise.
-- 2. Every temporary one is kept, whatever time it was given. An expired one
--    that is still there comes back, even past its purge date; one that
--    someone archived stays archived and is purged when it was due.
--
-- A row doesn't say whether someone chose temporary or got the default, and
-- its length doesn't settle it: a space's own setting gives other lengths
-- too. So one meant to be temporary is kept as well: archiving it again is
-- easy, and one deleted by a default nobody chose can't be brought back.

ALTER TABLE artifacts ALTER COLUMN retention SET DEFAULT 'kept';

UPDATE artifacts
SET archived_at = NULL, archived_by_actor_id = NULL, archived_reason = NULL, purge_after = NULL,
    version = version + 1
WHERE retention = 'scratch' AND archived_reason = 'expired';

UPDATE artifacts
SET retention = 'kept', expires_at = NULL, version = version + 1
WHERE retention = 'scratch';
