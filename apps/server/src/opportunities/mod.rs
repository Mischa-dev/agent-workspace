//! Opportunities: a light thing between an event and a task, for any
//! account's agenda (usually an agent's). Something is noticed, checked
//! cheaply, then dismissed, kept to revisit, or investigated, and in the end
//! suggested or done, with an outcome. Each one can wait for something (a
//! time the server watches; an event, a thing or a note the holder watches)
//! and expires. A person teaches an account by writing one for it
//! (`origin = taught`). Feedback comes in four parts: interest, timing,
//! execution and permission. One can be promoted into a task.
//!
//! Who sees one: whoever may see the space's tasks, or, when it is private,
//! only who recorded it, its holder and who it is for
//! (`opportunity_open_to` in SQL). Its events name ids and stages, never its
//! text, and a private one's events go to those accounts alone.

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
    jobs::JobRegistry,
};

/// noticed, checked, then dismissed, revisit or investigating, then
/// suggested or done; promoted and expired are set by the server.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "OpportunityStage")]
pub enum Stage {
    // Seen, not yet looked at.
    Noticed,
    // A cheap check was made.
    Checked,
    // Not worth it.
    Dismissed,
    // Not now: look again later (often with a wait).
    Revisit,
    // Being looked into properly.
    Investigating,
    // Put to someone to decide.
    Suggested,
    // Done without asking.
    Done,
    // Became a task (opportunity_promote).
    Promoted,
    // Its time ran out before anything came of it.
    Expired,
}

impl Stage {
    pub const ALL: [Self; 9] = [
        Self::Noticed,
        Self::Checked,
        Self::Dismissed,
        Self::Revisit,
        Self::Investigating,
        Self::Suggested,
        Self::Done,
        Self::Promoted,
        Self::Expired,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Noticed => "noticed",
            Self::Checked => "checked",
            Self::Dismissed => "dismissed",
            Self::Revisit => "revisit",
            Self::Investigating => "investigating",
            Self::Suggested => "suggested",
            Self::Done => "done",
            Self::Promoted => "promoted",
            Self::Expired => "expired",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|stage| stage.key() == value)
    }

    /// Nothing more comes of it: it no longer waits or expires.
    pub const fn closed(self) -> bool {
        matches!(
            self,
            Self::Dismissed | Self::Done | Self::Promoted | Self::Expired
        )
    }

    /// Whether a caller may move one here by hand: promoting makes a task
    /// (opportunity_promote) and expiring is the server's.
    pub const fn settable(self) -> bool {
        !matches!(self, Self::Promoted | Self::Expired)
    }
}

/// noticed, or taught (a person wrote it down for its holder).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "OpportunityOrigin")]
pub enum Origin {
    // Its holder (or anyone) noticed it.
    Noticed,
    // A person wrote it down for its holder: "I wish you'd suggested this".
    Taught,
}

impl Origin {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Noticed => "noticed",
            Self::Taught => "taught",
        }
    }
}

// How it went.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "OpportunityOutcome")]
pub enum Outcome {
    Worked,
    Partly,
    DidNotWork,
    Unknown,
}

impl Outcome {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Worked => "worked",
            Self::Partly => "partly",
            Self::DidNotWork => "did_not_work",
            Self::Unknown => "unknown",
        }
    }
}

// Was it worth noticing?
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "FeedbackInterest")]
pub enum Interest {
    Yes,
    Maybe,
    No,
}

// Did it come at the right time?
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "FeedbackTiming")]
pub enum Timing {
    Right,
    TooEarly,
    TooLate,
}

// Was it done well?
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "FeedbackExecution")]
pub enum Execution {
    Good,
    Okay,
    Poor,
}

/// What the holder may do with ones like it next time.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "FeedbackPermission")]
pub enum Permission {
    // Do it without asking.
    JustDo,
    // Do it, and say so.
    TellMe,
    // Ask before doing it.
    AskFirst,
    // Don't.
    Never,
}

macro_rules! keyed {
    ($($ty:ident { $($variant:ident => $key:literal),* $(,)? })*) => {
        $(impl $ty {
            pub const fn key(self) -> &'static str {
                match self { $(Self::$variant => $key),* }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value { $($key => Some(Self::$variant),)* _ => None }
            }
        })*
    };
}

