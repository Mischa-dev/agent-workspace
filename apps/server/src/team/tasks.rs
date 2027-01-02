//! What puts a task in front of the team. Everything here is a transition:
//! a task that becomes ready, is finished, is blocked, is let go. A task
//! that was already ready when someone edits it is left alone, and so is
//! the backlog, so turning this on never sets a board going.
//!
//! Each is a job a moment later (`tell`), so whoever made the task can still
//! give it to someone. The job looks at the task as it is then, writes down
//! how it stands and asks everyone who could take it at once. Who takes it is
//! settled by `task_claim`, which one of them gets.
//!
//! None of this is said in the task's comments (AWD-400). What agents are
//! asked about is a `status` (`conversations::record_status`): a message only
//! they are shown. People see one line on the task, read from the same asks
//! (`looks`), which changes as the agents make up their minds and goes when
//! the matter is settled.

use std::{collections::HashMap, time::Duration};

use agent_workspace_kernel::wakes::{self as rules, Because, Place, SpeaksUp};
use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{Acquire, FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    AppState,
    conversations::threads::ThreadCreator,
    discussion::SubjectKind,
    error::AppError,
    jobs::{self, Enqueued, JobContext, JobError, JobRegistry, NewJob},
    launch,
    replies::{self, NewMessage, Wakeup, reach::Reach, reach::reach_of},
    settings,
    work_item_commands::{LockedWorkItem, claims, wakes},
};

const TELL_KIND: &str = "team.tell";
/// How long a task rests before anyone is told, so whoever made it can still
/// give it to someone.
const SETTLE: Duration = Duration::from_secs(20);
/// How long a ready task waits before it is brought up once more.
const STILL_NOBODY: Duration = Duration::from_secs(15 * 60);
/// How often finished work goes back and forth before whoever manages the
/// project is told to decide.
const CHECK_ROUNDS: i64 = 3;
/// The most claims that ran out one pass looks at.
const SWEEP_BATCH: i64 = 50;

/// What there is to say about a task.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum News {
    /// To everyone who could: it is ready and nobody has it.
    Ready,
    /// The same, a while later: to the project's manager where there is one.
    StillNobody,
    /// To everyone but whoever did it: have a look at this.
    Check,
    /// To one account, about something that concerns it.
    Blocked,
    Lapsed,
    PartDone,
    Done,
    Rounds,
}

impl News {
    const fn key(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::StillNobody => "still_nobody",
            Self::Check => "check",
            Self::Blocked => "blocked",
            Self::Lapsed => "lapsed",
            Self::PartDone => "part_done",
            Self::Done => "done",
            Self::Rounds => "rounds",
        }
    }

    /// What the agents it is for are told. Agents' own instructions may quote
    /// these, so they are changed with care.
    const fn status(self) -> &'static str {
        match self {
            Self::Ready => "This is ready to start, and nobody has it.",
            Self::StillNobody => "This is ready, and still nobody has it.",
            Self::Check => "Finished. A second look would be good before it counts as done.",
            Self::Blocked => "This is blocked.",
            Self::Lapsed => "Whoever had this stopped checking in before it was finished.",
            Self::PartDone => "This part is finished.",
            Self::Done => "This is done.",
            Self::Rounds => "This has gone back and forth a few times. Someone should decide.",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tell {
    task_id: Uuid,
    news: News,
    /// Whoever made it so: who may ask whom is decided by who they are.
    by: Uuid,
    /// The one account it is for. None: everyone who could take it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<Uuid>,
    /// Who isn't told: whoever did the work, or let it go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    except: Option<Uuid>,
}

pub fn register_jobs(registry: &mut JobRegistry) {
    registry.register(TELL_KIND, |context: JobContext| async move {
        let tell: Tell = context.job.payload_as()?;
        Box::pin(tell_now(&context.state, context.job.id, tell))
            .await
            .map_err(|error| match error {
                // Whoever it was said for is gone, or no longer works here:
                // nobody is told in their name.
                AppError::NotFound(_) | AppError::Forbidden => {
                    JobError::permanent(error.log_category())
                }
                error => JobError::retry(error.log_category()),
            })
    });
}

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
/// lock. Tells whoever should know.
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
        // Whoever starts it has it; sent back, that was the check.
        settled(transaction, task_id, &[Because::Ready, Because::Check]).await?;
    }
    let free = task.category == "unstarted" && task.at_work() && task.nobody_has_it();
    if free && !before.as_ref().is_some_and(|before| before.free) {
        offer(transaction, &task, actor, by_agent.then_some(actor)).await?;
    }
    if moved && wakes::is_result(&task.category) {
        finished(transaction, &task, actor, by_agent, from, before.as_ref()).await?;
    }
    if by_agent && task.blocked && !before.as_ref().is_some_and(|before| before.blocked) {
        tell_manager(transaction, &task, actor, News::Blocked).await?;
    }
    Ok(())
}

