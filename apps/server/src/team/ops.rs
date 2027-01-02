//! `task_offer` (AWD-365): tell the team about a task now. Ready tasks and
//! finished work are brought up by themselves; this is for one nobody took
//! the first time, or for a space that has that off.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::tasks::{self, News};
use crate::ops::{
    ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
    Targeted, refs::IdRef,
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<TaskOffer>();
}

/// What someone is wanted for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferFor {
    /// To do the task.
    Work,
    /// To look at what was done.
    Check,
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
    /// False when the team was about to be told already.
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
    const TITLE: &'static str = "Tell the team about a task";
    const DESCRIPTION: &'static str = "Tell every agent of a task's space about it at once, so \
        one of them takes it: to do it when it is ready or started with nobody on it, to check \
        it when it is finished or in review. A task that becomes ready is brought up by itself, \
        so this is for one nobody took. A task in the backlog has to be moved to a ready status \
        first. To give a task to someone in particular, assign it with task_update instead.";

    type Input = TaskOfferInput;
    type Output = TaskOffered;

    async fn run(call: &mut OpCall<'_>, input: TaskOfferInput) -> Result<TaskOffered, OpError> {
        let task_id = input.task_id.id();
        let account = call.account_id();
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let tx = call.tx().await?;
        let (wanted_for, started) =
            match tasks::tell_the_team(tx, space_id, task_id, account).await? {
                Ok((News::Check, started)) => (OfferFor::Check, started),
                Ok((_, started)) => (OfferFor::Work, started),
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
