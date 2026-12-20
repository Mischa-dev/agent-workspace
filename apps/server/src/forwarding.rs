//! W21: forwarding a message to another conversation.
//!
//! A forward is a new message, sent as the forwarder with the ordinary send
//! command (so it can only go where they can post, and its reply rules and
//! mentions apply there), that points at the original. Its quote is read
//! live for each viewer and shown only to people who can see the original's
//! conversation now.
//!
//! AWD-323: the forwarder can also share the text on purpose
//! (`shareText`). The forward then keeps a copy of what they saw, with who
//! wrote it, where and when (`message_forward_copies`), and whoever can read
//! the forward reads that copy, marked as shared, with no link to the
//! original and nothing else of its conversation. Without it, someone who
//! can't see the original sees that a message was forwarded and nothing of
//! it, as before. Removing the original or the forward withdraws the copy.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    AppState,
    conversations::{
        AppendExtras, MessageAppendOutcome, MessageCommandActor, MessageView, TimelineEntryView,
        append_message_command_with,
    },
    error::AppError,
    idempotency::IdempotencyKey,
    message_content::MessageContent,
};

const QUOTE_CHARACTERS: i32 = 2_000;
pub(crate) const COMMENT_CHARACTERS: usize = 4_000;
/// The text of a forward sent without a comment.
pub const DEFAULT_TEXT: &str = "Forwarded a message";

/// The forwarded message, as one viewer may see it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardedView {
    pub message_id: Uuid,
    /// False when the viewer can't see the original: nothing else is set.
    pub available: bool,
    #[serde(default)]
    pub removed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_kind: Option<String>,
    /// "#general", "a DM", a group's or thread's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// Up to 2,000 characters of its text, as it reads now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// The forwarder shared its text on purpose (AWD-323). When `available`
    /// is false, what is set is their copy, as it read when they forwarded
    /// it: its author, place, time and text (`removed` once the original or
    /// the forward was removed), with no link.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

impl ForwardedView {
    /// Before the viewer's access is checked: shows nothing.
    pub fn unread(message_id: Uuid) -> Self {
        Self {
            message_id,
            available: false,
            removed: false,
            author_name: None,
            author_kind: None,
            place: None,
            text: None,
            created_at: None,
            href: None,
            shared: false,
        }
    }
}

/// What a forward shares on purpose (AWD-323): the original as the
/// forwarder read it, kept beside the forward.
#[derive(Clone, Debug)]
pub(crate) struct ForwardCopy {
    pub(crate) source_message_id: Uuid,
    pub(crate) author_name: String,
    pub(crate) author_kind: String,
    pub(crate) place: String,
    pub(crate) sent_at: DateTime<Utc>,
    pub(crate) text: String,
}

#[derive(FromRow)]
struct CopyRow {
    message_id: Uuid,
    source_message_id: Option<Uuid>,
    author_name: String,
    author_kind: String,
    place: String,
    source_sent_at: DateTime<Utc>,
    text: Option<String>,
}

impl CopyRow {
    fn view(self) -> ForwardedView {
        ForwardedView {
            message_id: self.source_message_id.unwrap_or(self.message_id),
            available: false,
            removed: self.text.is_none(),
            author_name: Some(self.author_name),
            author_kind: Some(self.author_kind),
            place: Some(self.place),
            text: self.text,
            created_at: Some(crate::later::timestamp(self.source_sent_at)),
            href: None,
            shared: true,
        }
    }
}

/// The shared copies among these forwards (`message_id`s of the forwards,
/// not of what they forward), by forward. The caller has already checked
/// the reader can read each forward: a copy is read with its forward, and
/// the row rule of the forward's conversation holds for it too.
pub(crate) async fn shared_copies<'e, E>(
    executor: E,
    forwards: &[Uuid],
) -> Result<std::collections::HashMap<Uuid, ForwardedView>, AppError>
where
    E: sqlx::PgExecutor<'e>,
{
    if forwards.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    Ok(sqlx::query_as::<_, CopyRow>(
        r#"
        SELECT message_id, source_message_id, author_name, author_kind, place,
               source_sent_at, text
        FROM message_forward_copies
        WHERE message_id = ANY($1)
        "#,
    )
    .bind(forwards)
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| (row.message_id, row.view()))
    .collect())
}

