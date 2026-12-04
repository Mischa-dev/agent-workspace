-- AWD-244 (outbox to events): an event has one name.
--
-- While the web still read the outbox's names, each change notice was
-- logged under its catalogue type with the outbox's name beside it in
-- `legacy_type`. Browsers now read the catalogue type like every other
-- reader of the log, and nothing writes or reads the second name.

ALTER TABLE event_staging DROP COLUMN legacy_type;
ALTER TABLE events DROP COLUMN legacy_type;
