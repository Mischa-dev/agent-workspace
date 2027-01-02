//! Work handed in to be checked (AWD-350): a request of the kind `result`.
//! It says what changed, names the message that holds the work (whose files
//! and links are its preview), and is answered with Approve or Send back,
//! with words if there are any.
//!
//! An answer does what the person would otherwise do by hand. Words go to
//! whoever did the work as an ordinary message from the person who answered,
//! so any agent hears them the way it hears everything else. A result about
//! a task moves the task: approved, it is finished; sent back, it is being
//! worked on again.

use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{REQUEST_COLUMNS, RequestRow, settle_only};
use crate::{
    AppState,
    access::Caller,
    conversations::{AppendExtras, MessageCommandActor, append_message_command_with},
    error::AppError,
    idempotency::IdempotencyKey,
    jobs::{JobError, JobRegistry, NewJob},
    ops::{DispatchRequest, Edge, OpContext, Target, Unkeyed},
};

pub const KIND: &str = "result";
const ANSWERED_JOB: &str = "requests.result_answered";
const MAX_CHANGES: usize = 20;
const MAX_CHANGE_CHARS: usize = 300;

/// The answers a result takes when none are given.
pub(super) fn usual_options() -> Vec<Value> {
    vec![
        json!({"id": "approve", "label": "Approve", "style": "approve"}),
        json!({"id": "send_back", "label": "Send back", "style": "deny"}),
    ]
}

/// What changed, one line each; `None` when it can't be taken.
pub(crate) fn clean_changes(value: Option<&Value>) -> Option<Vec<String>> {
    let lines = match value {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(Value::Array(lines)) if lines.len() <= MAX_CHANGES => lines,
        Some(_) => return None,
    };
    lines
        .iter()
        .map(|line| {
            let line = line.as_str()?.trim();
            (!line.is_empty()
                && line.chars().count() <= MAX_CHANGE_CHARS
                && !line.chars().any(char::is_control))
            .then(|| line.to_owned())
        })
        .collect()
}

/// The message that holds the work: the raiser's own, in the conversation
/// the request is in, or among the comments of the task it is about.
pub(super) async fn holds_the_work(
    transaction: &mut Transaction<'_, Postgres>,
    message_id: Uuid,
    raiser: Uuid,
    conversation_id: Option<Uuid>,
    task_id: Option<Uuid>,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1 FROM messages message
            JOIN conversations place ON place.id = message.conversation_id
            WHERE message.id = $1 AND message.author_actor_id = $2
              AND message.removed_at IS NULL
              AND conversation_visible_to(place.id, $2)
              AND (place.id = $3
                   OR (place.kind = 'comments' AND place.subject_kind = 'task'
                       AND place.subject_id = $4)))
        "#,
    )
    .bind(message_id)
    .bind(raiser)
    .bind(conversation_id)
    .bind(task_id)
    .fetch_one(&mut **transaction)
    .await?)
}

/// The words of the message a result names, while `viewer` can read it, and
/// whoever they are held to when they act for someone.
pub(super) async fn message_readable(
    transaction: &mut Transaction<'_, Postgres>,
    message_id: Uuid,
    viewer: Uuid,
) -> Result<Option<String>, AppError> {
    let bound = crate::replies::asker::read_bound(transaction, viewer).await?;
    Ok(sqlx::query_scalar::<_, String>(
        r#"
        SELECT message.plain_text FROM messages message
        WHERE message.id = $1 AND message.removed_at IS NULL
          AND conversation_visible_to(message.conversation_id, $2)
          AND ($3::uuid IS NULL OR conversation_visible_to(message.conversation_id, $3))
        "#,
    )
    .bind(message_id)
    .bind(viewer)
    .bind(bound)
    .fetch_optional(&mut **transaction)
    .await?)
}

