//! The daily brief: the few things worth knowing at the start of a day, the
//! most pressing first, each with why it matters and where it opens, and
//! what was finished since yesterday. It stores nothing: every read works
//! it out from your open tasks and your inbox, with your access now.
//!
//! The inbox says everything that happened and My work lists everything
//! that is yours; this ranks across both and stops at a handful. What it
//! read is counted in `from`, so a short brief is told from an empty one.

mod ops;
mod rank;

pub use ops::register_ops;

use std::collections::HashMap;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeZone, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    AppState,
    addresses::{self, Addresses, Target},
    error::AppError,
    modules::state::ProjectModules,
    notifications::{self, NotificationView, kind},
    ops::Operation,
    spaces::DIRECT,
    work_item_planning::HAS_OPEN_BLOCKER,
};
pub use rank::Why;
use rank::{TaskFacts, pick, task_reason};

/// How many lines a brief says unless asked for more.
const LINES: usize = 5;
const MAX_LINES: usize = 20;
/// How many finished tasks it names; the total counts the rest.
const FINISHED: i64 = 5;
/// The most of your open tasks it looks through, soonest due first.
const MAX_TASKS: i64 = 500;
/// How much of what somebody wrote a line quotes.
const QUOTE: usize = 160;

/// Kinds that report something broken. Each needs you
/// (`notifications::kind::NEEDS_YOU`).
const BROKEN: &[&str] = &[
    kind::RUN_FAILED,
    kind::CHECKS_FAILED,
    kind::SCHEDULED_SEND_FAILED,
    kind::CONNECTION_PROBLEM,
    kind::SERVER_PROBLEM,
    kind::AGENT_UNRESPONSIVE,
    kind::BUDGET_WARNING,
];

#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyBrief {
    /// The day it is for, in your time zone.
    pub date: NaiveDate,
    /// What matters today, most pressing first: the first is the one to
    /// start with.
    pub lines: Vec<BriefLine>,
    /// How many more things had a reason to be here.
    pub more: usize,
    /// Your work that others finished since the start of yesterday, newest
    /// first.
    pub finished: Vec<FinishedTask>,
    /// All of it, the named ones included.
    pub finished_total: i64,
    /// What this was worked out from.
    pub from: BriefSources,
}

#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefLine {
    pub why: Why,
    /// What it is: a task's title, a question, or what happened.
    pub title: String,
    /// Why it matters today, in a few words, or what somebody wrote.
    pub reason: String,
    /// The task, when it is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub task_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_key: Option<String>,
    /// The notification it came from, when it came from your inbox:
    /// notification_update marks it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub notification_id: Option<Uuid>,
    /// The notification's kind, such as mention or request_raised.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notification_kind: Option<String>,
    /// Who it is about, when somebody did it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<BriefAccount>,
    /// The space it is in, or "Messages" for a DM or group.
    pub space: String,
    /// When somebody did it. A task has none: its reason says its dates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Where it opens in the web app.
    pub href: String,
}

#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefAccount {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishedTask {
    #[schemars(with = "String")]
    pub task_id: Uuid,
    pub task_key: String,
    pub title: String,
    /// Who finished it.
    pub by: BriefAccount,
    pub space: String,
    pub at: DateTime<Utc>,
    pub href: String,
}

/// How much the brief read, so "nothing today" can be told from "nothing to
/// read".
#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefSources {
    /// Your open tasks.
    pub tasks: usize,
    /// What needs you in your inbox: unread, or a question not answered yet
    /// (at most 300).
    pub notifications: usize,
    /// The spaces it looked in.
    pub spaces: usize,
}

/// What to work a brief out from: who asks, where, and when.
pub(crate) struct Ask<'a> {
    pub reader: Uuid,
    /// The spaces the reader reaches, the direct scope among them when they
    /// reach DMs.
    pub spaces: &'a [Uuid],
    pub time_zone: Option<chrono_tz::Tz>,
    pub limit: Option<usize>,
    pub now: DateTime<Utc>,
}

