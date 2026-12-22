//! Work that is live (AWD-353): which commit of a repository is running,
//! which tasks its commits hold, and what becomes of each one.
//!
//! The app learns that a version went live in one of two ways: it reads an
//! address the space set for the repository, which answers with the commit
//! that is running (`release_address_set`), or someone reports it, such as a
//! deploy script or the agent that deployed (`release_report`).
//!
//! From the commits between the last live version and this one it takes the
//! task keys, the pull requests and the merges they name, never keeping the
//! text. Each task found is then settled: closed when nothing holds it, or
//! left where it is with the reason ([`Hold`]) and looked at again.
//!
//! What it never does:
//! - close work someone was asked to look at, or work with an open pull
//!   request or a blocker (it stays where it is);
//! - close a task whose subtasks or criteria are partly open (it moves on to
//!   verification, since the code is live and the rest isn't);
//! - touch a task that isn't in review or verification, or that got there
//!   after the version went live: that is about newer work;
//! - close the same task twice for one release, so reopening it holds.
//!
//! It acts as whoever reported the release or set the address, with what
//! that account may do now.

mod check;
pub mod ops;
mod settle;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    events::{self, NewEvent, catalog},
    jobs::{JobRegistry, NewJob},
};

pub use check::check_live;
pub use settle::{Finishing, Hold, finishing, settle_due, settle_merged};

/// The most commits of one release that are looked through.
pub const MAX_COMMITS: usize = 1_000;
/// The most releases and tasks one report or read handles.
const MAX_TASKS: usize = 500;

const CHECK_KIND: &str = "code.live_check";
const READ_KIND: &str = "code.release_read";
const SETTLE_KIND: &str = "code.release_settle";

pub fn register_jobs(registry: &mut JobRegistry) {
    let minute = std::time::Duration::from_secs(60);
    registry.register(CHECK_KIND, |context| async move {
        check::check_live(&context.state).await?;
        Ok(())
    });
    registry.every(CHECK_KIND, minute);
    registry.register(
        READ_KIND,
        |context| async move { check::read(context).await },
    );
    registry.register(SETTLE_KIND, |context| async move {
        settle_due(&context.state.pool, context.job.id).await?;
        Ok(())
    });
    registry.every(SETTLE_KIND, minute);
}

/// When a finished task closes by itself, in a space.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishOn {
    /// Once its work is live.
    #[default]
    Live,
    /// Once its pull request merges.
    Merge,
    /// Never: someone closes it.
    Off,
}

impl FinishOn {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Merge => "merge",
            Self::Off => "off",
        }
    }

    fn parse(key: &str) -> Self {
        match key {
            "merge" => Self::Merge,
            "off" => Self::Off,
            _ => Self::Live,
        }
    }
}

/// When a space's finished tasks close by themselves.
pub async fn finish_on(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<FinishOn, AppError> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT finish_on FROM project_github_automation_settings WHERE project_id = $1",
    )
    .bind(space_id)
    .fetch_optional(connection)
    .await?
    .map_or(FinishOn::Live, |key| FinishOn::parse(&key)))
}

/// A commit, as much of it as is read: its message's first line is looked
/// through for tasks and dropped.
#[derive(Clone, Debug)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub landed_at: DateTime<Utc>,
}

/// A version that went live, to record.
#[derive(Clone, Debug)]
pub struct NewRelease {
    pub workspace_id: Uuid,
    pub space_id: Uuid,
    pub repository_id: Option<Uuid>,
    pub commit: Option<String>,
    pub name: Option<String>,
    /// Read from the repository's address, rather than reported.
    pub from_address: bool,
    pub account_id: Uuid,
}

