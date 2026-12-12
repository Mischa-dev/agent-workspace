//! Wake receipts (AWD-283, AWD-285): what became of telling an account a
//! task is theirs.
//!
//! Assigning or handing a task to an account emits an event addressed to
//! it. Three things can then happen, and each is easy to mistake for the
//! next: the wake is delivered (a receiver answered), the account claims
//! the task for that wake, and a result or a blocker is left on the task.
//! A receipt keeps them apart, one row per event and account, so a retry
//! or a replay changes that row and never starts the work twice:
//!
//! - delivery is copied from the account's deliveries as they change (a
//!   trigger on `deliveries`, so every writer is covered);
//! - a claim that names the wake (`task_claim` with `wake`) is taken once,
//!   by the server, and refused when the wake no longer stands;
//! - an outcome is stamped where the task itself changes.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use crate::error::AppError;

/// Why the account was told.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeKind {
    Assigned,
    Delegated,
}

impl WakeKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Assigned => "assigned",
            Self::Delegated => "delegated",
        }
    }
}

/// What the account left on the task after it was woken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// It moved the task on for review, or finished it.
    Result,
    /// It marked the task blocked.
    Blocker,
    /// It let the task go with a note for whoever is next.
    HandedOff,
    /// It let the task go without one.
    Released,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Result => "result",
            Self::Blocker => "blocker",
            Self::HandedOff => "handed_off",
            Self::Released => "released",
        }
    }
}