/// Tells the team a task is ready, unless it waits for another or the space
/// has this off.
async fn offer(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    opened_by: Uuid,
    except: Option<Uuid>,
) -> Result<(), AppError> {
    if !settings::space_flag(transaction, task.space_id, "team.tasks").await?
        || !unblocked(transaction, task).await?
    {
        return Ok(());
    }
    let tell = Tell {
        task_id: task.id,
        news: News::Ready,
        by: opened_by,
        to: None,
        except,
    };
    later(transaction, task.space_id, tell, SETTLE).await?;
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
        settled(transaction, task.id, &[Because::Ready, Because::Check]).await?;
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
        && settings::space_flag(transaction, task.space_id, "team.checks").await?
    {
        if rounds(transaction, task.id).await? >= CHECK_ROUNDS {
            tell_manager(transaction, task, actor, News::Rounds).await?;
        } else {
            let tell = Tell {
                task_id: task.id,
                news: News::Check,
                by: actor,
                to: None,
                except: Some(actor),
            };
            later(transaction, task.space_id, tell, SETTLE).await?;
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
            tell(transaction, task, actor, holder, News::PartDone).await?;
        }
        if task.creator_answers && task.created_by != actor && whole != Some(task.created_by) {
            tell(transaction, task, actor, task.created_by, News::Done).await?;
        }
    }
    Ok(())
}

/// How often the team was asked to look at the finished task since a person
/// last did something to it.
async fn rounds(connection: &mut PgConnection, task_id: Uuid) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar::<_, i64>(
        r#"
        SELECT count(DISTINCT checked.message_id) FROM reply_requests checked
        -- visibility: how often a task was put up for a look; ids only
        JOIN conversations comments ON comments.id = checked.conversation_id
        WHERE comments.subject_kind = 'task' AND comments.subject_id = $1
          AND comments.kind = 'comments' AND checked.asked_because = 'check'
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

/// A claim began: the task is taken. Whoever took it needs no asking, and
/// nobody who hasn't looked yet has to.
pub(crate) async fn claimed(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    by: Uuid,
) -> Result<(), AppError> {
    let mine = sqlx::query_scalar::<_, Uuid>(
        r#"
        UPDATE reply_requests asked
        SET status = 'passed', reason = 'It took the task.', lease_expires_at = NULL,
            updated_at = now()
        -- visibility: the claimer's own ask in the comments of the task it claimed
        FROM conversations comments
        WHERE comments.id = asked.conversation_id AND comments.kind = 'comments'
          AND comments.subject_kind = 'task' AND comments.subject_id = $1
          AND asked.agent_actor_id = $2 AND asked.asked_because = 'ready'
          AND asked.status IN ('pending', 'claimed')
        RETURNING asked.id
        "#,
    )
    .bind(task_id)
    .bind(by)
    .fetch_all(&mut **transaction)
    .await?;
    for request in mine {
        replies::wake_queued(transaction, by, request).await?;
    }
    settled(transaction, task_id, &[Because::Ready]).await
}

/// A claim ended: `holder` let the task go, or stopped checking in
/// (`lapsed`). The others hear of work that is left with nobody on it; one
/// that still belongs to someone is the manager's to look at.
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
        tell_manager(transaction, &task, holder, News::Lapsed).await?;
    }
    Ok(())
}

