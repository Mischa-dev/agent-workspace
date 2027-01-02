//! AWD-393: the app puts its own new builds live, and someone who runs the
//! server says yes from their phone when one needs it.
//!
//! Three parts, each trusted with one thing (`docs/operations/updates.md`):
//!
//! - The **updater**, a program on the host outside the app
//!   (`deploy/redhat/agent-workspace-updater`), finds a build, checks it is
//!   the one it says it is, tries it against the live data and offers it
//!   here. It alone backs up, switches, checks and goes back. It talks to
//!   the app only through the server's own command on the host
//!   ([`command`]), so nothing on the network can offer or start one.
//! - The **app** keeps what was offered, shows it on a card and takes the
//!   yes ([`ops`]). It can't change what a build is or start one itself.
//! - The **rule** ([`rules`], the kernel's) says when a build may go out:
//!   a safe one by itself where the host's settings allow that, any other
//!   only with a yes to that very build. It is asked when the updater wants
//!   to start, and again after the backup, before the switch.

pub mod command;
pub mod ops;

use std::time::Duration;

use agent_workspace_kernel::updates::{self as rules, Approval, Asks, Checks, Facts, Verdict};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    config::AppConfig,
    error::AppError,
    notifications::{self, NewNotification, kind},
    server_status,
};

/// The most changes kept with a build; the card says how many more there are.
pub const MOST_CHANGES: usize = 200;
/// How long a build nobody started is kept after a newer one took its place.
const KEEP_REPLACED_DAYS: i32 = 30;

// ---------------------------------------------------------------------------
// The rule's words, in the database and on the wire

/// The names of what an update asks about, as stored and as sent.
pub const ASKS: [&str; 4] = [
    "changes_database",
    "checks_not_green",
    "little_room",
    "always",
];

pub fn asks_named(asks: Asks) -> Vec<String> {
    [
        asks.changes_database,
        asks.checks_not_green,
        asks.little_room,
        asks.always,
    ]
    .into_iter()
    .zip(ASKS)
    .filter(|(asked, _)| *asked)
    .map(|(_, name)| name.to_owned())
    .collect()
}

pub fn asks_from(names: &[String]) -> Asks {
    let has = |name: &str| names.iter().any(|given| given == name);
    Asks {
        changes_database: has(ASKS[0]),
        checks_not_green: has(ASKS[1]),
        little_room: has(ASKS[2]),
        always: has(ASKS[3]),
    }
}