pub(crate) async fn daily_brief(state: &AppState, ask: Ask<'_>) -> Result<DailyBrief, AppError> {
    let pool = &state.pool;
    let (requester, spaces, modules) = {
        let mut connection = crate::db::scoped_tx(pool).await?;
        // An agent held to its requester says only what they could read.
        let requester = crate::replies::asker::read_bound(&mut connection, ask.reader).await?;
        let spaces = match requester {
            Some(requester) => reached_by(&mut connection, requester, ask.spaces).await?,
            None => ask.spaces.to_vec(),
        };
        let modules = ProjectModules::load(&mut connection, ask.reader, &spaces).await?;
        connection.commit().await?;
        (requester, spaces, modules)
    };
    // Each part reads only where its module is on, as the page it comes
    // from does (AWD-75).
    let task_spaces = crate::search::projects_showing_tasks(
        pool,
        ask.reader,
        &modules.with(&spaces, crate::work_items::ops::reads::MyWorkGet::MODULE),
    )
    .await?;
    let inbox_spaces = modules.keep(&spaces, |on, _| {
        on.contains(crate::notifications::views::InboxViewList::MODULE)
    });
    let zone = match ask.time_zone {
        Some(zone) => zone,
        None => own_time_zone(pool, ask.reader).await?,
    };
    let today = ask.now.with_timezone(&zone).date_naive();

    let tasks = open_tasks(pool, ask.reader, &task_spaces).await?;
    let mut notices = notifications::needing_you(
        pool,
        Addresses::of(state),
        ask.reader,
        &inbox_spaces,
        requester,
    )
    .await?;
    // Newest first, which is how the lines are placed among their kind.
    notices.sort_by(|left, right| right.at.cmp(&left.at));
    let (finished, finished_total) =
        finished_since(state, ask.reader, &task_spaces, yesterday(zone, today)).await?;
    let from = BriefSources {
        tasks: tasks.len(),
        notifications: notices.len(),
        spaces: spaces.iter().filter(|space| **space != DIRECT).count(),
    };

    let lines = lines(state, tasks, notices, today);
    let known = lines.len();
    let limit = ask.limit.unwrap_or(LINES).clamp(1, MAX_LINES);
    let lines: Vec<BriefLine> = pick(lines, limit, |(line, order)| (line.why, *order))
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    Ok(DailyBrief {
        date: today,
        more: known - lines.len(),
        lines,
        finished,
        finished_total,
        from,
    })
}

/// Of `spaces`, those `account` reaches too. DMs and groups stay: each is
/// checked by itself.
async fn reached_by(
    connection: &mut sqlx::PgConnection,
    account: Uuid,
    spaces: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT space FROM unnest($2::uuid[]) space
        WHERE space = direct_scope_id() OR actor_can_access_project($1, NULL, space)
        "#,
    )
    .bind(account)
    .bind(spaces)
    .fetch_all(connection)
    .await?)
}

/// The time zone on the reader's profile, or UTC.
async fn own_time_zone(pool: &sqlx::PgPool, reader: Uuid) -> Result<chrono_tz::Tz, AppError> {
    let name = sqlx::query_scalar::<_, Option<String>>(
        "SELECT time_zone FROM account_profiles WHERE account_id = $1",
    )
    .bind(reader)
    .fetch_optional(crate::db::scoped(pool))
    .await?
    .flatten();
    Ok(name
        .as_deref()
        .and_then(crate::usage::schedule::parse_time_zone)
        .unwrap_or(chrono_tz::UTC))
}

/// When yesterday began where the reader is.
fn yesterday(zone: chrono_tz::Tz, today: NaiveDate) -> DateTime<Utc> {
    let midnight = (today - Days::new(1)).and_time(NaiveTime::MIN);
    zone.from_local_datetime(&midnight)
        .earliest()
        // Clocks that go forward at midnight have no such time that day.
        .map_or_else(|| midnight.and_utc(), |at| at.with_timezone(&Utc))
}

#[derive(FromRow)]
struct OpenTask {
    id: Uuid,
    space_id: Uuid,
    space: String,
    key: String,
    title: String,
    due_date: Option<NaiveDate>,
    priority: i32,
    blocked: bool,
    in_review: bool,
    started: bool,
    holds: i64,
    holds_first: Option<String>,
}