keyed! {
    Interest { Yes => "yes", Maybe => "maybe", No => "no" }
    Timing { Right => "right", TooEarly => "too_early", TooLate => "too_late" }
    Execution { Good => "good", Okay => "okay", Poor => "poor" }
    Permission { JustDo => "just_do", TellMe => "tell_me", AskFirst => "ask_first", Never => "never" }
}

/// One row as stored.
#[derive(Clone, Debug, FromRow)]
pub struct Row {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub space_id: Uuid,
    pub title: String,
    pub detail: String,
    pub why: String,
    pub kind: String,
    pub origin: String,
    pub stage: String,
    pub confidence: Option<f32>,
    pub holder_account_id: Option<Uuid>,
    pub for_account_id: Option<Uuid>,
    pub private: bool,
    pub about_kind: Option<String>,
    pub about_id: Option<Uuid>,
    pub wait_until: Option<DateTime<Utc>>,
    pub wait_event: Option<String>,
    pub wait_thing_id: Option<Uuid>,
    pub wait_note: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub outcome: Option<String>,
    pub outcome_note: String,
    pub task_id: Option<Uuid>,
    pub data: serde_json::Value,
    pub version: i64,
    pub created_by_actor_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

pub(crate) const COLUMNS: &str = "o.id, o.workspace_id, o.space_id, o.title, o.detail, o.why, o.kind, \
    o.origin, o.stage, o.confidence, o.holder_account_id, o.for_account_id, o.private, \
    o.about_kind, o.about_id, o.wait_until, o.wait_event, o.wait_thing_id, o.wait_note, \
    o.expires_at, o.outcome, o.outcome_note, o.task_id, o.data, o.version, \
    o.created_by_actor_id, o.created_at, o.updated_at, o.closed_at";

impl Row {
    pub fn stage(&self) -> Stage {
        Stage::parse(&self.stage).unwrap_or(Stage::Noticed)
    }

    /// Who hears about a private one: who recorded it, its holder and who
    /// it is for, once each.
    pub fn audience(&self) -> Vec<Uuid> {
        let mut accounts = vec![self.created_by_actor_id];
        for account in [self.holder_account_id, self.for_account_id]
            .into_iter()
            .flatten()
        {
            if !accounts.contains(&account) {
                accounts.push(account);
            }
        }
        accounts
    }

    /// Who is told when it is taught or its wait ends: its holder, else who
    /// it is for, else who recorded it.
    pub fn addressee(&self) -> Uuid {
        self.holder_account_id
            .or(self.for_account_id)
            .unwrap_or(self.created_by_actor_id)
    }
}

/// One row, as `viewer` may see it.
pub async fn get(
    connection: &mut PgConnection,
    id: Uuid,
    viewer: Uuid,
) -> Result<Option<Row>, AppError> {
    Ok(sqlx::query_as::<_, Row>(&format!(
        "SELECT {COLUMNS} FROM opportunities o WHERE o.id = $1 AND opportunity_open_to(o, $2)"
    ))
    .bind(id)
    .bind(viewer)
    .fetch_optional(connection)
    .await?)
}

/// One row locked for a change, as `viewer` may see it.
pub async fn lock(
    connection: &mut PgConnection,
    id: Uuid,
    viewer: Uuid,
) -> Result<Option<Row>, AppError> {
    Ok(sqlx::query_as::<_, Row>(&format!(
        "SELECT {COLUMNS} FROM opportunities o \
         WHERE o.id = $1 AND opportunity_open_to(o, $2) FOR UPDATE"
    ))
    .bind(id)
    .bind(viewer)
    .fetch_optional(connection)
    .await?)
}

/// What a list asks for.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub space_id: Uuid,
    pub stages: Vec<String>,
    pub holder: Option<Uuid>,
    pub for_account: Option<Uuid>,
    pub origin: Option<String>,
    pub include_closed: bool,
    /// Only ones whose wait time has passed or that wait for nothing.
    pub ready_only: bool,
}

