//! People and agents in one space as one team (AWD-365).
//!
//! What names nobody is heard by every agent that works there, and each
//! decides for itself whether to answer, take the work or stay quiet. Who
//! hears a message is `kernel::wakes`; this module holds what they are told
//! (`words`), what each can see of the others (`teammates`), and what puts a
//! task in front of the team (`tasks`) or its manager (`manager`).
//!
//! Nothing here picks an agent, orders them or waits for one before asking
//! the next. An agent that reads the same message as the others sees who
//! has spoken or taken something, and its answer is held back once when
//! someone spoke while it was thinking (`said_since`), which is what keeps
//! ten that hear at once from saying the same thing.

pub(crate) mod manager;
pub mod ops;
pub(crate) mod tasks;
pub(crate) mod words;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    replies::{reach::Reach, reach::reach_of, ready::about_of},
};

pub(crate) use tasks::{Moved, claim_ended, claimed, task_changed};

/// The most teammates an agent is told about.
const TEAMMATES: i64 = 30;
/// How close together someone's lines are to be read as one.
const BURST_SECONDS: f64 = 120.0;

/// Another agent on the team, as one that read a message sees it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PresentTeammate {
    pub name: String,
    pub handle: String,
    /// What it is for, where someone said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// It manages this project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manages: bool,
    /// What it is doing about this message: "reading it", "on it" (with what
    /// it says it is doing), "answered" or "stayed quiet". Missing when it
    /// hasn't looked, or wasn't told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
}

#[derive(FromRow)]
struct TeammateRow {
    id: Uuid,
    name: String,
    handle: String,
    manages: bool,
    status: Option<String>,
    progress: Option<String>,
    spoke: bool,
}

/// The other agents that work in the space of a request, and what each is
/// doing about what it asks. Empty for a DM or group, whose members the
/// request names already.
pub(crate) async fn teammates(
    connection: &mut PgConnection,
    request_id: Uuid,
    account: Uuid,
) -> Result<Vec<PresentTeammate>, AppError> {
    let Some((workspace_id, space_id, message_id)) = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT space.organization_id, space.id, request.message_id \
         FROM reply_requests request JOIN projects space ON space.id = request.project_id \
         WHERE request.id = $1",
    )
    .bind(request_id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(Vec::new());
    };
    let rows = sqlx::query_as::<_, TeammateRow>(
        r#"
        SELECT actor.id, member.display_name AS name, member.handle,
               EXISTS (SELECT 1 FROM space_statuses led
                       WHERE led.space_id = $1 AND led.lead_actor_id = actor.id) AS manages,
               asked.status, asked.progress_text AS progress,
               -- It said something here already and is still at it.
               -- visibility: about a message the caller was just given
               EXISTS (SELECT 1 FROM messages said
                       WHERE (said.conversation_id = asked.thread_id
                              OR (said.conversation_id = asked.conversation_id
                                  AND said.reply_to_message_id = asked.message_id))
                         AND said.author_actor_id = actor.id
                         AND said.removed_at IS NULL) AS spoke
        FROM project_memberships member
        JOIN actors actor ON actor.id = member.actor_id
        LEFT JOIN reply_requests asked
          ON asked.message_id = $4 AND asked.agent_actor_id = actor.id
        WHERE member.project_id = $1 AND member.enabled AND actor.id <> $2
          AND actor.status = 'active' AND actor.accepts_reply_requests
        ORDER BY lower(member.display_name), actor.id
        LIMIT $3
        "#,
    )
    .bind(space_id)
    .bind(account)
    .bind(TEAMMATES)
    .bind(message_id)
    .fetch_all(&mut *connection)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let reached = reach_of(connection, workspace_id, &ids).await?;
    let mut about = about_of(connection, &ids).await?;
    Ok(rows
        .into_iter()
        // One that isn't there to be counted on is not a teammate to leave
        // something to.
        .filter(|row| {
            reached.iter().any(|(account, reached)| {
                *account == row.id && matches!(reached.reach, Reach::Online | Reach::Asleep)
            })
        })
        .map(|row| PresentTeammate {
            now: doing(row.status.as_deref(), row.progress.as_deref(), row.spoke),
            about: about.remove(&row.id),
            name: row.name,
            handle: row.handle,
            manages: row.manages,
        })
        .collect())
}

