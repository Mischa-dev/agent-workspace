//! AWD-282: a workflow run that finished on GitHub, for the accounts that
//! watch its workflow (`code_host::watches`).
//!
//! GitHub says so with a signed `workflow_run` webhook, action `completed`.
//! The webhook is only the signal: the job it queues asks GitHub for that
//! exact attempt again (run id and attempt number) and tells nobody until
//! the answer says the same attempt of the same run, in the same
//! repository and workflow, is finished. The conclusion and head a watcher
//! is told are the ones GitHub answered with. A run of a workflow nobody
//! watches is dropped before GitHub is asked anything.
//!
//! Told once: the attempt is recorded under its repository, run and attempt
//! number, so GitHub delivering it again changes nothing, while a re-run of
//! the same commit (the same run, a higher attempt) is another result.
//! Nothing here starts, re-runs, merges or deploys anything: a wake says
//! what happened.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

use super::{
    GITHUB_JOB_LEASE, GitHubClient, GitHubError, InstallationToken, InstallationTokenScope,
    decode_response, github_headers, map_github_error,
};
use crate::{
    AppState,
    code_host::watches::{self, FinishedRun},
    error::AppError,
};

/// A workflow run attempt as GitHub answers for it.
#[derive(Debug, Deserialize)]
pub(super) struct GitHubWorkflowRun {
    id: u64,
    run_attempt: Option<u32>,
    status: Option<String>,
    conclusion: Option<String>,
    head_sha: String,
    path: String,
    html_url: String,
    updated_at: String,
    repository: GitHubRunRepository,
}

#[derive(Debug, Deserialize)]
struct GitHubRunRepository {
    id: u64,
}

impl GitHubClient {
    /// One attempt of one workflow run, by its numbers.
    async fn workflow_run_attempt(
        &self,
        token: &InstallationToken,
        owner: &str,
        repository: &str,
        run_id: u64,
        attempt: u32,
    ) -> Result<GitHubWorkflowRun, GitHubError> {
        let mut url =
            reqwest::Url::parse(&self.config.api_base_url).map_err(|_| GitHubError::Response)?;
        url.path_segments_mut()
            .map_err(|_| GitHubError::Response)?
            .extend([
                "repos",
                owner,
                repository,
                "actions",
                "runs",
                &run_id.to_string(),
                "attempts",
                &attempt.to_string(),
            ]);
        decode_response(
            self.http
                .get(url)
                .headers(github_headers(token.expose())?)
                .send()
                .await
                .map_err(|_| GitHubError::Http)?,
        )
        .await
    }
}

/// The run a webhook named: which attempt of which run, of which workflow.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Named {
    run_id: u64,
    attempt: u32,
    workflow_path: String,
}

impl Named {
    /// From the job's payload (`bounded_job_payload`).
    fn from_payload(payload: &Value) -> Option<Self> {
        let run_id = payload
            .get("run_id")
            .and_then(Value::as_u64)
            .filter(|id| *id > 0 && i64::try_from(*id).is_ok())?;
        let attempt = payload
            .get("run_attempt")
            .and_then(Value::as_u64)
            .and_then(|attempt| u32::try_from(attempt).ok())
            .filter(|attempt| (1..=100_000).contains(attempt))?;
        let workflow_path = payload
            .get("workflow_path")
            .and_then(Value::as_str)
            .map(watches::workflow_file)
            .filter(|path| !path.is_empty() && path.chars().count() <= 255)?
            .to_owned();
        Some(Self {
            run_id,
            attempt,
            workflow_path,
        })
    }
}

/// Why GitHub's answer can't be told to anyone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Unverified {
    /// It isn't the attempt, run, repository or workflow the webhook named,
    /// or a field of it isn't what GitHub documents.
    Mismatch,
    /// GitHub says this attempt hasn't finished.
    Unfinished,
}