/// Tell open pages that a result on a task was handed in or settled: they
/// watch the task's comments, where its work is.
pub(super) async fn announce(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Option<Uuid>,
    message_id: Option<Uuid>,
) -> Result<(), AppError> {
    let (Some(space), Some(message)) = (space_id, message_id) else {
        return Ok(());
    };
    let place = sqlx::query_scalar::<_, Uuid>(
        "SELECT conversation_id FROM messages \
         -- visibility: the place of an event, which carries no content\n \
         WHERE id = $1",
    )
    .bind(message)
    .fetch_optional(&mut **transaction)
    .await?;
    if let Some(place) = place {
        crate::replies::notify(transaction, space, place).await?;
    }
    Ok(())
}

/// Results of this raiser's still waiting on the task: a new one takes
/// their place.
pub(super) async fn replace_on_task(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    raiser: Uuid,
) -> Result<(), AppError> {
    let open = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT id FROM requests
        WHERE work_item_id = $1 AND kind = 'result' AND status = 'open'
          AND raised_by_account_id = $2
        ORDER BY id FOR UPDATE
        "#,
    )
    .bind(task_id)
    .bind(raiser)
    .fetch_all(&mut **transaction)
    .await?;
    for request_id in open {
        settle_only(transaction, request_id, "cancelled", None, None).await?;
    }
    Ok(())
}

/// A result an agent raised while it was still answering stands with that
/// answer once it is sent: the message is the work.
pub(crate) async fn hold_in(
    transaction: &mut Transaction<'_, Postgres>,
    reply_request_id: Uuid,
    message_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        UPDATE requests result
        SET message_id = $2, updated_at = now()
        FROM reply_requests answered
        WHERE answered.id = $1
          AND result.conversation_id = COALESCE(answered.thread_id, answered.conversation_id)
          AND result.raised_by_account_id = answered.agent_actor_id
          AND result.kind = 'result' AND result.status = 'open'
          AND result.message_id IS NULL
          AND result.created_at >= answered.claimed_at
        "#,
    )
    .bind(reply_request_id)
    .bind(message_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// A task moved to another status: once it is finished or dropped, nobody
/// is waiting for its result to be checked.
pub(crate) async fn task_moved(
    transaction: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    status_id: Uuid,
) -> Result<(), AppError> {
    let over = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT request.id FROM requests request
        JOIN work_item_statuses status ON status.id = $2
        WHERE request.work_item_id = $1 AND request.kind = 'result'
          AND request.status = 'open'
          AND status.semantic_category IN ('completed', 'canceled')
        ORDER BY request.id FOR UPDATE OF request
        "#,
    )
    .bind(task_id)
    .bind(status_id)
    .fetch_all(&mut **transaction)
    .await?;
    for request_id in over {
        settle_only(transaction, request_id, "cancelled", None, None).await?;
    }
    Ok(())
}

/// Work to hand in for someone, once it has been sent.
pub(crate) struct HandIn {
    pub title: String,
    pub changes: Vec<String>,
    /// The message or task comment that holds it.
    pub message_id: Uuid,
    pub conversation_id: Option<Uuid>,
    /// The task it is about, with its space.
    pub task: Option<(Uuid, Uuid)>,
    /// Who checks it.
    pub asks: Uuid,
}

/// Hand work in, as `request_create` does it, by whoever sent it. The work
/// itself is sent already: a card that can't be made is only logged, and
/// asking again with the same `key` makes it once.
pub(crate) async fn hand_in(
    state: &AppState,
    caller: Caller,
    edge: Edge,
    key: &str,
    work: HandIn,
) -> Option<Uuid> {
    let mut input = json!({
        "kind": KIND,
        "title": work.title,
        "changes": work.changes,
        "messageId": work.message_id,
        "audience": {"accounts": [work.asks]},
    });
    if let Some(conversation) = work.conversation_id {
        input["conversationId"] = json!(conversation);
    }
    if let Some((space, task)) = work.task {
        input["spaceId"] = json!(space);
        input["taskId"] = json!(task);
    }
    let request = DispatchRequest {
        caller,
        edge,
        trace_id: None,
        workspace: None,
        on_screen: None,
        request_id: Some(key.to_owned()),
        unkeyed: Unkeyed::Refuse("clientRequestId"),
        preview: false,
        defer_long: false,
    };
    let answer = crate::ops::dispatch(state, request, "request_create", input).await;
    if !answer.is_ok() {
        tracing::warn!(
            outcome = answer.outcome(),
            "a result was sent without its card"
        );
        return None;
    }
    answer.body["value"]["id"].as_str()?.parse().ok()
}