/// Opens the receipt for `event_id`, which told `account` that `task_id`
/// is theirs, in the transaction that emitted it. Someone who gave the
/// task to themselves is told nothing, so there is nothing to keep.
pub async fn open(
    connection: &mut PgConnection,
    space_id: Uuid,
    task_id: Uuid,
    event_id: Uuid,
    kind: WakeKind,
    account: Uuid,
    asked_by: Uuid,
) -> Result<(), AppError> {
    if account == asked_by {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO wake_receipts (id, workspace_id, space_id, task_id, event_id, kind, \
             account_id, asked_by_account_id, delivery_expected) \
         SELECT $1, space.organization_id, space.id, $3, $4, $5, $6, $7, \
                EXISTS (SELECT 1 FROM agent_connections pushed \
                        WHERE pushed.account_id = $6 AND pushed.state = 'active' \
                          AND pushed.webhook_url IS NOT NULL) \
         FROM projects space WHERE space.id = $2 \
         ON CONFLICT (event_id, account_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(space_id)
    .bind(task_id)
    .bind(event_id)
    .bind(kind.as_str())
    .bind(account)
    .bind(asked_by)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Why a claim that named a wake was refused: a code a caller can branch
/// on, and words for whoever reads the answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: &'static str,
    /// The receipt to note the refusal on, when the wake is the caller's.
    pub receipt: Option<Uuid>,
}

#[derive(Debug, FromRow)]
struct Standing {
    id: Uuid,
    task_id: Uuid,
    space_id: Uuid,
    kind: String,
    claimed: bool,
    task_space: Option<Uuid>,
    assignee: Option<Uuid>,
    delegate: Option<Uuid>,
    blocked: bool,
    archived: bool,
    status: Option<String>,
    superseded: bool,
}

/// Whether `account` may still claim `task_id` for the wake `event_id`:
/// the receipt to take when it may, the refusal when not. A wake stands
/// while the task is still the account's the way the wake said, is open,
/// and nothing newer has told the account about it since.
pub async fn standing(
    connection: &mut PgConnection,
    space_id: Uuid,
    task_id: Uuid,
    account: Uuid,
    event_id: Uuid,
) -> Result<Result<Uuid, Refusal>, AppError> {
    let found = sqlx::query_as::<_, Standing>(
        "SELECT receipt.id, receipt.task_id, receipt.space_id, receipt.kind, \
                receipt.claimed_at IS NOT NULL AS claimed, \
                task.project_id AS task_space, task.assignee_actor_id AS assignee, \
                task.delegate_actor_id AS delegate, \
                COALESCE(task.blocked_reason IS NOT NULL, false) AS blocked, \
                COALESCE(task.archived_at IS NOT NULL, false) AS archived, \
                status.semantic_category AS status, \
                EXISTS (SELECT 1 FROM wake_receipts newer \
                        WHERE newer.task_id = receipt.task_id \
                          AND newer.account_id = receipt.account_id \
                          AND (newer.created_at, newer.id) > (receipt.created_at, receipt.id)) \
                    AS superseded \
         FROM wake_receipts receipt \
         LEFT JOIN task_rows task ON task.id = receipt.task_id \
         LEFT JOIN work_item_statuses status ON status.id = task.status_id \
         WHERE receipt.event_id = $1 AND receipt.account_id = $2",
    )
    .bind(event_id)
    .bind(account)
    .fetch_optional(&mut *connection)
    .await?;
    let refuse = |receipt: Option<Uuid>, code: &'static str, message: &'static str| {
        Ok(Err(Refusal {
            code,
            message,
            receipt,
        }))
    };
    let Some(wake) = found else {
        return refuse(
            None,
            "wake_unknown",
            "That isn't a wake that gave you a task. Claim without it if the task is yours to \
             take.",
        );
    };
    let noted = Some(wake.id);
    if wake.task_id != task_id {
        return refuse(
            noted,
            "wake_other_task",
            "That wake is for another task. Claim the task it names.",
        );
    }
    if wake.space_id != space_id || wake.task_space != Some(space_id) {
        return refuse(
            noted,
            "wake_moved",
            "The task has moved to another space since that wake. Don't start on it from here.",
        );
    }
    if wake.claimed {
        return refuse(
            noted,
            "wake_claimed",
            "That wake was already claimed once. Don't start the work again: read the task \
             for where it stands.",
        );
    }
    if wake.superseded {
        return refuse(
            noted,
            "wake_superseded",
            "You were told about this task again since that wake. Use the newer one.",
        );
    }
    if wake.archived {
        return refuse(noted, "task_archived", "That task is archived.");
    }
    if matches!(wake.status.as_deref(), Some("completed" | "canceled")) {
        return refuse(
            noted,
            "task_finished",
            "That task is already finished or cancelled.",
        );
    }
    if wake.blocked {
        return refuse(
            noted,
            "task_blocked",
            "That task is marked blocked. It waits for whoever can clear the blocker.",
        );
    }
    let still_theirs = match wake.kind.as_str() {
        // Assigned to them, and not handed on to someone else since.
        "assigned" => {
            wake.assignee == Some(account) && wake.delegate.is_none_or(|held| held == account)
        }
        _ => wake.delegate == Some(account),
    };
    if !still_theirs {
        return refuse(
            noted,
            "wake_reassigned",
            "The task was given to someone else since that wake. It is no longer yours to \
             start.",
        );
    }
    Ok(Ok(wake.id))
}

/// Takes the receipt for the one claim it allows. False when another
/// claim took it first.
pub async fn take(connection: &mut PgConnection, receipt: Uuid) -> Result<bool, AppError> {
    Ok(sqlx::query(
        "UPDATE wake_receipts SET claimed_at = now(), refused_code = NULL, refused_at = NULL \
         WHERE id = $1 AND claimed_at IS NULL",
    )
    .bind(receipt)
    .execute(&mut *connection)
    .await?
    .rows_affected()
        == 1)
}

/// Notes on the receipt that a claim naming it was refused. The claim's
/// own transaction is rolled back with the refusal, so this is written on
/// its own; it changes one row nothing else in that transaction holds.
/// Best effort: the refusal already answered the caller.
pub async fn note_refusal(pool: &PgPool, receipt: Uuid, code: &'static str) {
    let noted = crate::db::scoped_one(pool, async |connection| {
        sqlx::query(
            "UPDATE wake_receipts SET refused_code = $2, refused_at = now() \
             WHERE id = $1 AND claimed_at IS NULL",
        )
        .bind(receipt)
        .bind(code)
        .execute(connection)
        .await
        .map(|_| ())
    })
    .await;
    if let Err(error) = noted {
        tracing::warn!(error = %error, "wake receipt: refusal not noted");
    }
}

/// Stamps what `account` left on the task onto its latest receipt there.
/// A result or a blocker is the latest word; letting the task go is noted
/// only when nothing else was.
pub async fn outcome(
    connection: &mut PgConnection,
    task_id: Uuid,
    account: Uuid,
    outcome: Outcome,
) -> Result<(), AppError> {
    let only_if_none = matches!(outcome, Outcome::HandedOff | Outcome::Released);
    sqlx::query(
        "UPDATE wake_receipts SET outcome = $3, outcome_at = now() \
         WHERE id = (SELECT latest.id FROM wake_receipts latest \
                     WHERE latest.task_id = $1 AND latest.account_id = $2 \
                     ORDER BY latest.created_at DESC, latest.id DESC LIMIT 1) \
           AND (outcome IS NULL OR NOT $4)",
    )
    .bind(task_id)
    .bind(account)
    .bind(outcome.as_str())
    .bind(only_if_none)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Whether a status in `category` is a result: the work was put up for
/// review or checking, or finished.
pub fn is_result(category: &str) -> bool {
    matches!(category, "review" | "verification" | "completed")
}

/// A status's category.
pub async fn status_category(
    connection: &mut PgConnection,
    status_id: Uuid,
) -> Result<Option<String>, AppError> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT semantic_category FROM work_item_statuses WHERE id = $1",
    )
    .bind(status_id)
    .fetch_optional(&mut *connection)
    .await?)
}

