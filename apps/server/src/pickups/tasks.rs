//! What opens a pickup for a task and what ends one. Everything here is a
//! transition: a task that becomes ready, is finished, is blocked, is let
//! go. A task that was already ready when someone edits it is left alone,
//! and so is the backlog, so turning this on never sets a board going.

use agent_workspace_kernel::pickups::{self as rules, Kind};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::{End, Pickup, Reason, settle};
use crate::{
    error::AppError,
    settings,
    work_item_commands::{LockedWorkItem, claims, wakes},
};

/// A task as it stood before a change.
#[derive(Clone, Debug)]
pub(crate) struct Moved {
    category: String,
    /// It could be started and nobody had it.
    free: bool,
    blocked: bool,
    assignee: Option<Uuid>,
    delegate: Option<Uuid>,
}

impl Moved {
    pub(crate) async fn from(
        connection: &mut PgConnection,
        before: &LockedWorkItem,
    ) -> Result<Self, AppError> {
        let category = wakes::status_category(connection, before.status_id)
            .await?
            .unwrap_or_default();
        Ok(Self {
            free: category == "unstarted"
                && before.assignee_actor_id.is_none()
                && before.delegate_actor_id.is_none()
                && before.blocked_reason.is_none(),
            blocked: before.blocked_reason.is_some(),
            assignee: before.assignee_actor_id,
            delegate: before.delegate_actor_id,
            category,
        })
    }
}

/// A task as it stands.
#[derive(Clone, Debug, FromRow)]
struct Facts {
    id: Uuid,
    space_id: Uuid,
    category: String,
    assignee: Option<Uuid>,
    delegate: Option<Uuid>,
    blocked: bool,
    archived: bool,
    parent: Option<Uuid>,
    created_by: Uuid,
    /// Who made it takes requests: an agent, which may owe someone word.
    creator_answers: bool,
    holder: Option<Uuid>,
    has_criteria: bool,
    /// The account that manages the space, where it takes requests.
    manager: Option<Uuid>,
}

impl Facts {
    /// Nobody was given it and nobody holds it.
    fn nobody_has_it(&self) -> bool {
        self.assignee.is_none() && self.delegate.is_none() && self.holder.is_none()
    }

    /// It is to be done, and nothing stops it.
    fn at_work(&self) -> bool {
        matches!(self.category.as_str(), "unstarted" | "started") && !self.blocked && !self.archived
    }
}

const FACTS: &str = r#"
    SELECT task.id, task.project_id AS space_id, status.semantic_category AS category,
           task.assignee_actor_id AS assignee, task.delegate_actor_id AS delegate,
           task.blocked_reason IS NOT NULL AS blocked,
           task.archived_at IS NOT NULL AS archived,
           task.parent_work_item_id AS parent, task.created_by_actor_id AS created_by,
           COALESCE((SELECT creator.accepts_reply_requests FROM actors creator
                     WHERE creator.id = task.created_by_actor_id), false) AS creator_answers,
           (SELECT claim.actor_id FROM work_item_claims claim
            WHERE claim.work_item_id = task.id AND claim.expires_at > now()) AS holder,
           EXISTS (SELECT 1 FROM work_item_acceptance_criteria criterion
                   WHERE criterion.work_item_id = task.id) AS has_criteria,
           (SELECT led.lead_actor_id FROM space_statuses led
            JOIN actors lead ON lead.id = led.lead_actor_id AND lead.accepts_reply_requests
            WHERE led.space_id = task.project_id) AS manager
    FROM task_rows task
    JOIN work_item_statuses status ON status.id = task.status_id
    WHERE task.id = $1
"#;

async fn facts(connection: &mut PgConnection, task_id: Uuid) -> Result<Option<Facts>, AppError> {
    Ok(sqlx::query_as::<_, Facts>(FACTS)
        .bind(task_id)
        .fetch_optional(connection)
        .await?)
}

async fn answers(connection: &mut PgConnection, account: Uuid) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT accepts_reply_requests FROM actors WHERE id = $1")
            .bind(account)
            .fetch_optional(connection)
            .await?
            .unwrap_or(false),
    )
}

/// Whether nothing the task waits for is still open.
async fn unblocked(connection: &mut PgConnection, task: &Facts) -> Result<bool, AppError> {
    Ok(
        crate::launch::open_blockers(connection, task.space_id, task.id)
            .await?
            .is_empty(),
    )
}