/// The quote a forward shows a reader who can't see its original now:
/// the shared copy if the forwarder shared one, else nothing but its ID.
pub(crate) fn fallback(source: Uuid, copy: Option<&ForwardedView>) -> ForwardedView {
    copy.cloned()
        .map(|mut copy| {
            copy.message_id = source;
            copy
        })
        .unwrap_or_else(|| ForwardedView::unread(source))
}

/// Removing `message_id` takes back every shared copy of it, and the copy
/// its own forward carried (AWD-323), in the removal's transaction. Copies
/// sit beside forwards in conversations the remover may not be in, which
/// their own scope can't reach: this one statement, keyed by the removed
/// message, runs as server-wide work.
pub(crate) async fn withdraw_copies(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    message_id: Uuid,
) -> Result<u64, AppError> {
    let own_scope =
        crate::tenancy::widen_to_system(transaction, "messages.forward_withdraw").await?;
    let withdrawn = sqlx::query(
        r#"
        UPDATE message_forward_copies
        SET text = NULL, withdrawn_at = now()
        WHERE (source_message_id = $1 OR message_id = $1) AND withdrawn_at IS NULL
        "#,
    )
    .bind(message_id)
    .execute(&mut **transaction)
    .await;
    crate::tenancy::restore(transaction, &own_scope).await?;
    Ok(withdrawn?.rows_affected())
}

#[derive(FromRow)]
struct SourceRow {
    id: Uuid,
    project_id: Uuid,
    conversation_id: Uuid,
    conversation_kind: String,
    conversation_name: String,
    parent_conversation_id: Option<Uuid>,
    direct_space: bool,
    removed: bool,
    text: String,
    author_name: Option<String>,
    author_kind: String,
    created_at: DateTime<Utc>,
}

/// Messages `$2` can see now, among `$1`. `$4` is the agent connection an
/// agent acts through (NULL for a person), which decides the projects it
/// reaches.
const SOURCE_SQL: &str = r#"
    SELECT message.id, COALESCE(message.project_id, direct_scope_id()) AS project_id,
           message.conversation_id,
           conversation.kind AS conversation_kind, conversation.name AS conversation_name,
           conversation.parent_channel_id AS parent_conversation_id,
           message.project_id IS NULL AS direct_space,
           message.removed_at IS NOT NULL AS removed,
           CASE WHEN message.removed_at IS NULL
                THEN left(message.plain_text, $3) ELSE '' END AS text,
           author.display_name AS author_name, author_actor.kind AS author_kind,
           message.created_at
    FROM messages message
    JOIN conversations conversation ON conversation.id = message.conversation_id
    JOIN actors author_actor ON author_actor.id = message.author_actor_id
    LEFT JOIN LATERAL place_profile(message.project_id, message.author_actor_id) author ON true
    WHERE message.id = ANY($1)
      AND (CASE WHEN message.project_id IS NULL
                THEN $4::uuid IS NULL OR agent_connection_can_reach_direct($4::uuid)
                ELSE actor_can_access_project($2, $4::uuid, message.project_id) END)
      AND conversation_visible_to(message.conversation_id, $2)
"#;

fn place(kind: &str, name: &str) -> String {
    match kind {
        "dm" => "a DM".to_owned(),
        "group" if !name.is_empty() => name.to_owned(),
        "group" => "a group".to_owned(),
        "channel" => format!("#{name}"),
        _ if !name.is_empty() => name.to_owned(),
        _ => "a conversation".to_owned(),
    }
}

/// A name or place as a copy keeps it: one line, at most 200 characters.
fn one_line(value: &str) -> String {
    let line = value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(200)
        .collect::<String>();
    if line.trim().is_empty() {
        "Someone".to_owned()
    } else {
        line
    }
}

fn available(row: SourceRow) -> ForwardedView {
    ForwardedView {
        message_id: row.id,
        available: true,
        removed: row.removed,
        author_name: Some(
            row.author_name
                .unwrap_or_else(|| "Former member".to_owned()),
        ),
        author_kind: Some(row.author_kind),
        place: Some(place(&row.conversation_kind, &row.conversation_name)),
        text: (!row.removed).then_some(row.text),
        created_at: Some(crate::later::timestamp(row.created_at)),
        // Where the workspace isn't at hand (`/w/-/...`): a quote's link is
        // kept in replays (a stopgap until the send pipeline builds views
        // with the server's addresses, C1).
        shared: false,
        href: Some(format!(
            "{}#message-{}",
            crate::later::message_target(
                row.project_id,
                row.direct_space,
                row.conversation_id,
                Some(&row.conversation_kind),
                row.parent_conversation_id,
            )
            .href(),
            row.id
        )),
    }
}