/// Lower-case hexadecimal, as Git writes a commit: 7 to 40 characters.
pub(crate) fn commit_sha(value: &str) -> Option<String> {
    let value = value.trim();
    ((7..=40).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

/// Whether two commits, either of which may be shortened, are the same one.
fn same_commit(one: &str, other: &str) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

/// Records that a version went live, unless it is the one already live in
/// that repository. Returns the release and whether it is new. Its commits
/// are read by a job, since that asks the code host.
pub async fn record(
    transaction: &mut Transaction<'_, Postgres>,
    release: &NewRelease,
) -> Result<(Uuid, bool), AppError> {
    let mut previous = None;
    if let (Some(repository), Some(commit)) = (release.repository_id, &release.commit) {
        // One recording of a repository's releases at a time.
        sqlx::query("SELECT 1 FROM repositories WHERE id = $1 FOR NO KEY UPDATE")
            .bind(repository)
            .execute(&mut **transaction)
            .await?;
        let live = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, commit_sha FROM code_releases \
             WHERE repository_id = $1 AND commit_sha IS NOT NULL \
             ORDER BY live_at DESC, id DESC LIMIT 1",
        )
        .bind(repository)
        .fetch_optional(&mut **transaction)
        .await?;
        if let Some((id, live)) = live {
            if same_commit(&live, commit) {
                return Ok((id, false));
            }
            previous = Some(live);
        }
    }
    let reads = release.repository_id.is_some() && release.commit.is_some();
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO code_releases (id, workspace_id, space_id, repository_id, commit_sha, \
             previous_sha, name, source, account_id, commits) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(release.workspace_id)
    .bind(release.space_id)
    .bind(release.repository_id)
    .bind(&release.commit)
    .bind(previous)
    .bind(&release.name)
    .bind(if release.from_address {
        "address"
    } else {
        "report"
    })
    .bind(release.account_id)
    .bind(if reads { "reading" } else { "read" })
    .execute(&mut **transaction)
    .await?;
    if reads {
        crate::jobs::enqueue(
            &mut **transaction,
            NewJob::new(READ_KIND)
                .payload(json!({ "releaseId": id }))
                .project(release.workspace_id, release.space_id)
                .unique(format!("{READ_KIND}:{id}")),
        )
        .await?;
    }
    events::emit(
        transaction,
        NewEvent {
            actor: Some(release.account_id),
            ..NewEvent::thing(&catalog::RELEASE_RECORDED, release.space_id, "release", id)
        },
    )
    .await?;
    Ok((id, true))
}

/// Keeps the tasks a release holds, to be settled. `landed` is when the
/// newest commit naming the task landed; none when the report named it. A
/// task the same repository already released with that commit isn't new.
async fn hold_tasks(
    connection: &mut PgConnection,
    release_id: Uuid,
    tasks: &[(Uuid, Option<DateTime<Utc>>)],
) -> Result<u64, AppError> {
    let (ids, landed): (Vec<Uuid>, Vec<Option<DateTime<Utc>>>) = tasks.iter().copied().unzip();
    Ok(sqlx::query(
        r#"
        INSERT INTO code_release_tasks (release_id, task_id, workspace_id, space_id, landed_at,
            look_again_at)
        SELECT release.id, named.task_id, release.workspace_id, release.space_id,
               named.landed_at, now()
        FROM code_releases release
        CROSS JOIN unnest($2::uuid[], $3::timestamptz[]) AS named(task_id, landed_at)
        WHERE release.id = $1
          AND NOT EXISTS (
                SELECT 1 FROM code_release_tasks earlier
                JOIN code_releases other ON other.id = earlier.release_id
                WHERE earlier.task_id = named.task_id
                  AND other.id <> release.id AND other.undone_at IS NULL
                  AND other.repository_id = release.repository_id
                  AND earlier.landed_at >= named.landed_at)
        ON CONFLICT (release_id, task_id) DO UPDATE
            SET landed_at = GREATEST(code_release_tasks.landed_at, EXCLUDED.landed_at)
        "#,
    )
    .bind(release_id)
    .bind(ids)
    .bind(landed)
    .execute(connection)
    .await?
    .rows_affected())
}

/// Stops earlier releases of the repository from closing tasks whose work
/// this one takes back, each with when it was taken back.
async fn let_go(
    connection: &mut PgConnection,
    release_id: Uuid,
    undone: &[(Uuid, DateTime<Utc>)],
) -> Result<(), AppError> {
    let (ids, times): (Vec<Uuid>, Vec<DateTime<Utc>>) = undone.iter().copied().unzip();
    sqlx::query(
        r#"
        UPDATE code_release_tasks held
        SET outcome = 'left', look_again_at = NULL, settled_at = now()
        FROM code_releases release, code_releases other,
             unnest($2::uuid[], $3::timestamptz[]) AS undone(task_id, at)
        WHERE release.id = $1 AND other.repository_id = release.repository_id
          AND other.id <> release.id AND other.live_at <= release.live_at
          AND held.release_id = other.id AND held.task_id = undone.task_id
          AND held.outcome = 'waiting'
          AND COALESCE(held.landed_at, other.live_at) <= undone.at
        "#,
    )
    .bind(release_id)
    .bind(ids)
    .bind(times)
    .execute(connection)
    .await?;
    Ok(())
}

/// The space's tasks these keys name, such as `AWD-7`.
async fn tasks_with_keys(
    connection: &mut PgConnection,
    space_id: Uuid,
    keys: &[String],
) -> Result<Vec<(Uuid, String)>, AppError> {
    Ok(sqlx::query_as::<_, (Uuid, String)>(
        r#"
        SELECT item.id, named.key
        FROM projects space
        JOIN unnest($2::text[]) AS named(key)
          ON split_part(named.key, '-', 1) = space.project_key
        JOIN task_rows item
          ON item.project_id = space.id
         AND item.number = split_part(named.key, '-', 2)::bigint
         AND item.archived_at IS NULL
        WHERE space.id = $1
        "#,
    )
    .bind(space_id)
    .bind(keys)
    .fetch_all(connection)
    .await?)
}

/// The pull request a commit's first line says it merged: `Fix it (#12)`,
/// or `Merge pull request #12 from …`.
fn merged_pull_request(subject: &str) -> Option<i64> {
    let digits = |text: &str| {
        let end = text
            .bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        text[..end].parse::<i64>().ok().filter(|number| *number > 0)
    };
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        return digits(rest);
    }
    let number = subject.trim_end().strip_suffix(')')?;
    let (_, number) = number.rsplit_once("(#")?;
    (number.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| digits(number))
        .flatten()
}