/// A task was made (`before` is `None`) or changed by `actor`, who holds its
/// lock. Opens and ends what waits on it.
pub(crate) async fn task_changed(
    transaction: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    task_id: Uuid,
    before: Option<Moved>,
) -> Result<(), AppError> {
    let Some(task) = facts(transaction, task_id).await? else {
        return Ok(());
    };
    let moved = before
        .as_ref()
        .is_none_or(|before| before.category != task.category);
    let from = before
        .as_ref()
        .map_or("", |before| before.category.as_str());
    let by_agent = answers(transaction, actor).await?;

    if moved && task.category == "started" {
        // Whoever starts it has it.
        close(transaction, task_id, Kind::Task, End::Taken(Some(actor))).await?;
        // Sent back: that was the check.
        close(transaction, task_id, Kind::Check, End::Taken(Some(actor))).await?;
    }
    let free = task.category == "unstarted" && task.at_work() && task.nobody_has_it();
    if free && !before.as_ref().is_some_and(|before| before.free) {
        offer(transaction, &task, actor, by_agent.then_some(actor)).await?;
    }
    if moved && wakes::is_result(&task.category) {
        finished(transaction, &task, actor, by_agent, from, before.as_ref()).await?;
    }
    if by_agent && task.blocked && !before.as_ref().is_some_and(|before| before.blocked) {
        tell_manager(transaction, &task, actor, Reason::Blocked).await?;
    }
    Ok(())
}

/// Puts a ready task to whoever could take it, unless it waits for another
/// or the space has this off.
async fn offer(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    opened_by: Uuid,
    except: Option<Uuid>,
) -> Result<(), AppError> {
    if !settings::space_flag(transaction, task.space_id, "pickups.tasks").await?
        || !unblocked(transaction, task).await?
    {
        return Ok(());
    }
    open(transaction, task.id, Kind::Task, opened_by, except).await?;
    Ok(())
}

/// Work was put up for review or finished.
async fn finished(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    actor: Uuid,
    by_agent: bool,
    from: &str,
    before: Option<&Moved>,
) -> Result<(), AppError> {
    let done = task.category == "completed";
    if done {
        // Someone else finishing it is the check. By whoever did the work,
        // it still wants one where there is something to check it against.
        if let Some(check) = waiting(transaction, task.id, Kind::Check).await? {
            if check.opened_by_account_id != actor {
                settle(transaction, &check, End::Taken(Some(actor))).await?;
            } else if !task.has_criteria {
                settle(transaction, &check, End::Withdrawn).await?;
            }
        }
        close(transaction, task.id, Kind::Task, End::Withdrawn).await?;
    }
    // Given to someone to look at in the same step: that is the check.
    let asked_someone = task
        .assignee
        .filter(|assignee| before.is_none_or(|before| before.assignee != Some(*assignee)))
        .or(task
            .delegate
            .filter(|delegate| before.is_none_or(|before| before.delegate != Some(*delegate))))
        .is_some_and(|given| given != actor);
    if by_agent
        && !asked_someone
        && !wakes::is_result(from)
        && (!done || task.has_criteria)
        && settings::space_flag(transaction, task.space_id, "pickups.checks").await?
    {
        if rounds(transaction, task.id).await? >= rules::CHECK_ROUNDS {
            tell_manager(transaction, task, actor, Reason::Rounds).await?;
        } else {
            open(transaction, task.id, Kind::Check, actor, Some(actor)).await?;
        }
    }
    if done {
        for next in waited_for(transaction, task).await? {
            if let Some(next) = facts(transaction, next).await?
                && next.category == "unstarted"
                && !next.blocked
                && !next.archived
                && next.nobody_has_it()
            {
                offer(transaction, &next, next.created_by, None).await?;
            }
        }
        let whole = whoever_has_the_whole(transaction, task).await?;
        if let Some(holder) = whole.filter(|holder| *holder != actor) {
            tell(transaction, task, actor, holder, Reason::PartDone).await?;
        }
        if task.creator_answers && task.created_by != actor && whole != Some(task.created_by) {
            tell(transaction, task, actor, task.created_by, Reason::Done).await?;
        }
    }
    Ok(())
}

/// How often the task was checked since a person last did something to it.
async fn rounds(connection: &mut PgConnection, task_id: Uuid) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar::<_, i64>(
        r#"
        SELECT count(*) FROM pickups checked
        WHERE checked.task_id = $1 AND checked.kind = 'check' AND checked.state = 'taken'
          AND checked.created_at > COALESCE((
              SELECT max(activity.created_at) FROM work_item_activity activity
              JOIN actors author ON author.id = activity.actor_id
              WHERE activity.work_item_id = $1 AND NOT author.accepts_reply_requests),
              '-infinity')
        "#,
    )
    .bind(task_id)
    .fetch_one(connection)
    .await?)
}

/// The tasks that waited for this one.
async fn waited_for(connection: &mut PgConnection, task: &Facts) -> Result<Vec<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        "SELECT blocked_work_item_id FROM task_dependencies \
         WHERE blocking_project_id = $1 AND blocking_work_item_id = $2 LIMIT 100",
    )
    .bind(task.space_id)
    .bind(task.id)
    .fetch_all(connection)
    .await?)
}