/// The reader's open tasks: assigned or handed to them, or claimed by them.
/// What waits on one is counted and named only among tasks they can see.
async fn open_tasks(
    pool: &sqlx::PgPool,
    reader: Uuid,
    spaces: &[Uuid],
) -> Result<Vec<OpenTask>, AppError> {
    Ok(sqlx::query_as::<_, OpenTask>(&format!(
        r#"
        SELECT item.id, item.project_id AS space_id, project.name AS space,
               project.project_key || '-' || item.number::text AS key,
               item.title, item.due_date,
               CASE item.priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1
                    WHEN 'medium' THEN 2 WHEN 'low' THEN 3 ELSE 4 END AS priority,
               (item.blocked_reason IS NOT NULL OR {HAS_OPEN_BLOCKER}) AS blocked,
               status.semantic_category IN ('review', 'verification')
                   AND item.assignee_actor_id = $1 AS in_review,
               EXISTS (SELECT 1 FROM work_item_claims claim
                        WHERE claim.work_item_id = item.id AND claim.actor_id = $1
                          AND claim.expires_at > now()) AS started,
               COALESCE(waiting.holds, 0) AS holds, waiting.holds_first
        FROM task_rows item
        JOIN projects project ON project.id = item.project_id
        JOIN work_item_statuses status
          ON status.project_id = item.project_id AND status.id = item.status_id
        LEFT JOIN LATERAL (
            SELECT count(*) AS holds,
                   (array_agg(held.title ORDER BY held.created_at, held.id))[1] AS holds_first
            FROM task_dependencies dependency
            JOIN task_rows held
              ON held.project_id = dependency.project_id
             AND held.id = dependency.blocked_work_item_id
            JOIN work_item_statuses held_status
              ON held_status.project_id = held.project_id AND held_status.id = held.status_id
            WHERE dependency.blocking_project_id = item.project_id
              AND dependency.blocking_work_item_id = item.id
              AND held.project_id = ANY($2)
              AND held.archived_at IS NULL
              AND held_status.semantic_category NOT IN ('completed', 'canceled')
        ) waiting ON true
        WHERE item.project_id = ANY($2) AND item.archived_at IS NULL
          AND status.semantic_category NOT IN ('completed', 'canceled')
          AND item.id IN (
              SELECT own.id FROM task_rows own
               WHERE own.project_id = ANY($2) AND own.archived_at IS NULL
                 AND own.assignee_actor_id = $1
              UNION
              SELECT own.id FROM task_rows own
               WHERE own.project_id = ANY($2) AND own.archived_at IS NULL
                 AND own.delegate_actor_id = $1
              UNION
              SELECT claim.work_item_id FROM work_item_claims claim
               WHERE claim.actor_id = $1 AND claim.expires_at > now())
        ORDER BY item.due_date NULLS LAST, item.updated_at DESC, item.id
        LIMIT $3
        "#
    ))
    .bind(reader)
    .bind(spaces)
    .bind(MAX_TASKS)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}

#[derive(FromRow)]
struct FinishedRow {
    id: Uuid,
    space_id: Uuid,
    space: String,
    key: String,
    title: String,
    at: DateTime<Utc>,
    by_id: Uuid,
    by_name: Option<String>,
    by_kind: String,
    total: i64,
}

/// Tasks of the reader's that somebody else finished since `since`: ones
/// they made, own, handed over or follow, and whatever agents they connected
/// finished.
async fn finished_since(
    state: &AppState,
    reader: Uuid,
    spaces: &[Uuid],
    since: DateTime<Utc>,
) -> Result<(Vec<FinishedTask>, i64), AppError> {
    let rows = sqlx::query_as::<_, FinishedRow>(
        r#"
        WITH mine AS (
            SELECT connection.actor_id AS id FROM external_agent_connections connection
             WHERE connection.created_by_actor_id = $1 AND connection.status <> 'removed'
        )
        SELECT item.id, item.project_id AS space_id, project.name AS space,
               project.project_key || '-' || item.number::text AS key, item.title,
               done.created_at AS at, done.actor_id AS by_id,
               member.display_name AS by_name, account.kind AS by_kind,
               count(*) OVER () AS total
        FROM task_rows item
        JOIN projects project ON project.id = item.project_id
        JOIN work_item_statuses status
          ON status.project_id = item.project_id AND status.id = item.status_id
        -- The change that gave it the status it has.
        JOIN LATERAL (
            SELECT activity.actor_id, activity.created_at
            FROM work_item_activity activity
            WHERE activity.project_id = item.project_id AND activity.work_item_id = item.id
              AND activity.payload ? 'statusId'
            ORDER BY activity.created_at DESC, activity.id DESC
            LIMIT 1
        ) done ON true
        JOIN actors account ON account.id = done.actor_id
        LEFT JOIN project_memberships member
          ON member.project_id = item.project_id AND member.actor_id = done.actor_id
        WHERE item.project_id = ANY($2) AND item.archived_at IS NULL
          AND item.updated_at >= $3 AND done.created_at >= $3
          AND status.semantic_category = 'completed'
          AND done.actor_id <> $1
          AND (item.created_by_actor_id = $1 OR item.assignee_actor_id = $1
               OR done.actor_id IN (SELECT id FROM mine)
               OR EXISTS (SELECT 1 FROM follows follow
                           WHERE follow.account_id = $1 AND follow.target_kind = 'task'
                             AND follow.target_id = item.id))
        ORDER BY done.created_at DESC, item.id
        LIMIT $4
        "#,
    )
    .bind(reader)
    .bind(spaces)
    .bind(since)
    .bind(FINISHED)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    let total = rows.first().map_or(0, |row| row.total);
    let finished = rows
        .into_iter()
        .map(|row| FinishedTask {
            href: addresses::link(state, None, &Target::task(row.space_id, row.id)),
            task_id: row.id,
            task_key: row.key,
            title: row.title,
            by: BriefAccount {
                id: row.by_id,
                name: row.by_name.unwrap_or_else(|| "Someone".to_owned()),
                kind: row.by_kind,
            },
            space: row.space,
            at: row.at,
        })
        .collect();
    Ok((finished, total))
}

/// Everything with a reason to be said today, each with its place among
/// lines of the same kind.
fn lines(
    state: &AppState,
    tasks: Vec<OpenTask>,
    notices: Vec<NotificationView>,
    today: NaiveDate,
) -> Vec<(BriefLine, i64)> {
    // A notice that a task is yours is part of that task's own line.
    let (given, notices): (Vec<_>, Vec<_>) = notices
        .into_iter()
        .partition(|notice| notice.kind == kind::ASSIGNED);
    let given: HashMap<Uuid, NotificationView> = given
        .into_iter()
        .map(|notice| (notice.subject.id, notice))
        .collect();
    let mut lines = Vec::new();
    for task in tasks {
        let notice = given.get(&task.id);
        let facts = TaskFacts {
            due: task.due_date,
            blocked: task.blocked,
            in_review: task.in_review,
            started: task.started,
            given_by: notice
                .and_then(|notice| notice.actor.as_ref())
                .map(|actor| actor.name.clone()),
            holds: task.holds,
            holds_first: task.holds_first,
        };
        let Some((why, reason)) = task_reason(&facts, today) else {
            continue;
        };
        // Longest overdue first, then how urgent it is; of the undated, the
        // one most others wait on.
        let order = match task.due_date {
            Some(due) => (due - today).num_days() * 10 + i64::from(task.priority),
            None => i64::from(task.priority) * 1_000 - task.holds.min(999),
        };
        lines.push((
            BriefLine {
                why,
                title: task.title,
                reason,
                task_id: Some(task.id),
                task_key: Some(task.key),
                notification_id: notice.map(|notice| notice.id),
                notification_kind: None,
                by: None,
                space: task.space,
                at: None,
                href: addresses::link(state, None, &Target::task(task.space_id, task.id)),
            },
            order,
        ));
    }
    // Several notices about one thing are one line: the most pressing, and
    // of those the newest (the list is newest first).
    let mut about: HashMap<(String, Uuid), usize> = HashMap::new();
    for (age, notice) in notices.into_iter().enumerate() {
        let why = notice_reason(&notice);
        // Who has waited longest comes first; anything else newest first.
        let age = i64::try_from(age).unwrap_or(i64::MAX);
        let order = if why == Why::Waiting { -age } else { age };
        let subject = (notice.subject.kind.clone(), notice.subject.id);
        let line = notice_line(why, notice);
        match about.get(&subject) {
            Some(at) if lines[*at].0.why <= why => {}
            Some(at) => lines[*at] = (line, order),
            None => {
                about.insert(subject, lines.len());
                lines.push((line, order));
            }
        }
    }
    lines
}

fn notice_reason(notice: &NotificationView) -> Why {
    if notice.request.is_some() || notice.kind == kind::RUN_WAITING {
        Why::Waiting
    } else if BROKEN.contains(&notice.kind.as_str()) {
        Why::Failed
    } else if notice.kind == kind::REVIEW_REQUESTED {
        Why::Review
    } else {
        Why::Message
    }
}

fn notice_line(why: Why, notice: NotificationView) -> BriefLine {
    let quote = notice
        .preview
        .as_deref()
        .map(quoted)
        .filter(|quote| !quote.is_empty() && !notice.title.contains(quote.as_str()));
    let (title, reason) = match (&notice.request, &notice.actor) {
        (Some(request), Some(actor)) => (
            request.title.clone(),
            format!("{} is waiting for your answer", actor.name),
        ),
        (Some(request), None) => (request.title.clone(), "Waiting for your answer".to_owned()),
        (None, _) => (
            notice.title,
            quote.unwrap_or_else(|| match why {
                Why::Waiting => "It can't go on until you answer".to_owned(),
                _ => notice.subject.title.clone(),
            }),
        ),
    };
    BriefLine {
        why,
        title,
        reason,
        task_id: None,
        task_key: None,
        notification_id: Some(notice.id),
        notification_kind: Some(notice.kind),
        by: notice.actor.map(|actor| BriefAccount {
            id: actor.id,
            name: actor.name,
            kind: actor.kind,
        }),
        space: notice.project_name,
        at: Some(notice.at),
        href: notice.href,
    }
}

/// What somebody wrote, on one line and short.
fn quoted(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= QUOTE {
        return line;
    }
    let cut: String = line.chars().take(QUOTE).collect();
    format!("{}…", cut.trim_end())
}
