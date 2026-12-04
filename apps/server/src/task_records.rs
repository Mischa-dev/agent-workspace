//! A task's record owns what a record and a task share: its title, its field
//! values and its archive state (T1.3, owner step 3a of moving tasks into
//! collection records), and since T1.4d it is the only place they are kept.
//! The task commands write them here; readers read them through the
//! `task_rows` view (the record joined to the task's core).
//!
//! A task has one version, its record's (`collection_records.version`,
//! which `task_rows` shows as the task's). Every change to a task advances
//! it once, whichever columns it wrote: the command calls [`advance`], or
//! [`bump`] when it goes on to write the task's own columns itself.
//! [`write_shared`] leaves the version alone, so a command that writes both
//! halves still counts once.

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::error::AppError;

/// A new task's record, written before the task itself (a task inserted
/// without its record is refused).
pub struct NewTaskRecord<'a> {
    pub project_id: Uuid,
    pub task_id: Uuid,
    /// The collection the task is in: `None` for the project's Tasks
    /// collection (made here if it doesn't exist yet).
    pub collection_id: Option<Uuid>,
    /// The task's number, which its record takes too.
    pub number: i64,
    pub title: &'a str,
    pub field_values: &'a serde_json::Value,
    pub actor_id: Uuid,
}

/// What changes on an existing task's record; `None` leaves it as it is.
#[derive(Default)]
pub struct SharedChange<'a> {
    pub title: Option<&'a str>,
    pub field_values: Option<&'a serde_json::Value>,
    /// Archive (`true`, as the writer) or restore (`false`).
    pub archived: Option<bool>,
}

impl SharedChange<'_> {
    fn is_empty(&self) -> bool {
        self.title.is_none() && self.field_values.is_none() && self.archived.is_none()
    }
}

/// Writes a new task's record.
pub async fn create(
    transaction: &mut Transaction<'_, Postgres>,
    record: NewTaskRecord<'_>,
) -> Result<(), AppError> {
    let title = crate::work_item_commands::normalize_title(record.title)?;
    sqlx::query(
        r#"
        INSERT INTO collection_records (
            id, project_id, collection_id, number, title, field_values,
            created_by_actor_id, updated_by_actor_id
        ) VALUES (
            $1, $2, COALESCE($3, ensure_tasks_collection($2, $7)), $4, $5, $6, $7, $7
        )
        "#,
    )
    .bind(record.task_id)
    .bind(record.project_id)
    .bind(record.collection_id)
    .bind(record.number)
    .bind(title)
    .bind(record.field_values)
    .bind(record.actor_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Writes the shared columns of a task's record. Returns false when the
/// record isn't there, or `archived` asks for the state it's already in
/// (nothing is written then). The caller holds the task's lock and
/// advances its version ([`advance`], [`bump`]).
pub async fn write_shared(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    task_id: Uuid,
    actor_id: Uuid,
    change: SharedChange<'_>,
) -> Result<bool, AppError> {
    if change.is_empty() {
        return Ok(true);
    }
    let title = change
        .title
        .map(crate::work_item_commands::normalize_title)
        .transpose()?;
    let written = sqlx::query(
        r#"
        UPDATE collection_records
        SET title = COALESCE($4, title),
            field_values = COALESCE($5, field_values),
            archived_at = CASE WHEN $6::boolean IS NULL THEN archived_at
                               WHEN $6 THEN now() END,
            archived_by_actor_id = CASE WHEN $6::boolean IS NULL THEN archived_by_actor_id
                                        WHEN $6 THEN $3::uuid END,
            updated_by_actor_id = $3, updated_at = now()
        WHERE project_id = $1 AND id = $2
          AND ($6::boolean IS NULL OR (archived_at IS NOT NULL) <> $6)
        "#,
    )
    .bind(project_id)
    .bind(task_id)
    .bind(actor_id)
    .bind(title)
    .bind(change.field_values)
    .bind(change.archived)
    .execute(&mut **transaction)
    .await?;
    Ok(written.rows_affected() == 1)
}

/// Advances a task's version by one and answers the new one. With
/// `expected`, only from that version: `None` when the task has moved on
/// (or isn't there). For a command that then writes the task's own columns
/// and its `updated_at`; any other calls [`advance`].
pub async fn bump(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    task_id: Uuid,
    expected: Option<i64>,
) -> Result<Option<i64>, AppError> {
    Ok(sqlx::query_scalar(
        "UPDATE collection_records SET version = version + 1 \
         WHERE project_id = $1 AND id = $2 AND ($3::bigint IS NULL OR version = $3) \
         RETURNING version",
    )
    .bind(project_id)
    .bind(task_id)
    .bind(expected)
    .fetch_optional(&mut **transaction)
    .await?)
}

/// A change to a task that wrote none of its own columns (a comment's
/// link, a label, a criterion, its record's title): advances its version
/// as [`bump`] does and marks the task changed now.
pub async fn advance(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    task_id: Uuid,
    expected: Option<i64>,
) -> Result<Option<i64>, AppError> {
    Ok(sqlx::query_scalar(
        "WITH versioned AS ( \
             UPDATE collection_records SET version = version + 1 \
             WHERE project_id = $1 AND id = $2 AND ($3::bigint IS NULL OR version = $3) \
             RETURNING id, version \
         ), touched AS ( \
             UPDATE work_items task SET updated_at = now() \
             FROM versioned WHERE task.id = versioned.id \
         ) \
         SELECT version FROM versioned",
    )
    .bind(project_id)
    .bind(task_id)
    .bind(expected)
    .fetch_optional(&mut **transaction)
    .await?)
}
