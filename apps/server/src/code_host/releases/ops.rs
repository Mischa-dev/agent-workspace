//! `release_report`, `release_list`, `release_address_set` and
//! `release_settings_set` (AWD-353): telling the app what is live, reading
//! what it knows, and deciding when a finished task closes by itself.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::{
    FinishOn, Hold, NewRelease, commit_sha, finish_on, hold_tasks, record, tasks_with_keys,
};
use crate::{
    access,
    error::AppError,
    events::{self, NewEvent, catalog},
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::{IdRef, parse_id},
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ReleaseReport>()
        .add::<ReleaseList>()
        .add::<ReleaseAddressSet>()
        .add::<ReleaseSettingsSet>();
}

const MODULE: &str = "code";
/// The most tasks one report names.
const MAX_NAMED: usize = 100;
const MAX_NOTES_LINES: usize = 1_000;
const DEFAULT_RELEASES: i64 = 10;
const MAX_RELEASES: i64 = 50;

/// What became of a task a release holds.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Not settled yet, or held (`heldBy`) and looked at again.
    Waiting,
    /// It was closed because its work is live.
    Closed,
    /// It was left as it is: closed already, or about newer work.
    Left,
}

/// A task whose work a release holds.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleasedTask {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub key: String,
    pub title: String,
    pub outcome: Outcome,
    /// What keeps it open.
    pub held_by: Option<Hold>,
}

/// A version that went live.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "Option<String>")]
    pub repository_id: Option<Uuid>,
    /// The repository as its code host names it: owner/name.
    pub repository: Option<String>,
    pub commit: Option<String>,
    pub name: Option<String>,
    /// Read from the repository's address, rather than reported.
    pub from_address: bool,
    pub live_at: DateTime<Utc>,
    /// reading, read, or unread when its commits couldn't be read.
    pub commits: String,
    pub commit_count: Option<i32>,
    /// not_connected (no code host to ask), no_answer, or older (it went
    /// back to an earlier version).
    pub unread_because: Option<String>,
    /// The tasks whose work it holds, when you can see tasks here.
    pub tasks: Vec<ReleasedTask>,
}

#[derive(FromRow)]
struct ReleaseRow {
    id: Uuid,
    repository_id: Option<Uuid>,
    repository: Option<String>,
    commit_sha: Option<String>,
    name: Option<String>,
    from_address: bool,
    live_at: DateTime<Utc>,
    commits: String,
    commit_count: Option<i32>,
    unread_because: Option<String>,
}

#[derive(FromRow)]
struct TaskRow {
    release_id: Uuid,
    id: Uuid,
    key: String,
    title: String,
    outcome: String,
    held_by: Option<String>,
}

/// The space's releases, newest first: one of them, or the last `limit`.
async fn releases(
    connection: &mut PgConnection,
    space_id: Uuid,
    only: Option<Uuid>,
    limit: i64,
    with_tasks: bool,
) -> Result<Vec<ReleaseView>, AppError> {
    let rows = sqlx::query_as::<_, ReleaseRow>(
        r#"
        SELECT release.id, release.repository_id,
               repository.owner || '/' || repository.name AS repository,
               release.commit_sha, release.name, release.source = 'address' AS from_address,
               release.live_at, release.commits, release.commit_count, release.unread_because
        FROM code_releases release
        LEFT JOIN repositories repository ON repository.id = release.repository_id
        WHERE release.space_id = $1 AND ($2::uuid IS NULL OR release.id = $2)
        ORDER BY release.live_at DESC, release.id DESC
        LIMIT $3
        "#,
    )
    .bind(space_id)
    .bind(only)
    .bind(limit)
    .fetch_all(&mut *connection)
    .await?;
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    let tasks = if with_tasks {
        sqlx::query_as::<_, TaskRow>(
            r#"
            SELECT held.release_id, item.id, space.project_key || '-' || item.number AS key,
                   item.title, held.outcome, held.held_by
            FROM code_release_tasks held
            JOIN task_rows item ON item.id = held.task_id AND item.archived_at IS NULL
            JOIN projects space ON space.id = item.project_id
            WHERE held.release_id = ANY($1) AND item.project_id = $2
            ORDER BY item.number DESC
            "#,
        )
        .bind(&ids)
        .bind(space_id)
        .fetch_all(connection)
        .await?
    } else {
        Vec::new()
    };
    let mut by_release = std::collections::HashMap::<Uuid, Vec<ReleasedTask>>::new();
    for task in tasks {
        by_release
            .entry(task.release_id)
            .or_default()
            .push(ReleasedTask {
                id: task.id,
                key: task.key,
                title: task.title,
                outcome: match task.outcome.as_str() {
                    "closed" => Outcome::Closed,
                    "left" => Outcome::Left,
                    _ => Outcome::Waiting,
                },
                held_by: task.held_by.as_deref().and_then(Hold::parse),
            });
    }
    Ok(rows
        .into_iter()
        .map(|row| ReleaseView {
            tasks: by_release.remove(&row.id).unwrap_or_default(),
            id: row.id,
            repository_id: row.repository_id,
            repository: row.repository,
            commit: row.commit_sha,
            name: row.name,
            from_address: row.from_address,
            live_at: row.live_at,
            commits: row.commits,
            commit_count: row.commit_count,
            unread_because: row.unread_because,
        })
        .collect())
}