/// The title of a result that was given none: how its words start.
pub(crate) fn title_from(text: &str) -> String {
    const MOST: usize = 160;
    let line = text
        .lines()
        .map(|line| line.trim_start_matches(['#', '-', '*', '>', ' ']).trim())
        .find(|line| !line.is_empty())
        .unwrap_or("Ready to check");
    let line = line.replace("**", "").replace('`', "");
    if line.chars().count() <= MOST {
        return line;
    }
    let cut = line.chars().take(MOST - 1).collect::<String>();
    let cut = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(words, _)| words);
    format!("{cut}…")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Approved,
    SentBack,
    /// Words alone, or an option of the raiser's own.
    Said,
}

fn verdict(row: &RequestRow) -> Verdict {
    let picked = row
        .answer
        .as_ref()
        .and_then(|answer| answer.get("optionId"))
        .and_then(Value::as_str);
    let style = super::options_of(&row.options)
        .into_iter()
        .find(|option| Some(option.id.as_str()) == picked)
        .and_then(|option| option.style);
    match style.as_deref() {
        Some("approve") => Verdict::Approved,
        Some("deny") => Verdict::SentBack,
        _ => Verdict::Said,
    }
}

/// What the person says to whoever did the work, if there is anything to
/// say: an approval without words needs none.
fn words(verdict: Verdict, typed: Option<&str>) -> Option<String> {
    let typed = typed.map(str::trim).filter(|typed| !typed.is_empty());
    match (verdict, typed) {
        (Verdict::Approved, Some(typed)) => Some(format!("Approved. {typed}")),
        (Verdict::Approved, None) => None,
        (Verdict::SentBack, Some(typed)) => Some(format!("Sent back: {typed}")),
        (Verdict::SentBack, None) => Some("Sent back.".to_owned()),
        (Verdict::Said, typed) => typed.map(str::to_owned),
    }
}

/// A result was answered: what follows is done once the answer is kept.
pub(super) async fn answered(
    transaction: &mut Transaction<'_, Postgres>,
    row: &RequestRow,
) -> Result<(), AppError> {
    let mut job = NewJob::new(ANSWERED_JOB)
        .payload(json!({"requestId": row.id}))
        .unique(format!("{ANSWERED_JOB}:{}", row.id))
        .priority(10)
        .max_attempts(5);
    // One in a DM or a group is in no workspace.
    if let Some(space) = row.space_id {
        job = job.project(row.workspace_id, space);
    }
    crate::jobs::enqueue(&mut **transaction, job).await?;
    Ok(())
}

pub(super) fn register_jobs(registry: &mut JobRegistry) {
    registry.register_with_timeout(
        ANSWERED_JOB,
        std::time::Duration::from_secs(60),
        |context| async move {
            let request_id = context
                .job
                .payload
                .get("requestId")
                .and_then(Value::as_str)
                .and_then(|id| id.parse::<Uuid>().ok())
                .ok_or_else(|| JobError::permanent("no request"))?;
            follow_up(&context.state, context.job.id, request_id).await
        },
    );
}