fn checks_from(name: &str) -> Checks {
    match name {
        "green" => Checks::Green,
        "failed" => Checks::Failed,
        _ => Checks::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Rows

#[derive(Clone, Debug, FromRow)]
pub(crate) struct UpdateRow {
    pub id: Uuid,
    pub commit_id: String,
    pub digest: String,
    pub from_commit: String,
    pub state: String,
    pub checks: String,
    pub migrations: i32,
    pub free_bytes: i64,
    pub rehearsed: bool,
    pub code_address: Option<String>,
    pub approved_by_account_id: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub accepted: Vec<String>,
    pub step: Option<String>,
    pub detail: Option<String>,
    pub offered_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub(crate) const SELECT: &str = "SELECT id, commit_id, digest, from_commit, state, checks, \
     migrations, free_bytes, rehearsed, code_address, approved_by_account_id, approved_at, \
     accepted, step, detail, offered_at, started_at, finished_at FROM server_updates";

impl UpdateRow {
    pub(crate) fn facts(&self) -> Facts {
        Facts {
            checks: checks_from(&self.checks),
            migrations: u32::try_from(self.migrations).unwrap_or(u32::MAX),
            free_bytes: u64::try_from(self.free_bytes).unwrap_or(0),
            rehearsed: self.rehearsed,
        }
    }

    /// The yes this row holds. It is to this row's build and no other: the
    /// row's commit and digest never change once it is written.
    fn approval(&self, now: DateTime<Utc>) -> Option<Approval<Uuid>> {
        self.approved_at.map(|at| Approval {
            build: self.id,
            accepted: asks_from(&self.accepted),
            age: (now - at).to_std().unwrap_or(Duration::ZERO),
        })
    }

    pub(crate) fn asks(&self, safe_ones_go: bool) -> Asks {
        rules::asks(&self.facts(), safe_ones_go)
    }

    /// Whether it may start now, and on whose word.
    pub(crate) fn verdict(&self, safe_ones_go: bool, now: DateTime<Utc>) -> Verdict {
        rules::may_start(
            &self.id,
            &self.facts(),
            safe_ones_go,
            self.approval(now).as_ref(),
        )
    }
}

#[derive(Clone, Debug, FromRow)]
pub(crate) struct UpdaterRow {
    pub seen_at: DateTime<Utc>,
    pub safe_ones_go: bool,
}

pub(crate) async fn updater(connection: &mut PgConnection) -> Result<Option<UpdaterRow>, AppError> {
    Ok(
        sqlx::query_as::<_, UpdaterRow>("SELECT seen_at, safe_ones_go FROM server_updater")
            .fetch_optional(connection)
            .await?,
    )
}

/// The row by id, held until the transaction ends.
pub(crate) async fn held(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<Option<UpdateRow>, AppError> {
    Ok(
        sqlx::query_as::<_, UpdateRow>(&format!("{SELECT} WHERE id = $1 FOR UPDATE"))
            .bind(id)
            .fetch_optional(connection)
            .await?,
    )
}

// ---------------------------------------------------------------------------
// What the updater says and asks

/// What the updater measured.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Measured {
    /// `green`, `failed` or `unknown`.
    pub checks: String,
    pub migrations: u32,
    pub free_bytes: u64,
    pub rehearsed: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub commit: String,
    pub title: String,
}

/// A build the updater holds, ready to go.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Offer {
    pub commit: String,
    pub digest: String,
    pub from_commit: String,
    pub measured: Measured,
    pub safe_ones_go: bool,
    #[serde(default)]
    pub code_address: Option<String>,
    /// Newest first.
    #[serde(default)]
    pub changes: Vec<Change>,
    /// What its own checks said, when they stopped it.
    #[serde(default)]
    pub detail: Option<String>,
}

/// What the updater should do about the build it asked about.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Go on: start on it, or make the switch.
    Go,
    /// Leave it and ask again later.
    Wait,
    /// It was started already. The updater knows whether it still is at it.
    Busy,
    /// It is settled: nothing more happens to this build.
    Done,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Said {
    pub act: Act,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// What it waits for, when it waits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<String>,
}

impl Said {
    fn about(row: &UpdateRow, act: Act, asks: Vec<String>) -> Self {
        Self {
            act,
            update_id: Some(row.id),
            commit: Some(row.commit_id.clone()),
            digest: Some(row.digest.clone()),
            asks,
        }
    }

    const NOTHING: Self = Self {
        act: Act::Wait,
        update_id: None,
        commit: None,
        digest: None,
        asks: Vec::new(),
    };
}

/// Notes that the updater is there, and how it is set.
pub async fn seen(connection: &mut PgConnection, safe_ones_go: bool) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO server_updater (safe_ones_go) VALUES ($1) \
         ON CONFLICT (only_row) DO UPDATE SET seen_at = now(), \
             safe_ones_go = EXCLUDED.safe_ones_go",
    )
    .bind(safe_ones_go)
    .execute(connection)
    .await?;
    Ok(())
}

