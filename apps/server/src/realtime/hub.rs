use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket, close_code},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::FromRow;
use tokio::{
    sync::broadcast,
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;

use super::{
    frame::EventFrame,
    subscriptions::{self, Hearing, Route, RouteAudience, SubscriptionSet},
    wire::{self, WireQuery},
};
use crate::{
    AppState,
    auth::{AuthenticatedActor, load_authenticated_actor, origin_is_allowed},
    error::AppError,
    policy::{Action, MembershipRole, RoleGrant},
};

const SESSION_REVALIDATION_INTERVAL: Duration = Duration::from_secs(15);
const REALTIME_RESYNC_CLOSE_REASON: &str = "realtime lag; reconnect and refetch";
/// Why a draining instance closes its sockets: reconnect (to another
/// instance) and refetch.
pub const SERVER_DRAINING_CLOSE_REASON: &str = "server_draining";
const MAX_REALTIME_FRAME_BYTES: usize = 70_000;
const MAX_REALTIME_CLIENT_FRAME_BYTES: usize = 4_096;
const MAX_EPHEMERAL_PAYLOAD_BYTES: usize = 65_536;

/// A run's streamed words. Durable changes are logged events, framed by
/// [`EventFrame`]; only bounded `message.delta` events come this way.

#[derive(Clone, Debug, Serialize)]
pub struct RealtimeEvent {
    pub event_id: Uuid,
    pub kind: &'static str,
    pub project_id: Uuid,
    pub conversation_id: Option<Uuid>,
    pub payload: serde_json::Value,
}

#[derive(Clone, Debug)]
pub(super) enum RealtimeDelivery {
    Durable {
        frame: EventFrame,
        /// Who hears it, from the log's audience (K5.8).
        route: Route,
    },
    Ephemeral(RealtimeEvent),
    /// What this account may hear changed (K5.8): its connections work
    /// out their sets again before routing anything after it.
    AccessChanged(Uuid),
    /// Presence, typing, awareness and live document changes (K5.10),
    /// for protocol 2 connections only.
    Live(Box<super::ephemeral::EphemeralFrame>),
    /// Every socket closes with 1012 and this reason, to reconnect and
    /// refetch: the tail skipped ahead (K5.5), or this instance is
    /// draining (K5.7).
    Restart(&'static str),
}

impl RealtimeDelivery {
    fn event_id(&self) -> Uuid {
        match self {
            Self::Durable { frame, .. } => frame.event_id,
            Self::Ephemeral(event) => event.event_id,
            Self::Restart(_) | Self::AccessChanged(_) | Self::Live(_) => Uuid::nil(),
        }
    }

    fn project_id(&self) -> Uuid {
        match self {
            Self::Durable { frame, .. } => frame.project_id,
            Self::Ephemeral(event) => event.project_id,
            Self::Restart(_) | Self::AccessChanged(_) | Self::Live(_) => Uuid::nil(),
        }
    }

    #[cfg(test)]
    fn conversation_id(&self) -> Option<Uuid> {
        match self {
            Self::Durable { frame, .. } => frame.conversation_id,
            Self::Ephemeral(event) => event.conversation_id,
            Self::Restart(_) | Self::AccessChanged(_) | Self::Live(_) => None,
        }
    }

    fn recipient_actor_id(&self) -> Option<Uuid> {
        match self {
            Self::Durable { frame, .. } => frame.recipient,
            Self::Ephemeral(_) | Self::Restart(_) | Self::AccessChanged(_) | Self::Live(_) => None,
        }
    }

    fn is_visible_to_actor(&self, actor_id: Uuid) -> bool {
        self.recipient_actor_id()
            .is_none_or(|recipient_actor_id| recipient_actor_id == actor_id)
    }

    fn to_wire_json(&self) -> Result<String, RealtimePublishError> {
        let json = match self {
            Self::Durable { frame, .. } => serde_json::to_string(frame),
            Self::Ephemeral(event) => serde_json::to_string(event),
            Self::Restart(_) | Self::AccessChanged(_) | Self::Live(_) => {
                return Err(RealtimePublishError::Serialization);
            }
        }
        .map_err(|_| RealtimePublishError::Serialization)?;
        if json.len() > MAX_REALTIME_FRAME_BYTES {
            return Err(RealtimePublishError::FrameTooLarge);
        }
        Ok(json)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RealtimePublishError {
    #[error("realtime event payload exceeds its bound")]
    FrameTooLarge,
    #[error("realtime event serialization failed")]
    Serialization,
}

/// This instance's sockets. Durable events reach it from the instance's
/// tail (`deliver_logged`, K5.5), ephemeral ones from this instance or, over
/// the bus, from the others (`realtime::ephemeral`).
#[derive(Clone)]
pub struct RealtimeHub {
    sender: broadcast::Sender<RealtimeDelivery>,
    session_revocations: broadcast::Sender<Uuid>,
    /// Who this hub is on the ephemeral bus, so it skips its own frames.
    origin: Uuid,
    /// Set when this instance drains: no new sockets.
    draining: Arc<AtomicBool>,
    /// The live contract's connections here (K5.19).
    contract: super::contract::LiveRouter,
    /// Wakes this instance's waiting reads when the log moves.
    log_moved: super::log_moved::LogMoved,
}

impl RealtimeHub {
    pub fn new(capacity: usize) -> Self {
        Self::with_contract(capacity, false)
    }

    /// A hub whose contract connections hear an outside publisher
    /// (`AGENT_WORKSPACE_LIVE_URL`) rather than this instance's own feeds.
    pub fn with_contract(capacity: usize, external: bool) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        let (session_revocations, _) = broadcast::channel(capacity);
        Self {
            sender,
            session_revocations,
            origin: Uuid::now_v7(),
            draining: Arc::new(AtomicBool::new(false)),
            contract: super::contract::LiveRouter::new(capacity.max(1_024), external),
            log_moved: super::log_moved::LogMoved::default(),
        }
    }

    /// What tells this instance's waiting reads that the log moved.
    pub fn log_moved(&self) -> &super::log_moved::LogMoved {
        &self.log_moved
    }

    /// The live contract's connections on this instance.
    pub fn contract(&self) -> &super::contract::LiveRouter {
        &self.contract
    }

    pub fn origin(&self) -> Uuid {
        self.origin
    }

    /// A logged event, from this instance's tail, to its sockets. An event
    /// that is no notice has no frame for a browser.
    pub fn deliver_logged(&self, event: &crate::events::LoggedEvent) {
        self.contract
            .publish_local(super::contract::publish::of_logged(event));
        if let Some(account) = access_changed(event) {
            let _ = self.sender.send(RealtimeDelivery::AccessChanged(account));
            return;
        }
        let Some(delivery) = durable(event) else {
            return;
        };
        // Bound the exact frame before making it observable.
        if let Err(error) = delivery.to_wire_json() {
            tracing::warn!(
                event_id = %event.id,
                event_position = event.position,
                error_category = %error,
                "logged event has no valid realtime frame"
            );
            return;
        }
        // No connected browser is still a successful broadcast: reconnect
        // correctness comes from the log's replay and HTTP refetch.
        let _ = self.sender.send(delivery);
    }

    /// The tail skipped ahead: every socket here closes to refetch.
    pub fn resync(&self) {
        let _ = self
            .sender
            .send(RealtimeDelivery::Restart(REALTIME_RESYNC_CLOSE_REASON));
    }

    /// This instance is stopping (K5.7): every socket here closes with 1012
    /// so its browser reconnects to another instance, and no new one opens.
    pub fn drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
        self.contract.drain();
        let _ = self
            .sender
            .send(RealtimeDelivery::Restart(SERVER_DRAINING_CLOSE_REASON));
    }

    /// A `message.delta` to this instance's sockets only; use
    /// `realtime::ephemeral::publish` to reach every instance's.
    pub fn publish(&self, event: RealtimeEvent) {
        if !ephemeral_event_is_valid(&event) {
            tracing::warn!(
                event_id = %event.event_id,
                event_kind = event.kind,
                "dropped invalid ephemeral realtime event"
            );
            return;
        }
        let _ = self.sender.send(RealtimeDelivery::Ephemeral(event));
    }

    /// Presence, typing, awareness or a document change to this instance's
    /// protocol 2 sockets; use `realtime::ephemeral::publish` to reach
    /// every instance's.
    pub(crate) fn live(&self, frame: super::ephemeral::EphemeralFrame) {
        let _ = self.sender.send(RealtimeDelivery::Live(Box::new(frame)));
    }

    /// Closes this instance's sockets for the session; use
    /// `realtime::ephemeral::revoke_session` to close every instance's.
    pub fn revoke_session(&self, session_id: Uuid) {
        let _ = self.session_revocations.send(session_id);
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<RealtimeDelivery> {
        self.sender.subscribe()
    }

    pub(crate) fn subscribe_session_revocations(&self) -> broadcast::Receiver<Uuid> {
        self.session_revocations.subscribe()
    }
}

/// A logged event as a delivery to this instance's sockets: its frame, and
/// its route from the log's audience (K5.8). None for an event with no
/// frame or an incomplete audience, which no connection hears.
pub(super) fn durable(event: &crate::events::LoggedEvent) -> Option<RealtimeDelivery> {
    Some(RealtimeDelivery::Durable {
        frame: EventFrame::of(event)?,
        route: Route::of_logged(event)?,
    })
}

fn ephemeral_event_is_valid(event: &RealtimeEvent) -> bool {
    if event.event_id.is_nil()
        || event.project_id.is_nil()
        || event.conversation_id.is_some_and(|id| id.is_nil())
        || event.kind != "message.delta"
    {
        return false;
    }
    let payload_is_bounded = serde_json::to_vec(&event.payload)
        .map(|payload| payload.len() <= MAX_EPHEMERAL_PAYLOAD_BYTES)
        .unwrap_or(false);
    payload_is_bounded
        && serde_json::to_vec(event)
            .map(|frame| frame.len() <= MAX_REALTIME_FRAME_BYTES)
            .unwrap_or(false)
}

pub async fn websocket(
    State(state): State<AppState>,
    Query(wire_query): Query<WireQuery>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !origin_is_allowed(&state.config, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Protocol 2 only (K5.15): a client that doesn't ask for it is told to
    // upgrade before anything is opened.
    if !wire_query.is_current() {
        return (
            StatusCode::UPGRADE_REQUIRED,
            "realtime protocol 2 (?v=2) is required",
        )
            .into_response();
    }
    let principal = match load_authenticated_actor(&state, &headers).await {
        Ok(Some(principal)) => principal,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => return error.into_response(),
    };
    let receiver = state.realtime.subscribe();
    let session_revocations = state.realtime.subscribe_session_revocations();
    // Checked after subscribing: a drain that starts from here on reaches
    // this socket's receiver, so no socket opens past it (K5.7).
    if state.realtime.draining.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    upgrade
        .max_frame_size(MAX_REALTIME_CLIENT_FRAME_BYTES)
        .max_message_size(MAX_REALTIME_CLIENT_FRAME_BYTES)
        .on_upgrade(move |socket| {
            crate::tenancy::system(
                "realtime.connections",
                serve_socket(
                    socket,
                    state,
                    headers,
                    principal,
                    receiver,
                    session_revocations,
                ),
            )
        })
        .into_response()
}

async fn serve_socket(
    mut socket: WebSocket,
    state: AppState,
    headers: HeaderMap,
    original_principal: AuthenticatedActor,
    mut receiver: broadcast::Receiver<RealtimeDelivery>,
    mut session_revocations: broadcast::Receiver<Uuid>,
) {
    let mut revalidation = interval(SESSION_REVALIDATION_INTERVAL);
    revalidation.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Authentication was checked immediately before the upgrade. Consuming
    // the eager first tick prevents a redundant query on socket startup.
    revalidation.tick().await;
    // What it may hear, worked out once now and again when access changes
    // (K5.8), with a backstop every few minutes.
    let mut subscription = match subscribe(&state, &original_principal).await {
        Ok(subscription) => subscription,
        Err(error) => {
            tracing::error!(
                error_category = error.log_category(),
                "realtime subscription failed"
            );
            close_socket(&mut socket).await;
            return;
        }
    };
    let mut backstop = interval(SUBSCRIPTION_BACKSTOP_INTERVAL);
    backstop.set_missed_tick_behavior(MissedTickBehavior::Delay);
    backstop.tick().await;
    // What it missed since `hello`'s position, then `ready`. Live events
    // were already arriving in `receiver`; those the replay covered are
    // dropped by position (catch up, then live).
    let mut last_position;
    {
        let resume_from = wait_for_hello(&mut socket).await;
        let mut sent = 0_usize;
        let mut position = resume_from.unwrap_or(0);
        let resumed = loop {
            match replay(
                &state,
                &original_principal,
                &mut subscription,
                resume_from,
                position,
            )
            .await
            {
                Ok(Replay::Batch {
                    frames,
                    events,
                    through,
                }) => {
                    for frame in frames {
                        if socket.send(Message::Text(frame.into())).await.is_err() {
                            return;
                        }
                    }
                    sent += events;
                    position = through;
                }
                Ok(Replay::Done { head, resumed }) => {
                    position = head;
                    break resumed;
                }
                Err(error) => {
                    tracing::error!(
                        error_category = error.log_category(),
                        "realtime resume failed"
                    );
                    close_socket(&mut socket).await;
                    return;
                }
            }
        };
        last_position = position;
        let ready = wire::ready(position, resumed, sent);
        if socket.send(Message::Text(ready.into())).await.is_err() {
            return;
        }
    }
    // Presence (K5.10): the connection is a row any instance can count.
    let connection_id = Uuid::now_v7();
    let account = original_principal.actor_id;
    match super::presence::open(&state.pool, connection_id, account, state.realtime.origin()).await
    {
        Ok(true) => announce(&state, account, &subscription, true).await,
        Ok(false) => {}
        Err(error) => tracing::warn!(
            error_category = error.log_category(),
            "realtime presence not recorded"
        ),
    }
    // C2.16: who is online already, so a page shows it before anyone moves.
    let mut workspaces = subscription.workspaces.iter().copied().collect::<Vec<_>>();
    workspaces.sort();
    for workspace in workspaces {
        let Ok(online) = super::presence::online_in(&state.pool, workspace).await else {
            break;
        };
        for who in online {
            let frame = wire::presence(workspace, who, true);
            if socket.send(Message::Text(frame.into())).await.is_err() {
                return;
            }
        }
    }
    let mut live = LiveState::default();

    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Some(frame) = wire::ClientFrame::parse(&text)
                            && let Err(error) = client_frame(
                                &state,
                                &original_principal,
                                connection_id,
                                &mut live,
                                frame,
                            )
                            .await
                        {
                            tracing::warn!(
                                error_category = error.log_category(),
                                "realtime client frame failed"
                            );
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
            received = receiver.recv() => {
                let event = match received {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(
                            skipped_events = skipped,
                            "realtime client lagged; forcing durable-state resynchronization"
                        );
                        let frame = wire::resync("too_far_behind", last_position);
                        let _ = socket.send(Message::Text(frame.into())).await;
                        close_socket_to_restart(&mut socket, REALTIME_RESYNC_CLOSE_REASON).await;
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if let RealtimeDelivery::Restart(reason) = event {
                    let frame = if reason == SERVER_DRAINING_CLOSE_REASON {
                        wire::reconnect(RECONNECT_AFTER_MS, reason)
                    } else {
                        wire::resync("too_far_behind", last_position)
                    };
                    let _ = socket.send(Message::Text(frame.into())).await;
                    close_socket_to_restart(&mut socket, reason).await;
                    break;
                }
                if let RealtimeDelivery::Live(frame) = &event {
                    let mut closed = false;
                    for text in live_frames(frame, &subscription, &live, connection_id, account) {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            closed = true;
                            break;
                        }
                    }
                    if closed {
                        break;
                    }
                    continue;
                }
                if let RealtimeDelivery::Durable { frame, .. } = &event
                    && frame.event_cursor <= last_position
                {
                    // The replay sent it already.
                    continue;
                }
                let access_may_change = refreshes(&subscription, &event);
                match refresh_if_changed(&state, &original_principal, &mut subscription, &event).await {
                    Ok(Some(access)) => {
                        if socket.send(Message::Text(access.into())).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::error!(
                            error_category = error.log_category(),
                            "realtime subscription failed"
                        );
                        close_socket(&mut socket).await;
                        break;
                    }
                }
                // The documents it watches are checked again too: a
                // document's updates are routed by the watch alone.
                if access_may_change && live.recheck(&state, account).await.is_err() {
                    close_socket(&mut socket).await;
                    break;
                }
                let heard = match hears(&state, &original_principal, &subscription, &event)
                    .await
                {
                    Ok(heard) => heard,
                    Err(error) => {
                        // Fail closed: it reconnects and works out its set afresh.
                        tracing::error!(
                            error_category = error.log_category(),
                            event_id = %event.event_id(),
                            project_id = %event.project_id(),
                            "realtime subscription failed"
                        );
                        close_socket(&mut socket).await;
                        break;
                    }
                };
                if !heard {
                    continue;
                }
                let json = match frame(&event) {
                    Ok(json) => json,
                    Err(error) => {
                        tracing::error!(
                            event_id = %event.event_id(),
                            project_id = %event.project_id(),
                            error_category = %error,
                            "realtime event failed bounded serialization"
                        );
                        continue;
                    }
                };
                if socket.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
                if let RealtimeDelivery::Durable { frame, .. } = &event {
                    last_position = last_position.max(frame.event_cursor);
                }
            }
            revoked = session_revocations.recv() => {
                match revoked {
                    Ok(session_id) if session_id == original_principal.session_id => {
                        close_socket(&mut socket).await;
                        break;
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        match current_principal(&state, &headers, &original_principal).await {
                            Ok(Some(_)) => {}
                            Ok(None) | Err(_) => {
                                close_socket(&mut socket).await;
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {}
                }
            }
            _ = backstop.tick() => {
                if live.recheck(&state, account).await.is_err() {
                    close_socket(&mut socket).await;
                    break;
                }
                match subscribe(&state, &original_principal).await {
                    Ok(fresh) => {
                        let access = wire::access(&subscription, &fresh);
                        subscription = fresh;
                        if let Some(access) = access
                            && socket.send(Message::Text(access.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => {
                        close_socket(&mut socket).await;
                        break;
                    }
                }
            }
            _ = revalidation.tick() => {
                let _ = super::presence::renew(&state.pool, connection_id).await;
                match current_principal(&state, &headers, &original_principal).await {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        close_socket(&mut socket).await;
                        break;
                    }
                    Err(error) => {
                        tracing::error!(
                            error_category = error.log_category(),
                            "realtime session revalidation failed"
                        );
                        close_socket(&mut socket).await;
                        break;
                    }
                }
            }
        }
    }
    if let Ok(true) = super::presence::close(&state.pool, connection_id, account).await {
        announce(&state, account, &subscription, false).await;
    }
}

/// What a protocol 2 connection keeps for presence, typing and watching.
#[derive(Default)]
pub(super) struct LiveState {
    watched: std::collections::BTreeSet<super::documents::DocumentRef>,
    last_typing: Option<tokio::time::Instant>,
}

impl LiveState {
    /// Drops the documents `account` can no longer open, so their updates
    /// stop reaching it.
    async fn recheck(&mut self, state: &AppState, account: Uuid) -> Result<(), AppError> {
        let mut kept = std::collections::BTreeSet::new();
        for document in std::mem::take(&mut self.watched) {
            if super::documents::can_view(&state.pool, account, document).await? {
                kept.insert(document);
            }
        }
        self.watched = kept;
        Ok(())
    }
}

/// Tells the account's workspaces it came online or went offline.
async fn announce(state: &AppState, account: Uuid, subscription: &SubscriptionSet, online: bool) {
    let mut workspaces = subscription.workspaces.iter().copied().collect::<Vec<_>>();
    workspaces.sort();
    super::ephemeral::publish(
        state,
        super::ephemeral::EphemeralFrame::Presence {
            account,
            workspaces,
            online,
        },
    )
    .await;
}

/// A protocol 2 client's own frame: typing, watching a document, or its
/// cursor in one it watches. Each is checked as it comes; one that isn't
/// allowed is dropped.
async fn client_frame(
    state: &AppState,
    principal: &AuthenticatedActor,
    connection: Uuid,
    live: &mut LiveState,
    frame: wire::ClientFrame,
) -> Result<(), AppError> {
    use super::ephemeral::{EphemeralFrame, publish};
    let account = principal.actor_id;
    match frame {
        wire::ClientFrame::Typing { conversation } => {
            let now = tokio::time::Instant::now();
            if live
                .last_typing
                .is_some_and(|last| now.duration_since(last) < wire::TYPING_EVERY)
            {
                return Ok(());
            }
            live.last_typing = Some(now);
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
                return Ok(());
            };
            let until = (chrono::Utc::now() + wire::TYPING_SHOWS_FOR)
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string();
            publish(
                state,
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
        }
        wire::ClientFrame::Watch { document } => {
            if live.watched.len() < wire::MAX_WATCHED
                && super::documents::can_view(&state.pool, account, document).await?
            {
                live.watched.insert(document);
            }
        }
        wire::ClientFrame::Unwatch { document } => {
            live.watched.remove(&document);
        }
        wire::ClientFrame::Awareness {
            document,
            state: cursor,
        } => {
            if live.watched.contains(&document)
                && cursor.to_string().len() <= wire::MAX_AWARENESS_BYTES
            {
                publish(
                    state,
                    EphemeralFrame::Awareness {
                        document,
                        connection,
                        account,
                        state: cursor,
                    },
                )
                .await;
            }
        }
        wire::ClientFrame::Hello { .. } | wire::ClientFrame::Other => {}
    }
    Ok(())
}

/// The protocol 2 frames a live signal becomes for this connection, routed
/// by its set and the documents it watches, with no query.
pub(super) fn live_frames(
    frame: &super::ephemeral::EphemeralFrame,
    subscription: &SubscriptionSet,
    live: &LiveState,
    connection: Uuid,
    account: Uuid,
) -> Vec<String> {
    use super::ephemeral::EphemeralFrame;
    match frame {
        EphemeralFrame::Presence {
            account: who,
            workspaces,
            online,
        } => {
            if *who == account {
                return Vec::new();
            }
            workspaces
                .iter()
                .filter(|workspace| subscription.workspaces.contains(workspace))
                .map(|workspace| wire::presence(*workspace, *who, *online))
                .collect()
        }
        EphemeralFrame::Typing {
            space,
            root,
            restricted,
            conversation,
            account: who,
            until,
        } => {
            let route = Route {
                workspace: Uuid::nil(),
                space: Some(*space),
                audience: RouteAudience::Conversation {
                    root: *root,
                    restricted: *restricted,
                },
                event_type: String::new(),
                about_account: None,
            };
            if *who == account || subscription.hears(&route) != Hearing::Yes {
                return Vec::new();
            }
            vec![wire::typing(*conversation, *who, until)]
        }
        EphemeralFrame::Awareness {
            document,
            connection: from,
            account: who,
            state,
        } => {
            if *from == connection || !live.watched.contains(document) {
                return Vec::new();
            }
            vec![wire::awareness(*document, *from, *who, state)]
        }
        EphemeralFrame::DocumentUpdate {
            document,
            generation,
            version,
            update,
        } => {
            if !live.watched.contains(document) {
                return Vec::new();
            }
            vec![wire::document_update(
                *document,
                *generation,
                *version,
                update,
            )]
        }
        _ => Vec::new(),
    }
}

async fn current_principal(
    state: &AppState,
    headers: &HeaderMap,
    original: &AuthenticatedActor,
) -> Result<Option<AuthenticatedActor>, AppError> {
    let Some(current) = load_authenticated_actor(state, headers).await? else {
        return Ok(None);
    };
    if current.session_id != original.session_id
        || current.user_id != original.user_id
        || current.actor_id != original.actor_id
    {
        return Ok(None);
    }
    Ok(Some(current))
}

/// How long a connection's set may go without being worked out again,
/// whatever the log says (K5.8's backstop).
const SUBSCRIPTION_BACKSTOP_INTERVAL: Duration = Duration::from_secs(300);

/// The connection's set, by the realtime policy for each space it holds.
async fn subscribe(
    state: &AppState,
    principal: &AuthenticatedActor,
) -> Result<SubscriptionSet, AppError> {
    subscription_for(state, principal.actor_id).await
}

/// What `account` may hear now, by the realtime policy.
pub(super) async fn subscription_for(
    state: &AppState,
    account: Uuid,
) -> Result<SubscriptionSet, AppError> {
    subscriptions::compute(&state.pool, account, |role, space| {
        realtime_policy_allows(account, role, true, space).unwrap_or(false)
    })
    .await
}

/// How long a protocol 2 client waits before reconnecting to another
/// instance when this one drains (it adds its own jitter).
const RECONNECT_AFTER_MS: u64 = 1_000;
/// Events one resume batch reads.
const REPLAY_BATCH: i64 = 500;

/// The account an `account.access_changed` signal is about.
pub(super) fn access_changed(event: &crate::events::LoggedEvent) -> Option<Uuid> {
    (event.event_type == crate::events::catalog::ACCOUNT_ACCESS_CHANGED.name)
        .then_some(event.audience_account_id)
        .flatten()
}

/// The frame a contract connection gets for a durable delivery: protocol
/// 2's `event`.
pub(super) fn contract_frame(event: &RealtimeDelivery) -> Result<String, RealtimePublishError> {
    frame(event)
}

/// The frame a delivery is sent as: protocol 2's `event` around the
/// event's frame, or a stream delta.
fn frame(event: &RealtimeDelivery) -> Result<String, RealtimePublishError> {
    let json = event.to_wire_json()?;
    Ok(match event {
        RealtimeDelivery::Durable { frame, .. } => wire::event(frame.event_cursor, &json),
        RealtimeDelivery::Ephemeral(delta) => {
            wire::stream_delta(delta.conversation_id, &delta.payload)
        }
        RealtimeDelivery::Restart(_)
        | RealtimeDelivery::AccessChanged(_)
        | RealtimeDelivery::Live(_) => {
            return Err(RealtimePublishError::Serialization);
        }
    })
}

/// A protocol 2 connection's `hello`: where it would resume from, if it
/// says. Anything else first, or nothing in time, means no resume.
async fn wait_for_hello(socket: &mut WebSocket) -> Option<i64> {
    let first = tokio::time::timeout(wire::HELLO_WAIT, socket.recv())
        .await
        .ok()??
        .ok()?;
    let Message::Text(text) = first else {
        return None;
    };
    match wire::ClientFrame::parse(&text)? {
        wire::ClientFrame::Hello { resume_from } => resume_from,
        _ => None,
    }
}

/// One step of a resume.
pub(super) enum Replay {
    /// Frames this connection may hear, from the log, through `through`.
    Batch {
        frames: Vec<String>,
        events: usize,
        through: i64,
    },
    /// Caught up to the head (or not resumable: `resumed` false).
    Done { head: i64, resumed: bool },
}

/// The next batch of what the connection missed after `position`, routed
/// by its set as live events are (access changes in the batch recompute
/// it, in order). Each batch reads in a transaction of its own, closed
/// before any frame is sent.
pub(super) async fn replay(
    state: &AppState,
    principal: &AuthenticatedActor,
    subscription: &mut SubscriptionSet,
    resume_from: Option<i64>,
    position: i64,
) -> Result<Replay, AppError> {
    let (head, batch) = {
        let mut connection = crate::db::scoped_tx(&state.pool).await?;
        let head = crate::events::head(&mut connection).await?;
        let Some(from) =
            resume_from.filter(|from| *from <= head && head - *from <= wire::RESUME_LIMIT)
        else {
            return Ok(Replay::Done {
                head,
                resumed: false,
            });
        };
        if position.max(from) >= head {
            return Ok(Replay::Done {
                head,
                resumed: true,
            });
        }
        let batch = crate::events::tail(&mut connection, position.max(from), REPLAY_BATCH).await?;
        (head, batch)
    };
    let Some(through) = batch.last().map(|event| event.position) else {
        return Ok(Replay::Done {
            head,
            resumed: true,
        });
    };
    let mut frames = Vec::new();
    let mut events = 0;
    for logged in &batch {
        if let Some(account) = access_changed(logged) {
            let signal = RealtimeDelivery::AccessChanged(account);
            if let Some(access) =
                refresh_if_changed(state, principal, subscription, &signal).await?
            {
                frames.push(access);
            }
            continue;
        }
        let Some(delivery) = durable(logged) else {
            continue;
        };
        if let Some(access) = refresh_if_changed(state, principal, subscription, &delivery).await? {
            frames.push(access);
        }
        if hears(state, principal, subscription, &delivery).await?
            && let Ok(frame) = frame(&delivery)
        {
            frames.push(frame);
            events += 1;
        }
    }
    Ok(Replay::Batch {
        frames,
        events,
        through,
    })
}

#[derive(Debug, FromRow)]
struct RealtimeMembership {
    role: String,
    enabled: bool,
}

/// A streamed delta's check: the account's membership of its space now,
/// and its conversation by the one gate.
async fn ephemeral_is_authorized(
    state: &AppState,
    principal: &AuthenticatedActor,
    delta: &RealtimeEvent,
) -> Result<bool, AppError> {
    // A DM or group (and threads under one) has no space: its participants
    // hear it, by `conversation_visible_to` alone.
    if delta.project_id == crate::spaces::DIRECT {
        let Some(conversation_id) = delta.conversation_id else {
            return Ok(false);
        };
        return sqlx::query_scalar::<_, bool>("SELECT conversation_visible_to($1, $2)")
            .bind(conversation_id)
            .bind(principal.actor_id)
            .fetch_one(crate::db::scoped(&state.pool))
            .await
            .map_err(AppError::from);
    }
    let membership = sqlx::query_as::<_, RealtimeMembership>(
        r#"
        SELECT pm.role, pm.enabled
        FROM project_memberships pm
        JOIN projects p ON p.id = pm.project_id
        JOIN organization_memberships om
          ON om.organization_id = p.organization_id
         AND om.actor_id = pm.actor_id
         AND om.enabled
        WHERE pm.actor_id = $1
          AND pm.project_id = $2
          AND p.archived_at IS NULL
          AND (
              $3::uuid IS NULL
              OR EXISTS (
                  SELECT 1
                  FROM conversations c
                  WHERE c.id = $3
                    AND c.project_id = pm.project_id
                    AND conversation_visible_to(c.id, pm.actor_id)
              )
          )
        "#,
    )
    .bind(principal.actor_id)
    .bind(delta.project_id)
    .bind(delta.conversation_id)
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?;
    let Some(membership) = membership else {
        return Ok(false);
    };
    realtime_policy_allows(
        principal.actor_id,
        &membership.role,
        membership.enabled,
        delta.project_id,
    )
}

/// Before routing an access change about the connection, its set is
/// worked out again; the answer is protocol 2's `access` frame, when
/// anything changed.
async fn refresh_if_changed(
    state: &AppState,
    principal: &AuthenticatedActor,
    subscription: &mut SubscriptionSet,
    event: &RealtimeDelivery,
) -> Result<Option<String>, AppError> {
    if !refreshes(subscription, event) {
        return Ok(None);
    }
    let fresh = subscribe(state, principal).await?;
    let access = wire::access(subscription, &fresh);
    *subscription = fresh;
    Ok(access)
}

/// Whether `event` may change what the connection's account can reach.
fn refreshes(subscription: &SubscriptionSet, event: &RealtimeDelivery) -> bool {
    match event {
        RealtimeDelivery::Durable { route, .. } => subscription.changed_by(route),
        RealtimeDelivery::AccessChanged(account) => *account == subscription.account,
        _ => false,
    }
}

async fn hears(
    state: &AppState,
    principal: &AuthenticatedActor,
    subscription: &SubscriptionSet,
    event: &RealtimeDelivery,
) -> Result<bool, AppError> {
    if !event.is_visible_to_actor(principal.actor_id) {
        return Ok(false);
    }
    match event {
        RealtimeDelivery::Durable { route, .. } => match subscription.hears(route) {
            Hearing::Yes => Ok(true),
            Hearing::No => Ok(false),
            Hearing::IfBoardVisible(board) => {
                crate::whiteboards::visible_to(&state.pool, board, principal.actor_id).await
            }
        },
        // Streamed words carry no audience and are never in the log: each
        // is checked as it comes, as before K5.8.
        RealtimeDelivery::Ephemeral(delta) => {
            ephemeral_is_authorized(state, principal, delta).await
        }
        RealtimeDelivery::Restart(_)
        | RealtimeDelivery::AccessChanged(_)
        | RealtimeDelivery::Live(_) => Ok(false),
    }
}

fn realtime_policy_allows(
    actor_id: Uuid,
    role: &str,
    membership_enabled: bool,
    project_id: Uuid,
) -> Result<bool, AppError> {
    // Subscribing needs only "Open projects", which every role holds,
    // custom ones included, so the built-in role decides it.
    Ok(crate::access::membership_allows(
        actor_id,
        project_id,
        RoleGrant::built_in(parse_membership_role(role)?),
        membership_enabled,
        Action::RealtimeSubscribe.permission(),
    ))
}

fn parse_membership_role(value: &str) -> Result<MembershipRole, AppError> {
    match value {
        "owner" => Ok(MembershipRole::Owner),
        "admin" => Ok(MembershipRole::Admin),
        "member" => Ok(MembershipRole::Member),
        "viewer" => Ok(MembershipRole::Viewer),
        "worker" => Ok(MembershipRole::Worker),
        _ => Err(AppError::Internal("unknown Project membership role")),
    }
}

async fn close_socket(socket: &mut WebSocket) {
    let _ = socket.send(Message::Close(None)).await;
}

async fn close_socket_to_restart(socket: &mut WebSocket, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code: close_code::RESTART,
            reason: reason.into(),
        })))
        .await;
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use axum::http::{HeaderMap, HeaderValue};
    use tokio::sync::broadcast;
    use uuid::Uuid;

    use super::{
        RealtimeDelivery, RealtimeEvent, RealtimeHub, RouteAudience, realtime_policy_allows,
    };
    use crate::{auth::origin_is_allowed, config::AppConfig, events::LoggedEvent};

    #[test]
    fn websocket_origin_uses_the_exact_configured_allowlist() {
        let config = AppConfig::from_values(&BTreeMap::from([(
            "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
            "postgres://example.invalid/db".to_owned(),
        )]))
        .expect("config");
        let mut headers = HeaderMap::new();
        headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:5173"));
        assert!(origin_is_allowed(&config, &headers));
        headers.insert(
            "origin",
            HeaderValue::from_static("http://127.0.0.1:5173.attacker.example"),
        );
        assert!(!origin_is_allowed(&config, &headers));
    }

    #[test]
    fn realtime_delivery_uses_subscription_policy_for_each_event() {
        let event = RealtimeEvent {
            event_id: Uuid::now_v7(),
            kind: "message.delta",
            project_id: Uuid::now_v7(),
            conversation_id: Some(Uuid::now_v7()),
            payload: serde_json::json!({"message_id": Uuid::now_v7(), "delta": "test"}),
        };
        let actor_id = Uuid::now_v7();

        assert!(
            realtime_policy_allows(actor_id, "viewer", true, event.project_id,)
                .expect("viewer policy")
        );
        assert!(
            realtime_policy_allows(actor_id, "member", true, event.project_id,)
                .expect("external member policy")
        );
        assert!(
            !realtime_policy_allows(actor_id, "owner", false, event.project_id,)
                .expect("disabled membership policy")
        );
        assert!(
            !realtime_policy_allows(actor_id, "worker", true, event.project_id,)
                .expect("undelegated Worker policy")
        );
    }

    /// A logged event as the tail reads it: in a space, filed for
    /// `audience`.
    fn logged(event_type: &str, audience: &str, payload: serde_json::Value) -> LoggedEvent {
        LoggedEvent {
            position: 41,
            id: Uuid::now_v7(),
            workspace_id: Uuid::now_v7(),
            space_id: Some(Uuid::now_v7()),
            thing_id: None,
            thing_kind: None,
            access_thing_id: None,
            thing_version: None,
            event_type: event_type.to_owned(),
            class: "fact".to_owned(),
            changes: Vec::new(),
            audience: audience.to_owned(),
            conversation_id: None,
            conversation_restricted: None,
            audience_account_id: None,
            actor_account_id: None,
            via_credential_id: None,
            requested_by_account_id: None,
            run_id: None,
            request_id: None,
            payload,
            created_at: chrono::Utc::now(),
        }
    }

    /// The event filed for a conversation's readers.
    fn in_conversation(mut event: LoggedEvent, root: Uuid, restricted: bool) -> LoggedEvent {
        event.conversation_id = Some(root);
        event.conversation_restricted = Some(restricted);
        event
    }

    /// The event filed for one account.
    fn for_account(mut event: LoggedEvent, account: Uuid) -> LoggedEvent {
        event.audience_account_id = Some(account);
        event
    }

    fn wire(delivery: &RealtimeDelivery) -> serde_json::Value {
        serde_json::from_str(&delivery.to_wire_json().expect("bounded wire JSON"))
            .expect("decode wire JSON")
    }

    /// What a socket is sent for the event, if anything.
    fn delivered(event: &LoggedEvent) -> Option<RealtimeDelivery> {
        let hub = RealtimeHub::new(4);
        let mut receiver = hub.subscribe();
        hub.deliver_logged(event);
        receiver.try_recv().ok()
    }

    #[test]
    fn a_logged_notice_reaches_sockets_under_its_catalogue_name() {
        let conversation = Uuid::now_v7();
        let event = in_conversation(
            logged(
                "message.created",
                "conversation",
                serde_json::json!({
                    "conversationId": conversation,
                    "messageId": Uuid::now_v7(),
                    "sequence": 2,
                    "authorActorId": Uuid::now_v7(),
                }),
            ),
            conversation,
            false,
        );
        let delivery = delivered(&event).expect("a frame for the message");
        assert_eq!(delivery.conversation_id(), Some(conversation));
        assert_eq!(delivery.event_id(), event.id);
        assert_eq!(Some(delivery.project_id()), event.space_id);
        let wire = wire(&delivery);
        assert_eq!(wire["event_cursor"], 41);
        assert_eq!(wire["version"], crate::realtime::FRAME_VERSION);
        assert_eq!(wire["conversationId"], conversation.to_string());
        assert_eq!(wire["type"], "message.created");
        assert!(wire.get("kind").is_none());
        assert!(wire.get("recipient").is_none());
    }

    /// A message in a thread is filed under the thread's root, and its
    /// frame still names the thread: the route is the log's, the frame's
    /// conversation is the notice's.
    #[test]
    fn a_threads_event_is_routed_by_its_root_and_names_the_thread() {
        let (root, thread) = (Uuid::now_v7(), Uuid::now_v7());
        let event = in_conversation(
            logged(
                "message.reactions_changed",
                "conversation",
                serde_json::json!({ "conversationId": thread, "messageId": Uuid::now_v7() }),
            ),
            root,
            true,
        );
        let delivery = delivered(&event).expect("a frame for the reaction");
        assert_eq!(delivery.conversation_id(), Some(thread));
        let RealtimeDelivery::Durable { route, .. } = &delivery else {
            panic!("a durable delivery")
        };
        assert_eq!(
            route.audience,
            RouteAudience::Conversation {
                root,
                restricted: true
            }
        );
    }

    /// A module change as the tail reads it from the log, for its space or
    /// (workspace-wide) the workspace: each reaches a socket.
    #[test]
    fn module_changes_reach_live_sockets() {
        let (workspace, space, module) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        for (change, event_type) in [
            ("created", "module.created"),
            ("updated", "module.updated"),
            ("switched", "module.switched"),
            ("removed", "module.removed"),
            ("connected", "module.connected"),
        ] {
            let whole_workspace = change == "connected";
            let event = logged(
                event_type,
                if whole_workspace {
                    "workspace"
                } else {
                    "space"
                },
                serde_json::json!({
                    "workspaceId": workspace,
                    "projectId": space,
                    "moduleId": module,
                    "change": change,
                    "wholeWorkspace": whole_workspace,
                }),
            );
            let wire = wire(&delivered(&event).expect("a live frame for the module change"));
            assert_eq!(wire["type"], event_type);
            assert_eq!(wire["payload"]["moduleId"], module.to_string());
            assert_eq!(wire["payload"]["workspaceId"], workspace.to_string());
            assert!(wire["conversationId"].is_null());
        }
    }

    /// A task's change is heard by its space, under each name the log
    /// files it by, with no conversation.
    #[test]
    fn a_tasks_change_is_space_wide_under_each_of_its_names() {
        for event_type in ["task.created", "task.updated", "task.placement_changed"] {
            let task = Uuid::now_v7();
            let event = logged(
                event_type,
                "space",
                serde_json::json!({ "workItemId": task, "version": 3 }),
            );
            let delivery = delivered(&event).expect("a frame for the task");
            assert_eq!(delivery.conversation_id(), None);
            let wire = wire(&delivery);
            assert_eq!(wire["type"], event_type);
            assert_eq!(wire["payload"]["workItemId"], task.to_string());
        }
    }

    /// A run record's change (any host's run) reaches browsers as the run
    /// event everyone else hears, in a conversation or outside one.
    #[test]
    fn a_run_records_change_reaches_sockets() {
        let run = Uuid::now_v7();
        let event = logged(
            "run.updated",
            "space",
            serde_json::json!({
                "runId": run, "change": "activity", "state": "working", "version": 2,
            }),
        );
        let wire_frame = wire(&delivered(&event).expect("a frame for the run"));
        assert_eq!(wire_frame["type"], "run.updated");
        assert_eq!(wire_frame["payload"]["runId"], run.to_string());

        let conversation = Uuid::now_v7();
        let finished = in_conversation(
            logged(
                "run.finished",
                "conversation",
                serde_json::json!({
                    "runId": run, "conversationId": conversation, "change": "finished",
                    "state": "done", "version": 3,
                }),
            ),
            conversation,
            false,
        );
        let delivery = delivered(&finished).expect("a frame for the finished run");
        assert_eq!(delivery.conversation_id(), Some(conversation));
        assert_eq!(wire(&delivery)["type"], "run.finished");
    }

    /// An event that is no notice has no frame: a type browsers aren't
    /// told about, another writer's payload under a notice's type, or
    /// anything beside the ids a notice names.
    #[test]
    fn an_event_that_is_no_notice_has_no_frame() {
        let page = serde_json::json!({ "pageId": Uuid::now_v7(), "version": 2 });
        assert!(delivered(&logged("page.content_saved", "space", page.clone())).is_some());
        assert!(delivered(&logged("page.updated", "space", page.clone())).is_none());
        assert!(
            delivered(&logged(
                "space.member.changed",
                "space",
                serde_json::json!({ "groupId": Uuid::now_v7() }),
            ))
            .is_none()
        );
        let mut with_text = page;
        with_text["title"] = serde_json::json!("must not pass through");
        assert!(delivered(&logged("page.content_saved", "space", with_text)).is_none());
    }

    /// One account's notice reaches that account alone, and only when the
    /// log filed it for that account.
    #[test]
    fn one_accounts_notice_reaches_that_account_alone() {
        let (conversation, reader, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let read = serde_json::json!({
            "conversationId": conversation,
            "actorId": reader,
            "highestSeenSequence": 3,
            "version": 1,
        });
        let delivery = delivered(&for_account(
            logged("conversation.read", "account", read.clone()),
            reader,
        ))
        .expect("the reader's own frame");
        assert!(delivery.is_visible_to_actor(reader));
        assert!(!delivery.is_visible_to_actor(other));
        let RealtimeDelivery::Durable { route, .. } = &delivery else {
            panic!("a durable delivery")
        };
        assert_eq!(route.audience, RouteAudience::Account(reader));
        let wire_frame = wire(&delivery);
        assert_eq!(wire_frame["conversationId"], conversation.to_string());
        assert!(wire_frame.get("recipient").is_none());

        // Filed for the space, for another account, or for nobody: no frame.
        assert!(delivered(&logged("conversation.read", "space", read.clone())).is_none());
        assert!(
            delivered(&for_account(
                logged("conversation.read", "account", read.clone()),
                other
            ))
            .is_none()
        );
        assert!(delivered(&logged("conversation.read", "account", read)).is_none());
    }

    /// Someone removed from a group can no longer see it: they alone are
    /// told, outside the conversation's scope, and the payload still names
    /// the group so their screens can drop it.
    #[test]
    fn member_removed_reaches_only_the_removed_actor() {
        let (group, removed, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let payload = serde_json::json!({
            "conversationId": group, "actorId": removed, "version": 3,
        });
        let delivery = delivered(&for_account(
            logged("conversation.member.removed", "account", payload.clone()),
            removed,
        ))
        .expect("the removed member's frame");
        assert_eq!(delivery.conversation_id(), None);
        assert!(delivery.is_visible_to_actor(removed));
        assert!(!delivery.is_visible_to_actor(other));
        let wire_frame = wire(&delivery);
        assert!(wire_frame["conversationId"].is_null());
        assert_eq!(wire_frame["payload"]["conversationId"], group.to_string());
        // Never to the group's readers.
        assert!(
            delivered(&in_conversation(
                logged("conversation.member.removed", "conversation", payload),
                group,
                true,
            ))
            .is_none()
        );
    }

    /// A notice for many is never one account's, and an audience the log
    /// left incomplete is heard by nobody.
    #[test]
    fn a_wrongly_filed_or_incomplete_audience_is_heard_by_nobody() {
        let conversation = Uuid::now_v7();
        let message = serde_json::json!({
            "conversationId": conversation,
            "messageId": Uuid::now_v7(),
            "sequence": 2,
            "authorActorId": Uuid::now_v7(),
        });
        assert!(
            delivered(&for_account(
                logged("message.created", "account", message.clone()),
                Uuid::now_v7(),
            ))
            .is_none()
        );
        // No root conversation beside a conversation audience.
        assert!(delivered(&logged("message.created", "conversation", message.clone())).is_none());
        // An audience this server doesn't know.
        assert!(delivered(&logged("message.created", "everyone", message)).is_none());
    }

    #[test]
    fn ephemeral_provider_compatibility_events_are_allowlisted_and_bounded() {
        let hub = RealtimeHub::new(2);
        let mut receiver = hub.subscribe();
        hub.publish(RealtimeEvent {
            event_id: Uuid::now_v7(),
            kind: "message.delta",
            project_id: Uuid::now_v7(),
            conversation_id: Some(Uuid::now_v7()),
            payload: serde_json::json!({"delta": "hello"}),
        });
        assert!(matches!(
            receiver.try_recv(),
            Ok(RealtimeDelivery::Ephemeral(_))
        ));

        hub.publish(RealtimeEvent {
            event_id: Uuid::now_v7(),
            kind: "message.delta",
            project_id: Uuid::now_v7(),
            conversation_id: Some(Uuid::now_v7()),
            payload: serde_json::json!({"delta": "x".repeat(66_000)}),
        });
        assert!(matches!(
            receiver.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn session_revocation_is_addressed_by_opaque_session_id() {
        let hub = RealtimeHub::new(4);
        let mut revocations = hub.subscribe_session_revocations();
        let session_id = Uuid::now_v7();

        hub.revoke_session(session_id);

        assert_eq!(
            revocations.recv().await.expect("session revocation"),
            session_id
        );
    }
}