/// Claims that ran out since the last pass. Each in its own transaction, so
/// one that fails leaves the rest.
pub(crate) async fn sweep_lapsed(pool: &PgPool) -> Result<(), AppError> {
    let due = sqlx::query_scalar::<_, Uuid>(
        "SELECT work_item_id FROM work_item_claims \
         WHERE lapse_noted_at IS NULL AND expires_at <= clock_timestamp() \
         ORDER BY expires_at LIMIT $1",
    )
    .bind(SWEEP_BATCH)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    for task_id in due {
        if let Err(error) = claim_lapsed(pool, task_id).await {
            jobs::row_failed(pool, replies::SWEEP, task_id, error).await?;
        }
    }
    Ok(())
}

/// Notes a claim that ran out, once.
async fn claim_lapsed(pool: &PgPool, task_id: Uuid) -> Result<(), AppError> {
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
    news: News,
) -> Result<(), AppError> {
    match task.manager.filter(|manager| *manager != about) {
        Some(manager) => tell(transaction, task, about, manager, news).await,
        None => Ok(()),
    }
}

/// Word to one account about a task.
async fn tell(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    by: Uuid,
    account: Uuid,
    news: News,
) -> Result<(), AppError> {
    if !settings::space_flag(transaction, task.space_id, "team.tasks").await? {
        return Ok(());
    }
    let tell = Tell {
        task_id: task.id,
        news,
        by,
        to: Some(account),
        except: None,
    };
    later(transaction, task.space_id, tell, SETTLE).await?;
    Ok(())
}

/// Queues it. One that waits already stands for this one too.
async fn later(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Uuid,
    tell: Tell,
    wait: Duration,
) -> Result<Enqueued, AppError> {
    let workspace_id =
        sqlx::query_scalar::<_, Uuid>("SELECT organization_id FROM projects WHERE id = $1")
            .bind(space_id)
            .fetch_one(&mut **transaction)
            .await?;
    let to = tell.to.unwrap_or_default();
    let key = format!("team.tell:{}:{}:{to}", tell.task_id, tell.news.key());
    jobs::enqueue(
        &mut **transaction,
        NewJob::new(TELL_KIND)
            .project(workspace_id, space_id)
            .payload(&tell)
            .unique(key)
            .delay(wait),
    )
    .await
}

/// What a task was told for is settled: whoever hasn't looked yet needn't.
async fn settled(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    asked_for: &[Because],
) -> Result<(), AppError> {
    let keys: Vec<&str> = asked_for.iter().map(|because| because.key()).collect();
    let over = sqlx::query_as::<_, (Uuid, Uuid, Uuid, Uuid)>(
        r#"
        UPDATE reply_requests asked
        SET status = 'superseded', reason = 'It isn''t needed any more.', updated_at = now()
        -- visibility: asks the server made in the comments of a task its caller changed
        -- not null: project_id: a task's comments are always in a space
        FROM conversations comments
        WHERE comments.id = asked.conversation_id AND comments.kind = 'comments'
          AND comments.subject_kind = 'task' AND comments.subject_id = $1
          AND asked.asked_because = ANY($2) AND asked.status = 'pending'
        RETURNING asked.id, asked.agent_actor_id, asked.project_id, asked.conversation_id
        "#,
    )
    .bind(task_id)
    .bind(&keys)
    .fetch_all(&mut **transaction)
    .await?;
    for (request, account, ..) in &over {
        replies::wake_queued(transaction, *account, *request).await?;
    }
    if let Some((_, _, space_id, conversation_id)) = over.first() {
        replies::notify(transaction, *space_id, *conversation_id).await?;
    }
    Ok(())
}

