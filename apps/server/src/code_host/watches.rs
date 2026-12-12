//! Watches (AWD-281, AWD-282): an account asks to be woken when the checks
//! of a linked pull request change, or when a workflow it names finishes.
//!
//! A watch is its account's own, in one space, for one repository. When
//! what it watches happens, that account alone is told, with an event
//! addressed to it (`pull_request.checks_changed`, `workflow_run.completed`),
//! so it arrives the way a mention or an assignment does: over whichever
//! connection the account hears through, signed, with ids and no text.
//!
//! The two events are different facts and stay apart:
//! - **Checks changed** is the result of a pull request's checks on its
//!   current head turning to failing or passing. One failed check is enough
//!   for failing while others still run (`pending` says so), so it never
//!   means "the build is finished".
//! - **A workflow finished** is one attempt of one run ending, read again
//!   from the code host before anybody is told. A second attempt of the
//!   same run is another event; the same attempt told twice is one.
//!
//! Who may hear is checked twice: the operation that sets a watch needs
//! "See code" in the space, and delivery asks again per event
//! (`delivery_still_relevant`), so a watch whose account lost that role, or
//! whose repository was disconnected, wakes nobody. A wake carries no
//! authority: it says something happened, and what the account may then do
//! is what its role lets it do.

pub mod ops;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    error::AppError,
    events::{self, Audience, NewEvent, catalog},
};

/// The most watches one account holds in a space.
pub const MAX_WATCHES: i64 = 100;

/// What a watch waits for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchKind {
    /// The checks of an open pull request linked to a task or run changed.
    PullRequestChecks,
    /// One run of a workflow ended.
    WorkflowRun,
}

impl WatchKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::PullRequestChecks => "pull_request_checks",
            Self::WorkflowRun => "workflow_run",
        }
    }

    fn parse(key: &str) -> Option<Self> {
        match key {
            "pull_request_checks" => Some(Self::PullRequestChecks),
            "workflow_run" => Some(Self::WorkflowRun),
            _ => None,
        }
    }
}

/// A watch, as its account sees it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WatchView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    #[schemars(with = "String")]
    pub repository_id: Uuid,
    /// The repository as its code host names it: owner/name.
    pub repository: String,
    pub kind: WatchKind,
    /// The event it wakes with: pull_request.checks_changed or
    /// workflow_run.completed.
    pub event: &'static str,
    /// A workflow_run watch's workflow: its file in the repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// The task it is for, when it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub task_id: Option<Uuid>,
    /// Whether the repository's code host reports this to the server now.
    /// False: nothing wakes this watch until notReadyBecause is dealt with.
    pub ready: bool,
    /// Why not, when ready is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_ready_because: Option<&'static str>,
    pub created_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct WatchRow {
    id: Uuid,
    space_id: Uuid,
    repository_id: Uuid,
    owner: String,
    name: String,
    kind: String,
    workflow_path: Option<String>,
    task_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    repository_connected: bool,
    host_connected: bool,
    host_includes_repository: bool,
    reports_workflow_runs: bool,
}

impl From<WatchRow> for WatchView {
    fn from(row: WatchRow) -> Self {
        let kind = WatchKind::parse(&row.kind).unwrap_or(WatchKind::PullRequestChecks);
        let not_ready_because = not_ready(&row, kind);
        Self {
            id: row.id,
            space_id: row.space_id,
            repository_id: row.repository_id,
            repository: format!("{}/{}", row.owner, row.name),
            kind,
            event: match kind {
                WatchKind::PullRequestChecks => catalog::PULL_REQUEST_CHECKS_CHANGED.name,
                WatchKind::WorkflowRun => catalog::WORKFLOW_RUN_COMPLETED.name,
            },
            workflow: row.workflow_path,
            task_id: row.task_id,
            ready: not_ready_because.is_none(),
            not_ready_because,
            created_at: row.created_at,
        }
    }
}

/// Why nothing reaches a watch as things stand, in words for its account.
fn not_ready(row: &WatchRow, kind: WatchKind) -> Option<&'static str> {
    if !row.repository_connected {
        return Some("The repository is archived or switched off in this space.");
    }
    if !row.host_connected {
        return Some(
            "The repository's code host isn't connected in this space, so the server hears \
             nothing from it.",
        );
    }
    if !row.host_includes_repository {
        return Some(
            "The code host's connection in this space no longer includes this repository, \
             so the server hears nothing from it.",
        );
    }
    if kind == WatchKind::WorkflowRun && !row.reports_workflow_runs {
        return Some(
            "The code host connection doesn't report workflow runs yet: it needs read access \
             to workflow runs and the workflow run event, then connecting again in the \
             space's settings.",
        );
    }
    None
}

