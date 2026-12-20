//! A sheet as a link opens it (AWD-340): each tab's values as they show,
//! and nothing from around it. No formulas, comments, history, views,
//! charts or who changed what.

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::engine::Value;
use crate::error::AppError;

/// The most cells one shared view carries; a bigger sheet says it was cut.
const MOST_CELLS: usize = 20_000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedSheet {
    pub id: Uuid,
    pub title: String,
    pub updated_at: String,
    pub tabs: Vec<SharedTab>,
    /// Some cells were left out: the sheet is bigger than a shared view
    /// shows.
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedTab {
    pub name: String,
    /// The last row and column anything is in, from 1; 0 for an empty tab.
    pub rows: i32,
    pub columns: i32,
    pub cells: Vec<SharedCell>,
}

/// One cell with something to show.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedCell {
    /// From 1.
    pub row: i32,
    pub column: i32,
    /// The value as the sheet shows it.
    pub text: String,
    pub numeric: bool,
}

/// The sheet's values. The caller has checked a link may open it
/// (`crate::shared::source`).
pub(crate) async fn view(
    connection: &mut PgConnection,
    sheet_id: Uuid,
    title: String,
    updated_at: String,
) -> Result<SharedSheet, AppError> {
    let mut tabs = super::tabs(&mut *connection, sheet_id)
        .await?
        .into_iter()
        .map(|tab| {
            (
                tab.id,
                SharedTab {
                    name: tab.name,
                    rows: 0,
                    columns: 0,
                    cells: Vec::new(),
                },
            )
        })
        .collect::<Vec<_>>();
    let mut shown = 0usize;
    let mut truncated = false;
    for cell in super::cells(&mut *connection, sheet_id).await? {
        let value = cell.value();
        let text = match cell.display.clone() {
            Some(display) => display,
            None => super::text_of(&value),
        };
        if text.is_empty() {
            continue;
        }
        let Some((_, tab)) = tabs.iter_mut().find(|(id, _)| *id == cell.tab_id) else {
            continue;
        };
        if shown == MOST_CELLS {
            truncated = true;
            break;
        }
        shown += 1;
        tab.rows = tab.rows.max(cell.row_number);
        tab.columns = tab.columns.max(cell.column_number);
        tab.cells.push(SharedCell {
            row: cell.row_number,
            column: cell.column_number,
            text,
            numeric: matches!(value, Value::Number(_)),
        });
    }
    Ok(SharedSheet {
        id: sheet_id,
        title,
        updated_at,
        tabs: tabs.into_iter().map(|(_, tab)| tab).collect(),
        truncated,
    })
}