// --- reading -------------------------------------------------------------------

/// Someone named on a receipt.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeAccount {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
}

/// Whether the wake reached somewhere.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeDelivery {
    /// Whether the account had an address wakes are pushed to. Without
    /// one, nothing is sent: it reads its events itself.
    pub expected: bool,
    /// none, queued, skipped (not sent: the account could no longer hear
    /// it), retrying, failed (given up) or accepted. Accepted means the
    /// receiver answered that it took the call. It does not mean work
    /// started.
    pub state: String,
    pub attempts: i32,
    /// The HTTP status the receiver last answered with, if it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// Whether the account took the task for this wake.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeClaim {
    /// claimed (a claim named this wake, once), unverified (the account
    /// worked on the task after the wake, but no claim named it, so the
    /// server can't say this wake started that work), refused (a claim
    /// named it and was refused) or none.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// For refused: why, as the claim was answered (wake_claimed,
    /// wake_reassigned, claimed and so on).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused_because: Option<String>,
}

/// What the account left on the task.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeOutcome {
    /// result (moved on for review, or finished), blocker (marked
    /// blocked), handed_off, released, expired (its claim ran out with
    /// nothing left on the task) or none.
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// One wake of a task, as the task shows it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WakeView {
    /// The event that told the account, as its deliveries name it. Pass it
    /// as `wake` to task_claim.
    pub event_id: String,
    /// assigned or delegated.
    pub kind: String,
    pub account: WakeAccount,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_by: Option<WakeAccount>,
    pub at: String,
    pub delivery: WakeDelivery,
    pub claim: WakeClaim,
    pub outcome: WakeOutcome,
}

#[derive(Debug, FromRow)]
struct WakeRow {
    event_id: Uuid,
    kind: String,
    account_id: Uuid,
    account_name: String,
    asked_by_account_id: Option<Uuid>,
    asked_by_name: Option<String>,
    created_at: DateTime<Utc>,
    delivery_expected: bool,
    delivery_state: String,
    delivery_attempts: i32,
    delivery_status: Option<i32>,
    delivery_at: Option<DateTime<Utc>>,
    claimed_at: Option<DateTime<Utc>>,
    refused_code: Option<String>,
    refused_at: Option<DateTime<Utc>>,
    outcome: Option<String>,
    outcome_at: Option<DateTime<Utc>>,
    /// The account holds the task now, by a claim made after the wake.
    holds_since: Option<DateTime<Utc>>,
}

