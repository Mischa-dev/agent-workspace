//! What becomes of a task whose work is live: closed, moved on to
//! verification, or left with the reason.

use chrono::{DateTime, Duration, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::{FinishOn, SETTLE_KIND, finish_on};
use crate::{
    error::AppError,
    policy::{Action, Decision},
    work_item_commands::{
        self, AuditAttribution, AuditVersionMetadata, BoardPlacement, CommandActor,
        TaskFieldChanges, UpdateWorkItemCommand, UpdateWorkItemOutcome,
    },
};

/// The most tasks one pass settles.
const SETTLE_BATCH: i64 = 100;
/// How long until a held task is looked at again.
const LOOK_AGAIN: Duration = Duration::minutes(10);
/// How far a merge's time may be from its commit's: two clocks tell them.
const SAME_MERGE: Duration = Duration::minutes(1);
/// How long a held task is looked at before the release lets it go.
const GIVE_UP: Duration = Duration::days(30);

/// What keeps a finished task open.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    /// Someone other than who moved it here is its assignee: it waits on
    /// them.
    Person,
    /// A pull request of it is still open.
    PullRequest,
    /// It is marked blocked, or an open task blocks it.
    Blocked,
    /// Some of its subtasks are open.
    Subtasks,
    /// Some of its criteria are ticked and some aren't.
    Criteria,
    /// The space's workflow has no way from here to done.
    Workflow,
    /// The account behind the release can't change this task.
    Access,
}

impl Hold {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::PullRequest => "pull_request",
            Self::Blocked => "blocked",
            Self::Subtasks => "subtasks",
            Self::Criteria => "criteria",
            Self::Workflow => "workflow",
            Self::Access => "access",
        }
    }

    pub(super) fn parse(key: &str) -> Option<Self> {
        [
            Self::Person,
            Self::PullRequest,
            Self::Blocked,
            Self::Subtasks,
            Self::Criteria,
            Self::Workflow,
            Self::Access,
        ]
        .into_iter()
        .find(|hold| hold.key() == key)
    }
}

/// A task in review or verification, with everything that decides whether it
/// is finished. One reading, for closing it and for saying what it waits on.
#[derive(Clone, Debug, FromRow)]
pub struct Finishing {
    pub id: Uuid,
    pub space_id: Uuid,
    /// The kind of status it is in: `review`, `verification`, and so on.
    pub category: String,
    pub assignee: Option<Uuid>,
    /// When it got to its status, and who moved it there.
    pub since: DateTime<Utc>,
    pub moved_by: Uuid,
    /// Its pull request moved it, so nobody asked anyone to look.
    pub moved_by_pull_request: bool,
    /// The assignee was set after it got there.
    pub assigned_since: bool,
    pub open_pull_request: Option<Uuid>,
    /// When the last of its pull requests to merge did.
    pub newest_merge: Option<DateTime<Utc>>,
    pub blocked: bool,
    pub open_subtasks: i64,
    pub open_criteria: i64,
    pub ticked_criteria: i64,
}

impl Finishing {
    /// What holds it, the most pressing first.
    pub fn held_by(&self) -> Option<Hold> {
        let asked = self.assignee.is_some_and(|assignee| {
            assignee != self.moved_by && (!self.moved_by_pull_request || self.assigned_since)
        });
        if asked {
            Some(Hold::Person)
        } else if self.open_pull_request.is_some() {
            Some(Hold::PullRequest)
        } else if self.blocked {
            Some(Hold::Blocked)
        } else if self.open_subtasks > 0 {
            Some(Hold::Subtasks)
        } else if self.open_criteria > 0 && self.ticked_criteria > 0 {
            Some(Hold::Criteria)
        } else {
            None
        }
    }
}