/// A space's opportunities `viewer` may see, most recently changed first.
/// When the call is held to who asked for it (K1.25), `bound` is that
/// account, and must be able to see each one too.
pub async fn list(
    connection: &mut PgConnection,
    viewer: Uuid,
    bound: Option<Uuid>,
    filter: &Filter,
    limit: i64,
    offset: i64,
) -> Result<Vec<Row>, AppError> {
    Ok(sqlx::query_as::<_, Row>(&format!(
        "SELECT {COLUMNS} FROM opportunities o \
         WHERE o.space_id = $1 AND opportunity_open_to(o, $2) \
           AND (cardinality($3::text[]) = 0 OR o.stage = ANY($3)) \
           AND ($4::uuid IS NULL OR o.holder_account_id = $4) \
           AND ($5::uuid IS NULL OR o.for_account_id = $5) \
           AND ($6::text IS NULL OR o.origin = $6) \
           AND ($7 OR o.closed_at IS NULL OR cardinality($3::text[]) > 0) \
           AND (NOT $8 OR o.wait_until IS NULL OR o.wait_until <= now()) \
           AND ($11::uuid IS NULL OR opportunity_open_to(o, $11)) \
         ORDER BY o.updated_at DESC, o.id DESC LIMIT $9 OFFSET $10"
    ))
    .bind(filter.space_id)
    .bind(viewer)
    .bind(&filter.stages)
    .bind(filter.holder)
    .bind(filter.for_account)
    .bind(filter.origin.as_deref())
    .bind(filter.include_closed)
    .bind(filter.ready_only)
    .bind(limit)
    .bind(offset)
    .bind(bound)
    .fetch_all(connection)
    .await?)
}

/// What one says, as text: what a guard's terms are looked for in when it
/// becomes a task. Empty for one that isn't there.
pub(crate) async fn words(connection: &mut PgConnection, id: Uuid) -> Result<String, AppError> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT concat_ws(E'\\n', title, detail, why) FROM opportunities WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(connection)
    .await?
    .unwrap_or_default())
}

/// A new opportunity, already checked.
#[derive(Clone, Debug)]
pub struct New {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub space_id: Uuid,
    pub title: String,
    pub detail: String,
    pub why: String,
    pub kind: String,
    pub origin: Origin,
    pub stage: Stage,
    pub confidence: Option<f32>,
    pub holder: Option<Uuid>,
    pub for_account: Option<Uuid>,
    pub private: bool,
    pub about: Option<(String, Uuid)>,
    pub wait: Wait,
    pub expires_at: Option<DateTime<Utc>>,
    pub data: serde_json::Value,
    pub created_by: Uuid,
}

/// What an opportunity waits for.
#[derive(Clone, Debug, Default)]
pub struct Wait {
    pub until: Option<DateTime<Utc>>,
    pub event: Option<String>,
    pub thing_id: Option<Uuid>,
    pub note: String,
}

pub async fn insert(connection: &mut PgConnection, new: &New) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO opportunities (id, workspace_id, space_id, title, detail, why, kind, origin, \
             stage, confidence, holder_account_id, for_account_id, private, about_kind, about_id, \
             wait_until, wait_event, wait_thing_id, wait_note, expires_at, data, \
             created_by_actor_id, closed_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, \
             $18, $19, $20, $21, $22, CASE WHEN $23 THEN now() END)",
    )
    .bind(new.id)
    .bind(new.workspace_id)
    .bind(new.space_id)
    .bind(&new.title)
    .bind(&new.detail)
    .bind(&new.why)
    .bind(&new.kind)
    .bind(new.origin.key())
    .bind(new.stage.key())
    .bind(new.confidence)
    .bind(new.holder)
    .bind(new.for_account)
    .bind(new.private)
    .bind(new.about.as_ref().map(|(kind, _)| kind.as_str()))
    .bind(new.about.as_ref().map(|(_, id)| *id))
    .bind(new.wait.until)
    .bind(new.wait.event.as_deref())
    .bind(new.wait.thing_id)
    .bind(&new.wait.note)
    .bind(new.expires_at)
    .bind(&new.data)
    .bind(new.created_by)
    .bind(new.stage.closed())
    .execute(connection)
    .await?;
    Ok(())
}

/// Who hears of a change to `row`: its space, or for a private one each
/// account in its audience.
pub fn audiences(row: &Row) -> Vec<Audience> {
    if row.private {
        row.audience().into_iter().map(Audience::Account).collect()
    } else {
        vec![Audience::Space]
    }
}