fn doing(status: Option<&str>, progress: Option<&str>, spoke: bool) -> Option<String> {
    Some(match (status?, progress) {
        ("claimed", Some(line)) => format!("on it: {line}"),
        ("claimed", None) if spoke => "on it".to_owned(),
        ("claimed", None) => "reading it".to_owned(),
        ("replied", _) => "answered".to_owned(),
        ("passed", _) => "stayed quiet".to_owned(),
        _ => return None,
    })
}

/// An agent starts reading what it was asked about: whatever is written from
/// here on, it may not have seen.
pub(crate) async fn reads_from_now(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("UPDATE reply_requests SET seen_at = clock_timestamp() WHERE id = $1")
        .bind(request_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// An agent read something that names nobody: the lines its author wrote
/// right before and after are part of it, so they don't ask it one by one.
/// Only those it was `shown`: a line left out of a long burst still asks.
pub(crate) async fn read_together(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    shown: &[Uuid],
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        UPDATE reply_requests beside
        SET status = 'superseded', reason = 'It was read together with the message beside it.',
            updated_at = now()
        FROM reply_requests first
        -- visibility: when messages this agent was asked about were written, and by whom
        JOIN messages asked ON asked.id = first.message_id
        JOIN messages line ON line.author_actor_id = asked.author_actor_id
         AND line.conversation_id = asked.conversation_id AND line.id <> asked.id
         AND abs(extract(epoch FROM line.created_at - asked.created_at)) < $2
        WHERE first.id = $1 AND first.asked_because = 'joins_in'
          AND beside.message_id = line.id AND beside.agent_actor_id = first.agent_actor_id
          AND beside.asked_because = 'joins_in' AND beside.status = 'pending'
          AND line.id = ANY($3)
        "#,
    )
    .bind(request_id)
    .bind(BURST_SECONDS)
    .bind(shown)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// What others wrote since the agent last read, where its answer would go or
/// right after what it answers. Finding something moves how far it has read,
/// so the same answer sent again is posted. `None` when nothing was, or the
/// request isn't held by `account`.
pub(crate) async fn said_since(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    account: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    let said = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT said.id FROM reply_requests request
        -- visibility: written where the request is, which its agent holds and can see
        JOIN messages asked ON asked.id = request.message_id
        JOIN messages said ON said.created_at > request.seen_at
         AND said.removed_at IS NULL AND said.author_actor_id <> request.agent_actor_id
         AND said.register = 'message'
         AND (said.conversation_id = COALESCE(request.thread_id, request.conversation_id)
              -- A short answer stands in the channel, quoting the message.
              OR (said.conversation_id = request.conversation_id
                  AND said.reply_to_message_id = asked.id)
              OR (said.conversation_id = request.conversation_id
                  AND said.author_actor_id = asked.author_actor_id
                  AND said.created_at < asked.created_at + make_interval(secs => $3)))
        WHERE request.id = $1 AND request.agent_actor_id = $2 AND request.status = 'claimed'
          AND conversation_visible_to(said.conversation_id, $2)
        ORDER BY said.created_at, said.id
        LIMIT 30
        "#,
    )
    .bind(request_id)
    .bind(account)
    .bind(BURST_SECONDS)
    .fetch_all(&mut **transaction)
    .await?;
    if !said.is_empty() {
        sqlx::query("UPDATE reply_requests SET seen_at = clock_timestamp() WHERE id = $1")
            .bind(request_id)
            .execute(&mut **transaction)
            .await?;
    }
    Ok(said)
}

/// Agents that answered something that names nobody and went on without
/// saying it was their last word: when the claim runs out, what they said
/// stands as the answer. Gives the space, conversation, request and agent.
pub(crate) async fn said_their_piece(
    transaction: &mut Transaction<'_, Postgres>,
) -> Result<Vec<(Uuid, Uuid, Uuid, Uuid)>, AppError> {
    Ok(sqlx::query_as(
        r#"
        UPDATE reply_requests request
        SET status = 'replied', reply_message_id = said.id, lease_expires_at = NULL,
            updated_at = now()
        FROM (
            SELECT DISTINCT ON (held.id) held.id AS request_id, message.id
            FROM reply_requests held
            -- visibility: what the agent itself said where its answer goes, for the sweep
            JOIN messages message
              ON (message.conversation_id = COALESCE(held.thread_id, held.conversation_id)
                  OR (message.conversation_id = held.conversation_id
                      AND message.reply_to_message_id = held.message_id))
             AND message.author_actor_id = held.agent_actor_id
             AND message.created_at > held.created_at AND message.removed_at IS NULL
            WHERE held.status = 'claimed' AND held.lease_expires_at < now()
              AND held.asked_because = 'joins_in'
            ORDER BY held.id, message.created_at DESC
        ) said
        WHERE request.id = said.request_id AND request.status = 'claimed'
        RETURNING COALESCE(request.project_id, direct_scope_id()), request.conversation_id,
                  request.id, request.agent_actor_id
        "#,
    )
    .fetch_all(&mut **transaction)
    .await?)
}

/// An agent that heard a message which names nobody, and where it is with it.
#[derive(Clone, Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeardView {
    pub message_id: Uuid,
    pub agent_id: Uuid,
    pub name: String,
    /// `reading`: it hasn't decided. `quiet`: it had nothing to add.
    pub state: String,
    /// Why it stayed quiet, in its own words.
    pub reason: Option<String>,
}

