//! The `api` side of the contract (K5.19): tickets, resume and the public
//! key a live service checks them with.
//!
//! - `GET /api/v2/live/ticket[?after=N]`: a ticket for the caller's
//!   connection, starting after `N` (default: the log's head now).
//! - `GET /api/v2/live/resume?after=N`: what the caller missed after `N`
//!   (access checked as of now), and a ticket starting where that ends;
//!   or `resync: true` when `N` is too far back to replay.
//! - `GET /api/v2/live/key`: the public keys, for an outside live service.
//!
//! Both take `documents=page.<id>,sheet.<id>` (K5.21): the ticket names
//! the room of each the caller may see now, checked here, so the live side
//! routes a document's changes and cursors without asking.
//!
//! The live side reads no database, so what needs one comes here:
//!
//! - Presence: a connection counts as online while it holds a ticket that
//!   works. Both calls take `connection=<id>` (an id the client chose,
//!   or the one the first answer gave) and answer with who is online in
//!   the caller's workspaces.
//!   `POST /api/v2/live/leave` says the page closed.
//! - `POST /api/v2/live/typing`: the caller is typing in a conversation
//!   they can see.
//!
//! The two posts are a session's writes like any other: they need its
//! request token and spend its write allowance.

use std::collections::BTreeSet;

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::ticket::{
    Audience, ConnectionKind, MAX_TICKET_BYTES, Signer, TICKET_LIFETIME_SECONDS, Ticket, VERSION,
    document_name, parse_document,
};
use crate::{
    AppState,
    auth::AuthenticatedActor,
    error::AppError,
    realtime::{
        documents::{DocumentRef, can_view},
        ephemeral::{self, EphemeralFrame},
        hub::{Replay, replay, subscription_for},
        presence,
        subscriptions::SubscriptionSet,
        wire::{MAX_WATCHED, TYPING_SHOWS_FOR},
    },
};

/// The most events one resume answers with; `more` says to ask again.
const RESUME_EVENTS: usize = 2_000;

#[derive(Debug, Deserialize)]
pub struct AfterQuery {
    /// A log position, as a string or a number.
    after: Option<String>,
    /// Documents to watch, comma separated, each `<kind>.<id>` (K5.21).
    documents: Option<String>,
    /// The connection this ticket is for: an id the client chose, or the
    /// one an earlier answer gave. Without it the answer names one.
    connection: Option<Uuid>,
}

impl AfterQuery {
    /// The documents asked for, at most as many as a connection watches.
    fn documents(&self) -> Result<Vec<DocumentRef>, AppError> {
        let Some(list) = self.documents.as_deref().filter(|list| !list.is_empty()) else {
            return Ok(Vec::new());
        };
        let documents = list
            .split(',')
            .map(|name| parse_document(name.trim()).ok_or(AppError::Validation("documents")))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if documents.len() > MAX_WATCHED {
            return Err(AppError::Validation("documents"));
        }
        Ok(documents.into_iter().collect())
    }

