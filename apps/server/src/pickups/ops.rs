//! `task_offer` and `task_offer_list` (AWD-365): put a task to whoever could
//! take it now, and see what waits for someone. Ready tasks and finished
//! work are offered by themselves; this is for one nobody took the first
//! time, or for a space that has that off.

use agent_workspace_kernel::pickups::Kind;
use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use super::tasks;
use crate::{
    error::AppError,
    ops::{
        ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<TaskOffer>();
    registry.add::<TaskOfferList>();
}

/// The most offers one read gives.
const MAX_OFFERS: i64 = 200;

/// What someone is wanted for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferFor {
    /// To do the task.
    Work,
    /// To check what was done.
    Check,
}

impl OfferFor {
    fn of(kind: &str) -> Self {
        if kind == Kind::Check.key() {
            Self::Check
        } else {
            Self::Work
        }
    }
}

pub struct TaskOffer;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskOfferInput {
    /// The task: its ID, link, or key such as AWD-12.
    pub task_id: IdRef,
}

impl Targeted for TaskOfferInput {
    fn target(&self) -> Target {
        Target::thing("task", self.task_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskOffered {
    #[schemars(with = "String")]
    pub task_id: Uuid,
    pub wanted_for: OfferFor,
    /// False when someone was being looked for already.
    pub started: bool,
}

impl Operation for TaskOffer {
    const NAME: &'static str = "task_offer";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = Some(Perm::TasksEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    /// The note on the task that agents are asked under, a moment later.
    const EMITS: &'static [&'static str] = &["message.created"];
    const TITLE: &'static str = "Find someone for a task";
    const DESCRIPTION: &'static str = "Put a task to the agents of its space, one at a time, \
        until one takes it: to do it when it is ready or started with nobody on it, to check it \
        when it is finished or in review. A task that becomes ready is offered by itself, so \
        this is for one nobody took. A task in the backlog has to be moved to a ready status \
        first. To give a task to someone in particular, assign it with task_update instead.";

    type Input = TaskOfferInput;
    type Output = TaskOffered;

    async fn run(call: &mut OpCall<'_>, input: TaskOfferInput) -> Result<TaskOffered, OpError> {
        let task_id = input.task_id.id();
        let account = call.account_id();
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let tx = call.tx().await?;
        let (wanted_for, started) = match tasks::offer_now(tx, space_id, task_id, account).await? {
            Ok((kind, started)) => (OfferFor::of(kind.key()), started),
            Err(why) => {
                return Err(OpError::Conflict {
                    reason: ConflictReason::State {
                        code: "not_offerable",
                    },
                    message: why.into(),
                    current: None,
                });
            }
        };
        call.audit_target("task", task_id, serde_json::json!({ "for": wanted_for }));
        Ok(TaskOffered {
            task_id,
            wanted_for,
            started,
        })
    }
}

pub struct TaskOfferList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskOfferListInput {
    /// The space (project): every task there someone is wanted for. Give
    /// this or task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<IdRef>,
    /// One task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<IdRef>,
}

impl Targeted for TaskOfferListInput {
    fn target(&self) -> Target {
        match (self.task, self.space) {
            (Some(task), _) => Target::thing("task", task.id()),
            (None, Some(space)) => Target::Space(space.id()),
            (None, None) => Target::Workspace(None),
        }
    }
}

/// An account asked to take a task.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OfferedTo {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    /// It has picked it up and is looking, rather than only being told.
    pub looking: bool,
}

/// A task someone is wanted for.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskOfferView {
    #[schemars(with = "String")]
    pub task_id: Uuid,
    pub wanted_for: OfferFor,
    /// open: someone is being looked for. nobody: everyone who could take
    /// it was asked and none did.
    pub state: String,
    /// Whose turn it is now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<OfferedTo>,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskOfferListOutput {
    /// The longest waiting first, at most 200.
    pub offers: Vec<TaskOfferView>,
}

