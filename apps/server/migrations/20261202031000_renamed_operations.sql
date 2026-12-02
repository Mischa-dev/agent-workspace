-- AWD-228: operations agents call by name were renamed (spaces are called
-- spaces, and one verb reads one thing). Automations and button fields that
-- run one by its old name run it by the new one. Only exact quoted
-- operation names are replaced, so nothing else in a rule or a field's
-- settings changes.

UPDATE automation_rules
SET actions = replace(replace(replace(replace(replace(replace(actions::text,
        '"project_status_set"', '"space_status_set"'),
        '"project_status_get"', '"space_status_get"'),
        '"project_update_create"', '"space_status_update_create"'),
        '"project_template_create"', '"space_template_create"'),
        '"project_template_update"', '"space_template_update"'),
        '"project_template_list"', '"space_template_list"')::jsonb
WHERE actions::text ~ '"project_(status_set|status_get|update_create|template_create|template_update|template_list)"';

UPDATE field_definitions
SET config = replace(replace(replace(replace(replace(replace(config::text,
        '"project_status_set"', '"space_status_set"'),
        '"project_status_get"', '"space_status_get"'),
        '"project_update_create"', '"space_status_update_create"'),
        '"project_template_create"', '"space_template_create"'),
        '"project_template_update"', '"space_template_update"'),
        '"project_template_list"', '"space_template_list"')::jsonb
WHERE field_type = 'button'
  AND config::text ~ '"project_(status_set|status_get|update_create|template_create|template_update|template_list)"';