/// Someone asked for the team to be told of this task now: to do it, or to
/// look at it once it is finished. Gives what for, and whether that was
/// started here; or why it can't be.
pub(super) async fn tell_the_team(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Uuid,
    task_id: Uuid,
    account: Uuid,
) -> Result<Result<(News, bool), &'static str>, AppError> {
    claims::lock(transaction, space_id, task_id).await?;
    let task = facts(transaction, task_id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    if task.archived {
        return Ok(Err("This task is archived."));
    }
    let (news, except) = if wakes::is_result(&task.category) {
        (News::Check, whoever_did_it(transaction, &task).await?)
    } else if !matches!(task.category.as_str(), "unstarted" | "started") {
        return Ok(Err(
            "This task isn't ready to start. Move it to a ready status first: that tells the \
             team by itself.",
        ));
    } else if task.blocked {
        return Ok(Err("This task is blocked. Clear that first."));
    } else if !task.nobody_has_it() {
        return Ok(Err("Someone has this task already."));
    } else if !unblocked(transaction, &task).await? {
        return Ok(Err(
            "This task waits for another one. The team hears of it by itself once that is done.",
        ));
    } else {
        (
            News::Ready,
            answers(transaction, account).await?.then_some(account),
        )
    };
    let tell = Tell {
        task_id: task.id,
        news,
        by: account,
        to: None,
        except,
    };
    let queued = later(transaction, space_id, tell, Duration::ZERO).await?;
    Ok(Ok((news, matches!(queued, Enqueued::Created(_)))))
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

// --- the job ---------------------------------------------------------------------

/// Whether there is still something to say, by the task as it is now.
async fn still_so(
    connection: &mut PgConnection,
    task: &Facts,
    news: News,
    except: Option<Uuid>,
) -> Result<bool, AppError> {
    Ok(!task.archived
        && match news {
            News::Ready | News::StillNobody => {
                task.at_work() && task.nobody_has_it() && unblocked(connection, task).await?
            }
            // Approved before this was said, it has had its look.
            News::Check if task.category == "completed" => {
                let finisher = whoever_did_it(connection, task).await?;
                finisher.is_none() || finisher == except
            }
            News::Check => wakes::is_result(&task.category),
            News::Blocked => task.blocked,
            News::Lapsed => task.holder.is_none() && task.at_work(),
            News::PartDone | News::Done | News::Rounds => true,
        })
}

/// Says it: how the task stands, and an ask about that to each account it is
/// for, in one transaction. What is written carries the job's id, so a job
/// that runs twice says it once; where nobody is asked, nothing is written.
async fn tell_now(state: &AppState, job: Uuid, tell: Tell) -> Result<(), AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let Some(task) = facts(&mut transaction, tell.task_id).await? else {
        return Ok(());
    };
    claims::lock(&mut transaction, task.space_id, task.id).await?;
    // How it stands under its lock is what counts.
    let Some(task) = facts(&mut transaction, tell.task_id).await? else {
        return Ok(());
    };
    if !still_so(&mut transaction, &task, tell.news, tell.except).await? {
        return Ok(());
    }
    let to = match tell.news {
        News::StillNobody => tell.to.or(task.manager),
        _ => tell.to,
    };
    let members = members(&mut transaction, &task, to, tell.except).await?;
    let nobody_yet = if members.is_empty() {
        true
    } else {
        let mut telling = transaction.begin().await?;
        let Some(about) = record(&mut telling, job, &task, &tell).await? else {
            return Ok(());
        };
        let because = match (to, tell.news) {
            (Some(_), _) => Because::Notice,
            (None, News::Check) => Because::Check,
            (None, _) => Because::Ready,
        };
        let asked = ask(&mut telling, &task, tell.by, about, &members, because).await?;
        if asked == 0 {
            telling.rollback().await?;
        } else {
            telling.commit().await?;
        }
        asked == 0
    };
    // A ready task is brought up once more if nobody takes it, at once when
    // there was nobody to tell and someone manages the project.
    if tell.news == News::Ready && (!nobody_yet || task.manager.is_some()) {
        let again = Tell {
            news: News::StillNobody,
            ..tell
        };
        let wait = if nobody_yet {
            Duration::ZERO
        } else {
            STILL_NOBODY
        };
        later(&mut transaction, task.space_id, again, wait).await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Writes down how the task stands beside its comments, where the agents
/// asked about it can read it. None when this job did that before.
async fn record(
    transaction: &mut Transaction<'_, Postgres>,
    job: Uuid,
    task: &Facts,
    tell: &Tell,
) -> Result<Option<(Uuid, Uuid)>, AppError> {
    crate::workspace::lifecycle::ensure_open_for_space(transaction, task.space_id, "team_tell")
        .await?;
    let (conversation_id, _) = crate::discussion::open_for(
        transaction,
        &ThreadCreator::plain(tell.by, None, "automation", None),
        SubjectKind::Task,
        task.id,
    )
    .await?;
    let written = crate::conversations::record_status(
        transaction,
        job,
        task.space_id,
        conversation_id,
        tell.by,
        tell.news.status(),
    )
    .await?;
    Ok(written.then_some((job, conversation_id)))
}

/// Who could be told about a task: those who work in the space, take
/// requests, may change tasks there and can be reached; or only `to`.
async fn members(
    connection: &mut PgConnection,
    task: &Facts,
    to: Option<Uuid>,
    except: Option<Uuid>,
) -> Result<Vec<Uuid>, AppError> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        r#"
        SELECT member.actor_id, space.organization_id
        FROM project_memberships member
        JOIN projects space ON space.id = member.project_id
        JOIN actors actor ON actor.id = member.actor_id
        WHERE member.project_id = $1 AND member.enabled
          AND actor.status = 'active' AND actor.accepts_reply_requests
          AND ($2::uuid IS NULL OR actor.id = $2)
          AND actor.id IS DISTINCT FROM $3
          AND ($2::uuid IS NOT NULL OR space_seat_allows(actor.id, $1, 'tasks.edit'))
        ORDER BY actor.id
        "#,
    )
    .bind(task.space_id)
    .bind(to)
    .bind(except)
    .fetch_all(&mut *connection)
    .await?;
    let Some((_, workspace)) = rows.first() else {
        return Ok(Vec::new());
    };
    let workspace = *workspace;
    let ids: Vec<Uuid> = rows.into_iter().map(|(account, _)| account).collect();
    Ok(reach_of(connection, workspace, &ids)
        .await?
        .into_iter()
        .filter(|(_, reached)| matches!(reached.reach, Reach::Online | Reach::Asleep))
        .map(|(account, _)| account)
        .collect())
}

