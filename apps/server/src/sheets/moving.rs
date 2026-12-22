//! Moving a sheet to another space (AWD-340, `doc_move` with toSpaceId).
//! The sheet keeps its id, tabs, cells, versions, views, named ranges,
//! charts and comments; access is the new space's from the moment the move
//! commits. Links, embeds and artifact bindings name it by id and keep
//! reading it for whoever can see it where it is now.

use std::borrow::Cow;

use uuid::Uuid;

use crate::{error::AppError, ops::OpError};

/// Moves the sheet to `to`. The caller has checked both ends.
pub(crate) async fn to_space(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
    to: Uuid,
    by: Uuid,
) -> Result<(), OpError> {
    let (name, archived, from, revision) = sqlx::query_as::<_, (String, bool, Uuid, i64)>(
        "SELECT name, archived_at IS NOT NULL, project_id, revision FROM sheets \
         WHERE id = $1 FOR UPDATE",
    )
    .bind(sheet_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That sheet"))?;
    if archived {
        return Err(OpError::invalid(
            "id",
            "That sheet is archived. Bring it back first.",
        ));
    }
    // A space keeps so many sheets (the list shows no more), however one
    // gets there: made, copied or moved in.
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
    let clash = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM sheets there \
         WHERE there.project_id = $1 AND lower(there.name) = lower($2) \
           AND there.archived_at IS NULL)",
    )
    .bind(to)
    .bind(&name)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if clash {
        return Err(OpError::invalid(
            "toSpaceId",
            "That space already has a sheet with this name. Rename one of them first.",
        ));
    }
    // Its tabs, cells, revisions, views, ranges, charts and snapshots follow
    // by their keys (ON UPDATE CASCADE).
    sqlx::query(
        "UPDATE sheets SET project_id = $2, updated_by_actor_id = $3, updated_at = now() \
         WHERE id = $1",
    )
    .bind(sheet_id)
    .bind(to)
    .bind(by)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    crate::discussion::follow(tx, crate::discussion::SubjectKind::Sheet, sheet_id, to).await?;
    crate::memory::page_move::follow_space(tx, "sheet", sheet_id, to).await?;
    // Whoever has the sheet open, and the sheet lists of both spaces, hear
    // that it changed: a read by its old address then says where it went.
    for place in [from, to] {
        crate::events::notice::sheet_updated(tx, place, sheet_id, revision).await?;
    }
    Ok(())
}