async fn follow_up(state: &AppState, job_id: Uuid, request_id: Uuid) -> Result<(), JobError> {
    let row = sqlx::query_as::<_, RequestRow>(&format!(
        "SELECT {REQUEST_COLUMNS} FROM requests request WHERE request.id = $1"
    ))
    .bind(request_id)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await
    .map_err(AppError::from)?;
    let Some(row) = row.filter(|row| row.kind == KIND && row.status == "answered") else {
        return Ok(());
    };
    let Some(by) = row.answered_by_account_id else {
        return Ok(());
    };
    let kind = sqlx::query_scalar::<_, String>(
        "SELECT kind FROM actors WHERE id = $1 AND status = 'active'",
    )
    .bind(by)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await
    .map_err(AppError::from)?;
    let Some(kind) = kind.as_deref().and_then(crate::ops::context::actor_kind_of) else {
        return Ok(());
    };
    let verdict = verdict(&row);
    let typed = row
        .answer
        .as_ref()
        .and_then(|answer| answer.get("text"))
        .and_then(Value::as_str);
    let said = words(verdict, typed);
    let caller = Caller::person(by, kind);
    match (row.conversation_id, row.space_id, row.work_item_id) {
        (Some(conversation), _, _) => {
            if let Some(said) = said
                && crate::accounts::messages_need_no_credential(kind)
            {
                say(state, &row, conversation, by, &said).await?;
            }
        }
        (None, _, Some(task)) => {
            if let Some(said) = said {
                comment(state, &row, caller.clone(), job_id, task, &said).await?;
            }
        }
        _ => {}
    }
    if let (Some(space), Some(task)) = (row.space_id, row.work_item_id) {
        move_task(state, &row, caller, job_id, space, task, verdict).await?;
    }
    Ok(())
}

/// How the raiser is named where the answer is said, so they hear it.
async fn mention(state: &AppState, row: &RequestRow) -> Result<String, AppError> {
    let Some(space) = row.space_id else {
        return Ok(String::new());
    };
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT handle FROM project_memberships \
         WHERE project_id = $1 AND actor_id = $2 AND enabled",
    )
    .bind(space)
    .bind(row.raised_by_account_id)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?
    .map(|handle| format!("@{handle} "))
    .unwrap_or_default())
}

/// An error that trying again won't change: the conversation was archived,
/// or the person left it.
fn settled(error: AppError) -> Result<(), JobError> {
    match error {
        AppError::NotFound(_)
        | AppError::Forbidden
        | AppError::Conflict(..)
        | AppError::ProjectArchived
        | AppError::Validation(_)
        | AppError::Invalid(_) => {
            tracing::info!(
                category = error.log_category(),
                "an answer to a result wasn't said where it was asked"
            );
            Ok(())
        }
        error => Err(error.into()),
    }
}

async fn say(
    state: &AppState,
    row: &RequestRow,
    conversation: Uuid,
    by: Uuid,
    said: &str,
) -> Result<(), JobError> {
    let text = format!("{}{said}", mention(state, row).await?);
    let content = crate::mcp::common::content_from_text(
        state,
        row.space_id.unwrap_or(crate::spaces::DIRECT),
        Some(conversation),
        &text,
    )
    .await?;
    // Said in reply to the work, while that is still there to point at.
    let answers = match row.message_id {
        Some(message) => sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM messages \
             -- visibility: only its id, where the person is about to write\n \
             WHERE id = $1 AND conversation_id = $2 AND removed_at IS NULL",
        )
        .bind(message)
        .bind(conversation)
        .fetch_optional(crate::db::scoped(&state.pool))
        .await
        .map_err(AppError::from)?,
        None => None,
    };
    let sent = append_message_command_with(
        state,
        MessageCommandActor {
            automated: false,
            actor_id: by,
            actor_kind: "human".to_owned(),
            mcp_credential: None,
            via_grant_id: None,
            run_id: None,
            spoken_for: false,
        },
        conversation,
        None,
        IdempotencyKey::parse(&format!("result-answer-{}", row.id))?,
        content,
        &[],
        None,
        AppendExtras {
            reply_to_message_id: answers,
            ..AppendExtras::default()
        },
    )
    .await;
    match sent {
        Ok(_) => Ok(()),
        Err(error) => settled(error),
    }
}

