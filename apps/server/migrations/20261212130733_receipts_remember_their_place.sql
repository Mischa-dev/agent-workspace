-- Reliability campaign (AWD-288, AWD-260): a kept answer remembers where
-- its call acted.
--
-- A call that removes the thing it names (deleting a whiteboard, a saved
-- query) leaves its retry nothing to find, so the retry was told "not
-- found" for a delete that worked. The dispatcher now gives such a retry
-- the answer kept under its request id, and the thing can no longer say
-- where it was: the workspace and space of the first call are kept with
-- the id, so the retry is admitted there (module, permission, the
-- credential's limits, as they are now) before it is answered.
--
-- Both are NULL for ids kept by commands themselves, for calls in a DM or
-- group, and for rows from before this migration: those get no answer once
-- their target is gone, as before. No foreign keys: a row lives a day, is
-- an account's and not a workspace's (`GLOBAL_TABLES`), and a place that no
-- longer exists admits nobody.
ALTER TABLE idempotency_keys
    ADD COLUMN workspace_id uuid,
    ADD COLUMN space_id uuid,
    ADD CONSTRAINT idempotency_keys_space_in_a_workspace
        CHECK (space_id IS NULL OR workspace_id IS NOT NULL);