/// A watch with its repository, and whether the code host's connection in
/// the space reports what it waits for.
const WATCH_SELECT: &str = "SELECT watch.id, watch.space_id, watch.repository_id, \
        repository.owner, repository.name, watch.kind, watch.workflow_path, watch.task_id, \
        watch.created_at, \
        (repository.enabled AND repository.archived_at IS NULL) AS repository_connected, \
        (installation.id IS NOT NULL) AS host_connected, \
        (selected.repository_id IS NOT NULL) AS host_includes_repository, \
        COALESCE(installation.actions_permission = 'read' \
                 AND 'workflow_run' = ANY (installation.subscribed_events), false) \
            AS reports_workflow_runs \
     FROM code_watches watch \
     JOIN repositories repository ON repository.id = watch.repository_id \
     LEFT JOIN github_installations installation \
       ON installation.project_id = repository.project_id \
      AND installation.installation_id = repository.github_app_installation_id \
      AND installation.enabled AND installation.state = 'available' \
     LEFT JOIN github_installation_repositories selected \
       ON selected.github_installation_id = installation.id \
      AND selected.repository_id = repository.id \
      AND selected.access_state = 'selected'";

/// A watch to set.
#[derive(Clone, Debug)]
pub struct NewWatch {
    pub repository_id: Uuid,
    pub kind: WatchKind,
    pub workflow: Option<String>,
    pub task_id: Option<Uuid>,
}

/// Why a watch can't be set, in words for whoever asked.
#[derive(Debug)]
pub enum Refused {
    Repository,
    Task,
    Workflow(&'static str),
    Full,
}

/// A workflow's file as a watch keeps it: the path in the repository, as
/// the code host reports it for a run (`.github/workflows/release.yml`).
pub fn workflow_path(given: &str) -> Result<String, Refused> {
    let path = given.trim().trim_start_matches('/');
    if path.is_empty() {
        return Err(Refused::Workflow(
            "Name the workflow's file, such as .github/workflows/release.yml.",
        ));
    }
    if path.chars().count() > 255 || path.chars().any(char::is_control) {
        return Err(Refused::Workflow(
            "A workflow's file path is one line of at most 255 characters.",
        ));
    }
    if !(path.ends_with(".yml") || path.ends_with(".yaml")) || path.contains("..") {
        return Err(Refused::Workflow(
            "Name the workflow by its file in the repository, such as \
             .github/workflows/release.yml, not by its title.",
        ));
    }
    Ok(path.to_owned())
}

/// A workflow's file from the path a code host reports for a run, which can
/// carry the ref it was read at (`path@ref`).
pub fn workflow_file(reported: &str) -> &str {
    reported.split('@').next().unwrap_or(reported)
}

/// Sets a watch for `account` in `space_id`, or finds the one it already
/// has for the same thing. The caller was checked for "See code" there.
/// Returns the watch and whether this call made it.
pub async fn set(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    space_id: Uuid,
    account: Uuid,
    watch: &NewWatch,
) -> Result<Result<(WatchView, bool), Refused>, AppError> {
    let workflow = match (watch.kind, watch.workflow.as_deref()) {
        (WatchKind::WorkflowRun, Some(given)) => match workflow_path(given) {
            Ok(path) => Some(path),
            Err(refused) => return Ok(Err(refused)),
        },
        (WatchKind::WorkflowRun, None) => {
            return Ok(Err(Refused::Workflow(
                "A workflow_run watch names its workflow: pass workflow, the file in the \
                 repository, such as .github/workflows/release.yml.",
            )));
        }
        (WatchKind::PullRequestChecks, Some(_)) => {
            return Ok(Err(Refused::Workflow(
                "A pull_request_checks watch takes no workflow: it hears every check of a \
                 linked pull request.",
            )));
        }
        (WatchKind::PullRequestChecks, None) => None,
    };
    // The repository is connected in this space, and its code host can
    // tell this server what happens there.
    let connected = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM repositories repository \
         WHERE repository.id = $1 AND repository.project_id = $2 \
           AND repository.enabled AND repository.archived_at IS NULL)",
    )
    .bind(watch.repository_id)
    .bind(space_id)
    .fetch_one(&mut *connection)
    .await?;
    if !connected {
        return Ok(Err(Refused::Repository));
    }
    if let Some(task) = watch.task_id {
        let here = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM task_rows item \
             WHERE item.id = $1 AND item.project_id = $2) \
             AND subject_visible_to('task', $1, $3)",
        )
        .bind(task)
        .bind(space_id)
        .bind(account)
        .fetch_one(&mut *connection)
        .await?;
        if !here {
            return Ok(Err(Refused::Task));
        }
    }
    // One account's watches in a space are written one at a time, so two
    // calls that both saw room can't both take the last place.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("code-watches:{space_id}:{account}"))
        .execute(&mut *connection)
        .await?;
    let existing = sqlx::query_as::<_, WatchRow>(&format!(
        "{WATCH_SELECT} \
         WHERE watch.account_id = $1 AND watch.repository_id = $2 AND watch.kind = $3 \
           AND watch.workflow_path IS NOT DISTINCT FROM $4 \
           AND watch.task_id IS NOT DISTINCT FROM $5"
    ))
    .bind(account)
    .bind(watch.repository_id)
    .bind(watch.kind.key())
    .bind(&workflow)
    .bind(watch.task_id)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(row) = existing {
        return Ok(Ok((row.into(), false)));
    }
    let held = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM code_watches WHERE space_id = $1 AND account_id = $2",
    )
    .bind(space_id)
    .bind(account)
    .fetch_one(&mut *connection)
    .await?;
    if held >= MAX_WATCHES {
        return Ok(Err(Refused::Full));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO code_watches (id, workspace_id, space_id, account_id, repository_id, kind, \
             workflow_path, task_id, created_by_account_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $4)",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(space_id)
    .bind(account)
    .bind(watch.repository_id)
    .bind(watch.kind.key())
    .bind(&workflow)
    .bind(watch.task_id)
    .execute(&mut *connection)
    .await?;
    let row = sqlx::query_as::<_, WatchRow>(&format!("{WATCH_SELECT} WHERE watch.id = $1"))
        .bind(id)
        .fetch_one(&mut *connection)
        .await?;
    Ok(Ok((row.into(), true)))
}