    fn position(&self) -> Result<Option<i64>, AppError> {
        self.after
            .as_deref()
            .map(|text| {
                text.parse::<i64>()
                    .ok()
                    .filter(|position| *position >= 0)
                    .ok_or(AppError::Validation("after"))
            })
            .transpose()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketResponse {
    pub ticket: String,
    /// Where to open the connection.
    pub url: String,
    /// Durable events after this position come over it.
    pub position: String,
    /// Unix seconds; fetch a new ticket before then.
    pub expires_at: i64,
    /// How long the ticket works for, in seconds: the same deadline for a
    /// client whose clock may be off.
    pub expires_in: i64,
    /// The asked-for documents whose rooms the ticket names: those the
    /// caller may see now.
    pub documents: Vec<String>,
    /// What to call this connection when asking for its next ticket.
    pub connection: Uuid,
    /// The accounts online now in the caller's workspaces.
    pub online: Vec<Uuid>,
    /// What the ticket lets the connection hear. A client keeps the last
    /// one and compares: what is gone from it, it may no longer see.
    pub hears: Hears,
}

/// The workspaces, spaces and private conversations a ticket names, each
/// in order.
#[derive(Debug, Serialize)]
pub struct Hears {
    pub workspaces: Vec<Uuid>,
    pub spaces: Vec<Uuid>,
    pub conversations: Vec<Uuid>,
}

impl Hears {
    fn of(set: &SubscriptionSet) -> Self {
        let sorted = |ids: &std::collections::HashSet<Uuid>| {
            ids.iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        Self {
            workspaces: sorted(&set.workspaces),
            spaces: sorted(&set.spaces),
            conversations: sorted(&set.restricted),
        }
    }
}

/// Counts the connection as online for this ticket's life, tells the
/// account's workspaces when it has just come online, and answers who is
/// online there now. Presence is a courtesy: a failure is logged and the
/// ticket still goes out.
async fn present(
    state: &AppState,
    account: Uuid,
    connection: Option<Uuid>,
    set: &SubscriptionSet,
) -> (Uuid, Vec<Uuid>) {
    let connection = connection.unwrap_or_else(Uuid::now_v7);
    let workspaces = set.workspaces.iter().copied().collect::<Vec<_>>();
    match presence::seen(&state.pool, connection, account, state.realtime.origin()).await {
        Ok(true) => presence::announce(state, account, workspaces.clone(), true).await,
        Ok(false) => {}
        Err(error) => tracing::warn!(
            error_category = error.log_category(),
            "live presence not recorded"
        ),
    }
    let mut online = BTreeSet::new();
    for workspace in workspaces {
        match presence::online_in(&state.pool, workspace).await {
            Ok(accounts) => online.extend(accounts),
            Err(_) => break,
        }
    }
    (connection, online.into_iter().collect())
}

/// The documents the account may see now, of those asked for.
async fn viewable(
    state: &AppState,
    account: uuid::Uuid,
    asked: Vec<DocumentRef>,
) -> Result<Vec<DocumentRef>, AppError> {
    let mut granted = Vec::with_capacity(asked.len());
    for document in asked {
        if can_view(&state.pool, account, document).await? {
            granted.push(document);
        }
    }
    Ok(granted)
}

/// The audiences a set names: every workspace, space and restricted
/// conversation it hears, and the account itself.
pub(crate) fn audiences(set: &SubscriptionSet) -> BTreeSet<Audience> {
    set.workspaces
        .iter()
        .map(|id| Audience::Workspace(*id))
        .chain(set.spaces.iter().map(|id| Audience::Space(*id)))
        .chain(set.restricted.iter().map(|id| Audience::Conversation(*id)))
        .chain([Audience::Account(set.account)])
        .collect()
}

/// Where connections open: the live origin when one is set, else the
/// public origin, as a WebSocket address.
fn socket_url(state: &AppState) -> String {
    let origin = state
        .config
        .live_origin
        .clone()
        .unwrap_or_else(|| crate::events::public_origin(state));
    let origin = origin
        .strip_prefix("https://")
        .map(|rest| format!("wss://{rest}"))
        .or_else(|| {
            origin
                .strip_prefix("http://")
                .map(|rest| format!("ws://{rest}"))
        })
        .unwrap_or(origin);
    format!("{}/live/v1/socket", origin.trim_end_matches('/'))
}

async fn issue(
    state: &AppState,
    principal: &AuthenticatedActor,
    set: &SubscriptionSet,
    documents: &[DocumentRef],
    connection: Option<Uuid>,
    from: i64,
    head: i64,
) -> Result<TicketResponse, AppError> {
    let mut named = audiences(set);
    named.extend(
        documents
            .iter()
            .map(|document| Audience::Document(*document)),
    );
    let signer = Signer::from_config(&state.config)?;
    let expires = chrono::Utc::now().timestamp() + TICKET_LIFETIME_SECONDS;
    let ticket = signer.sign(&Ticket {
        v: VERSION,
        kid: String::new(),
        account: principal.actor_id,
        session: principal.session_id,
        kind: ConnectionKind::Web,
        audiences: named,
        from,
        expires,
        head,
    });
    if ticket.len() > MAX_TICKET_BYTES {
        // The live side would refuse it, and the client would ask for
        // another just like it for ever.
        tracing::error!(
            bytes = ticket.len(),
            "a live ticket came out larger than a live service accepts"
        );
        return Err(AppError::Internal("live ticket too large"));
    }
    let (connection, online) = present(state, principal.actor_id, connection, set).await;
    Ok(TicketResponse {
        connection,
        online,
        hears: Hears::of(set),
        ticket,
        url: socket_url(state),
        position: from.to_string(),
        expires_at: expires,
        expires_in: TICKET_LIFETIME_SECONDS,
        documents: documents
            .iter()
            .map(|document| document_name(*document))
            .collect(),
    })
}

async fn head(state: &AppState) -> Result<i64, AppError> {
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    crate::events::head(&mut connection).await
}

pub async fn ticket(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    Query(query): Query<AfterQuery>,
) -> Result<Json<TicketResponse>, AppError> {
    // The head first: what the ticket names is read after it, so a change
    // to the account's access past it is newer than the ticket.
    let head = head(&state).await?;
    let from = query.position()?.map_or(head, |after| after.min(head));
    let set = subscription_for(&state, principal.actor_id).await?;
    let documents = viewable(&state, principal.actor_id, query.documents()?).await?;
    Ok(Json(
        issue(
            &state,
            &principal,
            &set,
            &documents,
            query.connection,
            from,
            head,
        )
        .await?,
    ))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeResponse {
    /// Protocol 2 `event` frames, in order.
    pub events: Vec<serde_json::Value>,
    /// What it read through; ask again from here when `more`.
    pub position: String,
    pub more: bool,
    /// Too far back to replay: refetch, then follow from `position`.
    pub resync: bool,
    #[serde(flatten)]
    pub ticket: TicketResponse,
}

pub async fn resume(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    Query(query): Query<AfterQuery>,
) -> Result<Json<ResumeResponse>, AppError> {
    let after = query.position()?.ok_or(AppError::Validation("after"))?;
    let asked = query.documents()?;
    let cut = head(&state).await?;
    let mut set = subscription_for(&state, principal.actor_id).await?;
    let mut events = Vec::new();
    let mut position = after;
    let (resync, more) = loop {
        match replay(&state, &principal, &mut set, Some(after), position).await? {
            Replay::Batch { frames, through } => {
                events.extend(
                    frames
                        .iter()
                        .filter_map(|frame| serde_json::from_str::<serde_json::Value>(frame).ok()),
                );
                position = through;
                if events.len() >= RESUME_EVENTS {
                    break (false, true);
                }
            }
            Replay::Done { head, resumed } => {
                // Read through to the head either way. What lies between
                // the last event this account may hear and the head is
                // other audiences': left behind it, a quiet workspace's
                // position would fall out of the live side's window while
                // others are busy, and every reconnect would be sent back
                // here to be given the same position again.
                position = if resumed { position.max(head) } else { head };
                break (!resumed, false);
            }
        }
    };
    let documents = viewable(&state, principal.actor_id, asked).await?;
    let ticket = issue(
        &state,
        &principal,
        &set,
        &documents,
        query.connection,
        position,
        cut,
    )
    .await?;
    Ok(Json(ResumeResponse {
        events,
        position: position.to_string(),
        more,
        resync,
        ticket,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaveBody {
    connection: Uuid,
}

/// `POST /api/v2/live/leave`: the caller's page closed, so its connection
/// stops counting now and not when its ticket runs out.
pub async fn leave(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    headers: HeaderMap,
    Json(body): Json<LeaveBody>,
) -> Result<StatusCode, AppError> {
    crate::auth::require_authenticated_write(&state, &headers, &principal).await?;
    let account = principal.actor_id;
    if presence::leave(&state.pool, body.connection, account).await? {
        let set = subscription_for(&state, account).await?;
        presence::announce(
            &state,
            account,
            set.workspaces.iter().copied().collect(),
            false,
        )
        .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypingBody {
    conversation_id: Uuid,
}

/// `POST /api/v2/live/typing`: the caller is typing in a conversation.
/// Everyone else who may see it is shown so for a few seconds; one the
/// caller can't see is answered the same and told nobody.
pub async fn typing(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    headers: HeaderMap,
    Json(body): Json<TypingBody>,
) -> Result<StatusCode, AppError> {
    crate::auth::require_authenticated_write(&state, &headers, &principal).await?;
    let account = principal.actor_id;
    let conversation = body.conversation_id;
    let Some((space, root, restricted)) = sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        r#"
        SELECT COALESCE(conversation.project_id, direct_scope_id()),
               COALESCE(conversation.parent_channel_id, conversation.id),
               COALESCE(parent.visibility, conversation.visibility) <> 'project'
        FROM conversations conversation
        LEFT JOIN conversations parent ON parent.id = conversation.parent_channel_id
        WHERE conversation.id = $1 AND conversation.archived_at IS NULL
          AND conversation_visible_to(conversation.id, $2)
        "#,
    )
    .bind(conversation)
    .bind(account)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?
    else {
        return Err(AppError::NotFound("conversation"));
    };
    let until = (chrono::Utc::now() + TYPING_SHOWS_FOR)
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    ephemeral::publish(
        &state,
        EphemeralFrame::Typing {
            space,
            root,
            restricted,
            conversation,
            account,
            until,
        },
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyResponse {
    pub keys: Vec<PublicKey>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicKey {
    pub kid: String,
    /// `Ed25519+ML-DSA-87`: a signature holds only when both halves do.
    pub alg: &'static str,
    /// `<ed25519>.<ml-dsa-87>`: the raw 32-byte Ed25519 key and the raw
    /// 2,592-byte ML-DSA-87 key, each base64url.
    pub key: String,
}

/// The public key tickets and publishes are signed with now. Public: it
/// only lets someone check a signature.
pub async fn key(State(state): State<AppState>) -> Result<Json<KeyResponse>, AppError> {
    let signer = Signer::from_config(&state.config)?;
    Ok(Json(KeyResponse {
        keys: vec![PublicKey {
            kid: signer.key_id().to_owned(),
            alg: crate::signing::ALGORITHM,
            key: signer.public_key().encode(),
        }],
    }))
}