/// Tells who may hear of a change to `row`.
pub async fn announce(
    connection: &mut PgConnection,
    row: &Row,
    ty: &'static events::EventType,
    changes: &[&str],
    actor: Option<Uuid>,
) -> Result<(), AppError> {
    announce_to(connection, row, ty, changes, actor, &[]).await
}

/// [`announce`], and also tell `also` (who heard of it before a change
/// that hid it from them). Each audience is told once; an account can still
/// hear twice, as itself and as one of the space, when `private` changes.
pub async fn announce_to(
    connection: &mut PgConnection,
    row: &Row,
    ty: &'static events::EventType,
    changes: &[&str],
    actor: Option<Uuid>,
    also: &[Audience],
) -> Result<(), AppError> {
    let payload = json!({
        "opportunityId": row.id,
        "stage": row.stage,
        "origin": row.origin,
        "holderId": row.holder_account_id,
    });
    let mut told = audiences(row);
    for audience in also {
        if !told.contains(audience) {
            told.push(*audience);
        }
    }
    for audience in told {
        let mut event = NewEvent::thing(ty, row.space_id, "opportunity", row.id)
            .workspace(row.workspace_id)
            .version(row.version)
            .changes(changes)
            .audience(audience)
            .payload(payload.clone());
        if let Some(actor) = actor {
            event = event.actor(actor);
        }
        events::emit(&mut *connection, event).await?;
    }
    Ok(())
}

/// Tells `row`'s addressee alone (`opportunity.taught`, `opportunity.due`).
pub async fn address(
    connection: &mut PgConnection,
    row: &Row,
    ty: &'static events::EventType,
    actor: Option<Uuid>,
) -> Result<(), AppError> {
    let mut event = NewEvent::thing(ty, row.space_id, "opportunity", row.id)
        .workspace(row.workspace_id)
        .version(row.version)
        .audience(Audience::Account(row.addressee()))
        .payload(json!({
            "opportunityId": row.id,
            "stage": row.stage,
            "origin": row.origin,
        }));
    if let Some(actor) = actor {
        event = event.actor(actor);
    }
    events::emit(connection, event).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The sweep: waits that end and opportunities that expire.

const SWEEP_KIND: &str = "opportunities.sweep";
/// Most rows one round of the sweep moves.
const SWEEP_BATCH: i64 = 200;

pub fn register_jobs(registry: &mut JobRegistry) {
    registry.register(SWEEP_KIND, |context| async move {
        while sweep(&context.state.pool, SWEEP_BATCH).await? == SWEEP_BATCH as usize {}
        Ok(())
    });
    registry.every(SWEEP_KIND, std::time::Duration::from_secs(60));
}

/// Ends the waits that are due (telling each addressee) and expires the
/// open opportunities whose time ran out, at most `limit` of each; returns
/// the larger of the two counts, for a caller that goes on while a round is
/// full.
pub async fn sweep(pool: &sqlx::PgPool, limit: i64) -> Result<usize, AppError> {
    // Due rows are found across every workspace.
    crate::tenancy::system("opportunities.sweep", Box::pin(sweep_here(pool, limit))).await
}

async fn sweep_here(pool: &sqlx::PgPool, limit: i64) -> Result<usize, AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    // Expiry first: one whose time ran out while it waited is over, and
    // nobody is woken for it. Each row is apart from the others, so one
    // that fails doesn't keep every workspace's from ending.
    let expired = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM opportunities \
         WHERE expires_at <= now() AND closed_at IS NULL \
         ORDER BY expires_at LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(limit)
    .fetch_all(&mut *transaction)
    .await?;
    let mut moved_out = 0;
    for id in expired {
        let done = crate::jobs::row_apart(&mut transaction, SWEEP_KIND, id, async |apart| {
            let row = sqlx::query_as::<_, Row>(&format!(
                "UPDATE opportunities o SET stage = 'expired', closed_at = now(), \
                     wait_until = NULL, version = o.version + 1, updated_at = now() \
                 WHERE o.id = $1 RETURNING {COLUMNS}"
            ))
            .bind(id)
            .fetch_one(&mut **apart)
            .await?;
            announce(apart, &row, &catalog::OPPORTUNITY_UPDATED, &["stage"], None).await
        })
        .await?;
        moved_out += usize::from(done.is_some());
    }
    let waited = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM opportunities \
         WHERE wait_until <= now() AND closed_at IS NULL \
         ORDER BY wait_until LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(limit)
    .fetch_all(&mut *transaction)
    .await?;
    let mut woken = 0;
    for id in waited {
        let done = crate::jobs::row_apart(&mut transaction, SWEEP_KIND, id, async |apart| {
            let row = sqlx::query_as::<_, Row>(&format!(
                "UPDATE opportunities o SET wait_until = NULL, version = o.version + 1, \
                     updated_at = now() \
                 WHERE o.id = $1 RETURNING {COLUMNS}"
            ))
            .bind(id)
            .fetch_one(&mut **apart)
            .await?;
            address(apart, &row, &catalog::OPPORTUNITY_DUE, None).await?;
            announce(
                apart,
                &row,
                &catalog::OPPORTUNITY_UPDATED,
                &["waitUntil"],
                None,
            )
            .await
        })
        .await?;
        woken += usize::from(done.is_some());
    }
    transaction.commit().await?;
    Ok(moved_out.max(woken))
}