/// The finished attempt, if GitHub's answer is the attempt the webhook
/// named and it has ended. Everything kept comes from the answer.
fn verified(
    named: &Named,
    github_repository_id: u64,
    run: &GitHubWorkflowRun,
) -> Result<(String, String, String, DateTime<Utc>), Unverified> {
    if run.id != named.run_id
        || run.run_attempt != Some(named.attempt)
        || run.repository.id != github_repository_id
        || watches::workflow_file(&run.path) != named.workflow_path
    {
        return Err(Unverified::Mismatch);
    }
    if run.status.as_deref() != Some("completed") {
        return Err(Unverified::Unfinished);
    }
    let conclusion = run
        .conclusion
        .as_deref()
        .filter(|conclusion| {
            matches!(
                *conclusion,
                "success"
                    | "failure"
                    | "cancelled"
                    | "timed_out"
                    | "action_required"
                    | "neutral"
                    | "skipped"
                    | "stale"
                    | "startup_failure"
            )
        })
        .ok_or(Unverified::Mismatch)?;
    if run.head_sha.len() != 40
        || !run
            .head_sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        || !run.html_url.starts_with("https://github.com/")
        || run.html_url.len() > 2048
        || run.html_url.chars().any(char::is_control)
    {
        return Err(Unverified::Mismatch);
    }
    let finished_at = DateTime::parse_from_rfc3339(&run.updated_at)
        .map_err(|_| Unverified::Mismatch)?
        .with_timezone(&Utc);
    Ok((
        conclusion.to_owned(),
        run.head_sha.clone(),
        run.html_url.clone(),
        finished_at,
    ))
}

#[derive(Debug, FromRow)]
pub(super) struct ClaimedWorkflowRunJob {
    pub(super) job_id: Uuid,
    pub(super) claim_id: Uuid,
    attempts: i32,
    max_attempts: i32,
    webhook_delivery_id: Option<Uuid>,
    installation_id: i64,
    github_repository_id: i64,
    owner: String,
    repository_name: String,
    payload: Value,
    scope_available: bool,
}

pub(super) async fn claim(state: &AppState) -> Result<Option<ClaimedWorkflowRunJob>, AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let claim_id = Uuid::now_v7();
    let job = sqlx::query_as::<_, ClaimedWorkflowRunJob>(
        r#"
        SELECT job.id AS job_id, $1::uuid AS claim_id,
               job.attempts + 1 AS attempts, job.max_attempts,
               job.webhook_delivery_id,
               installation.installation_id,
               COALESCE(repository.github_repository_id, 0) AS github_repository_id,
               repository.owner, repository.name AS repository_name,
               job.payload,
               COALESCE(installation.enabled
                   AND installation.state = 'available'
                   AND access.access_state = 'selected'
                   AND access.github_repository_id = repository.github_repository_id
                   AND repository.enabled
                   AND repository.archived_at IS NULL, false)
                   AS scope_available
        FROM github_jobs job
        JOIN github_installations installation
          ON installation.project_id = job.project_id
         AND installation.id = job.github_installation_id
        JOIN repositories repository
          ON repository.project_id = job.project_id
         AND repository.id = job.repository_id
        LEFT JOIN github_installation_repositories access
          ON access.project_id = job.project_id
         AND access.github_installation_id = installation.id
         AND access.repository_id = repository.id
        WHERE job.kind = 'workflow_run_sync'
          AND job.state IN ('queued', 'failed')
          AND job.next_attempt_at <= now()
          AND job.attempts < job.max_attempts
        ORDER BY job.next_attempt_at, job.created_at, job.id
        FOR UPDATE OF job SKIP LOCKED
        LIMIT 1
        "#,
    )
    .bind(claim_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(job) = job else {
        transaction.commit().await?;
        return Ok(None);
    };
    let updated = sqlx::query(
        r#"
        UPDATE github_jobs
        SET state = 'running', attempts = attempts + 1,
            lease_owner = $2,
            lease_expires_at = now() + make_interval(secs => $3),
            failure_category = NULL, updated_at = now()
        WHERE id = $1 AND state IN ('queued', 'failed')
        "#,
    )
    .bind(job.job_id)
    .bind(claim_id)
    .bind(GITHUB_JOB_LEASE.as_secs_f64())
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict("github_job", "claim_lost"));
    }
    if let Some(delivery_id) = job.webhook_delivery_id {
        sqlx::query(
            "UPDATE github_webhook_deliveries SET state = 'processing', failure_category = NULL, processed_at = NULL, updated_at = now() WHERE id = $1",
        )
        .bind(delivery_id)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(Some(job))
}

