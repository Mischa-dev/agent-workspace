-- AWD-340 part three: a response to an artifact can be reviewed.
--
-- What someone sent is never changed. A review is a decision about it,
-- made by someone who may read responses: approved or declined, or none
-- yet. An automation can wait for a response to be approved before it
-- acts, so nothing is written elsewhere on the word of whoever could
-- open the artifact.

ALTER TABLE artifact_responses
    ADD COLUMN review TEXT CHECK (review IN ('approved', 'declined')),
    ADD COLUMN reviewed_by UUID REFERENCES actors(id),
    ADD COLUMN reviewed_at TIMESTAMPTZ,
    ADD CONSTRAINT artifact_responses_review_whole CHECK (
        (review IS NULL) = (reviewed_by IS NULL)
        AND (review IS NULL) = (reviewed_at IS NULL)
    );

-- What still waits for a decision, oldest first.
CREATE INDEX artifact_responses_waiting
    ON artifact_responses (artifact_id, id)
    WHERE review IS NULL;

-- Rules can wait for a response, or for one to be approved or declined.
-- The list holds every trigger `automations::TRIGGER_KINDS` names.
ALTER TABLE automation_rules DROP CONSTRAINT automation_rules_trigger_kind_check;
ALTER TABLE automation_rules ADD CONSTRAINT automation_rules_trigger_kind_check CHECK (trigger_kind IN (
    'task_created', 'task_matches', 'run_finished', 'pull_request_checks_failed',
    'message_posted', 'record_created', 'record_changed', 'record_matches', 'field_changed',
    'page_changed', 'sheet_changed', 'whiteboard_changed', 'response_received',
    'response_reviewed', 'module_event', 'comment_posted', 'proposal_made', 'incoming_hook',
    'schedule', 'capacity_window'
));