/// What a commit's first line says it takes back: `Revert "Fix it (#12)"`.
fn taken_back(subject: &str) -> Option<&str> {
    let quoted = subject.strip_prefix("Revert \"")?;
    Some(quoted.rsplit_once('"').map_or(quoted, |(inner, _)| inner))
}

/// Finds the tasks a release's commits name and holds them for settling.
/// Returns how many there were.
pub async fn read_commits(
    connection: &mut PgConnection,
    release_id: Uuid,
    commits: &[Commit],
) -> Result<usize, AppError> {
    let Some((space_id, repository_id)) = sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT space_id, repository_id FROM code_releases WHERE id = $1 FOR UPDATE",
    )
    .bind(release_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(0);
    };
    let mut keys = std::collections::HashMap::<String, DateTime<Utc>>::new();
    let mut numbers = std::collections::HashMap::<i64, DateTime<Utc>>::new();
    // Work a later commit took back isn't live, whatever else names it.
    let mut undone_keys = std::collections::HashMap::<String, DateTime<Utc>>::new();
    let mut undone_numbers = std::collections::HashMap::<i64, DateTime<Utc>>::new();
    for commit in commits {
        if let Some(undone) = taken_back(&commit.subject) {
            for key in crate::github::task_keys_in(undone) {
                let at = undone_keys.entry(key).or_insert(commit.landed_at);
                *at = (*at).max(commit.landed_at);
            }
            if let Some(number) = merged_pull_request(undone) {
                undone_numbers.insert(number, commit.landed_at);
            }
            continue;
        }
        for key in crate::github::task_keys_in(&commit.subject) {
            let landed = keys.entry(key).or_insert(commit.landed_at);
            *landed = (*landed).max(commit.landed_at);
        }
        if let Some(number) = merged_pull_request(&commit.subject) {
            numbers.insert(number, commit.landed_at);
        }
    }
    let named = keys.keys().cloned().collect::<Vec<_>>();
    let mut tasks = std::collections::BTreeMap::<Uuid, DateTime<Utc>>::new();
    let mut hold = |task: Uuid, landed: DateTime<Utc>| {
        let held = tasks.entry(task).or_insert(landed);
        *held = (*held).max(landed);
    };
    for (task, key) in tasks_with_keys(connection, space_id, &named).await? {
        if let Some(landed) = keys.get(&key) {
            hold(task, *landed);
        }
    }
    let shas = commits
        .iter()
        .filter(|commit| taken_back(&commit.subject).is_none())
        .map(|commit| commit.sha.clone())
        .collect::<Vec<_>>();
    let numbered = numbers
        .keys()
        .chain(undone_numbers.keys())
        .copied()
        .collect::<Vec<_>>();
    let linked = sqlx::query_as::<_, (Uuid, i64, Option<DateTime<Utc>>)>(
        r#"
        SELECT link.work_item_id, pull_request.pull_request_number, pull_request.merged_at
        FROM github_pull_requests pull_request
        JOIN github_pull_request_work_item_links link
          ON link.project_id = pull_request.project_id
         AND link.github_pull_request_id = pull_request.id
         AND link.confirmed
        WHERE pull_request.project_id = $1 AND pull_request.repository_id = $2
          AND pull_request.state = 'merged'
          AND (pull_request.merge_commit_sha = ANY($3)
               OR pull_request.pull_request_number = ANY($4))
        "#,
    )
    .bind(space_id)
    .bind(repository_id)
    .bind(&shas)
    .bind(&numbered)
    .fetch_all(&mut *connection)
    .await?;
    let mut undone = Vec::new();
    for (task, number, merged_at) in linked {
        let Some(landed) = numbers.get(&number).copied().or(merged_at) else {
            continue;
        };
        match undone_numbers.get(&number) {
            Some(at) if *at >= landed => undone.push((task, *at)),
            _ => hold(task, landed),
        }
    }
    let named = undone_keys.keys().cloned().collect::<Vec<_>>();
    for (task, key) in tasks_with_keys(connection, space_id, &named).await? {
        let at = undone_keys[&key];
        if tasks.get(&task).is_none_or(|landed| *landed <= at) {
            tasks.remove(&task);
            undone.push((task, at));
        }
    }
    let_go(connection, release_id, &undone).await?;
    let tasks = tasks
        .into_iter()
        .take(MAX_TASKS)
        .map(|(task, landed)| (task, Some(landed)))
        .collect::<Vec<_>>();
    hold_tasks(connection, release_id, &tasks).await?;
    sqlx::query(
        "UPDATE code_releases SET commits = 'read', unread_because = NULL, commit_count = $2 \
         WHERE id = $1",
    )
    .bind(release_id)
    .bind(i32::try_from(commits.len()).unwrap_or(i32::MAX))
    .execute(connection)
    .await?;
    Ok(tasks.len())
}

