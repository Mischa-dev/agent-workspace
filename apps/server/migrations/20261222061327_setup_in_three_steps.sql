-- Setup is three steps now (your name, your first agent, say hi), each read
-- from what exists. The project the old path was setting up and the steps
-- only a person's word ticked have nobody left to read them.
ALTER TABLE onboarding_progress
    DROP COLUMN project_id,
    DROP COLUMN confirmed_steps;