/// Reads tasks as [`Finishing`]. The caller has checked who may see them.
pub async fn finishing(
    connection: &mut PgConnection,
    tasks: &[Uuid],
) -> Result<Vec<Finishing>, AppError> {
    Ok(sqlx::query_as::<_, Finishing>(
        r#"
        SELECT item.id, item.project_id AS space_id, status.semantic_category AS category,
               item.assignee_actor_id AS assignee,
               COALESCE(moved.created_at, item.created_at) AS since,
               COALESCE(moved.actor_id, item.created_by_actor_id) AS moved_by,
               EXISTS (
                   SELECT 1 FROM github_pull_request_automation_results result
                   WHERE result.project_id = item.project_id
                     AND result.work_item_id = item.id
                     AND result.work_item_activity_id = moved.id
               ) AS moved_by_pull_request,
               (
                   SELECT max(pull_request.merged_at)
                   FROM github_pull_request_work_item_links link
                   JOIN github_pull_requests pull_request
                     ON pull_request.project_id = link.project_id
                    AND pull_request.id = link.github_pull_request_id
                   WHERE link.project_id = item.project_id AND link.work_item_id = item.id
                     AND link.confirmed
               ) AS newest_merge,
               EXISTS (
                   SELECT 1 FROM work_item_activity assigned
                   WHERE assigned.project_id = item.project_id
                     AND assigned.work_item_id = item.id
                     AND assigned.created_at > COALESCE(moved.created_at, item.created_at)
                     AND assigned.payload -> 'changedFields' ? 'assignee'
               ) AS assigned_since,
               (
                   SELECT pull_request.id
                   FROM github_pull_request_work_item_links link
                   JOIN github_pull_requests pull_request
                     ON pull_request.project_id = link.project_id
                    AND pull_request.id = link.github_pull_request_id
                   WHERE link.project_id = item.project_id AND link.work_item_id = item.id
                     AND link.confirmed AND pull_request.state = 'open'
                   ORDER BY pull_request.external_updated_at DESC, pull_request.id
                   LIMIT 1
               ) AS open_pull_request,
               (item.blocked_reason IS NOT NULL OR EXISTS (
                   SELECT 1 FROM task_dependencies dependency
                   JOIN task_rows blocking ON blocking.id = dependency.blocking_work_item_id
                   JOIN work_item_statuses blocking_status
                     ON blocking_status.project_id = blocking.project_id
                    AND blocking_status.id = blocking.status_id
                   WHERE dependency.blocked_work_item_id = item.id
                     AND blocking.archived_at IS NULL
                     AND blocking_status.semantic_category NOT IN ('completed', 'canceled')
               )) AS blocked,
               (
                   SELECT count(*) FROM task_rows subtask
                   JOIN work_item_statuses subtask_status
                     ON subtask_status.project_id = subtask.project_id
                    AND subtask_status.id = subtask.status_id
                   WHERE subtask.project_id = item.project_id
                     AND subtask.parent_work_item_id = item.id
                     AND subtask.archived_at IS NULL
                     AND subtask_status.semantic_category NOT IN ('completed', 'canceled')
               ) AS open_subtasks,
               criteria.open AS open_criteria, criteria.ticked AS ticked_criteria
        FROM task_rows item
        JOIN work_item_statuses status
          ON status.project_id = item.project_id AND status.id = item.status_id
        LEFT JOIN LATERAL (
            SELECT activity.id, activity.actor_id, activity.created_at
            FROM work_item_activity activity
            WHERE activity.project_id = item.project_id AND activity.work_item_id = item.id
              AND activity.payload ->> 'statusId' = item.status_id::text
              AND activity.payload ->> 'previousStatusId' <> activity.payload ->> 'statusId'
            ORDER BY activity.created_at DESC, activity.id DESC
            LIMIT 1
        ) moved ON true
        CROSS JOIN LATERAL (
            SELECT count(*) FILTER (WHERE NOT criterion.completed) AS open,
                   count(*) FILTER (WHERE criterion.completed) AS ticked
            FROM work_item_acceptance_criteria criterion
            WHERE criterion.project_id = item.project_id AND criterion.work_item_id = item.id
        ) criteria
        WHERE item.id = ANY($1) AND item.archived_at IS NULL
        "#,
    )
    .bind(tasks)
    .fetch_all(connection)
    .await?)
}

/// What settling a task came to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Settled {
    Closed,
    /// It is about something newer, closed already, or closing is off.
    Left,
    /// Look again; `moved` when it went on to verification meanwhile.
    Waiting {
        hold: Hold,
        moved: bool,
    },
}

#[derive(Debug, FromRow)]
struct DueTask {
    release_id: Uuid,
    task_id: Uuid,
    account_id: Uuid,
    commit_sha: Option<String>,
    name: Option<String>,
    live_at: DateTime<Utc>,
    /// When the newest commit naming the task landed, of those the version
    /// brought; none when a report named the task.
    landed_at: Option<DateTime<Utc>>,
    /// An older version has since taken its place.
    undone: bool,
    /// Its status must be at least this old: the newer of when the version
    /// went live (for the first version seen, when the commit landed) and
    /// when this release last moved it.
    settled_before: DateTime<Utc>,
}