/// Who heard the latest messages of a conversation that name nobody and has
/// said nothing about them: those still reading, and those with nothing to
/// add. In the order of their names, so nobody's place in the line changes
/// while the others make up their minds. One that works on it is among the
/// conversation's reply requests. The viewer's access is checked in the
/// same query.
pub(crate) async fn heard(
    pool: &PgPool,
    conversation_id: Uuid,
    viewer: Uuid,
) -> Result<Vec<HeardView>, AppError> {
    Ok(sqlx::query_as::<_, HeardView>(
        r#"
        SELECT latest.message_id, latest.agent_id, named.display_name AS name,
               latest.state, latest.reason
        FROM (
            SELECT request.message_id, request.agent_actor_id AS agent_id, request.project_id,
                   CASE WHEN request.status = 'passed' THEN 'quiet' ELSE 'reading' END AS state,
                   CASE WHEN request.status = 'passed' THEN request.reason END AS reason
            FROM reply_requests request
            WHERE request.conversation_id = $1 AND request.asked_because = 'joins_in'
              AND (request.status = 'passed'
                   OR (request.status = 'claimed' AND request.progress_text IS NULL
                       AND request.lease_expires_at > now()
                       AND NOT EXISTS (SELECT 1 FROM reply_drafts draft
                                       WHERE draft.request_id = request.id
                                         AND draft.generation = request.generation
                                         AND draft.body <> '')
                       AND NOT EXISTS (SELECT 1 FROM reply_work work
                                       WHERE work.request_id = request.id
                                         AND work.generation = request.generation
                                         AND work.step_count > 0)))
              AND conversation_visible_to($1, $2)
            ORDER BY request.created_at DESC, request.id
            LIMIT 100
        ) latest
        CROSS JOIN LATERAL place_profile(latest.project_id, latest.agent_id) named
        ORDER BY lower(named.display_name), latest.agent_id
        "#,
    )
    .bind(conversation_id)
    .bind(viewer)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}