/// A release turned out to put an older version back: what came after that
/// version is no longer live, so those releases close nothing more. A version
/// that brings the work again holds its tasks anew.
pub async fn went_back(connection: &mut PgConnection, release_id: Uuid) -> Result<(), AppError> {
    leave_unread(connection, release_id, "older").await?;
    sqlx::query(
        r#"
        UPDATE code_releases later SET undone_at = now()
        FROM code_releases back
        WHERE back.id = $1 AND later.repository_id = back.repository_id
          AND later.id <> back.id AND later.undone_at IS NULL
          AND later.live_at <= back.live_at
          AND later.live_at > COALESCE((
                SELECT max(before.live_at) FROM code_releases before
                WHERE before.repository_id = back.repository_id AND before.id <> back.id
                  AND before.live_at <= back.live_at
                  AND (starts_with(before.commit_sha, back.commit_sha)
                       OR starts_with(back.commit_sha, before.commit_sha))
              ), '-infinity')
        "#,
    )
    .bind(release_id)
    .execute(connection)
    .await?;
    Ok(())
}

/// A release's commits can't be read, and why.
async fn leave_unread(
    connection: &mut PgConnection,
    release_id: Uuid,
    because: &str,
) -> Result<(), AppError> {
    sqlx::query("UPDATE code_releases SET commits = 'unread', unread_because = $2 WHERE id = $1")
        .bind(release_id)
        .bind(because)
        .execute(connection)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_names_the_pull_request_it_merged() {
        assert_eq!(
            merged_pull_request("Fix the board (AWD-7) (#412)"),
            Some(412)
        );
        assert_eq!(
            merged_pull_request("Merge pull request #9 from someone/branch"),
            Some(9)
        );
        // An issue it mentions is not one it merged.
        assert_eq!(merged_pull_request("Fix #12 at last"), None);
        assert_eq!(merged_pull_request("Fix it (#12, #13)"), None);
        assert_eq!(merged_pull_request("(#0)"), None);
    }

    #[test]
    fn a_revert_says_what_it_takes_back() {
        assert_eq!(
            taken_back("Revert \"Fix the board (AWD-7) (#412)\" (#415)"),
            Some("Fix the board (AWD-7) (#412)")
        );
        // Bringing it back is new work, and a sentence isn't a revert.
        assert_eq!(taken_back("Reapply \"Fix the board (AWD-7)\""), None);
        assert_eq!(taken_back("Revert the board (AWD-7)"), None);
    }

    #[test]
    fn a_commit_is_seven_to_forty_hexadecimal_characters() {
        assert_eq!(commit_sha(" 38821231 \n").as_deref(), Some("38821231"));
        assert_eq!(commit_sha("ABCDEF1").as_deref(), Some("abcdef1"));
        assert_eq!(commit_sha("abc123"), None);
        assert_eq!(commit_sha("not a commit"), None);
        assert_eq!(commit_sha(&"a".repeat(41)), None);
        assert!(same_commit("38821231279b", "3882123"));
        assert!(!same_commit("38821231279b", "3882124"));
    }
}