/// Settles the tasks whose time has come, each in its own transaction.
/// Returns how many it looked at.
pub async fn settle_due(pool: &PgPool, job_id: Uuid) -> Result<usize, AppError> {
    let due = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        r#"
        SELECT held.release_id, held.task_id, held.workspace_id
        FROM code_release_tasks held
        JOIN code_releases release ON release.id = held.release_id
        WHERE held.outcome = 'waiting' AND held.look_again_at <= now()
          -- A newer version may be an older one put back, so what it brought
          -- is read first.
          AND NOT EXISTS (
              SELECT 1 FROM code_releases newer
              WHERE newer.repository_id = release.repository_id
                AND newer.live_at > release.live_at AND newer.commits = 'reading'
                AND newer.live_at > now() - interval '1 hour')
        ORDER BY held.look_again_at, held.release_id, held.task_id
        LIMIT $1
        "#,
    )
    .bind(SETTLE_BATCH)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    for (release_id, task_id, workspace) in &due {
        let settled = crate::tenancy::scoped(
            crate::tenancy::Tenancy::Workspace {
                account: None,
                workspace: *workspace,
            },
            settle_one(pool, *release_id, *task_id, job_id),
        )
        .await;
        if let Err(error) = settled {
            crate::jobs::row_failed(pool, SETTLE_KIND, *task_id, error).await?;
            // It goes to the back of the line rather than holding it up.
            sqlx::query(
                "UPDATE code_release_tasks SET look_again_at = now() + interval '10 minutes' \
                 WHERE release_id = $1 AND task_id = $2 AND outcome = 'waiting'",
            )
            .bind(release_id)
            .bind(task_id)
            .execute(crate::db::scoped(pool))
            .await?;
        }
    }
    Ok(due.len())
}

async fn settle_one(
    pool: &PgPool,
    release_id: Uuid,
    task_id: Uuid,
    job_id: Uuid,
) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let Some(due) = sqlx::query_as::<_, DueTask>(
        r#"
        SELECT held.release_id, held.task_id, release.account_id, release.commit_sha,
               release.name, release.live_at, held.landed_at,
               release.undone_at IS NOT NULL AS undone,
               GREATEST(held.moved_at,
                   CASE WHEN release.previous_sha IS NULL
                        THEN COALESCE(held.landed_at, release.live_at)
                        ELSE release.live_at END) AS settled_before
        FROM code_release_tasks held
        JOIN code_releases release ON release.id = held.release_id
        WHERE held.release_id = $1 AND held.task_id = $2
          AND held.outcome = 'waiting' AND held.look_again_at <= now()
        FOR UPDATE OF held SKIP LOCKED
        "#,
    )
    .bind(release_id)
    .bind(task_id)
    .fetch_optional(&mut *transaction)
    .await?
    else {
        return Ok(());
    };
    let settled = settle(&mut transaction, &due, job_id).await?;
    let (outcome, hold, moved) = match settled {
        Settled::Closed => ("closed", None, false),
        Settled::Left => ("left", None, false),
        Settled::Waiting { hold, moved } => {
            // Nothing can come of asking again when it can't be moved.
            let over =
                Utc::now() - due.live_at > GIVE_UP || matches!(hold, Hold::Workflow | Hold::Access);
            (if over { "left" } else { "waiting" }, Some(hold), moved)
        }
    };
    sqlx::query(
        "UPDATE code_release_tasks SET outcome = $3, held_by = $4, \
             moved_at = CASE WHEN $5 THEN now() ELSE moved_at END, \
             look_again_at = CASE WHEN $3 = 'waiting' THEN $6::timestamptz END, \
             settled_at = CASE WHEN $3 <> 'waiting' THEN now() END \
         WHERE release_id = $1 AND task_id = $2",
    )
    .bind(due.release_id)
    .bind(due.task_id)
    .bind(outcome)
    .bind(hold.map(Hold::key))
    .bind(moved)
    .bind(Utc::now() + LOOK_AGAIN)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

