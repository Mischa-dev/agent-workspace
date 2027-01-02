//! Who is working now (AWD-350): answers being written in the conversations
//! the caller sees, and tasks someone has taken up, each with one line
//! saying what they are doing. What an answer holds so far comes with
//! `reply_work_get` and the `reply.live` frames that follow.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    access::{self, Need},
    addresses::Target as Address,
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

/// The most of each kind listed: who started last comes first.
const MOST: i64 = 50;
const ASKED_CHARACTERS: i32 = 280;

/// Who is working now.
pub(crate) struct WorkingList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkingListInput {
    /// Only this space (project).
    #[serde(default, alias = "projectId", skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// Only work on this task: its id or link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<IdRef>,
}

impl Targeted for WorkingListInput {
    fn target(&self) -> Target {
        match (self.task_id, self.space_id) {
            (Some(task), _) => Target::thing("task", task.id()),
            (None, Some(space)) => Target::Space(space.id()),
            (None, None) => Target::Workspace(None),
        }
    }
}

/// Who is at work, named as they are where they work.
#[derive(Clone, Debug, FromRow, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Worker {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub handle: String,
    /// human or external_agent.
    pub kind: String,
}

/// The task some work is on.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkedTask {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    pub key: String,
    pub title: String,
}

/// The message an answer is to.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Asked {
    pub by: String,
    /// How it starts.
    pub text: String,
}

/// An answer being written.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkingAnswer {
    /// For `reply_work_get` and `reply_stop`.
    #[schemars(with = "String")]
    pub request_id: Uuid,
    pub generation: i32,
    pub agent: Worker,
    /// Where the answer goes.
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    /// dm, group, channel, thread or comments.
    pub conversation_kind: String,
    /// The conversation's name, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_name: Option<String>,
    /// Where it opens in the web app.
    pub href: String,
    pub asked: Asked,
    /// The task whose comments it answers in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<WorkedTask>,
    /// What the agent says it is doing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    pub step_count: i32,
    /// It asked something here and waits for the answer.
    pub waiting: bool,
    /// Whether you may write here: to add to the work, or to stop it.
    pub may_post: bool,
    pub started_at: DateTime<Utc>,
}

/// A task someone has taken up (`task_claim`).
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkingClaim {
    pub task: WorkedTask,
    pub worker: Worker,
    /// What they say they are doing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub href: String,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkingListOutput {
    /// Answers being written, the latest started first.
    pub answers: Vec<WorkingAnswer>,
    /// Tasks taken up by others, the latest first.
    pub tasks: Vec<WorkingClaim>,
}

#[derive(FromRow)]
struct AnswerRow {
    request_id: Uuid,
    generation: i32,
    agent_id: Uuid,
    agent_name: String,
    agent_handle: String,
    agent_kind: String,
    conversation_id: Uuid,
    conversation_kind: String,
    conversation_name: Option<String>,
    parent_id: Option<Uuid>,
    space_id: Option<Uuid>,
    asked_by: String,
    asked_text: String,
    task_id: Option<Uuid>,
    task_key: Option<String>,
    task_title: Option<String>,
    progress_text: Option<String>,
    step_count: i32,
    waiting: bool,
    claimed_at: DateTime<Utc>,
}

#[derive(FromRow)]
struct ClaimRow {
    task_id: Uuid,
    space_id: Uuid,
    task_key: String,
    task_title: String,
    worker_id: Uuid,
    worker_name: String,
    worker_handle: String,
    worker_kind: String,
    note: Option<String>,
    claimed_at: DateTime<Utc>,
}

impl Operation for WorkingList {
    const NAME: &'static str = "working_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See who is working now";
    const DESCRIPTION: &'static str = "Who is working right now, where you can see it: answers \
        being written (with what the agent says it is doing, where, and who asked), and tasks \
        others have claimed, with their note. For the whole workspace, one space or one task. \
        reply_work_get has an answer's steps and words so far; reply_stop stops it.";