/// Asks each of `accounts` about it, where its own settings let
/// whoever this comes from ask it. Gives how many were asked.
async fn ask(
    transaction: &mut Transaction<'_, Postgres>,
    task: &Facts,
    by: Uuid,
    (message_id, conversation_id): (Uuid, Uuid),
    accounts: &[Uuid],
    because: Because,
) -> Result<usize, AppError> {
    let message = NewMessage {
        project_id: task.space_id,
        conversation_id,
        members_conversation_id: conversation_id,
        conversation_kind: "thread",
        message_id,
        author_actor_id: by,
        mentioned_actor_ids: &[],
        note: false,
        reply_to_message_id: None,
        by_hand: false,
        asker: None,
        while_working: None,
        hand_off: false,
    };
    let candidates = replies::candidates(transaction, &message, Place::Thread, accounts).await?;
    let by_answers = replies::author_answers(transaction, by).await?;
    let mut asked = Vec::new();
    for (account, candidate) in candidates {
        let told = candidate.active
            && candidate.takes_requests
            && candidate.can_see
            && candidate.works_here
            && rules::may_ask(
                candidate.who_can_ask,
                by_answers,
                candidate.sender_manages_it,
                candidate.sender_chosen,
            )
            // One that keeps to itself hears only what is for it.
            && (because == Because::Notice || candidate.speaks_up == SpeaksUp::JoinsIn);
        if !told {
            continue;
        }
        let request = sqlx::query_scalar::<_, Uuid>(
            r#"
            INSERT INTO reply_requests (
                id, project_id, conversation_id, message_id, agent_actor_id,
                required, mentioned, chain_depth, asked_because
            )
            VALUES ($1, $2, $3, $4, $5, false, false, 0, $6)
            ON CONFLICT (message_id, agent_actor_id) DO NOTHING
            RETURNING id
            "#,
        )
        .bind(Uuid::now_v7())
        .bind(task.space_id)
        .bind(conversation_id)
        .bind(message_id)
        .bind(account)
        .bind(because.key())
        .fetch_optional(&mut **transaction)
        .await?;
        if let Some(request) = request {
            replies::wake(
                transaction,
                task.space_id,
                conversation_id,
                account,
                request,
                Wakeup::Requested,
            )
            .await?;
        }
        asked.push(account);
    }
    // Where every one of them is run by a host, one run is started: it takes
    // the task, and a second would only find it taken.
    if let Some(first) = only_hosts(transaction, &asked).await? {
        launch::queue_tag_launches(
            transaction,
            task.space_id,
            conversation_id,
            message_id,
            &[first],
            true,
        )
        .await?;
    }
    replies::notify(transaction, task.space_id, conversation_id).await?;
    Ok(asked.len())
}