async fn settle(
    transaction: &mut Transaction<'_, Postgres>,
    due: &DueTask,
    job_id: Uuid,
) -> Result<Settled, AppError> {
    if due.undone {
        return Ok(Settled::Left);
    }
    let Some(space_id) =
        sqlx::query_scalar::<_, Uuid>("SELECT project_id FROM task_rows WHERE id = $1")
            .bind(due.task_id)
            .fetch_optional(&mut **transaction)
            .await?
    else {
        return Ok(Settled::Left);
    };
    // Locks the space first, as every task write does.
    let actor = acting_actor(transaction, space_id, due.account_id, job_id).await?;
    work_item_commands::lock_work_item(transaction, space_id, due.task_id).await?;
    if finish_on(transaction, space_id).await? == FinishOn::Off {
        return Ok(Settled::Left);
    }
    let Some(task) = finishing(transaction, &[due.task_id]).await?.pop() else {
        return Ok(Settled::Left);
    };
    // Work of it that merged after what this version holds is still to come:
    // the version that brings it closes the task.
    let holds_until = due
        .landed_at
        .map_or(due.live_at, |landed| landed + SAME_MERGE);
    if task.newest_merge.is_some_and(|merged| merged > holds_until) {
        return Ok(Settled::Left);
    }
    // A pull request's merge moves the task on whenever the code host says
    // so, which can be after the version is already live.
    let about_this = task.since <= due.settled_before
        || (task.moved_by_pull_request && task.category == "verification");
    if !matches!(task.category.as_str(), "review" | "verification") || !about_this {
        return Ok(Settled::Left);
    }
    let Some(actor) = actor else {
        return Ok(Settled::Waiting {
            hold: Hold::Access,
            moved: false,
        });
    };
    let version = match (&due.name, &due.commit_sha) {
        (Some(name), _) => format!("Its work is live in {name}"),
        (None, Some(commit)) => format!("Its work is live in {}", &commit[..7]),
        (None, None) => "Its work is live".to_owned(),
    };
    finish(transaction, &actor, &task, &version).await
}

/// Moves a task as far as nothing holds it: to done, or to verification
/// when only its own checks are open.
async fn finish(
    transaction: &mut Transaction<'_, Postgres>,
    actor: &CommandActor,
    task: &Finishing,
    because: &str,
) -> Result<Settled, AppError> {
    let Some(hold) = task.held_by() else {
        return Ok(
            if walk(transaction, actor, task.id, "completed", because).await? {
                Settled::Closed
            } else {
                Settled::Waiting {
                    hold: Hold::Workflow,
                    moved: false,
                }
            },
        );
    };
    let moved = matches!(hold, Hold::Subtasks | Hold::Criteria)
        && task.category == "review"
        && walk(transaction, actor, task.id, "verification", because).await?;
    Ok(Settled::Waiting { hold, moved })
}

/// Settles the tasks a merged pull request just moved on, in a space where
/// finished tasks close at the merge.
pub async fn settle_merged(
    transaction: &mut Transaction<'_, Postgres>,
    actor: &CommandActor,
    tasks: &[Uuid],
) -> Result<(), AppError> {
    if tasks.is_empty() || finish_on(transaction, actor.project_id).await? != FinishOn::Merge {
        return Ok(());
    }
    for task in finishing(transaction, tasks).await? {
        if matches!(task.category.as_str(), "review" | "verification") {
            finish(transaction, actor, &task, "Its pull request merged").await?;
        }
    }
    Ok(())
}

/// Moves a task to the first status of a kind it can reach, step by step
/// through the space's workflow, as a person would. False when it can't.
async fn walk(
    transaction: &mut Transaction<'_, Postgres>,
    actor: &CommandActor,
    task_id: Uuid,
    category: &str,
    because: &str,
) -> Result<bool, AppError> {
    let Some(current) =
        work_item_commands::lock_work_item(transaction, actor.project_id, task_id).await?
    else {
        return Ok(false);
    };
    let targets = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM work_item_statuses \
         WHERE project_id = $1 AND semantic_category = $2 AND enabled ORDER BY position, id",
    )
    .bind(actor.project_id)
    .bind(category)
    .fetch_all(&mut **transaction)
    .await?;
    // Never through a status that says something else happened to it.
    let edges = sqlx::query_as::<_, (Uuid, Uuid)>(
        r#"
        SELECT step.from_status_id, step.to_status_id
        FROM work_item_status_transitions step
        JOIN work_item_statuses target
          ON target.project_id = step.project_id AND target.id = step.to_status_id
        WHERE step.project_id = $1 AND target.enabled
          AND target.semantic_category IN ('review', 'verification', 'completed')
        ORDER BY target.position, target.id
        "#,
    )
    .bind(actor.project_id)
    .fetch_all(&mut **transaction)
    .await?;
    let path = targets
        .iter()
        .filter_map(|target| {
            crate::work_item_planning::shortest_path(&edges, current.status_id, *target)
        })
        .min_by_key(Vec::len);
    let Some(path) = path else {
        return Ok(false);
    };
    let mut current = Some(current);
    for step in path.into_iter().skip(1) {
        let task = match current.take() {
            Some(task) => task,
            None => work_item_commands::lock_work_item(transaction, actor.project_id, task_id)
                .await?
                .ok_or(AppError::Conflict("work_item", "version"))?,
        };
        let expected_version = task.version;
        let outcome = work_item_commands::update_locked_work_item(
            transaction,
            actor,
            task,
            UpdateWorkItemCommand {
                expected_version,
                title: None,
                description: None,
                type_id: None,
                status_id: Some(step),
                priority: None,
                assignee_actor_id: None,
                parent_work_item_id: None,
                board_placement: Some(BoardPlacement::Bottom),
                labels: None,
                fields: TaskFieldChanges::default(),
                field_values: None,
                summary: because,
                audit_action: "work_item.finished_by_release",
                audit_version_metadata: AuditVersionMetadata::Include,
            },
        )
        .await?;
        if !matches!(outcome, UpdateWorkItemOutcome::Applied { .. }) {
            return Err(AppError::Conflict("work_item", "version"));
        }
    }
    Ok(true)
}