#[derive(FromRow)]
struct OfferRow {
    task_id: Uuid,
    kind: String,
    state: String,
    created_at: DateTime<Utc>,
    asked_id: Option<Uuid>,
    asked_name: Option<String>,
    looking: Option<bool>,
}

impl Operation for TaskOfferList {
    const NAME: &'static str = "task_offer_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = Some(Perm::TasksView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Tasks someone is wanted for";
    const DESCRIPTION: &'static str = "The tasks of a space, or one task, that are waiting for \
        an agent to take them or to check them: whose turn it is now, and the ones nobody took. \
        Offer those again with task_offer, split them, or assign them with task_update.";

    type Input = TaskOfferListInput;
    type Output = TaskOfferListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: TaskOfferListInput,
    ) -> Result<TaskOfferListOutput, OpError> {
        let space_id = call
            .ctx
            .space_id
            .ok_or(OpError::invalid("space", "Pass a space, or one task."))?;
        let tx = call.tx().await?;
        let rows = sqlx::query_as::<_, OfferRow>(
            r#"
            SELECT waiting.task_id, waiting.kind, waiting.state, waiting.created_at,
                   asked.id AS asked_id, asked.name AS asked_name, asked.looking
            FROM (
                -- The latest of each kind for a task is the one that counts.
                SELECT DISTINCT ON (pickup.task_id, pickup.kind) pickup.*
                FROM pickups pickup
                JOIN task_rows task ON task.id = pickup.task_id
                WHERE pickup.space_id = $1 AND pickup.kind IN ('task', 'check')
                  AND task.archived_at IS NULL
                  AND ($2::uuid IS NULL OR pickup.task_id = $2)
                ORDER BY pickup.task_id, pickup.kind, pickup.created_at DESC
            ) waiting
            JOIN task_rows task ON task.id = waiting.task_id
            JOIN work_item_statuses status ON status.id = task.status_id
            LEFT JOIN LATERAL (
                SELECT request.agent_actor_id AS id, named.display_name AS name,
                       request.status = 'claimed' AS looking
                FROM reply_requests request
                CROSS JOIN LATERAL place_profile(waiting.space_id, request.agent_actor_id) named
                WHERE waiting.state = 'open' AND request.message_id = waiting.message_id
                  AND request.status IN ('pending', 'claimed')
                ORDER BY request.created_at DESC LIMIT 1
            ) asked ON true
            WHERE waiting.state = 'open'
               OR (waiting.state = 'nobody'
                   -- And it still needs someone.
                   AND CASE WHEN waiting.kind = 'check'
                            -- Finished work stays finished when nobody checks
                            -- it, so it is only listed for a week.
                            THEN status.semantic_category IN ('review', 'verification')
                                 OR (status.semantic_category = 'completed'
                                     AND waiting.updated_at > now() - interval '7 days')
                            ELSE status.semantic_category IN ('unstarted', 'started')
                                 AND task.assignee_actor_id IS NULL
                                 AND task.delegate_actor_id IS NULL
                                 AND task.blocked_reason IS NULL
                                 AND NOT EXISTS (
                                     SELECT 1 FROM work_item_claims claim
                                     WHERE claim.work_item_id = task.id
                                       AND claim.expires_at > now())
                       END)
            ORDER BY waiting.created_at, waiting.task_id
            LIMIT $3
            "#,
        )
        .bind(space_id)
        .bind(input.task.map(|task| task.id()))
        .bind(MAX_OFFERS)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        Ok(TaskOfferListOutput {
            offers: rows
                .into_iter()
                .map(|row| TaskOfferView {
                    task_id: row.task_id,
                    wanted_for: OfferFor::of(&row.kind),
                    state: row.state,
                    asked: row
                        .asked_id
                        .zip(row.asked_name)
                        .map(|(id, name)| OfferedTo {
                            id,
                            name,
                            looking: row.looking.unwrap_or(false),
                        }),
                    since: row.created_at,
                })
                .collect(),
        })
    }
}
