//! Asking what is live: the address a space set for its repository, and the
//! code host for the commits a release brought.

use serde::Deserialize;
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

use super::{NewRelease, commit_sha, leave_unread, read_commits, record, went_back};
use crate::{
    AppState,
    error::AppError,
    github::commits::{BetweenCommits, CommitsUnavailable},
    jobs::{JobContext, JobError},
};

/// The most of an address's answer that is read.
const ANSWER_BYTES: usize = 64 * 1024;
/// The most addresses one pass asks.
const CHECK_BATCH: i64 = 20;

#[derive(Debug, FromRow)]
struct DueSource {
    repository_id: Uuid,
    workspace_id: Uuid,
    space_id: Uuid,
    address: String,
    set_by_account_id: Uuid,
}

/// Asks each address whose time has come, and records a release where the
/// commit it answers with changed. An address that fails is asked less and
/// less often, down to once an hour. The due few are taken before anything is
/// joined to them, so a pass costs the same however many projects there are.
pub async fn check_live(state: &AppState) -> Result<usize, AppError> {
    let due = sqlx::query_as::<_, DueSource>(
        r#"
        WITH asked AS (
            UPDATE code_live_sources source
            SET next_check_at =
                now() + make_interval(mins => LEAST(60, 5 * (1 + source.failures)))
            WHERE source.repository_id IN (
                SELECT repository_id FROM code_live_sources
                WHERE next_check_at <= now()
                ORDER BY next_check_at
                LIMIT $1
                FOR UPDATE SKIP LOCKED
            )
            RETURNING source.repository_id, source.workspace_id, source.space_id,
                      source.address, source.set_by_account_id
        )
        SELECT asked.* FROM asked
        JOIN repositories repository ON repository.id = asked.repository_id
        JOIN projects space ON space.id = asked.space_id
        WHERE repository.enabled AND repository.archived_at IS NULL
          AND space.archived_at IS NULL
        "#,
    )
    .bind(CHECK_BATCH)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    for source in &due {
        let answer = ask(state, &source.address).await;
        let recorded = crate::tenancy::scoped(
            crate::tenancy::Tenancy::Workspace {
                account: None,
                workspace: source.workspace_id,
            },
            note(state, source, answer),
        )
        .await;
        if let Err(error) = recorded {
            crate::jobs::row_failed(&state.pool, super::CHECK_KIND, source.repository_id, error)
                .await?;
        }
    }
    Ok(due.len())
}