pub(super) async fn process(state: &AppState, job: &ClaimedWorkflowRunJob) -> Result<(), AppError> {
    if !job.scope_available {
        return fail(state, job, "workflow_run_scope_unavailable", true).await;
    }
    let Some(named) = Named::from_payload(&job.payload) else {
        return fail(state, job, "workflow_run_payload_invalid", true).await;
    };
    // The run is told wherever this repository is connected through this
    // installation and someone watches the workflow: GitHub reports it
    // once, and the job stands for one of those spaces only. Nobody
    // watching anywhere: done, and GitHub isn't asked.
    let (installation, repository) = (job.installation_id, job.github_repository_id);
    let path = named.workflow_path.clone();
    let copies = crate::db::scoped_one(&state.pool, async |connection| {
        watches::watching_copies(connection, installation, repository, &path).await
    })
    .await?;
    if copies.is_empty() {
        return complete(state, job, Vec::new()).await;
    }
    let Some(config) = state.config.github.as_ref() else {
        return fail(state, job, "github_not_configured", true).await;
    };
    let (Ok(installation_id), Ok(github_repository_id)) = (
        u64::try_from(job.installation_id),
        u64::try_from(job.github_repository_id),
    ) else {
        return fail(state, job, "repository_identity_invalid", true).await;
    };
    let client = GitHubClient::new(config).map_err(map_github_error)?;
    let token = match client
        .installation_token(
            installation_id,
            &[github_repository_id],
            InstallationTokenScope::ActionsRead,
        )
        .await
    {
        Ok(token) => token,
        Err(GitHubError::Scope) => {
            return fail(state, job, "github_scope_incompatible", true).await;
        }
        // Most often the app was not given "Actions: read" on this
        // installation: tried again, and it says so when it gives up.
        Err(_) => {
            return fail(state, job, "actions_read_unavailable", false).await;
        }
    };
    let answer = client
        .workflow_run_attempt(
            &token,
            &job.owner,
            &job.repository_name,
            named.run_id,
            named.attempt,
        )
        .await;
    drop(token);
    let Ok(run) = answer else {
        return fail(state, job, "workflow_run_fetch_failed", false).await;
    };
    let (conclusion, head_sha, url, finished_at) =
        match verified(&named, github_repository_id, &run) {
            Ok(finished) => finished,
            // Asked too soon: the next try asks again.
            Err(Unverified::Unfinished) => {
                return fail(state, job, "workflow_run_not_finished", false).await;
            }
            Err(Unverified::Mismatch) => {
                return fail(state, job, "workflow_run_mismatch", true).await;
            }
        };
    let (Ok(external_run_id), Ok(run_attempt)) =
        (i64::try_from(named.run_id), i32::try_from(named.attempt))
    else {
        return fail(state, job, "workflow_run_payload_invalid", true).await;
    };
    let finished = copies
        .into_iter()
        .map(|(space_id, repository_id)| FinishedRun {
            space_id,
            repository_id,
            external_run_id,
            run_attempt,
            workflow_path: named.workflow_path.clone(),
            head_sha: head_sha.clone(),
            conclusion: conclusion.clone(),
            url: url.clone(),
            finished_at,
        })
        .collect();
    complete(state, job, finished).await
}

/// Ends the job, and with a verified attempt records it in each space
/// that watches it and wakes the watchers, all in the same transaction.
async fn complete(
    state: &AppState,
    job: &ClaimedWorkflowRunJob,
    finished: Vec<FinishedRun>,
) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let updated = sqlx::query(
        r#"
        UPDATE github_jobs
        SET state = 'completed', lease_owner = NULL, lease_expires_at = NULL,
            failure_category = NULL, completed_at = now(), updated_at = now()
        WHERE id = $1 AND state = 'running' AND lease_owner = $2
        "#,
    )
    .bind(job.job_id)
    .bind(job.claim_id)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict("github_job", "lease_lost"));
    }
    if let Some(delivery_id) = job.webhook_delivery_id {
        sqlx::query(
            "UPDATE github_webhook_deliveries SET state = 'processed', failure_category = NULL, processed_at = now(), updated_at = now() WHERE id = $1",
        )
        .bind(delivery_id)
        .execute(&mut *transaction)
        .await?;
    }
    for finished in &finished {
        watches::workflow_run_finished(&mut transaction, finished).await?;
    }
    transaction.commit().await?;
    Ok(())
}

