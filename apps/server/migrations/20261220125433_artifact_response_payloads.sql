-- A response is any JSON a bundle sends but null (AWD-340): a rating is a
-- number, a choice a string. The check asked for an object, so those were
-- refused by the table after the operation had accepted them.
ALTER TABLE artifact_responses DROP CONSTRAINT artifact_responses_payload_check;
ALTER TABLE artifact_responses ADD CONSTRAINT artifact_responses_payload_check
    CHECK (jsonb_typeof(payload) <> 'null' AND pg_column_size(payload) <= 16384);