/// Whether the caller can see tasks in the space.
async fn sees_tasks(call: &mut OpCall<'_>, space_id: Uuid) -> Result<bool, OpError> {
    let caller = call.ctx.caller.clone();
    let tx = call.tx().await?;
    Ok(access::check(
        tx,
        &caller,
        access::Need::permission(Perm::TasksView),
        access::Target::Space(space_id),
    )
    .await?
    .is_ok())
}

fn space_of(call: &OpCall<'_>) -> Result<Uuid, OpError> {
    call.ctx.space_id.ok_or(OpError::Unavailable)
}

/// The repository, when it is one of the space's that is still in use.
async fn repository_in(
    connection: &mut PgConnection,
    space_id: Uuid,
    repository_id: Uuid,
) -> Result<Uuid, OpError> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM repositories \
         WHERE project_id = $1 AND id = $2 AND enabled AND archived_at IS NULL",
    )
    .bind(space_id)
    .bind(repository_id)
    .fetch_optional(connection)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That repository"))
}

// ---------------------------------------------------------------------------
// release_report

/// Say that a version went live.
pub struct ReleaseReport;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseReportInput {
    /// The space (project) whose work went live: its id, key or link.
    pub space: IdRef,
    /// The repository it was built from, from repository_list. With commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<IdRef>,
    /// The commit now running, 7 to 40 characters. With repository, the app
    /// reads what it brought since the last one from the code host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Tasks whose work is in it, by key such as AWD-12, link or ID, up to
    /// 100.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
    /// Instead of listing tasks: text that names them by key, one commit or
    /// change a line, such as the output of git log --format=%s. Only the
    /// keys are read; the text isn't kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// What people call this version, such as 1.4.0. Up to 80 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Targeted for ReleaseReportInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseReportOutput {
    pub release: ReleaseView,
    /// False when that commit was already the live one: what you named was
    /// added to it.
    pub created: bool,
}

impl Operation for ReleaseReport {
    const NAME: &'static str = "release_report";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::CodePublish);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["release.recorded"];
    const TITLE: &'static str = "Say what went live";
    const DESCRIPTION: &'static str = "After a deploy, tell a space what is live now, so tasks \
        whose work is in it close by themselves instead of sitting in review. Give the \
        repository and commit (the app finds the tasks from its commits and merged pull \
        requests), or name the tasks, or pass notes that mention them by key. Within a minute \
        each one that is in review or verification closes, unless something holds it: someone \
        else is its assignee, a pull request is open, it is blocked, or some of its subtasks or \
        criteria are open. Reporting changes nothing outside the app. A repository with an \
        address set (release_address_set) reports itself. See what came of it with \
        release_list.";