pub(super) async fn fail(
    state: &AppState,
    job: &ClaimedWorkflowRunJob,
    category: &'static str,
    terminal: bool,
) -> Result<(), AppError> {
    let exhausted = terminal || job.attempts >= job.max_attempts;
    let next_state = if exhausted { "exhausted" } else { "failed" };
    let backoff_seconds = i64::from(job.attempts.clamp(1, 6)).pow(2).min(60);
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let updated = sqlx::query(
        r#"
        UPDATE github_jobs
        SET state = $3, lease_owner = NULL, lease_expires_at = NULL,
            failure_category = $4,
            next_attempt_at = now() + make_interval(secs => $5),
            updated_at = now()
        WHERE id = $1 AND state = 'running' AND lease_owner = $2
        "#,
    )
    .bind(job.job_id)
    .bind(job.claim_id)
    .bind(next_state)
    .bind(category)
    .bind(backoff_seconds as f64)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Conflict("github_job", "lease_lost"));
    }
    if let Some(delivery_id) = job.webhook_delivery_id {
        sqlx::query(
            "UPDATE github_webhook_deliveries SET state = $2, failure_category = $3, processed_at = NULL, updated_at = now() WHERE id = $1",
        )
        .bind(delivery_id)
        .bind(next_state)
        .bind(category)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const REPOSITORY: u64 = 7_001;
    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    fn named() -> Named {
        Named {
            run_id: 9_100,
            attempt: 2,
            workflow_path: ".github/workflows/release.yml".to_owned(),
        }
    }

    fn answer(change: impl FnOnce(&mut Value)) -> GitHubWorkflowRun {
        let mut run = json!({
            "id": 9_100,
            "run_attempt": 2,
            "status": "completed",
            "conclusion": "success",
            "head_sha": HEAD,
            "path": ".github/workflows/release.yml",
            "html_url": "https://github.com/acme/app/actions/runs/9100/attempts/2",
            "updated_at": "2026-12-12T10:00:00Z",
            "repository": { "id": REPOSITORY },
        });
        change(&mut run);
        serde_json::from_value(run).expect("a workflow run")
    }

    #[test]
    fn the_job_names_the_run_the_webhook_named() {
        let payload = json!({
            "action": "completed",
            "run_id": 9_100,
            "run_attempt": 2,
            "workflow_path": ".github/workflows/release.yml",
            "head_sha": HEAD,
            "conclusion": "failure",
        });
        assert_eq!(Named::from_payload(&payload), Some(named()));
        for missing in ["run_id", "run_attempt", "workflow_path"] {
            let mut payload = payload.clone();
            payload.as_object_mut().expect("object").remove(missing);
            assert_eq!(Named::from_payload(&payload), None, "without {missing}");
        }
        for (field, bad) in [
            ("run_id", json!(0)),
            ("run_id", json!("9100")),
            ("run_attempt", json!(0)),
            ("run_attempt", json!(-1)),
            ("workflow_path", json!("")),
        ] {
            let mut payload = payload.clone();
            payload[field] = bad.clone();
            assert_eq!(Named::from_payload(&payload), None, "{field} = {bad}");
        }
    }

    /// What is told comes from GitHub's answer for that attempt: its
    /// conclusion, head and time.
    #[test]
    fn a_finished_attempt_is_told_as_github_answered() {
        let (conclusion, head, url, finished_at) =
            verified(&named(), REPOSITORY, &answer(|_| {})).expect("verified");
        assert_eq!(conclusion, "success");
        assert_eq!(head, HEAD);
        assert!(url.ends_with("/attempts/2"));
        assert_eq!(finished_at.to_rfc3339(), "2026-12-12T10:00:00+00:00");
        let failed = verified(
            &named(),
            REPOSITORY,
            &answer(|run| run["conclusion"] = json!("failure")),
        )
        .expect("a failure is a result too");
        assert_eq!(failed.0, "failure");
    }

    /// Another attempt, run, repository or workflow than the one named is
    /// never told as it; neither is anything GitHub doesn't document.
    #[test]
    fn an_answer_about_something_else_is_refused() {
        let changes: Vec<(&str, Value)> = vec![
            ("id", json!(9_101)),
            ("run_attempt", json!(1)),
            ("run_attempt", json!(3)),
            ("run_attempt", Value::Null),
            ("path", json!(".github/workflows/ci.yml")),
            ("conclusion", json!("exploded")),
            ("conclusion", Value::Null),
            ("head_sha", json!("abc")),
            ("html_url", json!("https://example.org/run")),
            ("updated_at", json!("yesterday")),
        ];
        for (field, value) in changes {
            let run = answer(|run| run[field] = value.clone());
            assert_eq!(
                verified(&named(), REPOSITORY, &run).err(),
                Some(Unverified::Mismatch),
                "{field} = {value}"
            );
        }
        let elsewhere = answer(|run| run["repository"]["id"] = json!(REPOSITORY + 1));
        assert_eq!(
            verified(&named(), REPOSITORY, &elsewhere).err(),
            Some(Unverified::Mismatch)
        );
    }

    /// A run GitHub says is still going is asked about again, not told.
    #[test]
    fn an_unfinished_attempt_is_not_told() {
        for status in ["in_progress", "queued", "waiting"] {
            let run = answer(|run| {
                run["status"] = json!(status);
                run["conclusion"] = Value::Null;
            });
            assert_eq!(
                verified(&named(), REPOSITORY, &run).err(),
                Some(Unverified::Unfinished),
                "{status}"
            );
        }
    }
}