/// The first of `accounts` when a host starts every one of them.
async fn only_hosts(
    connection: &mut PgConnection,
    accounts: &[Uuid],
) -> Result<Option<Uuid>, AppError> {
    let started: Vec<Uuid> = sqlx::query_scalar::<_, Uuid>(
        "SELECT DISTINCT binding.account_id FROM host_agents binding \
         WHERE binding.account_id = ANY($1) AND binding.status = 'active' \
           AND binding.hears = 'starts' ORDER BY binding.account_id",
    )
    .bind(accounts)
    .fetch_all(connection)
    .await?;
    Ok(started
        .first()
        .copied()
        .filter(|_| started.len() == accounts.len()))
}

/// A task a conversation is about, as an agent asked there is told of it.
#[derive(Clone, Debug, serde::Serialize, rmcp::schemars::JsonSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct AboutTask {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// Such as AW-12.
    pub key: String,
    pub title: String,
    pub status: String,
}

#[derive(sqlx::FromRow)]
struct InSpace {
    project_id: Uuid,
    #[sqlx(flatten)]
    task: AboutTask,
}

/// The tasks `conversation_id` is about: those a thread is attached to, and
/// for the discussion of a task, or a thread in it, that task. Only for
/// someone who sees the conversation and the tasks of its space.
pub(crate) async fn about(
    connection: &mut PgConnection,
    conversation_id: Uuid,
    account: Uuid,
) -> Result<Vec<AboutTask>, AppError> {
    let tasks = sqlx::query_as::<_, InSpace>(
        r#"
        SELECT task.project_id, task.id, space.project_key || '-' || task.number::text AS key,
               task.title, status.name AS status
        FROM conversations place
        LEFT JOIN conversations parent
          ON parent.id = place.parent_channel_id AND parent.kind = 'comments'
        JOIN task_rows task
          ON task.id IN (SELECT link.work_item_id FROM task_threads link
                         WHERE link.conversation_id = place.id)
          OR (COALESCE(parent.subject_kind, place.subject_kind) = 'task'
              AND task.id = COALESCE(parent.subject_id, place.subject_id))
        JOIN projects space ON space.id = task.project_id
        JOIN work_item_statuses status
          ON status.project_id = task.project_id AND status.id = task.status_id
        WHERE place.id = $1 AND task.archived_at IS NULL
          AND conversation_visible_to(place.id, $2)
        ORDER BY task.number, task.id
        LIMIT 20
        "#,
    )
    .bind(conversation_id)
    .bind(account)
    .fetch_all(&mut *connection)
    .await?;
    let Some(space) = tasks.first().map(|task| task.project_id) else {
        return Ok(Vec::new());
    };
    if !crate::conversations::sees_tasks_in(&mut *connection, account, space).await? {
        return Ok(Vec::new());
    }
    Ok(tasks.into_iter().map(|row| row.task).collect())
}