    type Input = WorkingListInput;
    type Output = WorkingListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: WorkingListInput,
    ) -> Result<WorkingListOutput, OpError> {
        let caller = call.ctx.caller.clone();
        let viewer = caller.account_id;
        let workspace = call.ctx.workspace_id;
        let task = input.task_id.map(|task| task.id());
        let space = call.ctx.space_id.filter(|_| task.is_none());
        let reach = access::Bounds::current(viewer, None);
        let tx = call.tx().await?;
        let bound = super::asker::read_bound(tx, viewer).await?;
        let rows = sqlx::query_as::<_, AnswerRow>(
            &format!(
        r#"
            SELECT request.id AS request_id, request.generation,
                   agent.id AS agent_id, named.display_name AS agent_name,
                   named.handle AS agent_handle, agent.kind AS agent_kind,
                   place.id AS conversation_id, place.kind AS conversation_kind,
                   CASE WHEN place.kind IN ('channel', 'thread', 'group')
                        THEN NULLIF(btrim(place.name), '') END AS conversation_name, place.parent_channel_id AS parent_id,
                   place.project_id AS space_id,
                   asker.display_name AS asked_by,
                   left(asked.plain_text, $7) AS asked_text,
                   task.id AS task_id,
                   space.project_key || '-' || task.number::text AS task_key,
                   task.title AS task_title,
                   request.progress_text,
                   COALESCE(work.step_count, 0) AS step_count,
                   EXISTS (SELECT 1 FROM requests question
                           WHERE question.conversation_id = place.id
                             AND question.raised_by_account_id = agent.id
                             AND question.status = 'open'
                             AND question.kind <> 'result') AS waiting,
                   COALESCE(request.claimed_at, request.updated_at) AS claimed_at
            FROM reply_requests request
            JOIN conversations place
              ON place.id = {answers_in}
            JOIN actors agent ON agent.id = request.agent_actor_id
            CROSS JOIN LATERAL place_profile(place.project_id, agent.id) named
            JOIN messages asked ON asked.id = request.message_id
            CROSS JOIN LATERAL place_profile(place.project_id, asked.author_actor_id) asker
            LEFT JOIN projects space ON space.id = place.project_id
            LEFT JOIN task_rows task
              ON place.kind = 'comments' AND place.subject_kind = 'task'
             AND task.id = place.subject_id
            LEFT JOIN reply_work work
              ON work.request_id = request.id AND work.generation = request.generation
            WHERE request.status = 'claimed' AND request.lease_expires_at > now()
              AND request.agent_actor_id <> $1
              AND (place.project_id IS NULL OR space.organization_id = $2)
              AND ($3::uuid IS NULL OR place.project_id = $3)
              AND ($4::uuid IS NULL OR task.id = $4)
              AND conversation_visible_to(request.conversation_id, $1)
              AND conversation_visible_to(place.id, $1)
              AND credential_reaches(place.project_id, place.id, $5::uuid[], $6::uuid[])
              -- An agent held to its requester sees what they could.
              AND ($8::uuid IS NULL OR conversation_visible_to(place.id, $8))
            ORDER BY claimed_at DESC, request.id DESC
            LIMIT $9
            "#,
            answers_in = super::place::ANSWERS_IN,
        ),
        )
        .bind(viewer)
        .bind(workspace)
        .bind(space)
        .bind(task)
        .bind(&reach.spaces)
        .bind(&reach.direct)
        .bind(ASKED_CHARACTERS)
        .bind(bound)
        .bind(MOST)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let mut may_post_in = std::collections::HashMap::new();
        let mut answers = Vec::with_capacity(rows.len());
        for row in rows {
            // In a DM or a group whoever reads it writes there.
            let may_post = match row.space_id {
                None => true,
                Some(space) => match may_post_in.get(&space) {
                    Some(may) => *may,
                    None => {
                        let may = access::check(
                            tx,
                            &caller,
                            Need::permission(Perm::ChannelsPost).writes(),
                            access::Target::Space(space),
                        )
                        .await?
                        .is_ok();
                        may_post_in.insert(space, may);
                        may
                    }
                },
            };
            let task = match (row.task_id, row.space_id, row.task_key, row.task_title) {
                (Some(id), Some(space_id), Some(key), Some(title)) => Some(WorkedTask {
                    id,
                    space_id,
                    key,
                    title,
                }),
                _ => None,
            };
            let address = match &task {
                Some(task) => Address::task(task.space_id, task.id),
                None => Address::conversation(
                    row.space_id.unwrap_or(crate::spaces::DIRECT),
                    &row.conversation_kind,
                    row.conversation_id,
                    row.parent_id,
                    row.space_id.is_none(),
                    true,
                ),
            };
            answers.push(WorkingAnswer {
                request_id: row.request_id,
                generation: row.generation,
                agent: Worker {
                    id: row.agent_id,
                    name: row.agent_name,
                    handle: row.agent_handle,
                    kind: row.agent_kind,
                },
                conversation_id: row.conversation_id,
                conversation_name: row.conversation_name,
                conversation_kind: row.conversation_kind,
                href: address.legacy_path(),
                asked: Asked {
                    by: row.asked_by,
                    text: row.asked_text,
                },
                task,
                progress: row.progress_text,
                step_count: row.step_count,
                waiting: row.waiting,
                may_post,
                started_at: row.claimed_at,
            });
        }
        let tasks = sqlx::query_as::<_, ClaimRow>(
            r#"
            SELECT task.id AS task_id, task.project_id AS space_id,
                   space.project_key || '-' || task.number::text AS task_key,
                   task.title AS task_title,
                   worker.id AS worker_id, named.display_name AS worker_name,
                   named.handle AS worker_handle, worker.kind AS worker_kind,
                   claim.note, claim.claimed_at
            FROM work_item_claims claim
            JOIN task_rows task ON task.id = claim.work_item_id
            JOIN projects space ON space.id = task.project_id
            JOIN actors worker ON worker.id = claim.actor_id
            CROSS JOIN LATERAL place_profile(task.project_id, worker.id) named
            WHERE claim.expires_at > now() AND claim.actor_id <> $1
              AND space.organization_id = $2
              AND ($3::uuid IS NULL OR task.project_id = $3)
              AND ($4::uuid IS NULL OR task.id = $4)
              AND task.archived_at IS NULL
              AND subject_visible_to('task', task.id, $1)
              AND credential_reaches(task.project_id, NULL, $5::uuid[], $6::uuid[])
              AND ($7::uuid IS NULL OR subject_visible_to('task', task.id, $7))
            ORDER BY claim.claimed_at DESC, task.id DESC
            LIMIT $8
            "#,
        )
        .bind(viewer)
        .bind(workspace)
        .bind(space)
        .bind(task)
        .bind(&reach.spaces)
        .bind(&reach.direct)
        .bind(bound)
        .bind(MOST)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?
        .into_iter()
        .map(|row| WorkingClaim {
            href: Address::task(row.space_id, row.task_id).legacy_path(),
            task: WorkedTask {
                id: row.task_id,
                space_id: row.space_id,
                key: row.task_key,
                title: row.task_title,
            },
            worker: Worker {
                id: row.worker_id,
                name: row.worker_name,
                handle: row.worker_handle,
                kind: row.worker_kind,
            },
            note: row.note,
            started_at: row.claimed_at,
        })
        .collect();
        Ok(WorkingListOutput { answers, tasks })
    }
}