impl From<WakeRow> for WakeView {
    fn from(row: WakeRow) -> Self {
        let time = |at: DateTime<Utc>| at.to_rfc3339();
        let claim = if let Some(at) = row.claimed_at {
            WakeClaim {
                state: "claimed",
                at: Some(time(at)),
                refused_because: None,
            }
        } else if row.holds_since.is_some() || row.outcome.is_some() {
            WakeClaim {
                state: "unverified",
                at: row.holds_since.map(time),
                refused_because: None,
            }
        } else if let (Some(code), Some(at)) = (row.refused_code, row.refused_at) {
            WakeClaim {
                state: "refused",
                at: Some(time(at)),
                refused_because: Some(code),
            }
        } else {
            WakeClaim {
                state: "none",
                at: None,
                refused_because: None,
            }
        };
        let outcome = match (row.outcome, row.outcome_at) {
            (Some(state), at) => WakeOutcome {
                state,
                at: at.map(time),
            },
            (None, _) if row.claimed_at.is_some() && row.holds_since.is_none() => WakeOutcome {
                state: "expired".to_owned(),
                at: None,
            },
            (None, _) => WakeOutcome {
                state: "none".to_owned(),
                at: None,
            },
        };
        Self {
            event_id: crate::delivery::envelope::event_id(row.event_id),
            kind: row.kind,
            account: WakeAccount {
                id: row.account_id,
                name: row.account_name,
            },
            asked_by: row
                .asked_by_account_id
                .zip(row.asked_by_name)
                .map(|(id, name)| WakeAccount { id, name }),
            at: time(row.created_at),
            delivery: WakeDelivery {
                expected: row.delivery_expected,
                state: row.delivery_state,
                attempts: row.delivery_attempts,
                status: row.delivery_status,
                at: row.delivery_at.map(time),
            },
            claim,
            outcome,
        }
    }
}

/// The most wakes of one task that are listed.
pub const MAX_LISTED: i64 = 30;

/// A task's wakes, newest first.
pub async fn list(connection: &mut PgConnection, task_id: Uuid) -> Result<Vec<WakeView>, AppError> {
    Ok(sqlx::query_as::<_, WakeRow>(
        "SELECT receipt.event_id, receipt.kind, receipt.account_id, \
                COALESCE(member.display_name, 'Former member') AS account_name, \
                receipt.asked_by_account_id, asker.display_name AS asked_by_name, \
                receipt.created_at, receipt.delivery_expected, receipt.delivery_state, \
                receipt.delivery_attempts, receipt.delivery_status, receipt.delivery_at, \
                receipt.claimed_at, receipt.refused_code, receipt.refused_at, \
                receipt.outcome, receipt.outcome_at, \
                held.claimed_at AS holds_since \
         FROM wake_receipts receipt \
         LEFT JOIN project_memberships member \
           ON member.project_id = receipt.space_id AND member.actor_id = receipt.account_id \
         LEFT JOIN project_memberships asker \
           ON asker.project_id = receipt.space_id \
          AND asker.actor_id = receipt.asked_by_account_id \
         LEFT JOIN work_item_claims held \
           ON held.work_item_id = receipt.task_id AND held.actor_id = receipt.account_id \
          AND held.expires_at > now() AND held.claimed_at >= receipt.created_at \
         WHERE receipt.task_id = $1 \
         ORDER BY receipt.created_at DESC, receipt.id DESC LIMIT $2",
    )
    .bind(task_id)
    .bind(MAX_LISTED)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .map(WakeView::from)
    .collect())
}
