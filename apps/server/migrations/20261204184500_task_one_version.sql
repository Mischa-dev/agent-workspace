-- AWD-244 (tasks as records): a task has one version counter, its record's.
--
-- Until now a task had two. `work_items.version` was the public one, which
-- every change advanced; its record kept a counter of its own that only
-- writes to the title, the field values and the archive state advanced.
-- A collection switched off from acting like a task showed the record's
-- counter instead, and one switched on gave each new task version 1 beside
-- a record at some other number. Where the two numbers differed, a version
-- read from one side could match the other by accident, and a stale write
-- would go through.
--
-- * The record's counter is the one that stays (`collection_records.
--   version`): a record is what a task is in every state of its collection.
--   Each record takes the larger of the two numbers, so neither side's
--   version goes back and a version read before this ran either still
--   holds or conflicts.
-- * `task_rows.version` and the thing registry's task source read it.
-- * `work_items.version` is dropped. The app advances the record's version
--   once for each change to a task (crate::task_records).
-- * The registry row of a task follows its record's title, version and
--   archive state by a trigger on the record, instead of relying on every
--   such write also touching `work_items`.

UPDATE collection_records record
SET version = core.version
FROM work_items core
WHERE core.id = record.id AND core.version > record.version;

CREATE OR REPLACE VIEW task_rows AS
SELECT core.id, core.project_id, core.number, record.title, core.description,
       core.type_id, core.status_id, core.priority, core.assignee_actor_id,
       core.created_by_actor_id, record.archived_at, record.archived_by_actor_id,
       core.board_rank, record.version, core.created_at, core.updated_at,
       core.next_timeline_sequence, core.parent_work_item_id, core.blocked_reason,
       core.blocked_at, core.blocked_by_actor_id,
       record.search_vector || core.description_vector AS search_vector,
       core.milestone_id, core.start_date, core.due_date, core.estimate,
       record.field_values, core.collection_id,
       record.collection_id AS record_collection_id,
       record.updated_at AS record_updated_at,
       record.search_vector AS record_search_vector,
       core.description_vector,
       core.delegate_actor_id,
       core.cycle_id
FROM work_items core
JOIN collection_records record
  ON record.id = core.id AND record.project_id = core.project_id
-- A subquery rather than a join, so FOR UPDATE through the view locks the
-- task and its record, never the collection.
WHERE EXISTS (
    SELECT 1 FROM collections task_collection
    WHERE task_collection.id = record.collection_id AND task_collection.acts_like_task
);

CREATE OR REPLACE VIEW thing_source_work_items AS
SELECT item.id, 'task'::text AS kind, project.organization_id AS workspace_id,
       item.project_id AS space_id, thing_if_registered(item.parent_work_item_id) AS parent_id,
       NULL::uuid AS access_parent_id, left(record.title, 300) AS title,
       status.semantic_category AS status,
       item.assignee_actor_id AS owner_account_id, item.created_by_actor_id AS created_by_account_id,
       NULL::uuid AS updated_by_account_id, record.version,
       item.created_at, item.updated_at, record.archived_at, NULL::timestamptz AS deleted_at
FROM work_items item
JOIN collection_records record ON record.id = item.id AND record.project_id = item.project_id
JOIN projects project ON project.id = item.project_id
JOIN work_item_statuses status ON status.id = item.status_id;

-- The trigger names the column it is about to lose.
DROP TRIGGER things_sync ON work_items;

ALTER TABLE work_items DROP COLUMN version;

CREATE TRIGGER things_sync
    AFTER INSERT OR DELETE OR UPDATE OF project_id, parent_work_item_id, status_id,
        assignee_actor_id, updated_at
    ON work_items FOR EACH ROW EXECUTE FUNCTION things_sync('thing_source_work_items', '{task}');

-- A task's registry row reads three things from its record. For a record
-- with no task the source has no row and nothing is written.
CREATE TRIGGER things_sync_task
    AFTER UPDATE OF title, version, archived_at
    ON collection_records FOR EACH ROW
    WHEN (OLD.title IS DISTINCT FROM NEW.title
          OR OLD.version IS DISTINCT FROM NEW.version
          OR OLD.archived_at IS DISTINCT FROM NEW.archived_at)
    EXECUTE FUNCTION things_sync('thing_source_work_items', '{task}');

-- A task whose record was ahead of it (a record edited before its
-- collection held tasks) has the task's old number in the registry: the
-- source now says the record's.
UPDATE things thing
SET version = source.version
FROM thing_source_work_items source
WHERE thing.id = source.id AND thing.kind = 'task' AND thing.version <> source.version;
