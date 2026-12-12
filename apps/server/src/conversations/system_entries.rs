//! System entries (C2.20): a line in a conversation's timeline that says what
//! happened there, such as "Lena made this into a page". An entry carries ids
//! and kinds only (rule 10); the timeline resolves the actor's name, and the
//! web reads the thing's title live with the reader's own access, so a thing
//! the reader can't open shows no title.

use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    events::notice::{self, ConversationUpdatedPayload, Notice},
};

/// What a system entry says.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SystemEvent {
    /// Someone made a thing (a task, page, record, sheet row, sticky…) from
    /// a message here.
    #[serde(rename_all = "camelCase")]
    MadeInto {
        actor_id: Uuid,
        /// The thing's kind, as its module's manifest names it (`page`,
        /// `task`, `record`…).
        thing_kind: String,
        thing_id: Uuid,
        /// The message it was made from, when it was one message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<Uuid>,
    },
}

/// Posts a system entry in `conversation`, inside the caller's transaction,
/// after the caller has checked the actor may act there. Returns the entry's
/// sequence. Everyone with the conversation open sees it arrive.
pub(crate) async fn post(
    tx: &mut Transaction<'_, Postgres>,
    conversation: Uuid,
    event: &SystemEvent,
) -> Result<i64, AppError> {
    let sequence = crate::domain::allocate_conversation_sequence(tx, conversation).await?;
    sqlx::query(
        r#"
        INSERT INTO conversation_entries (id, conversation_id, sequence, kind, system_event)
        VALUES ($1, $2, $3, 'system', $4)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(conversation)
    .bind(sequence)
    .bind(serde_json::to_value(event).map_err(|_| AppError::Internal("encode a system entry"))?)
    .execute(&mut **tx)
    .await?;
    announce(tx, conversation).await?;
    Ok(sequence)
}

/// Tells everyone with `conversation` open that its timeline changed.
pub(crate) async fn announce(
    tx: &mut Transaction<'_, Postgres>,
    conversation: Uuid,
) -> Result<(), AppError> {
    let (project, version) = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT COALESCE(project_id, direct_scope_id()), version FROM conversations \
         WHERE id = $1 -- visibility: checked by the caller",
    )
    .bind(conversation)
    .fetch_one(&mut **tx)
    .await?;
    notice::send(
        tx,
        project,
        Notice::ConversationUpdated(ConversationUpdatedPayload {
            conversation_id: conversation,
            version,
        }),
    )
    .await?;
    Ok(())
}

/// A task made from a message (C2.20): links the task back to the message,
/// which must be one in `space` that `actor` can read, and with `say_so`
/// says so in the message's conversation. The one writer of these links for
/// every edge (the web's New task from this message, and task_create's
/// fromMessageId). Returns false, having written nothing, when the message
/// isn't one the actor can read there.
pub(crate) async fn task_made_from_message(
    tx: &mut Transaction<'_, Postgres>,
    space: Uuid,
    task: Uuid,
    actor: Uuid,
    message: Uuid,
    say_so: bool,
) -> Result<bool, AppError> {
    let conversation = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT message.conversation_id
        FROM messages message
        WHERE message.id = $3 AND message.project_id = $1
          AND message.removed_at IS NULL
          AND conversation_visible_to(message.conversation_id, $2)
        "#,
    )
    .bind(space)
    .bind(actor)
    .bind(message)
    .fetch_optional(&mut **tx)
    .await?;
    if conversation.is_some() {
        crate::links::put_checked(tx, task, message, "made_from", Some(actor)).await?;
    }
    let Some(conversation) = conversation else {
        return Ok(false);
    };
    made_from_message(tx, conversation, actor, "task", task, message, say_so).await?;
    Ok(true)
}

/// After `actor` made `message` (in `conversation`, which they can read)
/// into a thing: with `say_so`, a system entry says so there, when they may
/// post in it (someone who may only read it makes the thing quietly);
/// either way, the message's made-into line changes, so open timelines
/// refresh.
pub(crate) async fn made_from_message(
    tx: &mut Transaction<'_, Postgres>,
    conversation: Uuid,
    actor: Uuid,
    kind: &str,
    thing: Uuid,
    message: Uuid,
    say_so: bool,
) -> Result<(), AppError> {
    if say_so && may_post(tx, conversation, actor).await? {
        post(
            tx,
            conversation,
            &SystemEvent::MadeInto {
                actor_id: actor,
                thing_kind: kind.to_owned(),
                thing_id: thing,
                message_id: Some(message),
            },
        )
        .await?;
    } else {
        announce(tx, conversation).await?;
    }
    Ok(())
}

