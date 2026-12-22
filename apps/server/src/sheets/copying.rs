//! Copying a sheet (AWD-340, `doc_duplicate`): a new sheet with the
//! original's tabs, cells, formats, rules, named ranges, charts and shared
//! views as they are now, in the same space or another. Its history starts
//! at the copy; comments, proposals and other people's own views stay with
//! the original.
//!
//! A copy saved from a share link (`shared_thing_duplicate`) takes values
//! only, as the link shows them: each formula becomes the value it had,
//! and the rules, named ranges, views and charts stay behind. Of a sheet
//! bigger than a shared view carries it takes the cells the view shows
//! (`shared::shown`), never one the view left out.

use std::{borrow::Cow, collections::HashSet};

use serde_json::json;
use uuid::Uuid;

use super::engine;
use crate::{error::AppError, ops::OpError};

/// What a copy takes from the original.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Take {
    /// Everything the sheet is made of: for someone who can open it.
    Whole,
    /// The values and how they look, never a formula: for someone who
    /// holds a link to it.
    Values,
}

/// Makes a sheet a template, or an ordinary sheet again
/// (`crate::template_library`). A template is in no list of sheets and no
/// tree of documents; new sheets start from a copy of it.
pub(crate) async fn set_template(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
    is_template: bool,
) -> Result<(), AppError> {
    sqlx::query("UPDATE sheets SET is_template = $2 WHERE id = $1")
        .bind(sheet_id)
        .bind(is_template)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The name the copy takes in `to`: `wanted`, numbered when a sheet there
/// already has it.
pub(crate) async fn free_name(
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
/// checked the reader may open the sheet (`Take::Whole`) or holds a link
/// that opens it (`Take::Values`), and may edit sheets in `to`.
pub(crate) async fn copy(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
    to: Uuid,
    by: Uuid,
    name: &str,
    take: Take,
) -> Result<(Uuid, String), OpError> {
    let whole = take == Take::Whole;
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
    // A link shows the start of a sheet bigger than its view carries, and
    // a copy made from one takes those cells and no others.
    let only = match take {
        Take::Whole => None,
        Take::Values => {
            let shown = super::shared::shown(tx, sheet_id).await?;
            shown.truncated.then(|| {
                shown
                    .cells
                    .iter()
                    .map(|(cell, _)| (cell.tab_id, cell.row_number, cell.column_number))
                    .collect::<HashSet<_>>()
            })
        }
    };
    let only_columns = only.as_ref().map(|only| {
        let mut columns = (vec![], vec![], vec![]);
        for (tab, row, column) in only {
            columns.0.push(*tab);
            columns.1.push(*row);
            columns.2.push(*column);
        }
        columns
    });
    let name = free_name(tx, to, name).await?;
    let copy = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO sheets \
           (id, project_id, name, description, text_content, created_by_actor_id, \
            updated_by_actor_id) \
         SELECT $2, $3, $4, CASE WHEN $6 THEN description ELSE '' END, text_content, $5, $5 \
         FROM sheets WHERE id = $1",
    )
    .bind(sheet_id)
    .bind(copy)
    .bind(to)
    .bind(&name)
    .bind(by)
    .bind(whole)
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
                source.column_widths, \
                CASE WHEN $5 THEN source.conditional_formats ELSE '[]'::jsonb END, \
                CASE WHEN $5 THEN source.validations ELSE '[]'::jsonb END \
         FROM {TABS} JOIN sheet_tabs source ON source.id = tab.old_id"
    ))
    .bind(&old_tabs)
    .bind(&new_tabs)
    .bind(to)
    .bind(copy)
    .bind(whole)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    // Cells as they are; taking values only, a formula's cell is left for
    // `values` below, and a look a rule gave is not carried without its rule.
    sqlx::query(&format!(
        "INSERT INTO sheet_cells \
           (project_id, sheet_id, tab_id, row_number, column_number, input, kind, value, \
            revision, updated_by_actor_id, format, style, display, conditional) \
         SELECT $3, $4, tab.new_id, cell.row_number, cell.column_number, cell.input, \
                cell.kind, cell.value, 1, $5, cell.format, cell.style, cell.display, \
                CASE WHEN $6 THEN cell.conditional END \
         FROM {TABS} JOIN sheet_cells cell ON cell.tab_id = tab.old_id \
         WHERE ($6 OR left(cell.input, 1) <> '=') \
           AND ($7::uuid[] IS NULL \
                OR (cell.tab_id, cell.row_number, cell.column_number) IN ( \
                    SELECT * FROM unnest($7::uuid[], $8::int[], $9::int[])))"
    ))
    .bind(&old_tabs)
    .bind(&new_tabs)
    .bind(to)
    .bind(copy)
    .bind(by)
    .bind(whole)
    .bind(only_columns.as_ref().map(|columns| &columns.0))
    .bind(only_columns.as_ref().map(|columns| &columns.1))
    .bind(only_columns.as_ref().map(|columns| &columns.2))
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if whole {
        for statement in [
            format!(
                "INSERT INTO sheet_named_ranges \
                   (id, workspace_id, space_id, sheet_id, tab_id, name, first_row, last_row, \
                    first_column, last_column, created_by_actor_id) \
                 SELECT gen_random_uuid(), named.workspace_id, $3, $4, tab.new_id, named.name, \
                        named.first_row, named.last_row, named.first_column, \
                        named.last_column, $5 \
                 FROM {TABS} JOIN sheet_named_ranges named ON named.tab_id = tab.old_id"
            ),
            // Views everyone has, and the copier's own.
            format!(
                "INSERT INTO sheet_views \
                   (id, workspace_id, space_id, sheet_id, tab_id, name, owner_actor_id, \
                    filters, sort, hidden_columns, created_by_actor_id) \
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
        // A chart names what it reads by a range's name or a tab's, so it
        // reads the copy's.
        sqlx::query(
            "INSERT INTO sheet_charts \
               (id, workspace_id, space_id, sheet_id, title, style, source, position, \
                created_by_actor_id, summary) \
             SELECT gen_random_uuid(), chart.workspace_id, $2, $3, chart.title, chart.style, \
                    chart.source, chart.position, $4, chart.summary \
             FROM sheet_charts chart WHERE chart.sheet_id = $1",
        )
        .bind(sheet_id)
        .bind(to)
        .bind(copy)
        .bind(by)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
    } else {
        values(
            tx,
            sheet_id,
            (&old_tabs, &new_tabs),
            only.as_ref(),
            to,
            copy,
            by,
        )
        .await?;
        // What search finds in the copy is the copy's own text.
        sqlx::query("UPDATE sheets SET text_content = sheet_text_content(id) WHERE id = $1")
            .bind(copy)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
    }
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

/// Puts each formula's cell in the copy as the value it had: what someone
/// would type for the cell to hold that value itself, with the cell's look.
async fn values(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
    (old_tabs, new_tabs): (&[Uuid], &[Uuid]),
    only: Option<&HashSet<(Uuid, i32, i32)>>,
    to: Uuid,
    copy: Uuid,
    by: Uuid,
) -> Result<(), OpError> {
    let computed = super::cells(&mut **tx, sheet_id)
        .await?
        .into_iter()
        .filter(|cell| cell.input.starts_with('='))
        .filter(|cell| {
            only.is_none_or(|only| {
                only.contains(&(cell.tab_id, cell.row_number, cell.column_number))
            })
        })
        .collect::<Vec<_>>();
    if computed.is_empty() {
        return Ok(());
    }
    let literals =
        engine::literals(computed.iter().map(super::StoredCell::value)).map_err(|error| {
            OpError::Invalid {
                field: Cow::Borrowed("token"),
                message: Cow::Owned(error.message),
            }
        })?;
    let (mut tabs, mut rows, mut columns, mut inputs) = (vec![], vec![], vec![], vec![]);
    for (cell, literal) in computed.iter().zip(literals) {
        let Some(at) = old_tabs.iter().position(|tab| *tab == cell.tab_id) else {
            continue;
        };
        tabs.push(new_tabs[at]);
        rows.push(cell.row_number);
        columns.push(cell.column_number);
        inputs.push(literal);
    }
    // The value, format, look and shown text come from the original's cell.
    sqlx::query(
        "INSERT INTO sheet_cells \
           (project_id, sheet_id, tab_id, row_number, column_number, input, kind, value, \
            revision, updated_by_actor_id, format, style, display) \
         SELECT $1, $2, made.tab_id, made.row_number, made.column_number, made.input, \
                CASE WHEN made.input = '' THEN 'empty' ELSE cell.kind END, \
                CASE WHEN made.input = '' THEN 'null'::jsonb ELSE cell.value END, \
                1, $3, cell.format, cell.style, \
                CASE WHEN made.input <> '' THEN cell.display END \
         FROM unnest($4::uuid[], $5::int[], $6::int[], $7::text[], $8::uuid[]) \
              AS made(tab_id, row_number, column_number, input, old_tab) \
         JOIN sheet_cells cell ON cell.tab_id = made.old_tab \
          AND cell.row_number = made.row_number AND cell.column_number = made.column_number \
         WHERE made.input <> '' OR cell.format IS NOT NULL OR cell.style IS NOT NULL",
    )
    .bind(to)
    .bind(copy)
    .bind(by)
    .bind(&tabs)
    .bind(&rows)
    .bind(&columns)
    .bind(&inputs)
    .bind(
        computed
            .iter()
            .filter(|cell| old_tabs.contains(&cell.tab_id))
            .map(|cell| cell.tab_id)
            .collect::<Vec<_>>(),
    )
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}