/// The account at work on the task this one is a part of, where it takes
/// requests: the one holding it, else the one it is given to.
async fn whoever_has_the_whole(
    connection: &mut PgConnection,
    task: &Facts,
) -> Result<Option<Uuid>, AppError> {
    let Some(parent) = task.parent else {
        return Ok(None);
    };
    let Some(whole) = facts(connection, parent).await? else {
        return Ok(None);
    };
    if whole.archived || matches!(whole.category.as_str(), "completed" | "canceled") {
        return Ok(None);
    }
    let Some(account) = whole.holder.or(whole.delegate).or(whole.assignee) else {
        return Ok(None);
    };
    Ok(answers(connection, account).await?.then_some(account))
}

/// A claim began: the task is taken.
pub(crate) async fn claimed(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    by: Uuid,
) -> Result<(), AppError> {
    close(transaction, task_id, Kind::Task, End::Taken(Some(by))).await
}

/// A claim ended: `holder` let the task go, or stopped checking in
/// (`lapsed`). Work that is left with nobody on it is offered again, to the
/// others; one that still belongs to someone is the manager's to look at.
pub(crate) async fn claim_ended(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    holder: Uuid,
    lapsed: bool,
) -> Result<(), AppError> {
    let Some(task) = facts(transaction, task_id).await? else {
        return Ok(());
    };
    // A person who stops is not an agent that went missing.
    if !task.at_work() || !answers(transaction, holder).await? {
        return Ok(());
    }
    if task.nobody_has_it() {
        return offer(transaction, &task, holder, Some(holder)).await;
    }
    if lapsed && task.holder.is_none() {
        tell_manager(transaction, &task, holder, Reason::Lapsed).await?;
    }
    Ok(())
}