    type Input = ReleaseReportInput;
    type Output = ReleaseReportOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReleaseReportInput,
    ) -> Result<ReleaseReportOutput, OpError> {
        let space_id = space_of(call)?;
        let workspace_id = call.ctx.workspace_id;
        let account_id = call.account_id();
        let commit = match &input.commit {
            Some(commit) => Some(commit_sha(commit).ok_or_else(|| {
                OpError::invalid(
                    "commit",
                    "A commit is 7 to 40 characters, 0 to 9 and a to f.",
                )
            })?),
            None => None,
        };
        if commit.is_some() != input.repository.is_some() {
            return Err(OpError::invalid(
                if commit.is_some() {
                    "repository"
                } else {
                    "commit"
                },
                "Pass repository and commit together.",
            ));
        }
        let name = input.name.as_deref().map(str::trim);
        if name.is_some_and(|name| {
            name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control)
        }) {
            return Err(OpError::invalid(
                "name",
                "A version's name is one line of up to 80 characters.",
            ));
        }
        if input.tasks.len() > MAX_NAMED {
            return Err(OpError::invalid("tasks", "Name up to 100 tasks at once."));
        }
        let notes = input.notes.as_deref().unwrap_or_default();
        if commit.is_none() && input.tasks.is_empty() && notes.trim().is_empty() {
            return Err(OpError::invalid(
                "tasks",
                "Say what went live: a repository and commit, tasks, or notes that name tasks.",
            ));
        }
        let with_tasks = sees_tasks(call, space_id).await?;
        let tx = call.tx().await?;
        let repository_id = match input.repository {
            Some(repository) => Some(repository_in(tx, space_id, repository.id()).await?),
            None => None,
        };
        let named = named_tasks(tx, space_id, &input.tasks).await?;
        let (release_id, created) = record(
            tx,
            &NewRelease {
                workspace_id,
                space_id,
                repository_id,
                commit,
                name: name.map(str::to_owned),
                from_address: false,
                account_id,
            },
        )
        .await?;
        let mut held = named
            .into_iter()
            .map(|task| (task, None))
            .collect::<Vec<_>>();
        let keys = notes
            .lines()
            .take(MAX_NOTES_LINES)
            .flat_map(crate::github::task_keys_in)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        held.extend(
            tasks_with_keys(tx, space_id, &keys)
                .await?
                .into_iter()
                .map(|(task, _)| (task, None)),
        );
        held.sort_unstable_by_key(|(task, _)| *task);
        held.dedup();
        hold_tasks(tx, release_id, &held).await?;
        let release = releases(tx, space_id, Some(release_id), 1, with_tasks)
            .await?
            .pop()
            .ok_or(OpError::Unavailable)?;
        call.audit_target(
            "release",
            release_id,
            json!({ "created": created, "tasks": held.len() }),
        );
        Ok(ReleaseReportOutput { release, created })
    }
}

/// The tasks a report names, each of which must be one of the space's.
async fn named_tasks(
    connection: &mut PgConnection,
    space_id: Uuid,
    named: &[String],
) -> Result<Vec<Uuid>, OpError> {
    let mut ids = Vec::new();
    let mut keys = Vec::new();
    for task in named {
        match (parse_id(task), crate::github::task_keys_in(task).as_slice()) {
            (Some(id), _) => ids.push(id),
            (None, [key]) => keys.push(key.clone()),
            _ => {
                return Err(OpError::invalid(
                    "tasks",
                    "Give each task as its key (AWD-12), link or ID.",
                ));
            }
        }
    }
    let mut found = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM task_rows WHERE project_id = $1 AND id = ANY($2) AND archived_at IS NULL",
    )
    .bind(space_id)
    .bind(&ids)
    .fetch_all(&mut *connection)
    .await
    .map_err(AppError::from)?;
    let by_key = tasks_with_keys(connection, space_id, &keys).await?;
    if ids.iter().any(|id| !found.contains(id))
        || keys
            .iter()
            .any(|key| !by_key.iter().any(|(_, found)| found == key))
    {
        return Err(OpError::not_found("One of those tasks"));
    }
    found.extend(by_key.into_iter().map(|(task, _)| task));
    Ok(found)
}

// ---------------------------------------------------------------------------
// release_list