/// The updater holds a build and has tried it. Saying so again updates what
/// was measured; a build that already ended stays as it ended, so one that
/// didn't work is never tried again by itself. One that waited before it is
/// replaced.
pub async fn offer(
    transaction: &mut Transaction<'static, Postgres>,
    config: &AppConfig,
    offer: &Offer,
) -> Result<Said, AppError> {
    seen(transaction, offer.safe_ones_go).await?;
    let known = sqlx::query_as::<_, UpdateRow>(&format!(
        "{SELECT} WHERE commit_id = $1 AND digest = $2 AND state <> 'replaced' \
         ORDER BY offered_at DESC LIMIT 1 FOR UPDATE"
    ))
    .bind(&offer.commit)
    .bind(&offer.digest)
    .fetch_optional(&mut **transaction)
    .await?;
    let migrations = i32::try_from(offer.measured.migrations).unwrap_or(i32::MAX);
    let free_bytes = i64::try_from(offer.measured.free_bytes).unwrap_or(i64::MAX);
    let id = match known {
        Some(row) if row.state != "waiting" => {
            return Ok(Said::about(&row, Act::Done, Vec::new()));
        }
        Some(row) => {
            sqlx::query(
                "UPDATE server_updates SET checks = $2, migrations = $3, free_bytes = $4, \
                     rehearsed = $5, from_commit = $6 WHERE id = $1",
            )
            .bind(row.id)
            .bind(&offer.measured.checks)
            .bind(migrations)
            .bind(free_bytes)
            .bind(offer.measured.rehearsed)
            .bind(&offer.from_commit)
            .execute(&mut **transaction)
            .await?;
            row.id
        }
        None => {
            let working = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM server_updates WHERE state = 'working')",
            )
            .fetch_one(&mut **transaction)
            .await?;
            if working {
                return Ok(Said::NOTHING);
            }
            replace_waiting(transaction).await?;
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO server_updates (id, commit_id, digest, from_commit, checks, \
                     migrations, free_bytes, rehearsed, code_address) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(id)
            .bind(&offer.commit)
            .bind(&offer.digest)
            .bind(&offer.from_commit)
            .bind(&offer.measured.checks)
            .bind(migrations)
            .bind(free_bytes)
            .bind(offer.measured.rehearsed)
            .bind(&offer.code_address)
            .execute(&mut **transaction)
            .await?;
            for (position, change) in offer.changes.iter().take(MOST_CHANGES).enumerate() {
                sqlx::query(
                    "INSERT INTO server_update_changes (update_id, position, commit_id, title) \
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(id)
                .bind(i32::try_from(position).unwrap_or(i32::MAX))
                .bind(&change.commit)
                .bind(one_line(&change.title, 300))
                .execute(&mut **transaction)
                .await?;
            }
            id
        }
    };
    if !offer.measured.rehearsed {
        return end(
            transaction,
            config,
            id,
            Ending::Stopped,
            offer
                .detail
                .as_deref()
                .unwrap_or("Its own checks found a problem on this server."),
        )
        .await;
    }
    let row = held(transaction, id)
        .await?
        .ok_or(AppError::NotFound("server update"))?;
    let asks = row.asks(offer.safe_ones_go);
    if !asks.none() {
        tell(
            transaction,
            config,
            &row,
            kind::SERVER_UPDATE,
            "waiting",
            &asks_named(asks),
        )
        .await?;
    }
    Ok(Said::about(&row, Act::Wait, asks_named(asks)))
}

/// A newer build takes the place of the one that waited, with any yes it had.
async fn replace_waiting(transaction: &mut Transaction<'static, Postgres>) -> Result<(), AppError> {
    let replaced = sqlx::query_scalar::<_, Uuid>(
        "UPDATE server_updates SET state = 'replaced', finished_at = now() \
         WHERE state = 'waiting' RETURNING id",
    )
    .fetch_all(&mut **transaction)
    .await?;
    notifications::withdraw(transaction, kind::SERVER_UPDATE, &replaced).await?;
    sqlx::query(
        "DELETE FROM server_updates WHERE state = 'replaced' \
         AND finished_at < now() - make_interval(days => $1)",
    )
    .bind(KEEP_REPLACED_DAYS)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// The updater asks whether to start. Saying go takes the build: it is
/// `working` from then on, so no second updater starts it too.
///
/// `running` is the commit that serves now. A build that somebody put live
/// by hand in the meantime has nothing left to do, and one measured against
/// another build than the running one has to be measured again first.
pub async fn next(
    transaction: &mut Transaction<'static, Postgres>,
    safe_ones_go: bool,
    running: &str,
) -> Result<Said, AppError> {
    seen(transaction, safe_ones_go).await?;
    let Some(row) = sqlx::query_as::<_, UpdateRow>(&format!(
        "{SELECT} WHERE state IN ('waiting', 'working') FOR UPDATE"
    ))
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(Said::NOTHING);
    };
    if row.state == "working" {
        return Ok(Said::about(&row, Act::Busy, Vec::new()));
    }
    if row.commit_id == running {
        replace_waiting(transaction).await?;
        return Ok(Said::about(&row, Act::Done, Vec::new()));
    }
    if row.from_commit != running {
        return Ok(Said::about(&row, Act::Wait, Vec::new()));
    }
    match row.verdict(safe_ones_go, Utc::now()) {
        Verdict::Safe | Verdict::Approved => {
            sqlx::query(
                "UPDATE server_updates SET state = 'working', step = 'backup', \
                     started_at = now() WHERE id = $1",
            )
            .bind(row.id)
            .execute(&mut **transaction)
            .await?;
            notifications::withdraw(transaction, kind::SERVER_UPDATE, &[row.id]).await?;
            Ok(Said::about(&row, Act::Go, Vec::new()))
        }
        Verdict::Ask(asks) => Ok(Said::about(&row, Act::Wait, asks_named(asks))),
        Verdict::Never(_) => Ok(Said::about(&row, Act::Wait, Vec::new())),
    }
}

/// Which part of it the updater is on, for the card.
pub async fn step(connection: &mut PgConnection, id: Uuid, step: &str) -> Result<(), AppError> {
    sqlx::query(
        "WITH there AS (UPDATE server_updater SET seen_at = now()) \
         UPDATE server_updates SET step = $2 WHERE id = $1 AND state = 'working'",
    )
    .bind(id)
    .bind(step)
    .execute(connection)
    .await?;
    Ok(())
}