/// The watches `account` holds in the workspace, or in one space of it,
/// newest first, in the spaces the credential asking reaches: an agent's
/// connection's spaces, or the one space a scoped credential is held to.
pub async fn list(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    space_id: Option<Uuid>,
    account: Uuid,
    reach: crate::drafts::Reach,
) -> Result<Vec<WatchView>, AppError> {
    Ok(sqlx::query_as::<_, WatchRow>(&format!(
        "{WATCH_SELECT} \
         WHERE watch.workspace_id = $1 AND watch.account_id = $2 \
           AND ($3::uuid IS NULL OR watch.space_id = $3) \
           AND actor_can_access_project($2, $4, watch.space_id) \
           AND ($5::uuid IS NULL OR watch.space_id = $5) \
         ORDER BY watch.created_at DESC, watch.id DESC LIMIT 500"
    ))
    .bind(workspace_id)
    .bind(account)
    .bind(space_id)
    .bind(reach.connection_id)
    .bind(reach.confined_space)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .map(WatchView::from)
    .collect())
}

/// Ends `account`'s watch. False when it holds no such watch.
pub async fn remove(
    connection: &mut PgConnection,
    id: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    Ok(
        sqlx::query("DELETE FROM code_watches WHERE id = $1 AND account_id = $2")
            .bind(id)
            .bind(account)
            .execute(&mut *connection)
            .await?
            .rows_affected()
            == 1,
    )
}

// --- what wakes a watch -------------------------------------------------------

/// The result of a linked pull request's checks changed on its head.
#[derive(Clone, Copy, Debug)]
pub struct ChecksChange<'a> {
    pub space_id: Uuid,
    pub pull_request_id: Uuid,
    /// `failure` or `success`, as the pull request's fact says it.
    pub checks: &'a str,
    /// Some checks on this head had not finished when it was read.
    pub pending: bool,
    pub head_sha: &'a str,
    /// A task the pull request is linked to, and a run that opened it.
    pub task_id: Option<Uuid>,
    pub agent_run_id: Option<Uuid>,
}

#[derive(FromRow)]
struct Watcher {
    id: Uuid,
    account_id: Uuid,
    task_id: Option<Uuid>,
}