// ---------------------------------------------------------------------------
// Feedback

#[derive(Clone, Debug, FromRow)]
pub struct FeedbackRow {
    pub id: Uuid,
    pub actor_id: Uuid,
    pub interest: Option<String>,
    pub timing: Option<String>,
    pub execution: Option<String>,
    pub permission: Option<String>,
    pub note: String,
    pub created_at: DateTime<Utc>,
}

/// Feedback on one opportunity, newest first.
pub async fn feedback_of(
    connection: &mut PgConnection,
    opportunity: Uuid,
    limit: i64,
) -> Result<Vec<FeedbackRow>, AppError> {
    Ok(sqlx::query_as::<_, FeedbackRow>(
        "SELECT id, actor_id, interest, timing, execution, permission, note, created_at \
         FROM opportunity_feedback WHERE opportunity_id = $1 \
         ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(opportunity)
    .bind(limit)
    .fetch_all(connection)
    .await?)
}

/// Feedback to keep, already checked: at least one part given.
#[derive(Clone, Debug, Default)]
pub struct NewFeedback {
    pub interest: Option<Interest>,
    pub timing: Option<Timing>,
    pub execution: Option<Execution>,
    pub permission: Option<Permission>,
    pub note: String,
}

impl NewFeedback {
    pub fn is_empty(&self) -> bool {
        self.interest.is_none()
            && self.timing.is_none()
            && self.execution.is_none()
            && self.permission.is_none()
            && self.note.is_empty()
    }
}

pub async fn insert_feedback(
    connection: &mut PgConnection,
    row: &Row,
    actor: Uuid,
    feedback: &NewFeedback,
) -> Result<Uuid, AppError> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO opportunity_feedback (id, workspace_id, space_id, opportunity_id, actor_id, \
             interest, timing, execution, permission, note) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(row.workspace_id)
    .bind(row.space_id)
    .bind(row.id)
    .bind(actor)
    .bind(feedback.interest.map(Interest::key))
    .bind(feedback.timing.map(Timing::key))
    .bind(feedback.execution.map(Execution::key))
    .bind(feedback.permission.map(Permission::key))
    .bind(&feedback.note)
    .execute(connection)
    .await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_round_trip_and_close() {
        for stage in Stage::ALL {
            assert_eq!(Stage::parse(stage.key()), Some(stage));
        }
        let closed: Vec<_> = Stage::ALL
            .into_iter()
            .filter(|s| s.closed())
            .map(Stage::key)
            .collect();
        assert_eq!(closed, ["dismissed", "done", "promoted", "expired"]);
        assert!(!Stage::Promoted.settable());
        assert!(!Stage::Expired.settable());
        assert!(Stage::Revisit.settable());
    }

    #[test]
    fn feedback_parts_round_trip() {
        for value in ["yes", "maybe", "no"] {
            assert_eq!(Interest::parse(value).map(Interest::key), Some(value));
        }
        for value in ["just_do", "tell_me", "ask_first", "never"] {
            assert_eq!(Permission::parse(value).map(Permission::key), Some(value));
        }
        assert!(NewFeedback::default().is_empty());
    }
}