/// Notes a claim that ran out, once.
pub(super) async fn claim_lapsed(pool: &PgPool, task_id: Uuid) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let Some(space_id) =
        sqlx::query_scalar::<_, Uuid>("SELECT project_id FROM task_rows WHERE id = $1")
            .bind(task_id)
            .fetch_optional(&mut *transaction)
            .await?
    else {
        return Ok(());
    };
    claims::lock(&mut transaction, space_id, task_id).await?;
    let holder = sqlx::query_scalar::<_, Uuid>(
        "UPDATE work_item_claims SET lapse_noted_at = now() \
         WHERE work_item_id = $1 AND expires_at <= clock_timestamp() AND lapse_noted_at IS NULL \
         RETURNING actor_id",
    )
    .bind(task_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(holder) = holder {
        claim_ended(&mut transaction, task_id, holder, true).await?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn tell_manager(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    about: Uuid,
    reason: Reason,
) -> Result<(), AppError> {
    match task.manager.filter(|manager| *manager != about) {
        Some(manager) => tell(transaction, task, about, manager, reason).await,
        None => Ok(()),
    }
}

/// Word to one account about a task.
async fn tell(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    opened_by: Uuid,
    account: Uuid,
    reason: Reason,
) -> Result<(), AppError> {
    if !settings::space_flag(transaction, task.space_id, "pickups.tasks").await? {
        return Ok(());
    }
    sqlx::query(
        r#"
        INSERT INTO pickups (id, workspace_id, space_id, kind, reason, task_id,
                             opened_by_account_id, for_account_id, due_at)
        SELECT $1, space.organization_id, space.id, 'notice', $3, $4, $5, $6,
               now() + make_interval(secs => $7)
        FROM projects space WHERE space.id = $2
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(task.space_id)
    .bind(reason.key())
    .bind(task.id)
    .bind(opened_by)
    .bind(account)
    .bind(rules::MESSAGE_SETTLE as f64)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Starts looking for someone for a task: to do it, or to check it. Gives
/// false when that is already going on.
pub(super) async fn open(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    kind: Kind,
    opened_by: Uuid,
    except: Option<Uuid>,
) -> Result<bool, AppError> {
    Ok(sqlx::query(
        r#"
        INSERT INTO pickups (id, workspace_id, space_id, kind, task_id, opened_by_account_id,
                             except_account_id, due_at)
        SELECT $1, space.organization_id, space.id, $3, task.id, $4, $5,
               now() + make_interval(secs => $6)
        FROM task_rows task JOIN projects space ON space.id = task.project_id
        WHERE task.id = $2
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(task_id)
    .bind(kind.key())
    .bind(opened_by)
    .bind(except)
    .bind(rules::TASK_SETTLE as f64)
    .execute(&mut **transaction)
    .await?
    .rows_affected()
        == 1)
}

/// Someone asked for this task to find somebody now: to do it, or to check
/// it once it is finished. Gives what for, and whether that started here;
/// or why it can't be offered.
pub(super) async fn offer_now(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Uuid,
    task_id: Uuid,
    account: Uuid,
) -> Result<Result<(Kind, bool), &'static str>, AppError> {
    claims::lock(transaction, space_id, task_id).await?;
    let task = facts(transaction, task_id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    if task.archived {
        return Ok(Err("This task is archived."));
    }
    let kind = if wakes::is_result(&task.category) {
        Kind::Check
    } else {
        Kind::Task
    };
    let except = if kind == Kind::Check {
        whoever_did_it(transaction, &task).await?
    } else if !matches!(task.category.as_str(), "unstarted" | "started") {
        return Ok(Err(
            "This task isn't ready to start. Move it to a ready status first: that finds \
             someone by itself.",
        ));
    } else if task.blocked {
        return Ok(Err("This task is blocked. Clear that first."));
    } else if !task.nobody_has_it() {
        return Ok(Err("Someone has this task already."));
    } else if !unblocked(transaction, &task).await? {
        return Ok(Err(
            "This task waits for another one. It is offered by itself once that is done.",
        ));
    } else {
        answers(transaction, account).await?.then_some(account)
    };
    let started = open(transaction, task.id, kind, account, except).await?;
    sqlx::query(
        "UPDATE pickups SET due_at = now(), updated_at = now() \
         WHERE task_id = $1 AND kind = $2 AND state = 'open' AND message_id IS NULL",
    )
    .bind(task.id)
    .bind(kind.key())
    .execute(&mut **transaction)
    .await?;
    Ok(Ok((kind, started)))
}

/// Who last put a finished task up: it isn't asked to check itself.
async fn whoever_did_it(
    connection: &mut PgConnection,
    task: &Facts,
) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT activity.actor_id FROM work_item_activity activity
        WHERE activity.work_item_id = $1 AND activity.payload ? 'statusId'
        ORDER BY activity.created_at DESC LIMIT 1
        "#,
    )
    .bind(task.id)
    .fetch_optional(connection)
    .await?)
}

/// What is open of `kind` for a task whose lock the caller holds, locked.
async fn waiting(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    kind: Kind,
) -> Result<Option<Pickup>, AppError> {
    Ok(sqlx::query_as::<_, Pickup>(&format!(
        "{} WHERE task_id = $1 AND kind = $2 AND state = 'open' FOR UPDATE",
        super::PICKUP
    ))
    .bind(task_id)
    .bind(kind.key())
    .fetch_optional(&mut **transaction)
    .await?)
}

async fn close(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    kind: Kind,
    end: End,
) -> Result<(), AppError> {
    match waiting(transaction, task_id, kind).await? {
        Some(pickup) => settle(transaction, &pickup, end).await,
        None => Ok(()),
    }
}

/// What the task itself says about what waits on it.
pub(super) async fn overtaken(
    transaction: &mut Transaction<'_, Postgres>,
    pickup: &Pickup,
) -> Result<Option<End>, AppError> {
    let task = match pickup.task_id {
        Some(task_id) => facts(transaction, task_id).await?,
        None => None,
    };
    let Some(task) = task.filter(|task| !task.archived && task.space_id == pickup.space_id) else {
        return Ok(Some(End::Withdrawn));
    };
    Ok(match (pickup.kind(), pickup.reason()) {
        (Kind::Task, _) => {
            if let Some(holder) = task.holder {
                Some(End::Taken(Some(holder)))
            } else if !task.at_work()
                || !task.nobody_has_it()
                || !unblocked(transaction, &task).await?
            {
                Some(End::Withdrawn)
            } else {
                None
            }
        }
        (Kind::Check, _) => (!wakes::is_result(&task.category)).then_some(End::Withdrawn),
        (_, Some(Reason::Blocked)) => (!task.blocked).then_some(End::Withdrawn),
        (_, Some(Reason::Lapsed | Reason::Nobody)) => {
            (task.holder.is_some() || !task.at_work()).then_some(End::Withdrawn)
        }
        _ => None,
    })
}

/// One for a task ended. Work nobody could take is the manager's to look
/// at, unless it was put to the manager too.
pub(super) async fn settled(
    transaction: &mut Transaction<'_, Postgres>,
    pickup: &Pickup,
    end: End,
) -> Result<(), AppError> {
    if end != End::Nobody || pickup.kind() != Kind::Task {
        return Ok(());
    }
    let Some(task) = (match pickup.task_id {
        Some(task_id) => facts(transaction, task_id).await?,
        None => None,
    }) else {
        return Ok(());
    };
    let Some(manager) = task.manager else {
        return Ok(());
    };
    let asked = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM reply_requests \
                        WHERE message_id = $1 AND agent_actor_id = $2)",
    )
    .bind(pickup.message_id)
    .bind(manager)
    .fetch_one(&mut **transaction)
    .await?;
    if asked {
        return Ok(());
    }
    tell_manager(
        transaction,
        &task,
        pickup.opened_by_account_id,
        Reason::Nobody,
    )
    .await
}