/// Fill in the quotes of forwarded messages, and of the messages replies
/// answer (AWD-70), among these entries, as `viewer` may see them. Both are
/// read through `conversation_visible_to` for the viewer every time, so a
/// quote never shows to someone who can't see the original now.
pub(crate) async fn attach_forwards(
    connection: &mut sqlx::PgConnection,
    entries: &mut [TimelineEntryView],
    viewer: Uuid,
) -> Result<(), AppError> {
    let sources = entries
        .iter()
        .filter_map(|entry| entry.message.as_ref())
        .filter(|message| message.removed.is_none())
        .flat_map(|message| [message.forwarded.as_ref(), message.reply_to.as_ref()])
        .flatten()
        .map(|quoted| quoted.message_id)
        .collect::<Vec<_>>();
    if sources.is_empty() {
        return Ok(());
    }
    let rows = sqlx::query_as::<_, SourceRow>(SOURCE_SQL)
        .bind(&sources)
        .bind(viewer)
        .bind(QUOTE_CHARACTERS)
        .bind(None::<Uuid>)
        .fetch_all(&mut *connection)
        .await?;
    let found = rows
        .into_iter()
        .map(|row| (row.id, available(row)))
        .collect::<std::collections::HashMap<_, _>>();
    // Shared copies: shown where the viewer can't see the original, and
    // marked on the live quote where they can.
    let forwards = entries
        .iter()
        .filter_map(|entry| entry.message.as_ref())
        .filter(|message| message.removed.is_none() && message.forwarded.is_some())
        .map(|message| message.id)
        .collect::<Vec<_>>();
    let copies = shared_copies(&mut *connection, &forwards).await?;
    for message in entries
        .iter_mut()
        .filter_map(|entry| entry.message.as_mut())
    {
        if message.removed.is_some() {
            message.forwarded = None;
            message.reply_to = None;
            continue;
        }
        if let Some(quoted) = message.forwarded.as_mut() {
            let copy = copies.get(&message.id);
            *quoted = match found.get(&quoted.message_id) {
                Some(live) => ForwardedView {
                    shared: copy.is_some(),
                    ..live.clone()
                },
                None => fallback(quoted.message_id, copy),
            };
        }
        if let Some(quoted) = message.reply_to.as_mut() {
            *quoted = found
                .get(&quoted.message_id)
                .cloned()
                .unwrap_or_else(|| ForwardedView::unread(quoted.message_id));
        }
    }
    Ok(())
}

/// A reply as a stored command response keeps it (an idempotent send or
/// edit, AWD-70): which message it replies to, never that message's text. A
/// replay reads the quote again (`refresh_reply_quote`), so it never shows a
/// message removed since, or one the caller can no longer see.
pub(crate) fn without_reply_quote_text(message: &mut MessageView) {
    if let Some(quoted) = message.reply_to.as_mut() {
        *quoted = ForwardedView::unread(quoted.message_id);
    }
}

/// A replayed command response's message and entry with the reply's quote
/// read for `viewer` now, as a timeline read shows it. Only the reply's
/// quote changes.
pub(crate) async fn refresh_reply_quote(
    connection: &mut sqlx::PgConnection,
    message: &mut MessageView,
    entry: &mut TimelineEntryView,
    viewer: Uuid,
) -> Result<(), AppError> {
    if message.reply_to.is_none() {
        return Ok(());
    }
    let mut fresh = entry.clone();
    attach_forwards(connection, std::slice::from_mut(&mut fresh), viewer).await?;
    let reply_to = fresh.message.and_then(|refreshed| refreshed.reply_to);
    if let Some(shown) = entry.message.as_mut() {
        shown.reply_to = reply_to.clone();
    }
    message.reply_to = reply_to;
    Ok(())
}

