//! Moving a whiteboard to another space (AWD-340, `doc_move` with
//! toSpaceId). The board keeps its id, elements, images, versions and
//! comments; access is the new space's from the moment the move commits.

use uuid::Uuid;

use crate::{error::AppError, ops::OpError};

/// Moves the board to `to`. The caller has checked both ends.
pub(crate) async fn to_space(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    whiteboard_id: Uuid,
    to: Uuid,
    by: Uuid,
) -> Result<(), OpError> {
    let moved = sqlx::query_scalar::<_, Uuid>(
        "UPDATE whiteboards SET project_id = $2, updated_by_actor_id = $3, updated_at = now() \
         WHERE id = $1 AND deleted_at IS NULL AND NOT is_template RETURNING id",
    )
    .bind(whiteboard_id)
    .bind(to)
    .bind(by)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if moved.is_none() {
        return Err(OpError::not_found("That whiteboard"));
    }
    crate::discussion::follow(
        tx,
        crate::discussion::SubjectKind::Whiteboard,
        whiteboard_id,
        to,
    )
    .await?;
    crate::memory::page_move::follow_space(tx, "whiteboard", whiteboard_id, to).await?;
    Ok(())
}