/// Wakes every account that watches the pull request's repository for
/// check changes, in the transaction that records the change. A watch for
/// one task hears only pull requests linked to that task. Returns how many
/// were told; whether each still may hear is asked again at delivery.
pub async fn checks_changed(
    connection: &mut PgConnection,
    change: ChecksChange<'_>,
) -> Result<usize, AppError> {
    let Some((repository_id, repository, number)) = sqlx::query_as::<_, (Uuid, String, i64)>(
        "SELECT repository.id, repository.owner || '/' || repository.name, \
                pull_request.pull_request_number \
         FROM github_pull_requests pull_request \
         JOIN repositories repository ON repository.id = pull_request.repository_id \
         WHERE pull_request.id = $1 AND pull_request.project_id = $2",
    )
    .bind(change.pull_request_id)
    .bind(change.space_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(0);
    };
    let watchers = sqlx::query_as::<_, Watcher>(
        "SELECT watch.id, watch.account_id, watch.task_id FROM code_watches watch \
         WHERE watch.space_id = $1 AND watch.repository_id = $2 \
           AND watch.kind = 'pull_request_checks' \
           AND (watch.task_id IS NULL OR EXISTS ( \
                SELECT 1 FROM github_pull_request_work_item_links link \
                WHERE link.project_id = watch.space_id \
                  AND link.github_pull_request_id = $3 \
                  AND link.work_item_id = watch.task_id)) \
         ORDER BY watch.id",
    )
    .bind(change.space_id)
    .bind(repository_id)
    .bind(change.pull_request_id)
    .fetch_all(&mut *connection)
    .await?;
    for watcher in &watchers {
        events::emit(
            &mut *connection,
            NewEvent::thing(
                &catalog::PULL_REQUEST_CHECKS_CHANGED,
                change.space_id,
                "pull_request",
                change.pull_request_id,
            )
            .audience(Audience::Account(watcher.account_id))
            .payload(json!({
                "watchId": watcher.id,
                "pullRequestId": change.pull_request_id,
                "repositoryId": repository_id,
                "repository": repository,
                "number": number,
                "headSha": change.head_sha,
                "checks": change.checks,
                "pending": change.pending,
                "taskId": watcher.task_id.or(change.task_id),
                "agentRunId": change.agent_run_id,
            })),
        )
        .await?;
    }
    Ok(watchers.len())
}

/// One attempt of a workflow run that ended, as the code host reported it
/// when asked for that attempt.
#[derive(Clone, Debug)]
pub struct FinishedRun {
    pub space_id: Uuid,
    pub repository_id: Uuid,
    pub external_run_id: i64,
    pub run_attempt: i32,
    pub workflow_path: String,
    pub head_sha: String,
    pub conclusion: String,
    pub url: String,
    pub finished_at: DateTime<Utc>,
}

/// What recording a finished attempt did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recorded {
    /// Nobody watches this workflow: nothing was kept.
    Unwatched,
    /// This attempt was already recorded: nothing changed, nobody was told.
    Duplicate,
    /// A later attempt of the same run was already recorded: this one was
    /// kept as superseded, and nobody was told.
    Superseded,
    /// Kept, and this many watching accounts were told.
    Woke(usize),
}

/// Every space's copy of one code host repository where someone watches
/// `workflow_path`, as `(space, repository)`, in a fixed order. The code
/// host reports a run once for the repository, however many spaces
/// connected it through the same installation, so the one report is told
/// in each of them. Empty when nobody waits for it, and then the code host
/// need not be asked about the run.
pub async fn watching_copies(
    connection: &mut PgConnection,
    host_installation: i64,
    host_repository: i64,
    workflow_path: &str,
) -> Result<Vec<(Uuid, Uuid)>, AppError> {
    Ok(sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT repository.project_id, repository.id \
         FROM github_installations installation \
         JOIN github_installation_repositories selected \
           ON selected.github_installation_id = installation.id \
          AND selected.project_id = installation.project_id \
          AND selected.access_state = 'selected' \
         JOIN repositories repository \
           ON repository.id = selected.repository_id \
          AND repository.project_id = selected.project_id \
         WHERE installation.installation_id = $1 \
           AND installation.enabled AND installation.state = 'available' \
           AND repository.github_repository_id = $2 \
           AND repository.enabled AND repository.archived_at IS NULL \
           AND EXISTS (SELECT 1 FROM code_watches watch \
                       WHERE watch.repository_id = repository.id \
                         AND watch.space_id = repository.project_id \
                         AND watch.kind = 'workflow_run' AND watch.workflow_path = $3) \
         ORDER BY repository.project_id, repository.id",
    )
    .bind(host_installation)
    .bind(host_repository)
    .bind(workflow_path)
    .fetch_all(&mut *connection)
    .await?)
}

