-- AWD-370: an artifact is kept unless whoever makes it asks for a temporary
-- one. Until now every new one was temporary ('scratch') by default: it was
-- archived after a week and deleted a month later without anyone choosing
-- that.
--
-- 1. New rows are kept unless they say otherwise.
-- 2. The ones made under the old default are kept. An expired one that is
--    still there comes back; one that someone archived stays archived.

ALTER TABLE artifacts ALTER COLUMN retention SET DEFAULT 'kept';

UPDATE artifacts
SET archived_at = NULL, archived_by_actor_id = NULL, archived_reason = NULL, purge_after = NULL,
    version = version + 1
WHERE retention = 'scratch' AND archived_reason = 'expired';

UPDATE artifacts
SET retention = 'kept', expires_at = NULL, version = version + 1
WHERE retention = 'scratch';