/// Who a release acts as in a space: whoever reported it or set its
/// address, while they can still edit tasks there.
async fn acting_actor(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Uuid,
    account_id: Uuid,
    job_id: Uuid,
) -> Result<Option<CommandActor>, AppError> {
    let Some(membership) =
        work_item_commands::lock_membership(transaction, account_id, space_id).await?
    else {
        return Ok(None);
    };
    if membership.project_archived_at.is_some() {
        return Ok(None);
    }
    let kind = sqlx::query_scalar::<_, String>("SELECT kind FROM actors WHERE id = $1")
        .bind(account_id)
        .fetch_one(&mut **transaction)
        .await?;
    let actor = CommandActor {
        actor_id: account_id,
        actor_kind: crate::conversations::parse_actor_kind(&kind)?,
        project_id: space_id,
        audit: AuditAttribution::Job {
            job_id,
            source: "release",
        },
    };
    Ok(
        match work_item_commands::authorize_mutation(
            &actor,
            &membership,
            Action::WorkItemEdit,
            None,
        )? {
            Decision::Allow => Some(actor),
            Decision::Deny(_) => None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> Finishing {
        Finishing {
            id: Uuid::now_v7(),
            space_id: Uuid::now_v7(),
            category: "review".to_owned(),
            assignee: None,
            since: Utc::now(),
            moved_by: Uuid::now_v7(),
            moved_by_pull_request: false,
            newest_merge: None,
            assigned_since: false,
            open_pull_request: None,
            blocked: false,
            open_subtasks: 0,
            open_criteria: 0,
            ticked_criteria: 0,
        }
    }

    #[test]
    fn a_task_waits_on_its_assignee_only_when_someone_else_put_it_there() {
        let someone = Uuid::now_v7();
        assert_eq!(task().held_by(), None);
        // An agent finished its own work: nobody was asked to look.
        let own = Finishing {
            assignee: Some(someone),
            moved_by: someone,
            ..task()
        };
        assert_eq!(own.held_by(), None);
        let asked = Finishing {
            assignee: Some(someone),
            ..task()
        };
        assert_eq!(asked.held_by(), Some(Hold::Person));
        // Its pull request moved it, which asks nobody, until it is given
        // to someone afterwards.
        let by_pull_request = Finishing {
            moved_by_pull_request: true,
            ..asked
        };
        assert_eq!(by_pull_request.held_by(), None);
        let then_given = Finishing {
            assigned_since: true,
            ..by_pull_request
        };
        assert_eq!(then_given.held_by(), Some(Hold::Person));
    }

    #[test]
    fn criteria_hold_a_task_only_once_someone_uses_them() {
        let untouched = Finishing {
            open_criteria: 3,
            ..task()
        };
        assert_eq!(untouched.held_by(), None);
        let partly = Finishing {
            ticked_criteria: 1,
            ..untouched
        };
        assert_eq!(partly.held_by(), Some(Hold::Criteria));
        let blocked = Finishing {
            blocked: true,
            open_subtasks: 1,
            ..partly
        };
        assert_eq!(blocked.held_by(), Some(Hold::Blocked));
    }
}