/// The last question before the switch, with everything measured again after
/// the backup. When it turned out worse than what was said yes to, the
/// build goes back to waiting and the card asks anew.
pub async fn switch(
    transaction: &mut Transaction<'static, Postgres>,
    config: &AppConfig,
    id: Uuid,
    measured: &Measured,
    safe_ones_go: bool,
    backup_age: Option<Duration>,
) -> Result<Said, AppError> {
    seen(transaction, safe_ones_go).await?;
    let Some(mut row) = held(transaction, id).await? else {
        return Err(AppError::NotFound("server update"));
    };
    if row.state != "working" {
        return Ok(Said::about(&row, Act::Done, Vec::new()));
    }
    row.checks = measured.checks.clone();
    row.migrations = i32::try_from(measured.migrations).unwrap_or(i32::MAX);
    row.free_bytes = i64::try_from(measured.free_bytes).unwrap_or(i64::MAX);
    row.rehearsed = measured.rehearsed;
    sqlx::query(
        "UPDATE server_updates SET checks = $2, migrations = $3, free_bytes = $4, \
             rehearsed = $5 WHERE id = $1",
    )
    .bind(id)
    .bind(&row.checks)
    .bind(row.migrations)
    .bind(row.free_bytes)
    .bind(row.rehearsed)
    .execute(&mut **transaction)
    .await?;
    let verdict = rules::may_switch(
        &row.id,
        &row.facts(),
        safe_ones_go,
        row.approval(Utc::now()).as_ref(),
        backup_age,
    );
    match verdict {
        Verdict::Safe | Verdict::Approved => {
            sqlx::query("UPDATE server_updates SET step = 'switch' WHERE id = $1")
                .bind(id)
                .execute(&mut **transaction)
                .await?;
            Ok(Said::about(&row, Act::Go, Vec::new()))
        }
        Verdict::Ask(asks) => {
            sqlx::query(
                "UPDATE server_updates SET state = 'waiting', step = NULL, started_at = NULL, \
                     approved_by_account_id = NULL, approved_at = NULL, accepted = '{}' \
                 WHERE id = $1",
            )
            .bind(id)
            .execute(&mut **transaction)
            .await?;
            let asks = asks_named(asks);
            tell(
                transaction,
                config,
                &row,
                kind::SERVER_UPDATE,
                // Told once for each time it came back.
                &format!("waiting_again_{}", Utc::now().timestamp()),
                &asks,
            )
            .await?;
            Ok(Said::about(&row, Act::Wait, asks))
        }
        Verdict::Never(stop) => {
            let why = match stop {
                rules::Stop::NotRehearsed => "Its own checks found a problem on this server.",
                rules::Stop::NoBackup => "No backup was taken for it, so nothing was changed.",
            };
            end(transaction, config, id, Ending::Stopped, why).await
        }
    }
}

/// How a build ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    Live,
    WentBack,
    Stopped,
    Stuck,
}

impl Ending {
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Live, Self::WentBack, Self::Stopped, Self::Stuck]
            .into_iter()
            .find(|ending| ending.key() == name)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::WentBack => "went_back",
            Self::Stopped => "stopped",
            Self::Stuck => "stuck",
        }
    }
}

/// How it ended, and the operators told. Saying it twice changes nothing:
/// the updater repeats itself when it isn't sure it was heard.
pub async fn end(
    transaction: &mut Transaction<'static, Postgres>,
    config: &AppConfig,
    id: Uuid,
    ending: Ending,
    detail: &str,
) -> Result<Said, AppError> {
    let ended = sqlx::query(
        "UPDATE server_updates SET state = $2, detail = $3, finished_at = now() \
         WHERE id = $1 AND state IN ('waiting', 'working')",
    )
    .bind(id)
    .bind(ending.key())
    .bind(Some(one_line(detail, 1000)).filter(|detail| !detail.is_empty()))
    .execute(&mut **transaction)
    .await?
    .rows_affected()
        > 0;
    let row = held(transaction, id)
        .await?
        .ok_or(AppError::NotFound("server update"))?;
    if ended {
        notifications::withdraw(transaction, kind::SERVER_UPDATE, &[id]).await?;
        let kind = if ending == Ending::Stuck {
            kind::SERVER_UPDATE
        } else {
            kind::SERVER_UPDATED
        };
        tell(transaction, config, &row, kind, ending.key(), &[]).await?;
    }
    Ok(Said::about(&row, Act::Done, Vec::new()))
}

