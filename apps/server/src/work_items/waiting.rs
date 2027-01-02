//! `task_waiting_list` (AWD-353): what each task in review or verification
//! waits on, in one word a person can act on. Without it, a review column
//! says only that work stopped there. The reading is the one that decides
//! whether a task closes by itself (`code_host::releases::finishing`), so
//! what a card says and what the app does can't disagree.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    code_host::releases::{self, FinishOn, Finishing, Hold},
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
    team::tasks::TeamLook,
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<TaskWaitingList>();
}

/// The most tasks one read answers for.
const MAX_TASKS: i64 = 500;

/// What a task in review or verification waits on.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingOn {
    /// Its assignee, whom someone else asked to look.
    Person,
    /// An open pull request.
    PullRequest,
    /// It is blocked.
    Blocked,
    /// Open subtasks.
    Subtasks,
    /// Criteria nobody ticked yet, beside some that are.
    Criteria,
    /// Its pull request merged and isn't live yet.
    Release,
    /// Nobody was asked to look at it, and nothing else holds it.
    Nobody,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitingPerson {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitingPullRequest {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub number: i64,
    pub url: String,
    /// unknown, pending, success or failure.
    pub checks: String,
}

/// The version that first held the task's newest work.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiveWork {
    pub since: DateTime<Utc>,
    pub commit: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitingTask {
    #[schemars(with = "String")]
    pub task_id: Uuid,
    /// None once it is neither in review nor in verification.
    pub waiting_on: Option<WaitingOn>,
    /// When it got to its status.
    pub since: DateTime<Utc>,
    /// The assignee it waits on.
    pub person: Option<WaitingPerson>,
    /// The open pull request it waits on, when you can see it.
    pub pull_request: Option<WaitingPullRequest>,
    pub open_subtasks: i64,
    pub open_criteria: i64,
    /// Set when its work is live.
    pub live: Option<LiveWork>,
    /// What the agents here were last told about it, while that holds: it is
    /// ready and nobody has it, or it could do with a second look.
    pub team: Option<TeamLook>,
}

pub struct TaskWaitingList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskWaitingListInput {
    /// The space (project): every task there in review or verification.
    /// Give this or task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<IdRef>,
    /// One task, whatever its status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<IdRef>,
}

impl Targeted for TaskWaitingListInput {
    fn target(&self) -> Target {
        match (self.task, self.space) {
            (Some(task), _) => Target::thing("task", task.id()),
            (None, Some(space)) => Target::Space(space.id()),
            (None, None) => Target::Workspace(None),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskWaitingListOutput {
    /// The longest waiting first, at most 500.
    pub tasks: Vec<WaitingTask>,
}

#[derive(FromRow)]
struct Around {
    task_id: Uuid,
    assignee_name: Option<String>,
    pull_request_number: Option<i64>,
    pull_request_url: Option<String>,
    pull_request_checks: Option<String>,
    merged_at: Option<DateTime<Utc>>,
    live_at: Option<DateTime<Utc>>,
    live_commit: Option<String>,
    live_name: Option<String>,
}

/// What to say beside each task: names, the pull request where the viewer
/// may see it, and the version its work went live in.
async fn around(
    connection: &mut PgConnection,
    tasks: &[Finishing],
    viewer: Uuid,
    (workspace_id, space_id): (Uuid, Uuid),
) -> Result<Vec<Around>, AppError> {
    let ids = tasks.iter().map(|task| task.id).collect::<Vec<_>>();
    let people = tasks.iter().map(|task| task.assignee).collect::<Vec<_>>();
    let open = tasks
        .iter()
        .map(|task| task.open_pull_request)
        .collect::<Vec<_>>();
    Ok(sqlx::query_as::<_, Around>(
        r#"
        SELECT asked.task_id, COALESCE(member.display_name, person.display_name) AS assignee_name,
               pull_request.pull_request_number,
               pull_request.html_url AS pull_request_url,
               pull_request.checks_state AS pull_request_checks,
               merged.at AS merged_at,
               live.live_at, live.commit_sha AS live_commit, live.name AS live_name
        FROM unnest($1::uuid[], $2::uuid[], $3::uuid[])
             AS asked(task_id, assignee, pull_request)
        LEFT JOIN project_memberships member
          ON member.project_id = $5 AND member.actor_id = asked.assignee
        LEFT JOIN organization_actor_profiles person
          ON person.organization_id = $6 AND person.actor_id = asked.assignee
        LEFT JOIN github_pull_requests pull_request
          ON pull_request.id = asked.pull_request
         AND pull_request_visible_to(pull_request.id, $4)
        LEFT JOIN LATERAL (
            SELECT max(merge.merged_at) AS at
            FROM github_pull_request_work_item_links link
            JOIN github_pull_requests merge
              ON merge.project_id = link.project_id
             AND merge.id = link.github_pull_request_id
            WHERE link.work_item_id = asked.task_id AND link.confirmed
        ) merged ON true
        LEFT JOIN LATERAL (
            SELECT release.live_at, release.commit_sha, release.name
            FROM code_release_tasks held
            JOIN code_releases release ON release.id = held.release_id
            WHERE held.task_id = asked.task_id AND release.undone_at IS NULL
              -- Its newest merge, not only an earlier one.
              AND (merged.at IS NULL OR release.live_at >= merged.at)
            ORDER BY release.live_at DESC, release.id DESC
            LIMIT 1
        ) live ON true
        "#,
    )
    .bind(ids)
    .bind(people)
    .bind(open)
    .bind(viewer)
    .bind(space_id)
    .bind(workspace_id)
    .fetch_all(connection)
    .await?)
}

/// What a task waits on. `merged`: a pull request of it merged; `live`: a
/// version holding its work is live.
fn waiting_on(
    task: &Finishing,
    finish_on: FinishOn,
    merged: bool,
    live: bool,
) -> Option<WaitingOn> {
    if !matches!(task.category.as_str(), "review" | "verification") {
        return None;
    }
    Some(match task.held_by() {
        Some(Hold::Person) => WaitingOn::Person,
        Some(Hold::PullRequest) => WaitingOn::PullRequest,
        Some(Hold::Blocked) => WaitingOn::Blocked,
        Some(Hold::Subtasks) => WaitingOn::Subtasks,
        Some(Hold::Criteria) => WaitingOn::Criteria,
        _ if merged && !live && finish_on == FinishOn::Live => WaitingOn::Release,
        _ => WaitingOn::Nobody,
    })
}

impl Operation for TaskWaitingList {
    const NAME: &'static str = "task_waiting_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = Some(Perm::TasksView);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "What tasks in review wait on";
    const DESCRIPTION: &'static str = "For each task of a space in review or verification, or \
        for one task: what it waits on, and since when. person is an assignee someone else \
        asked to look; pull_request, blocked, subtasks and criteria are what they say; release \
        means it merged and isn't live yet; nobody means nothing holds it and nobody was asked, \
        so close it with task_update or give it to whoever should look. live says which version \
        its work went live in. team says which agents were told that the task is ready and \
        nobody has it, or that it could do with a second look, and where each is with it. \
        Tasks whose work goes live close by themselves (release_report).";

    type Input = TaskWaitingListInput;
    type Output = TaskWaitingListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: TaskWaitingListInput,
    ) -> Result<TaskWaitingListOutput, OpError> {
        let space_id = call
            .ctx
            .space_id
            .ok_or(OpError::invalid("space", "Pass a space, or one task."))?;
        let workspace_id = call.ctx.workspace_id;
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let ids = match input.task {
            Some(task) => vec![task.id()],
            None => sqlx::query_scalar::<_, Uuid>(
                r#"
                SELECT item.id
                FROM task_rows item
                JOIN work_item_statuses status
                  ON status.project_id = item.project_id AND status.id = item.status_id
                WHERE item.project_id = $1 AND item.archived_at IS NULL
                  AND status.semantic_category IN ('review', 'verification')
                ORDER BY item.record_updated_at DESC, item.id
                LIMIT $2
                "#,
            )
            .bind(space_id)
            .bind(MAX_TASKS)
            .fetch_all(&mut **tx)
            .await
            .map_err(AppError::from)?,
        };
        let finish_on = releases::finish_on(tx, space_id).await?;
        let mut tasks = releases::finishing(tx, &ids).await?;
        tasks.retain(|task| task.space_id == space_id);
        tasks.sort_by_key(|task| (task.since, task.id));
        let mut around = around(tx, &tasks, viewer, (workspace_id, space_id))
            .await?
            .into_iter()
            .map(|row| (row.task_id, row))
            .collect::<std::collections::HashMap<_, _>>();
        let ids = tasks.iter().map(|task| task.id).collect::<Vec<_>>();
        let mut looks = crate::team::tasks::looks(tx, &ids, viewer).await?;
        let tasks = tasks
            .into_iter()
            .filter_map(|task| {
                let row = around.remove(&task.id)?;
                // Done is settled, unless it was finished straight away and
                // someone asked about that since may still look.
                let team = looks.remove(&task.id).filter(|team| {
                    task.category != "completed" || (team.since >= task.since && team.is_open())
                });
                let waiting_on = waiting_on(
                    &task,
                    finish_on,
                    row.merged_at.is_some(),
                    row.live_at.is_some(),
                );
                Some(WaitingTask {
                    task_id: task.id,
                    waiting_on,
                    since: task.since,
                    person: match (waiting_on, task.assignee, row.assignee_name) {
                        (Some(WaitingOn::Person), Some(id), Some(name)) => {
                            Some(WaitingPerson { id, name })
                        }
                        _ => None,
                    },
                    pull_request: match (
                        task.open_pull_request,
                        row.pull_request_number,
                        row.pull_request_url,
                    ) {
                        (Some(id), Some(number), Some(url)) => Some(WaitingPullRequest {
                            id,
                            number,
                            url,
                            checks: row.pull_request_checks.unwrap_or_else(|| "unknown".into()),
                        }),
                        _ => None,
                    },
                    open_subtasks: task.open_subtasks,
                    open_criteria: task.open_criteria,
                    live: row.live_at.map(|since| LiveWork {
                        since,
                        commit: row.live_commit,
                        name: row.live_name,
                    }),
                    team,
                })
            })
            .collect();
        Ok(TaskWaitingListOutput { tasks })
    }
}