/// An agent made or took a task for something it was asked: the call's
/// `context` says so, or the task was made from the message it was asked
/// with. The thread of that ask is attached to the task, so whoever opens
/// either finds the other. A thread nobody has used yet shows on the task
/// once something is said in it. An ask the agent merely holds isn't taken
/// for the reason: several sessions can work as one account.
pub(crate) async fn attach_where_asked(
    connection: &mut PgConnection,
    task_id: Uuid,
    account: Uuid,
    from_message: Option<Uuid>,
) -> Result<(), AppError> {
    let thread = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT thread.id FROM reply_requests request
        JOIN conversations thread
          ON thread.id = COALESCE(request.thread_id, request.conversation_id)
         AND thread.kind = 'thread'
        JOIN task_rows task ON task.id = $2 AND task.project_id = thread.project_id
        WHERE (request.id = $1 OR ($1 IS NULL AND request.message_id = $4))
          AND request.agent_actor_id = $3
          AND conversation_visible_to(thread.id, $3)
        LIMIT 1
        "#,
    )
    .bind(crate::access::acting::current().answering)
    .bind(task_id)
    .bind(account)
    .bind(from_message)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(thread) = thread
        && !crate::links::has_explicit(&mut *connection, task_id, thread, "about").await?
    {
        crate::links::put_checked(connection, task_id, thread, "about", Some(account)).await?;
    }
    Ok(())
}

/// What a run started for a task's status is to do, and which task. None for
/// any other message: that is asked in its own words.
pub(crate) async fn for_a_run(
    connection: &mut PgConnection,
    message_id: Uuid,
    account: Uuid,
) -> Result<Option<(Uuid, String)>, AppError> {
    let row = sqlx::query_as::<_, (String, Uuid, String)>(ABOUT_TASK)
        .bind(message_id)
        .bind(account)
        .fetch_optional(connection)
        .await?;
    Ok(row.and_then(|(because, task, key)| Some((task, words(&because, &key)?))))
}

/// What an ask about a task tells the agent. `because` is why it was asked.
pub(crate) fn words(because: &str, task_key: &str) -> Option<String> {
    let words = match Because::parse(because)? {
        Because::Ready => super::words::READY,
        Because::Check => super::words::CHECK,
        Because::Notice => super::words::NOTICE,
        _ => return None,
    };
    Some(words.replace("{task}", task_key))
}

const ABOUT_TASK: &str = r#"
    SELECT asked.asked_because, task.id, space.project_key || '-' || task.number::text
    FROM reply_requests asked
    -- visibility: which task an ask the server made is about
    -- not null: asked_because: only asks with one of these reasons are read
    JOIN conversations comments ON comments.id = asked.conversation_id
     AND comments.kind = 'comments' AND comments.subject_kind = 'task'
    JOIN task_rows task ON task.id = comments.subject_id
    JOIN projects space ON space.id = task.project_id
    WHERE asked.message_id = $1 AND asked.agent_actor_id = $2
      AND asked.asked_because IN ('ready', 'check', 'notice')"#;

/// Where one agent is with a task it was told about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "rmcp::schemars")]
pub enum LookState {
    /// It was told and hasn't looked yet.
    Told,
    /// It is on it: reading, or at work.
    Looking,
    /// It said something about it on the task.
    Answered,
    /// It looked and leaves it to others.
    LeftIt,
    /// It didn't look in time.
    Missed,
}

/// An agent the team's news of a task reached.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(crate = "rmcp::schemars")]
pub struct Look {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub state: LookState,
    /// What it says it is doing, or why it left it, in its own words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
}

/// What the team was last told about a task, while it still holds.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(crate = "rmcp::schemars")]
pub struct TeamLook {
    /// work: someone is wanted to do it. check: someone is wanted to look at
    /// what was done.
    pub wanted_for: super::ops::OfferFor,
    pub since: chrono::DateTime<chrono::Utc>,
    /// Who was told, by name.
    pub agents: Vec<Look>,
}

impl TeamLook {
    /// Someone who was told may still look.
    pub(crate) fn is_open(&self) -> bool {
        self.agents
            .iter()
            .any(|agent| matches!(agent.state, LookState::Told | LookState::Looking))
    }
}

