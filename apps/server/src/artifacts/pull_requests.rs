//! An artifact on a pull request (AWD-371): a design written as one HTML
//! file ([`super::single_file`]) and put beside the pull request's
//! conversation on its code host, so a reviewer sees it without an account
//! here. The copy there is a snapshot of one design; putting it there again
//! makes a new version of the same one.
//!
//! The code host is asked with no transaction open. A call that is lost
//! after it and made again puts the same design under the same name, so it
//! is never there twice.

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    code_host::{ops::PullRequestGet, pull_request_by_url},
    error::AppError,
    ops::{OpError, Operation as _},
};

/// A pull request an artifact is on.
#[derive(Clone, Debug, FromRow, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactOnPullRequest")]
pub struct OnPullRequest {
    /// The repository, as owner/name.
    pub repository: String,
    /// The pull request's number.
    pub number: i64,
    /// Where the artifact opens there.
    pub url: String,
    /// The design it shows there.
    pub revision: i32,
    /// The commit it is tied to there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub published_by_name: String,
    pub published_at: String,
}

/// Of `spaces`, the ones whose code `viewer` may see: their role there
/// shows it, and Code is on.
async fn showing_code(
    connection: &mut PgConnection,
    viewer: Uuid,
    spaces: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    let mut showing = Vec::new();
    for space in crate::search::projects_allowing_on(
        &mut *connection,
        viewer,
        spaces,
        crate::policy::Permission::CodeView,
    )
    .await?
    {
        if crate::modules::state::for_project(connection, space, viewer)
            .await?
            .is_some_and(|on| on.contains(PullRequestGet::MODULE))
        {
            showing.push(space);
        }
    }
    Ok(showing)
}

/// The pull requests an artifact is on that `viewer` may know of: ones of
/// repositories in a space whose code they see, and never one a private
/// thread's run opened that they can't see.
pub(crate) async fn of(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<OnPullRequest>, AppError> {
    let spaces = sqlx::query_scalar::<_, Uuid>(
        "SELECT DISTINCT repository.project_id FROM artifact_pull_requests placed \
         JOIN repositories repository ON repository.id = placed.repository_id \
         WHERE placed.artifact_id = $1",
    )
    .bind(artifact_id)
    .fetch_all(&mut *connection)
    .await?;
    if spaces.is_empty() {
        return Ok(Vec::new());
    }
    let spaces = showing_code(connection, viewer, &spaces).await?;
    let publisher = super::name_sql("placed.workspace_id", "placed.published_by_actor_id");
    Ok(sqlx::query_as::<_, OnPullRequest>(&format!(
        "SELECT repository.owner || '/' || repository.name AS repository, \
                placed.pull_request_number AS number, placed.url, placed.revision, \
                placed.commit_sha AS commit, {publisher} AS published_by_name, \
                to_char(placed.published_at AT TIME ZONE 'UTC', {}) AS published_at \
         FROM artifact_pull_requests placed \
         JOIN repositories repository ON repository.id = placed.repository_id \
         LEFT JOIN github_pull_requests known \
           ON known.repository_id = placed.repository_id \
          AND known.pull_request_number = placed.pull_request_number \
         WHERE placed.artifact_id = $1 AND repository.project_id = ANY($3) \
           AND (known.id IS NULL OR pull_request_visible_to(known.id, $2)) \
         ORDER BY placed.published_at DESC LIMIT 50",
        super::TIMESTAMP
    ))
    .bind(artifact_id)
    .bind(viewer)
    .bind(&spaces)
    .fetch_all(connection)
    .await?)
}

/// A pull request someone named, found among the repositories they reach.
#[derive(Debug, FromRow)]
pub(crate) struct Named {
    /// The space its repository is connected in.
    pub(crate) space_id: Uuid,
    pub(crate) repository_id: Uuid,
    pub(crate) number: i64,
}

/// Finds the pull request `named` (its id here, or its address on the code
/// host) in the workspace. The artifact's own space comes first when
/// several have its repository. A pull request the space hasn't read yet is
/// found by its address; one `viewer` can't see isn't.
pub(crate) async fn find(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    space_id: Uuid,
    viewer: Uuid,
    named: &str,
) -> Result<Named, OpError> {
    let named = named.trim();
    let (id, full_name, number, code_host) = match Uuid::parse_str(named) {
        Ok(id) => (Some(id), None, None, None),
        Err(_) => {
            let Some((repository, number)) = pull_request_by_url(named) else {
                return Err(OpError::invalid(
                    "pullRequest",
                    "Pass the pull request's address on its code host, or its id from \
                     pull_request_list.",
                ));
            };
            (
                None,
                Some(repository.full_name),
                Some(number),
                Some(repository.code_host),
            )
        }
    };
    let found = sqlx::query_as::<_, Named>(
        "SELECT repository.project_id AS space_id, repository.id AS repository_id, \
                COALESCE($4, known.pull_request_number) AS number \
         FROM repositories repository \
         JOIN projects space ON space.id = repository.project_id \
         LEFT JOIN github_pull_requests known \
           ON known.repository_id = repository.id \
          AND (known.id = $3 OR known.pull_request_number = $4) \
         WHERE space.organization_id = $1 AND space_readable_by(space.id, $6) \
           AND repository.archived_at IS NULL \
           AND CASE WHEN $3::uuid IS NOT NULL THEN known.id IS NOT NULL \
                    ELSE repository.code_host = $7 \
                         AND lower(repository.owner || '/' || repository.name) = lower($5) END \
           AND (known.id IS NULL OR pull_request_visible_to(known.id, $6)) \
         ORDER BY space.id = $2 DESC, repository.id LIMIT 50",
    )
    .bind(workspace_id)
    .bind(space_id)
    .bind(id)
    .bind(number)
    .bind(full_name)
    .bind(viewer)
    .bind(code_host)
    .fetch_all(&mut *connection)
    .await
    .map_err(AppError::from)?;
    let spaces = found.iter().map(|at| at.space_id).collect::<Vec<_>>();
    let showing = showing_code(connection, viewer, &spaces).await?;
    found
        .into_iter()
        .find(|at| showing.contains(&at.space_id))
        .ok_or(OpError::invalid(
            "pullRequest",
            "No repository you can see here has that pull request. Check the link, and that its \
             repository is connected to a space whose code you can see.",
        ))
}

/// What the code host knows the artifact by on a pull request: the name it
/// was first put there under, or one made from its title now. The end of
/// the artifact's id keeps two with one title apart.
pub(crate) async fn name_on(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    title: &str,
    at: &Named,
) -> Result<String, AppError> {
    let kept = sqlx::query_scalar::<_, String>(
        "SELECT name FROM artifact_pull_requests \
         WHERE artifact_id = $1 AND repository_id = $2 AND pull_request_number = $3",
    )
    .bind(artifact_id)
    .bind(at.repository_id)
    .bind(at.number)
    .fetch_optional(connection)
    .await?;
    Ok(kept.unwrap_or_else(|| name_for(title, artifact_id)))
}

/// Letters and digits with single spaces between, which every code host
/// takes as a name.
fn name_for(title: &str, artifact_id: Uuid) -> String {
    let plain = title
        .chars()
        .map(|letter| {
            if letter.is_alphanumeric() {
                letter
            } else {
                ' '
            }
        })
        .take(100)
        .collect::<String>();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let id = artifact_id.simple().to_string();
    let words = if words.is_empty() { "Artifact" } else { &words };
    format!("{words} {}", &id[id.len() - 6..])
}

/// Where an artifact is on a pull request now.
pub(crate) struct Placed<'a> {
    pub(crate) workspace_id: Uuid,
    pub(crate) artifact_id: Uuid,
    pub(crate) at: &'a Named,
    pub(crate) name: &'a str,
    pub(crate) revision: i32,
    pub(crate) commit: Option<&'a str>,
    pub(crate) external_number: i64,
    pub(crate) url: &'a str,
    pub(crate) actor: Uuid,
}