/// Records a finished attempt once and wakes the accounts that watch its
/// workflow. The same repository, run and attempt a second time changes
/// nothing; an attempt older than one already recorded is kept and wakes
/// nobody, so a late report never replaces a newer result.
pub async fn workflow_run_finished(
    connection: &mut PgConnection,
    run: &FinishedRun,
) -> Result<Recorded, AppError> {
    let watchers = sqlx::query_as::<_, Watcher>(
        "SELECT watch.id, watch.account_id, watch.task_id FROM code_watches watch \
         WHERE watch.space_id = $1 AND watch.repository_id = $2 \
           AND watch.kind = 'workflow_run' AND watch.workflow_path = $3 \
         ORDER BY watch.id",
    )
    .bind(run.space_id)
    .bind(run.repository_id)
    .bind(&run.workflow_path)
    .fetch_all(&mut *connection)
    .await?;
    if watchers.is_empty() {
        return Ok(Recorded::Unwatched);
    }
    // One run's attempts are recorded one at a time, so "is a later attempt
    // known" is answered the same by both of two that arrive together.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!(
            "code-workflow-run:{}:{}",
            run.repository_id, run.external_run_id
        ))
        .execute(&mut *connection)
        .await?;
    let id = Uuid::now_v7();
    let kept = sqlx::query_as::<_, (Uuid, bool)>(
        "INSERT INTO code_workflow_runs (id, workspace_id, space_id, repository_id, \
             external_run_id, run_attempt, workflow_path, head_sha, conclusion, url, \
             superseded, finished_at) \
         SELECT $1, space.organization_id, space.id, $3, $4, $5, $6, $7, $8, $9, \
                EXISTS (SELECT 1 FROM code_workflow_runs later \
                        WHERE later.repository_id = $3 AND later.external_run_id = $4 \
                          AND later.run_attempt > $5), \
                $10 \
         FROM projects space WHERE space.id = $2 \
         ON CONFLICT (repository_id, external_run_id, run_attempt) DO NOTHING \
         RETURNING id, superseded",
    )
    .bind(id)
    .bind(run.space_id)
    .bind(run.repository_id)
    .bind(run.external_run_id)
    .bind(run.run_attempt)
    .bind(&run.workflow_path)
    .bind(&run.head_sha)
    .bind(&run.conclusion)
    .bind(&run.url)
    .bind(run.finished_at)
    .fetch_optional(&mut *connection)
    .await?;
    let Some((id, superseded)) = kept else {
        return Ok(Recorded::Duplicate);
    };
    if superseded {
        return Ok(Recorded::Superseded);
    }
    // Earlier attempts of this run are no longer its result.
    sqlx::query(
        "UPDATE code_workflow_runs SET superseded = true \
         WHERE repository_id = $1 AND external_run_id = $2 AND run_attempt < $3 \
           AND NOT superseded",
    )
    .bind(run.repository_id)
    .bind(run.external_run_id)
    .bind(run.run_attempt)
    .execute(&mut *connection)
    .await?;
    let repository = sqlx::query_scalar::<_, String>(
        "SELECT owner || '/' || name FROM repositories WHERE id = $1",
    )
    .bind(run.repository_id)
    .fetch_one(&mut *connection)
    .await?;
    for watcher in &watchers {
        events::emit(
            &mut *connection,
            NewEvent::thing(
                &catalog::WORKFLOW_RUN_COMPLETED,
                run.space_id,
                "workflow_run",
                id,
            )
            .audience(Audience::Account(watcher.account_id))
            .payload(json!({
                "watchId": watcher.id,
                "workflowRunId": id,
                "repositoryId": run.repository_id,
                "repository": repository,
                "workflow": run.workflow_path,
                "hostRunId": run.external_run_id,
                "runAttempt": run.run_attempt,
                "headSha": run.head_sha,
                "conclusion": run.conclusion,
                "url": run.url,
                "taskId": watcher.task_id,
            })),
        )
        .await?;
    }
    Ok(Recorded::Woke(watchers.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workflow_is_named_by_its_file() {
        assert_eq!(
            workflow_path(" /.github/workflows/release.yml ").ok(),
            Some(".github/workflows/release.yml".to_owned())
        );
        assert!(workflow_path(".github/workflows/ci.yaml").is_ok());
        for bad in [
            "",
            "Release",
            "release.txt",
            "../other/.github/workflows/ci.yml",
            "a\nb.yml",
        ] {
            assert!(workflow_path(bad).is_err(), "accepted {bad:?}");
        }
        assert!(workflow_path(&format!("{}.yml", "a".repeat(300))).is_err());
    }
}