/// The messages among `ids` that `viewer` can see now, quoted. One the
/// viewer can't see is simply missing. An agent reads through
/// `connection`, the connection it acts through.
pub(crate) async fn quotes<'e, E>(
    executor: E,
    ids: &[Uuid],
    viewer: Uuid,
    connection: Option<Uuid>,
) -> Result<std::collections::HashMap<Uuid, ForwardedView>, AppError>
where
    E: sqlx::PgExecutor<'e>,
{
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    Ok(sqlx::query_as::<_, SourceRow>(SOURCE_SQL)
        .bind(ids)
        .bind(viewer)
        .bind(QUOTE_CHARACTERS)
        .bind(connection)
        .fetch_all(executor)
        .await?
        .into_iter()
        .map(|row| (row.id, available(row)))
        .collect())
}

/// The message a new reply answers, as its sender sees it (AWD-70). It must
/// be in `conversation_id`, the conversation the sender was just allowed to
/// post in, and not removed. Anything else, including a message elsewhere
/// that the sender can't see, gets the same refusal, so it says nothing
/// about what's there. An agent sends with `sender_connection`, the
/// connection it acts through.
pub(crate) async fn quote_for_reply(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    conversation_id: Uuid,
    message_id: Uuid,
    sender: Uuid,
    sender_connection: Option<Uuid>,
) -> Result<ForwardedView, AppError> {
    sqlx::query_as::<_, SourceRow>(SOURCE_SQL)
        .bind(vec![message_id])
        .bind(sender)
        .bind(QUOTE_CHARACTERS)
        .bind(sender_connection)
        .fetch_optional(&mut **transaction)
        .await?
        .filter(|row| row.conversation_id == conversation_id && !row.removed)
        .map(available)
        .ok_or(AppError::Refused {
            field: "replyToMessageId",
            message: "Reply to a message in this conversation that hasn't been removed.",
        })
}

/// Forward `message_id`, which the sender must be able to see now, into
/// `conversation_id`, where the send command checks they can post. With
/// `share_text`, the forward carries a copy of the text for everyone who
/// can read it there (AWD-323).
pub(crate) async fn forward(
    state: &AppState,
    actor: MessageCommandActor,
    message_id: Uuid,
    conversation_id: Uuid,
    text: Option<&str>,
    share_text: bool,
    idempotency_key: IdempotencyKey,
) -> Result<MessageAppendOutcome, AppError> {
    let source = sqlx::query_as::<_, SourceRow>(SOURCE_SQL)
        .bind(vec![message_id])
        .bind(actor.actor_id)
        .bind(QUOTE_CHARACTERS)
        .bind(
            actor
                .mcp_credential
                .as_ref()
                .map(|credential| credential.connection_id),
        )
        .fetch_optional(crate::db::scoped(&state.pool))
        .await?
        .filter(|row| !row.removed)
        .ok_or(AppError::NotFound("message"))?;
    if source.conversation_id == conversation_id {
        return Err(AppError::Validation("conversationId"));
    }
    let text = text.map(str::trim).filter(|text| !text.is_empty());
    if text.is_some_and(|text| text.chars().count() > COMMENT_CHARACTERS) {
        return Err(AppError::Validation("text"));
    }
    let content = MessageContent::from_plain_text(text.unwrap_or(DEFAULT_TEXT))
        .map_err(|_| AppError::Validation("text"))?;
    let (content, _, _) = content.into_parts();
    let forward_copy = share_text.then(|| ForwardCopy {
        source_message_id: source.id,
        author_name: one_line(source.author_name.as_deref().unwrap_or("Former member")),
        author_kind: source.author_kind.clone(),
        place: one_line(&place(&source.conversation_kind, &source.conversation_name)),
        sent_at: source.created_at,
        text: source.text.clone(),
    });
    let outcome = append_message_command_with(
        state,
        actor,
        conversation_id,
        None,
        idempotency_key,
        serde_json::to_value(content).map_err(|_| AppError::Internal("forward content"))?,
        &[],
        None,
        AppendExtras {
            forwarded_message_id: Some(source.id),
            forward_copy,
            ..AppendExtras::default()
        },
    )
    .await?;
    let mut outcome = outcome;
    let mut quote = available(source);
    quote.shared = share_text;
    outcome.body.message.forwarded = Some(quote.clone());
    if let Some(message) = outcome.body.entry.message.as_mut() {
        message.forwarded = Some(quote);
    }
    Ok(outcome)
}