/// Keeps where the artifact is on the pull request.
pub(crate) async fn keep(
    connection: &mut PgConnection,
    placed: Placed<'_>,
) -> Result<(), AppError> {
    // The artifact's space is read as it is now: it may have moved while
    // the code host was asked.
    sqlx::query(
        "INSERT INTO artifact_pull_requests \
           (artifact_id, workspace_id, space_id, repository_id, pull_request_number, name, \
            revision, commit_sha, external_number, url, published_by_actor_id) \
         SELECT artifact.id, $2, artifact.space_id, $3, $4, $5, $6, $7, $8, $9, $10 \
         FROM artifacts artifact WHERE artifact.id = $1 \
         ON CONFLICT (artifact_id, repository_id, pull_request_number) DO UPDATE \
         SET name = EXCLUDED.name, revision = EXCLUDED.revision, \
             commit_sha = EXCLUDED.commit_sha, external_number = EXCLUDED.external_number, \
             url = EXCLUDED.url, published_by_actor_id = EXCLUDED.published_by_actor_id, \
             published_at = now()",
    )
    .bind(placed.artifact_id)
    .bind(placed.workspace_id)
    .bind(placed.at.repository_id)
    .bind(placed.at.number)
    .bind(placed.name)
    .bind(placed.revision)
    .bind(placed.commit)
    .bind(placed.external_number)
    .bind(placed.url)
    .bind(placed.actor)
    .execute(connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_plain_and_tells_two_artifacts_apart() {
        let one = Uuid::parse_str("01a2ba71-554c-7fc0-a119-2e59c20bfd66").expect("id");
        assert_eq!(
            name_for("Before/after: the  “new” nav 🎄", one),
            "Before after the new nav 0bfd66"
        );
        assert_eq!(name_for("🎄", one), "Artifact 0bfd66");
        // A name of digits alone would be read as a number.
        assert_eq!(name_for("2026", one), "2026 0bfd66");
    }
}
