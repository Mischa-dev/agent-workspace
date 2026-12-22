//! An artifact as a link opens it (AWD-340): its current design in the
//! viewer frame, and nothing from around it. The design is shown without
//! the workspace behind it: no data it reads, no votes, responses or
//! viewer state, because whoever holds a link is nobody in the workspace.
//! A design that needs those says so itself, as it does for a viewer who
//! can't read its sources.

use serde::Serialize;
use sqlx::PgConnection;
use uuid::Uuid;

use super::{content, host};
use crate::{AppState, error::AppError};

/// The most passes one link holds at a time. Every open makes one, and a
/// public link is opened without signing in, so the rows it can make are
/// bounded; past this the view says it is busy until some run out.
const MOST_PASSES: i64 = 400;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedArtifact {
    pub id: Uuid,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub updated_at: String,
    /// The design shown: the current one when the link was opened.
    pub design: i32,
    /// The address the frame shows. Left out when it can't be shown now
    /// (`unavailable` says why).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_url: Option<String>,
    /// `no_content_site`: this server shows no artifacts. `busy`: the link
    /// is open in too many places at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<&'static str>,
}

/// The artifact's current design. The caller has checked a link may open
/// it (`crate::shared::source`). `link` is the link's row; the pass made
/// here stops with it.
pub(crate) async fn view(
    state: &AppState,
    connection: &mut PgConnection,
    artifact_id: Uuid,
    title: String,
    updated_at: String,
    link: Uuid,
    viewer: Option<Uuid>,
) -> Result<Option<SharedArtifact>, AppError> {
    let Some((summary, design)) = sqlx::query_as::<_, (Option<String>, i32)>(
        "SELECT summary, revision FROM artifacts WHERE id = $1",
    )
    .bind(artifact_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let Some((manifest, _)) = host::design_manifest(connection, artifact_id, design).await? else {
        return Ok(None);
    };
    let open = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifact_view_tickets WHERE shared_by = $1 AND expires_at > now()",
    )
    .bind(link)
    .fetch_one(&mut *connection)
    .await?;
    let (frame_url, unavailable) = if open >= MOST_PASSES {
        (None, Some("busy"))
    } else {
        match content::mint(
            state,
            connection,
            artifact_id,
            design,
            &manifest.entry,
            viewer,
            Some(link),
        )
        .await?
        {
            Some(ticket) => (Some(ticket.url), None),
            None => (None, Some("no_content_site")),
        }
    };
    Ok(Some(SharedArtifact {
        id: artifact_id,
        title,
        summary,
        updated_at,
        design,
        frame_url,
        unavailable,
    }))
}