#[derive(FromRow)]
struct LookRow {
    task_id: Uuid,
    because: String,
    since: chrono::DateTime<chrono::Utc>,
    account: Uuid,
    name: String,
    status: String,
    words: Option<String>,
}

/// What the team was last told about each of `tasks`, and where each agent
/// is with it: only what still holds (a ready task nobody has, finished work
/// nobody sent back), and only for a viewer who reads the task's comments,
/// where the agents answer.
pub(crate) async fn looks(
    connection: &mut PgConnection,
    tasks: &[Uuid],
    viewer: Uuid,
) -> Result<HashMap<Uuid, TeamLook>, AppError> {
    let rows = sqlx::query_as::<_, LookRow>(
        r#"
        SELECT task.id AS task_id, last.because, last.since, asked.agent_actor_id AS account,
               named.display_name AS name, COALESCE(busy.status, asked.status) AS status,
               CASE WHEN busy.status IS NOT NULL THEN busy.progress_text
                    WHEN asked.status = 'claimed' THEN asked.progress_text
                    WHEN asked.status = 'passed' THEN asked.reason END AS words
        FROM task_rows task
        JOIN work_item_statuses status ON status.id = task.status_id
        JOIN conversations comments
          ON comments.kind = 'comments' AND comments.subject_kind = 'task'
         AND comments.subject_id = task.id AND conversation_visible_to(comments.id, $2)
        CROSS JOIN LATERAL (
            SELECT newest.message_id, newest.asked_because AS because, newest.created_at AS since
            FROM reply_requests newest
            WHERE newest.conversation_id = comments.id
              AND newest.asked_because IN ('ready', 'check')
            ORDER BY newest.created_at DESC, newest.id DESC LIMIT 1
        ) last
        JOIN reply_requests asked ON asked.message_id = last.message_id
        -- Told again while it was looking, it still is.
        LEFT JOIN LATERAL (
            SELECT held.status, held.progress_text FROM reply_requests held
            WHERE held.conversation_id = comments.id
              AND held.agent_actor_id = asked.agent_actor_id
              AND held.asked_because = last.because
              AND held.status = 'claimed' AND asked.status = 'pending'
            ORDER BY held.created_at DESC LIMIT 1
        ) busy ON true
        CROSS JOIN LATERAL place_profile(task.project_id, asked.agent_actor_id) named
        WHERE task.id = ANY($1) AND task.archived_at IS NULL
          AND CASE last.because
                  WHEN 'ready' THEN status.semantic_category IN ('unstarted', 'started')
                       AND task.assignee_actor_id IS NULL AND task.delegate_actor_id IS NULL
                       AND task.blocked_reason IS NULL
                       AND NOT EXISTS (SELECT 1 FROM work_item_claims claim
                                       WHERE claim.work_item_id = task.id
                                         AND claim.expires_at > now())
                  ELSE status.semantic_category IN ('review', 'verification', 'completed') END
          -- Settled before it looked: it has nothing to do with it.
          AND asked.status NOT IN ('superseded', 'cancelled')
        ORDER BY lower(named.display_name), asked.agent_actor_id
        "#,
    )
    .bind(tasks)
    .bind(viewer)
    .fetch_all(connection)
    .await?;
    let mut looks = HashMap::new();
    for row in rows {
        let look: &mut TeamLook = looks.entry(row.task_id).or_insert_with(|| TeamLook {
            wanted_for: if row.because == Because::Check.key() {
                super::ops::OfferFor::Check
            } else {
                super::ops::OfferFor::Work
            },
            since: row.since,
            agents: Vec::new(),
        });
        look.agents.push(Look {
            id: row.account,
            name: row.name,
            state: match row.status.as_str() {
                "claimed" => LookState::Looking,
                "replied" => LookState::Answered,
                "pending" => LookState::Told,
                "expired" => LookState::Missed,
                _ => LookState::LeftIt,
            },
            words: row.words,
        });
    }
    Ok(looks)
}