/// Whether `actor` may send in `conversation` now, by the send pipeline's
/// own rule (their role's posting permission there, and the
/// conversation's).
async fn may_post(
    tx: &mut Transaction<'_, Postgres>,
    conversation: Uuid,
    actor: Uuid,
) -> Result<bool, AppError> {
    let known = sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM actors WHERE id = $1)")
        .bind(actor)
        .fetch_one(&mut **tx)
        .await?;
    if !known {
        return Ok(false);
    }
    match crate::conversations::lock_conversation_for(
        tx,
        actor,
        conversation,
        crate::policy::Action::MessageSend,
        false,
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(AppError::NotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

/// A thing a message was made into (C2.20), as a chip under the message:
/// its kind and id only. The web reads its title with the reader's access.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MadeIntoView {
    pub kind: String,
    pub id: Uuid,
}

/// Puts on each message of `entries` (a page of `conversation`'s timeline,
/// already read with the viewer's access) what it was made into: the tasks
/// linked to it, which only a reader who sees tasks in the space is told
/// of, the decisions and records made from it, the boards, sheets and pages
/// that link back to it, and every other thing a system entry here says was
/// made from it. The web names each with the reader's access
/// and leaves out one they can't open.
pub(crate) async fn attach_made_into<'e, E>(
    executor: E,
    conversation: Uuid,
    entries: &mut [super::TimelineEntryView],
    sees_tasks: bool,
) -> Result<(), AppError>
where
    E: sqlx::PgExecutor<'e>,
{
    let messages = entries
        .iter()
        .filter_map(|entry| entry.message.as_ref())
        .filter(|message| message.removed.is_none())
        .map(|message| message.id)
        .collect::<Vec<_>>();
    if messages.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query_as::<_, (Uuid, String, Uuid)>(
        r#"
        SELECT made.message_id, made.kind, made.id
        FROM (
            SELECT link.target_id AS message_id, 'task' AS kind,
                   link.work_item_id AS id, link.created_at
            FROM task_links link
            JOIN task_rows item ON item.id = link.work_item_id
            WHERE $3 AND link.target_kind = 'message' AND link.target_id = ANY($1)
            UNION ALL
            SELECT decision.source_message_id, 'decision', decision.id, decision.created_at
            FROM project_decisions decision
            WHERE decision.source_message_id = ANY($1)
            UNION ALL
            SELECT record.source_message_id, 'record', record.id, record.created_at
            FROM collection_records record
            WHERE record.source_message_id = ANY($1) AND record.archived_at IS NULL
            UNION ALL
            -- A sticky, a sheet row or a page made quietly: its link back,
            -- when the thing is in this conversation's own space, which the
            -- conversation's readers are in. One made elsewhere (from a DM,
            -- into a space of the maker's) stays unnamed to the others.
            SELECT link.to_thing_id,
                   CASE source.kind::text WHEN 'whiteboard' THEN 'sticky'
                        WHEN 'sheet' THEN 'sheet_row' ELSE source.kind::text END,
                   source.id, link.created_at
            FROM links link
            JOIN things source ON source.id = link.from_thing_id
            WHERE link.kind = 'made_from' AND link.to_thing_id = ANY($1)
              AND source.kind::text IN ('whiteboard', 'sheet', 'page')
              AND source.deleted_at IS NULL
              AND source.space_id = (SELECT place.space_id FROM things place WHERE place.id = $2)
            UNION ALL
            SELECT (entry.system_event->>'messageId')::uuid,
                   entry.system_event->>'thingKind',
                   (entry.system_event->>'thingId')::uuid, entry.created_at
            FROM conversation_entries entry
            WHERE entry.conversation_id = $2 AND entry.kind = 'system'
              AND entry.system_event->>'type' = 'made_into'
              AND entry.system_event->>'thingKind' NOT IN ('task', 'decision', 'record')
              AND (entry.system_event->>'messageId')::uuid = ANY($1)
        ) made
        ORDER BY made.created_at, made.id
        "#,
    )
    .bind(&messages)
    .bind(conversation)
    .bind(sees_tasks)
    .fetch_all(executor)
    .await?;
    for message in entries
        .iter_mut()
        .filter_map(|entry| entry.message.as_mut())
    {
        for (_, kind, id) in rows.iter().filter(|(from, ..)| *from == message.id) {
            if !message
                .made_into
                .iter()
                .any(|made| made.id == *id && made.kind == *kind)
            {
                message.made_into.push(MadeIntoView {
                    kind: kind.clone(),
                    id: *id,
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_event_is_ids_and_kinds() {
        let event = SystemEvent::MadeInto {
            actor_id: Uuid::nil(),
            thing_kind: "page".to_owned(),
            thing_id: Uuid::nil(),
            message_id: None,
        };
        let value = serde_json::to_value(&event).expect("encode");
        assert_eq!(value["type"], "made_into");
        assert_eq!(value["thingKind"], "page");
        assert!(value.get("messageId").is_none());
        assert_eq!(
            serde_json::from_value::<SystemEvent>(value).expect("decode"),
            event
        );
    }
}