async fn comment(
    state: &AppState,
    row: &RequestRow,
    caller: Caller,
    job_id: Uuid,
    task: Uuid,
    said: &str,
) -> Result<(), JobError> {
    let text = format!("{}{said}", mention(state, row).await?);
    let request = DispatchRequest {
        caller,
        edge: Edge::Job {
            job_id,
            source: "result_answer",
        },
        trace_id: None,
        workspace: Some(row.workspace_id),
        on_screen: None,
        request_id: Some(format!("result-answer-{}", row.id)),
        unkeyed: Unkeyed::Refuse("clientRequestId"),
        preview: false,
        defer_long: false,
    };
    let answer = crate::ops::dispatch(
        state,
        request,
        "task_comment_create",
        json!({"taskId": task, "text": text}),
    )
    .await;
    if matches!(answer.outcome(), "temporarily_unavailable" | "rate_limited") {
        return Err(JobError::retry("the comment wasn't taken yet"));
    }
    if !answer.is_ok() {
        tracing::info!(
            outcome = answer.outcome(),
            "an answer to a result wasn't said on its task"
        );
    }
    Ok(())
}

/// Finish the task, or put it back to work, as whoever answered: within
/// what they may do, and only from where a result leaves it.
async fn move_task(
    state: &AppState,
    row: &RequestRow,
    caller: Caller,
    job_id: Uuid,
    space: Uuid,
    task: Uuid,
    verdict: Verdict,
) -> Result<(), JobError> {
    let (group, from): (_, &[&str]) = match verdict {
        // Work can be handed in on a task nobody had moved yet.
        Verdict::Approved => (
            "completed",
            &["backlog", "unstarted", "started", "review", "verification"],
        ),
        Verdict::SentBack => ("started", &["review", "verification"]),
        Verdict::Said => return Ok(()),
    };
    let ctx = OpContext {
        caller,
        edge: Edge::Job {
            job_id,
            source: "result_answer",
        },
        trace_id: None,
        workspace_id: row.workspace_id,
        space_id: Some(space),
        direct: None,
        requested_workspace: None,
        named_workspace: None,
        target: Target::thing("task", task),
        request_id: Some(format!("result-moved-{}", row.id)),
        op: "task_update",
        across_workspaces: false,
        preview: false,
    };
    let moved =
        crate::mcp::task_commands::walk_to(state, &ctx, space, task, group, Some(from)).await;
    match moved {
        Ok(_) => Ok(()),
        Err(crate::ops::OpError::Unavailable) => {
            Err(JobError::retry("the task couldn't be moved yet"))
        }
        // Not theirs to move, or changed meanwhile: it stays where it is.
        Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_carries_the_verdict_and_never_makes_words_up() {
        assert_eq!(words(Verdict::Approved, None), None);
        assert_eq!(
            words(Verdict::Approved, Some(" Lovely. ")).as_deref(),
            Some("Approved. Lovely.")
        );
        assert_eq!(
            words(Verdict::SentBack, Some("Use the blue one")).as_deref(),
            Some("Sent back: Use the blue one")
        );
        assert_eq!(
            words(Verdict::SentBack, Some("  ")).as_deref(),
            Some("Sent back.")
        );
        assert_eq!(words(Verdict::Said, Some("Hm")).as_deref(), Some("Hm"));
    }

    #[test]
    fn changes_are_short_lines() {
        assert_eq!(clean_changes(None), Some(Vec::new()));
        assert_eq!(
            clean_changes(Some(&json!([" New cover ", "Two typos"]))),
            Some(vec!["New cover".to_owned(), "Two typos".to_owned()])
        );
        assert_eq!(clean_changes(Some(&json!(["two\nlines"]))), None);
        assert_eq!(clean_changes(Some(&json!([""]))), None);
        assert_eq!(clean_changes(Some(&json!(vec!["x"; 21]))), None);
        assert_eq!(clean_changes(Some(&json!("x"))), None);
    }

    #[test]
    fn a_title_is_how_the_words_start() {
        assert_eq!(
            title_from("\n## **Cover** is `done`\nMore"),
            "Cover is done"
        );
        assert_eq!(title_from("  "), "Ready to check");
        let long = title_from(&"word ".repeat(80));
        assert!(
            long.ends_with("word…") && long.chars().count() <= 160,
            "{long}"
        );
    }
}
