//! Copying a sheet (AWD-340, `doc_duplicate`): a new sheet with the
//! original's tabs, cells, formats, rules, named ranges, charts and shared
//! views as they are now, in the same space or another. Its history starts
//! at the copy; comments, proposals and other people's own views stay with
//! the original.

use std::borrow::Cow;

use serde_json::json;
use uuid::Uuid;

use crate::{error::AppError, ops::OpError};

/// The name the copy takes in `to`: `wanted`, numbered when a sheet there
/// already has it.
async fn free_name(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    to: Uuid,
    wanted: &str,
) -> Result<String, AppError> {
    let base = wanted
        .chars()
        .take(super::MAX_NAME_CHARACTERS - 6)
        .collect::<String>();
    let base = base.trim_end().to_owned();
    let taken: std::collections::HashSet<String> = sqlx::query_scalar::<_, String>(
        "SELECT lower(name) FROM sheets \
         WHERE project_id = $1 AND archived_at IS NULL \
           AND left(lower(name), char_length($2)) = lower($2)",
    )
    .bind(to)
    .bind(&base)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    Ok((1..=1000)
        .map(|number| match number {
            1 => base.clone(),
            number => format!("{base} ({number})"),
        })
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or(base))
}

/// Makes the copy in `to` and answers its id and name. The caller has
/// checked the reader may open the sheet and edit sheets in `to`.
pub(crate) async fn copy(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
    to: Uuid,
    by: Uuid,
    name: &str,
) -> Result<(Uuid, String), OpError> {
    // Held as a write holds it, so the copy is of one revision.
    let from = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT project_id, archived_at IS NOT NULL FROM sheets WHERE id = $1 FOR UPDATE",
    )
    .bind(sheet_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That sheet"))?;
    if from.1 {
        return Err(OpError::invalid(
            "id",
            "That sheet is archived. Bring it back first.",
        ));
    }
    let (active, all) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT count(*) FILTER (WHERE archived_at IS NULL), count(*) \
         FROM sheets WHERE project_id = $1",
    )
    .bind(to)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if active >= super::MAX_ACTIVE_SHEETS || all >= super::MAX_SHEET_ROWS {
        return Err(OpError::Invalid {
            field: Cow::Borrowed("toSpaceId"),
            message: Cow::Owned(format!(
                "That space has as many sheets as it can keep ({} active). Archive one there \
                 first.",
                super::MAX_ACTIVE_SHEETS
            )),
        });
    }
    let name = free_name(tx, to, name).await?;
    let copy = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO sheets \
           (id, project_id, name, description, text_content, created_by_actor_id, \
            updated_by_actor_id) \
         SELECT $2, $3, $4, description, text_content, $5, $5 FROM sheets WHERE id = $1",
    )
    .bind(sheet_id)
    .bind(copy)
    .bind(to)
    .bind(&name)
    .bind(by)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let (old_tabs, new_tabs): (Vec<Uuid>, Vec<Uuid>) =
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM sheet_tabs WHERE sheet_id = $1")
            .bind(sheet_id)
            .fetch_all(&mut **tx)
            .await
            .map_err(AppError::from)?
            .into_iter()
            .map(|old| (old, Uuid::now_v7()))
            .unzip();
    // `tab` pairs each of the original's tabs with the copy's.
    const TABS: &str = "unnest($1::uuid[], $2::uuid[]) AS tab(old_id, new_id)";
    sqlx::query(&format!(
        "INSERT INTO sheet_tabs \
           (id, project_id, sheet_id, name, position, frozen_rows, column_widths, \
            conditional_formats, validations) \
         SELECT tab.new_id, $3, $4, source.name, source.position, source.frozen_rows, \
                source.column_widths, source.conditional_formats, source.validations \
         FROM {TABS} JOIN sheet_tabs source ON source.id = tab.old_id"
    ))
    .bind(&old_tabs)
    .bind(&new_tabs)
    .bind(to)
    .bind(copy)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    for statement in [
        format!(
            "INSERT INTO sheet_cells \
               (project_id, sheet_id, tab_id, row_number, column_number, input, kind, value, \
                revision, updated_by_actor_id, format, style, display, conditional) \
             SELECT $3, $4, tab.new_id, cell.row_number, cell.column_number, cell.input, \
                    cell.kind, cell.value, 1, $5, cell.format, cell.style, cell.display, \
                    cell.conditional \
             FROM {TABS} JOIN sheet_cells cell ON cell.tab_id = tab.old_id"
        ),
        format!(
            "INSERT INTO sheet_named_ranges \
               (id, workspace_id, space_id, sheet_id, tab_id, name, first_row, last_row, \
                first_column, last_column, created_by_actor_id) \
             SELECT gen_random_uuid(), named.workspace_id, $3, $4, tab.new_id, named.name, \
                    named.first_row, named.last_row, named.first_column, named.last_column, $5 \
             FROM {TABS} JOIN sheet_named_ranges named ON named.tab_id = tab.old_id"
        ),
        // Views everyone has, and the copier's own.
        format!(
            "INSERT INTO sheet_views \
               (id, workspace_id, space_id, sheet_id, tab_id, name, owner_actor_id, filters, \
                sort, hidden_columns, created_by_actor_id) \
             SELECT gen_random_uuid(), view.workspace_id, $3, $4, tab.new_id, view.name, \
                    view.owner_actor_id, view.filters, view.sort, view.hidden_columns, $5 \
             FROM {TABS} JOIN sheet_views view ON view.tab_id = tab.old_id \
             WHERE view.owner_actor_id IS NULL OR view.owner_actor_id = $5"
        ),
    ] {
        sqlx::query(&statement)
            .bind(&old_tabs)
            .bind(&new_tabs)
            .bind(to)
            .bind(copy)
            .bind(by)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
    }
    // A chart names what it reads by a range's name or a tab's, so it reads
    // the copy's.
    sqlx::query(
        "INSERT INTO sheet_charts \
           (id, workspace_id, space_id, sheet_id, title, style, source, position, \
            created_by_actor_id) \
         SELECT gen_random_uuid(), chart.workspace_id, $2, $3, chart.title, chart.style, \
                chart.source, chart.position, $4 \
         FROM sheet_charts chart WHERE chart.sheet_id = $1",
    )
    .bind(sheet_id)
    .bind(to)
    .bind(copy)
    .bind(by)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    super::insert_revision(
        tx,
        to,
        copy,
        1,
        by,
        json!({ "created": true, "copiedFrom": sheet_id }),
    )
    .await?;
    super::history::snapshot(tx, copy, 1).await?;
    crate::events::notice::sheet_updated(tx, to, copy, 1).await?;
    Ok((copy, name))
}