/// What is live, and what became of the work in it.
pub struct ReleaseList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseListInput {
    /// The space (project): its id, key or link.
    pub space: IdRef,
    /// How many releases, newest first: 10 unless you say, up to 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

impl Targeted for ReleaseListInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

/// Where a repository's running version is read.
#[derive(Clone, Debug, FromRow, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiveSource {
    #[schemars(with = "String")]
    pub repository_id: Uuid,
    /// The repository as its code host names it: owner/name.
    pub repository: String,
    /// The address that answers with the running commit; none when releases
    /// of this repository are only reported.
    pub address: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
    /// Why the last check found nothing: unreachable, refused (it answered
    /// with an error), or no_commit (its answer named none).
    pub failure: Option<String>,
    /// The commit live now, and since when.
    pub live_commit: Option<String>,
    pub live_since: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseListOutput {
    /// When a finished task closes by itself here.
    pub finish_on: FinishOn,
    /// The space's repositories, and what is live in each.
    pub sources: Vec<LiveSource>,
    /// Newest first.
    pub releases: Vec<ReleaseView>,
}

async fn sources(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<Vec<LiveSource>, AppError> {
    Ok(sqlx::query_as::<_, LiveSource>(
        r#"
        SELECT repository.id AS repository_id,
               repository.owner || '/' || repository.name AS repository,
               source.address, source.checked_at, source.failure,
               live.commit_sha AS live_commit, live.live_at AS live_since
        FROM repositories repository
        LEFT JOIN code_live_sources source ON source.repository_id = repository.id
        LEFT JOIN LATERAL (
            SELECT release.commit_sha, release.live_at
            FROM code_releases release
            WHERE release.repository_id = repository.id AND release.commit_sha IS NOT NULL
            ORDER BY release.live_at DESC, release.id DESC
            LIMIT 1
        ) live ON true
        WHERE repository.project_id = $1 AND repository.archived_at IS NULL
        ORDER BY repository.owner, repository.name
        "#,
    )
    .bind(space_id)
    .fetch_all(connection)
    .await?)
}

impl Operation for ReleaseList {
    const NAME: &'static str = "release_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::CodeView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "What is live";
    const DESCRIPTION: &'static str = "What is live in a space: the commit running for each \
        repository, where the app reads it, and the last versions that went live, newest \
        first, with the tasks whose work each one held and what became of them (closed, left, \
        or waiting with what holds it).";

    type Input = ReleaseListInput;
    type Output = ReleaseListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReleaseListInput,
    ) -> Result<ReleaseListOutput, OpError> {
        let space_id = space_of(call)?;
        let limit = input.limit.unwrap_or(DEFAULT_RELEASES);
        if !(1..=MAX_RELEASES).contains(&limit) {
            return Err(OpError::invalid("limit", "Ask for 1 to 50 releases."));
        }
        let with_tasks = sees_tasks(call, space_id).await?;
        let tx = call.tx().await?;
        Ok(ReleaseListOutput {
            finish_on: finish_on(tx, space_id).await?,
            sources: sources(tx, space_id).await?,
            releases: releases(tx, space_id, None, limit, with_tasks).await?,
        })
    }
}

// ---------------------------------------------------------------------------
// release_address_set

/// Where a repository's running version can be read.
pub struct ReleaseAddressSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseAddressSetInput {
    /// The repository's id, from repository_list.
    pub repository: IdRef,
    /// An https address anyone can open that answers with the commit
    /// running now: as plain text, or JSON with a commit, sha or revision
    /// field. Null stops reading it.
    pub address: Option<String>,
}

impl Targeted for ReleaseAddressSetInput {
    fn target(&self) -> Target {
        Target::thing("repository", self.repository.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAddressSetOutput {
    pub source: LiveSource,
}

async fn settings_changed(connection: &mut PgConnection, space_id: Uuid) -> Result<(), AppError> {
    events::emit(
        connection,
        NewEvent::thing(
            &catalog::RELEASE_SETTINGS_CHANGED,
            space_id,
            "space",
            space_id,
        ),
    )
    .await?;
    Ok(())
}

impl Operation for ReleaseAddressSet {
    const NAME: &'static str = "release_address_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::CodeManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["release.settings_changed"];
    const TITLE: &'static str = "Set where the live version is read";
    const DESCRIPTION: &'static str = "Give the app an address that answers with the commit \
        running now, such as a health or version page. It looks every five minutes, and when \
        the commit changes it records a release, so tasks whose work is in it close by \
        themselves. The tasks are closed as you, with what you may do in the space. The answer \
        is plain text or JSON with a commit, sha or revision field. Pass null to stop. Without \
        an address, a deploy script or agent can say what went live with release_report.";

    type Input = ReleaseAddressSetInput;
    type Output = ReleaseAddressSetOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReleaseAddressSetInput,
    ) -> Result<ReleaseAddressSetOutput, OpError> {
        let space_id = space_of(call)?;
        let workspace_id = call.ctx.workspace_id;
        let account_id = call.account_id();
        let address = match input.address.as_deref().map(str::trim) {
            Some(address) => Some(
                crate::outbound::validate_webhook_url(
                    address,
                    &call.state.config.webhook_trusted_origins,
                )
                .map_err(|_| {
                    OpError::invalid(
                        "address",
                        "Use a full https address that is open to anyone, without a username \
                         or a # part, up to 500 characters.",
                    )
                })?
                .to_string(),
            ),
            None => None,
        };
        let tx = call.tx().await?;
        let repository_id = repository_in(tx, space_id, input.repository.id()).await?;
        match &address {
            Some(address) => {
                sqlx::query(
                    r#"
                    INSERT INTO code_live_sources (repository_id, workspace_id, space_id, address,
                        set_by_account_id)
                    VALUES ($1, $2, $3, $4, $5)
                    ON CONFLICT (repository_id) DO UPDATE
                        SET address = EXCLUDED.address,
                            set_by_account_id = EXCLUDED.set_by_account_id,
                            checked_at = NULL, failure = NULL, failures = 0,
                            next_check_at = now(), updated_at = now()
                    "#,
                )
                .bind(repository_id)
                .bind(workspace_id)
                .bind(space_id)
                .bind(address)
                .bind(account_id)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
            }
            None => {
                sqlx::query("DELETE FROM code_live_sources WHERE repository_id = $1")
                    .bind(repository_id)
                    .execute(&mut **tx)
                    .await
                    .map_err(AppError::from)?;
            }
        }
        settings_changed(tx, space_id).await?;
        let source = sources(tx, space_id)
            .await?
            .into_iter()
            .find(|source| source.repository_id == repository_id)
            .ok_or(OpError::Unavailable)?;
        call.audit_target(
            "repository",
            repository_id,
            json!({ "liveAddress": address.is_some() }),
        );
        Ok(ReleaseAddressSetOutput { source })
    }
}

// ---------------------------------------------------------------------------
// release_settings_set

/// When a finished task closes by itself.
pub struct ReleaseSettingsSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseSettingsSetInput {
    /// The space (project): its id, key or link.
    pub space: IdRef,
    /// live: once its work is live. merge: once its pull request merges.
    /// off: never by itself.
    pub finish_on: FinishOn,
}

impl Targeted for ReleaseSettingsSetInput {
    fn target(&self) -> Target {
        Target::Space(self.space.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseSettingsSetOutput {
    pub finish_on: FinishOn,
}

impl Operation for ReleaseSettingsSet {
    const NAME: &'static str = "release_settings_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::CodeManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["release.settings_changed"];
    const TITLE: &'static str = "Set when finished tasks close";
    const DESCRIPTION: &'static str = "Choose when a task in review or verification closes by \
        itself in a space: once its work is live (live, the default), once its pull request \
        merges (merge), or never (off). Whatever you choose, a task that waits on someone, has \
        an open pull request, or is blocked stays open.";

    type Input = ReleaseSettingsSetInput;
    type Output = ReleaseSettingsSetOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReleaseSettingsSetInput,
    ) -> Result<ReleaseSettingsSetOutput, OpError> {
        let space_id = space_of(call)?;
        let tx = call.tx().await?;
        sqlx::query(
            "UPDATE project_github_automation_settings \
             SET finish_on = $2, updated_at = now() WHERE project_id = $1",
        )
        .bind(space_id)
        .bind(input.finish_on.key())
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        settings_changed(tx, space_id).await?;
        call.audit_target(
            "space",
            space_id,
            json!({ "finishOn": input.finish_on.key() }),
        );
        Ok(ReleaseSettingsSetOutput {
            finish_on: input.finish_on,
        })
    }
}