/// Writes down what an address answered.
async fn note(
    state: &AppState,
    source: &DueSource,
    answer: Result<String, &'static str>,
) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let failure = answer.as_ref().err().copied();
    // The address may have been changed or removed while it was asked.
    let kept = sqlx::query(
        "UPDATE code_live_sources \
         SET checked_at = now(), failure = $3, \
             failures = CASE WHEN $3::text IS NULL THEN 0 ELSE failures + 1 END \
         WHERE repository_id = $1 AND address = $2",
    )
    .bind(source.repository_id)
    .bind(&source.address)
    .bind(failure)
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if let (1, Ok(commit)) = (kept, answer) {
        record(
            &mut transaction,
            &NewRelease {
                workspace_id: source.workspace_id,
                space_id: source.space_id,
                repository_id: Some(source.repository_id),
                commit: Some(commit),
                name: None,
                from_address: true,
                account_id: source.set_by_account_id,
            },
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// The commit an address says is running, or why it didn't say.
pub(super) async fn ask(state: &AppState, address: &str) -> Result<String, &'static str> {
    let (url, client) =
        crate::outbound::webhook_client(address, &state.config.webhook_trusted_origins)
            .await
            .map_err(|_| "unreachable")?;
    let mut response = client
        .get(url)
        .header("accept", "application/json, text/plain")
        .send()
        .await
        .map_err(|_| "unreachable")?;
    if !response.status().is_success() {
        return Err("refused");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "unreachable")? {
        if bytes.len() + chunk.len() > ANSWER_BYTES {
            return Err("no_commit");
        }
        bytes.extend_from_slice(&chunk);
    }
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(commit_in)
        .ok_or("no_commit")
}

/// The commit in an answer: the whole of a plain one, or a field of a JSON
/// one that is named for it, at the top or one level down.
fn commit_in(answer: &str) -> Option<String> {
    const NAMES: [&str; 8] = [
        "commit",
        "commitSha",
        "commit_sha",
        "gitCommit",
        "git_commit",
        "gitSha",
        "sha",
        "revision",
    ];
    let named = |value: &Value| {
        NAMES
            .iter()
            .find_map(|name| value.get(name).and_then(Value::as_str).and_then(commit_sha))
    };
    match serde_json::from_str::<Value>(answer) {
        Ok(value @ Value::Object(_)) => named(&value).or_else(|| {
            value
                .as_object()
                .into_iter()
                .flat_map(|fields| fields.values())
                .find_map(named)
        }),
        Ok(Value::String(commit)) => commit_sha(&commit),
        _ => commit_sha(answer),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadPayload {
    release_id: Uuid,
}

/// Reads the commits a release brought from the code host and holds the
/// tasks they name. A code host that doesn't answer is asked again a few
/// times; then the release says its commits weren't read.
pub(super) async fn read(context: JobContext) -> Result<(), JobError> {
    let state = &context.state;
    let ReadPayload { release_id } = context.job.payload_as()?;
    let Some((space_id, repository_id, commit, previous)) =
        sqlx::query_as::<_, (Uuid, Uuid, String, Option<String>)>(
            "SELECT space_id, repository_id, commit_sha, previous_sha FROM code_releases \
             WHERE id = $1 AND commits = 'reading' \
               AND repository_id IS NOT NULL AND commit_sha IS NOT NULL",
        )
        .bind(release_id)
        .fetch_optional(crate::db::scoped(&state.pool))
        .await
        .map_err(AppError::from)?
    else {
        return Ok(());
    };
    let answer = crate::github::commits::between(
        state,
        space_id,
        repository_id,
        previous.as_deref(),
        &commit,
    )
    .await?;
    let because = match answer {
        Ok(BetweenCommits::Newer(commits)) => {
            let mut transaction = crate::db::scoped_tx(&state.pool)
                .await
                .map_err(AppError::from)?;
            read_commits(&mut transaction, release_id, &commits).await?;
            transaction.commit().await.map_err(AppError::from)?;
            return Ok(());
        }
        Ok(BetweenCommits::Older) => {
            let mut transaction = crate::db::scoped_tx(&state.pool)
                .await
                .map_err(AppError::from)?;
            went_back(&mut transaction, release_id).await?;
            transaction.commit().await.map_err(AppError::from)?;
            return Ok(());
        }
        Err(CommitsUnavailable::NotConnected) => "not_connected",
        Err(CommitsUnavailable::NoAnswer) => {
            if context.job.attempts < context.job.max_attempts {
                return Err(JobError::retry("the code host didn't answer for a release"));
            }
            "no_answer"
        }
    };
    let mut transaction = crate::db::scoped_tx(&state.pool)
        .await
        .map_err(AppError::from)?;
    leave_unread(&mut transaction, release_id, because).await?;
    transaction.commit().await.map_err(AppError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::commit_in;

    #[test]
    fn a_commit_is_read_from_the_usual_answers() {
        let sha = "38821231279bdfb397e336a70073d6ba03b5cd41";
        for answer in [
            format!("{sha}\n"),
            format!("\"{sha}\""),
            format!(r#"{{"version":"0.0.1","commit":"{sha}"}}"#),
            format!(r#"{{"status":"ok","build":{{"revision":"{sha}"}}}}"#),
        ] {
            assert_eq!(commit_in(&answer).as_deref(), Some(sha), "{answer}");
        }
        for answer in [
            "<!doctype html>",
            "{}",
            r#"{"commit":"main"}"#,
            "[]",
            "12345678901",
        ] {
            // A bare number is JSON, but seven digits or more could be a
            // shortened commit written as plain text.
            let expected = answer.bytes().all(|byte| byte.is_ascii_digit());
            assert_eq!(commit_in(answer).is_some(), expected, "{answer}");
        }
    }
}