fn one_line(text: &str, characters: usize) -> String {
    text.split(|character: char| character.is_control())
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(characters)
        .collect()
}

// ---------------------------------------------------------------------------
// Telling the operators

/// What an update's notification says: made from its state and counts, so
/// nothing that stores one stores words (rule 10).
pub fn words(detail: &serde_json::Value) -> (String, Option<String>) {
    let changes = detail
        .get("changes")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let has = match changes {
        0 => String::new(),
        1 => "It has 1 change. ".to_owned(),
        many => format!("It has {many} changes. "),
    };
    let asks = detail
        .get("asks")
        .and_then(serde_json::Value::as_array)
        .map(|asks| {
            asks.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let asks = asks_from(&asks);
    let (title, preview) = match detail.get("state").and_then(serde_json::Value::as_str) {
        Some("live") => (
            "The app is updated",
            format!("{has}Everything was checked after the switch."),
        ),
        Some("went_back") => (
            "An update didn't work, and was undone",
            "The app runs the version it had before.".to_owned(),
        ),
        Some("stopped") => (
            "An update was stopped before it started",
            "Nothing changed. The Server page says why.".to_owned(),
        ),
        Some("stuck") => (
            "An update needs you",
            "The new version isn't working, and it can't be undone without losing data. The \
             Server page says what was found."
                .to_owned(),
        ),
        _ => (
            "A new version is ready",
            format!(
                "{has}{}",
                if asks.changes_database {
                    "It changes the database, so it waits for your yes."
                } else if asks.checks_not_green {
                    "Not every check passed, so it waits for your yes."
                } else if asks.little_room {
                    "The server is short of space, so it waits for your yes."
                } else {
                    "It waits for your yes."
                }
            ),
        ),
    };
    (title.to_owned(), Some(preview))
}

async fn tell(
    transaction: &mut Transaction<'static, Postgres>,
    config: &AppConfig,
    row: &UpdateRow,
    kind: &'static str,
    occasion: &str,
    asks: &[String],
) -> Result<(), AppError> {
    let changes = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM server_update_changes WHERE update_id = $1",
    )
    .bind(row.id)
    .fetch_one(&mut **transaction)
    .await?;
    for operator in server_status::operators(transaction, config).await? {
        // Told where they are: the workspace they open first.
        let Some((workspace, _)) =
            crate::workspace::default_workspace(&mut **transaction, operator).await?
        else {
            continue;
        };
        let space = crate::spaces::workspace::ensure(transaction, workspace).await?;
        let told = notifications::deliver(
            transaction,
            &NewNotification {
                project_id: space,
                recipient_actor_id: operator,
                kind,
                subject_kind: "server_update",
                subject_id: row.id,
                actor_id: None,
                conversation_id: None,
                message_id: None,
                work_item_id: None,
                agent_run_id: None,
                pull_request_id: None,
                detail: json!({
                    "state": if asks.is_empty() { occasion } else { "waiting" },
                    "changes": changes,
                    "asks": asks,
                    "href": "/settings/workspace/server",
                }),
                group_key: format!("server_update:{}", row.id),
                dedupe_key: format!("server_update:{}:{occasion}", row.id),
            },
        )
        .await?;
        if told {
            notifications::announce(transaction, space, operator).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_goes_to_names_and_back() {
        let names = ASKS.map(str::to_owned).to_vec();
        assert_eq!(asks_named(asks_from(&names)), names);
        for name in ASKS {
            let one = vec![name.to_owned()];
            assert_eq!(asks_named(asks_from(&one)), one);
        }
        assert!(asks_from(&["something_else".to_owned()]).none());
    }

    #[test]
    fn every_ending_is_told_in_words_of_its_own() {
        let mut titles = std::collections::BTreeSet::new();
        for state in ["waiting", "live", "went_back", "stopped", "stuck"] {
            let (title, preview) = words(&json!({ "state": state, "changes": 3 }));
            assert!(!preview.unwrap_or_default().contains('_'), "{state}");
            assert!(titles.insert(title), "{state}");
        }
        for ask in ASKS {
            let (_, preview) = words(&json!({ "state": "waiting", "changes": 1, "asks": [ask] }));
            let preview = preview.unwrap_or_default();
            assert!(preview.starts_with("It has 1 change. "), "{preview}");
            assert!(preview.ends_with("waits for your yes."), "{preview}");
        }
    }

    #[test]
    fn what_the_updater_said_is_kept_on_one_line() {
        assert_eq!(one_line(" a\n\tb \u{7} c ", 100), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc");
    }
}
