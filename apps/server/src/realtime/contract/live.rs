//! The live side of the contract, in process (K5.19): connections that
//! opened with a ticket hear the frames published to any audience their
//! ticket names. Nothing here reads the database: a ticket says what its
//! connection may hear, and the database side publishes every frame with
//! the audiences it is for.
//!
//! The router keeps the last few thousand durable frames, so a connection
//! whose ticket starts a little behind the newest frame catches up without
//! a gap; further behind, it is told to resume through `api`. That window
//! is the only thing it keeps.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};

use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast;
use uuid::Uuid;

use super::ticket::{self, Audience, KeyringKeys, PublicKeys, Ticket};
use crate::{
    AppState,
    realtime::{
        documents::DocumentRef,
        ephemeral::EphemeralFrame,
        wire::{self, MAX_AWARENESS_BYTES},
    },
};

/// Durable frames the router keeps for connections that start a little
/// behind.
const WINDOW: usize = 2_048;
/// How long a connection has to say `hello` with its ticket.
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// How long a connection told its ticket is stale has to send a new one.
pub const STALE_GRACE: Duration = Duration::from_secs(15);
/// A connection's cursors closer together than this are dropped.
const CURSOR_EVERY: Duration = Duration::from_millis(50);
/// The largest frame a client sends: a `hello` or `ticket` carries a
/// ticket, with a little JSON around it.
const MAX_CLIENT_FRAME_BYTES: usize = super::ticket::MAX_TICKET_BYTES + 1024;
/// What a connection sets aside for reading before a frame arrives. The
/// library's 128 KiB is for connections that read a lot; these read a
/// ticket every few minutes, and each one that is open holds this much. A
/// longer frame still fits: the buffer grows to it.
const READ_BUFFER_BYTES: usize = 4 * 1024;
/// A publish older than this is refused (replays).
const PUBLISH_MAX_AGE_SECONDS: i64 = 60;
/// The header a publish's signature comes in.
pub const SIGNATURE_HEADER: &str = "x-live-signature";
/// The largest publish body taken, by a live side fed from outside, of a
/// request that carries a signature (`publish` reads no body otherwise).
/// The publisher keeps its bodies far below it (`publish::PUBLISH_BYTES`)
/// unless one event is larger by itself: a frame kept to a great many
/// accounts lists each of them.
pub const MAX_PUBLISH_BODY_BYTES: usize = 4 * 1024 * 1024;

/// One published item: a frame for some audiences, or a control message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Publish {
    /// `frame` (a JSON text, sent as it is) to every connection in any of
    /// `audiences`. A durable frame has its log position and goes out in
    /// position order, once.
    Frame {
        audiences: Vec<Audience>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "optional_position"
        )]
        position: Option<i64>,
        /// Not to this account's own connections (its own typing).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        except_account: Option<Uuid>,
        /// Kept to the accounts that could open what it names when it was
        /// published (`realtime::kept`). A ticket always names its own
        /// account, so the audience can't say whether that still holds: one
        /// is never replayed from the window, only sent as it happens. A
        /// connection that missed one resumes through `api`, which asks as
        /// of now.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        kept: bool,
        frame: String,
    },
    /// What these audiences may hear changed: their connections fetch a
    /// new ticket, and take none cut before `position` (the change's place
    /// in the log). Kept in the window, so a connection that opens later
    /// with an older ticket is stale from the start.
    #[serde(rename = "ticket.stale")]
    Stale {
        audiences: Vec<Audience>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "optional_position"
        )]
        position: Option<i64>,
    },
    /// A signed-out session: its connections close. A durable one (from
    /// the log, with its position) is kept in the window, so a connection
    /// that opens later with a ticket cut before it is refused on any
    /// instance; one that opens on an instance whose window starts after
    /// its ticket resumes through `api`, which checks the session.
    Revoke {
        session: Uuid,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "optional_position"
        )]
        position: Option<i64>,
    },
}

mod optional_position {
    use serde::{Deserialize, Deserializer, Serializer};

    #[allow(clippy::ref_option)]
    pub fn serialize<S: Serializer>(value: &Option<i64>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(position) => serializer.collect_str(position),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<i64>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| text.parse().map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// A publish request's body.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishBody {
    /// Unix seconds when it was sent.
    pub sent_at: i64,
    pub items: Vec<Publish>,
}

/// Recent durable frames, by position.
type Window = VecDeque<(i64, Arc<Publish>)>;

#[derive(Clone, Debug)]
enum Delivery {
    Item(Arc<Publish>),
    /// This instance is stopping: reconnect elsewhere.
    Drain,
    /// This instance's feed skipped ahead: resume through `api`.
    Skipped,
}

/// The router's start after a skip whose end it wasn't told: it vouches
/// for nothing until the next event says where the feed is.
const UNKNOWN: i64 = i64::MAX - 1;

/// The in-process live role's routing: every connection hears every
/// delivery and keeps those for its audiences.
#[derive(Clone)]
pub struct LiveRouter {
    sender: broadcast::Sender<Delivery>,
    recent: Arc<Mutex<Window>>,
    /// The position this router has every durable frame after (until the
    /// next is published); `i64::MAX` until it knows, and [`UNKNOWN`]
    /// after its feed skipped ahead to it knows not where.
    start: Arc<AtomicI64>,
    /// Fed by publishes from the database side (an outside publisher, with
    /// `AGENT_WORKSPACE_LIVE_URL`), not by this instance's own tail.
    external: bool,
    draining: Arc<AtomicBool>,
}

impl LiveRouter {
    pub fn new(capacity: usize, external: bool) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self {
            sender,
            recent: Arc::new(Mutex::new(VecDeque::with_capacity(WINDOW))),
            start: Arc::new(AtomicI64::new(i64::MAX)),
            external,
            draining: Arc::new(AtomicBool::new(false)),
        }
    }

    /// This instance's feed starts after `position` (its tail's start, or
    /// the first event after a skip of unknown length).
    pub fn begin(&self, position: i64) {
        for unset in [i64::MAX, UNKNOWN] {
            let _ =
                self.start
                    .compare_exchange(unset, position, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    /// This instance's feed skipped ahead, to `position` when it says: the
    /// frames in between never come, so every connection here resumes
    /// through `api`, and the window starts again.
    pub fn skipped(&self, position: Option<i64>) {
        if self.external {
            return;
        }
        {
            let mut recent = self
                .recent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            recent.clear();
            self.start
                .store(position.unwrap_or(UNKNOWN), Ordering::SeqCst);
        }
        let _ = self.sender.send(Delivery::Skipped);
    }

    /// Whether frames come from publishes rather than this instance.
    pub fn external(&self) -> bool {
        self.external
    }

    /// Route one item to this instance's connections.
    pub fn publish(&self, item: Publish) {
        let item = Arc::new(item);
        if let Publish::Frame {
            position: Some(position),
            ..
        }
        | Publish::Stale {
            position: Some(position),
            ..
        }
        | Publish::Revoke {
            position: Some(position),
            ..
        } = item.as_ref()
        {
            let mut recent = self
                .recent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // An event can publish a frame and a `ticket.stale` at its one
            // position; anything else at or before the newest was routed
            // already (a publish sent twice).
            let routed = recent.back().is_some_and(|(last, _)| last > position)
                || recent
                    .iter()
                    .rev()
                    .take_while(|(last, _)| last == position)
                    .any(|(_, routed)| routed == &item);
            if routed {
                return;
            }
            // The first frame an outside publisher sends starts what this
            // router knows.
            self.begin(position - 1);
            if recent.len() == WINDOW
                && let Some((dropped, _)) = recent.pop_front()
            {
                self.start.store(dropped, Ordering::SeqCst);
            }
            recent.push_back((*position, Arc::clone(&item)));
        }
        let _ = self.sender.send(Delivery::Item(item));
    }

    /// Route what this instance's own feeds produce, unless the frames come
    /// from an outside publisher instead.
    pub fn publish_local(&self, items: impl IntoIterator<Item = Publish>) {
        if self.external {
            return;
        }
        for item in items {
            self.publish(item);
        }
    }

    /// What this router sends its connections from now on, one item a call.
    #[cfg(test)]
    pub(crate) fn watch(&self) -> impl FnMut() -> Option<Publish> {
        let mut receiver = self.sender.subscribe();
        move || match receiver.try_recv() {
            Ok(Delivery::Item(item)) => Some(item.as_ref().clone()),
            _ => None,
        }
    }

    /// Every connection is told to reconnect elsewhere; none opens.
    pub fn drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
        let _ = self.sender.send(Delivery::Drain);
    }

    /// The durable frames after `from`, and whether the window reaches
    /// back to it (None when it doesn't: resume through `api`).
    fn after(&self, from: i64) -> Option<Vec<Arc<Publish>>> {
        let recent = self
            .recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let start = self.start.load(Ordering::SeqCst);
        if from < start && start != i64::MAX {
            return None;
        }
        Some(
            recent
                .iter()
                .filter(|(position, _)| *position > from)
                .map(|(_, item)| Arc::clone(item))
                .collect(),
        )
    }
}

/// The live side's routes, on any instance with `live`.
pub fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/live/v1/socket", axum::routing::get(socket))
        .route("/live/v1/publish", axum::routing::post(publish))
}

/// `GET /live/v1/socket`: a connection that says `hello` with its ticket.
pub async fn socket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    let router = state.realtime.contract().clone();
    let receiver = router.sender.subscribe();
    if router.draining.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    upgrade
        .read_buffer_size(READ_BUFFER_BYTES)
        .max_frame_size(MAX_CLIENT_FRAME_BYTES)
        .max_message_size(MAX_CLIENT_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let keys = KeyringKeys(&state.config);
            crate::tenancy::system(
                "realtime.connections",
                serve(socket, &router, receiver, &keys, &state),
            )
            .await;
        })
        .into_response()
}

/// Why a connection closes, as its close code: 4401 means fetch a new
/// ticket first.
const CLOSE_TICKET: u16 = 4401;
const CLOSE_RESTART: u16 = 1012;

async fn close(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        })))
        .await;
}

async fn send(socket: &mut WebSocket, text: String) -> bool {
    socket.send(Message::Text(text.into())).await.is_ok()
}

fn hears(ticket: &Ticket, audiences: &[Audience]) -> bool {
    audiences
        .iter()
        .any(|audience| ticket.audiences.contains(audience))
}

/// A client frame naming a ticket (`hello` or `ticket`).
fn ticket_in(text: &str, kind: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    (value.get("type")?.as_str()? == kind)
        .then(|| value.get("ticket")?.as_str().map(str::to_owned))
        .flatten()
}

/// A client's cursor frame: the document and the state to relay, when the
/// state is small enough.
fn cursor_in(text: &str) -> Option<(DocumentRef, serde_json::Value)> {
    let mut value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("type")?.as_str()? != "awareness" {
        return None;
    }
    let document = serde_json::from_value(value.get("document")?.clone()).ok()?;
    let cursor = value.get_mut("state")?.take();
    (cursor.to_string().len() <= MAX_AWARENESS_BYTES).then_some((document, cursor))
}

/// Sends a connection's own signal to everyone it is for: over the bus
/// between this server's instances, or straight to this router when its
/// frames come from publishes (the one live service there is).
async fn relay(state: &AppState, router: &LiveRouter, frame: EphemeralFrame) {
    if router.external() {
        for item in super::publish::of_ephemeral(&frame) {
            router.publish(item);
        }
    } else {
        crate::realtime::ephemeral::publish(state, frame).await;
    }
}

/// Whether a ticket's session is still signed in.
async fn session_open(pool: &sqlx::PgPool, session: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE id = $1 AND revoked_at IS NULL)",
    )
    .bind(session)
    .fetch_one(crate::db::scoped(pool))
    .await
}

async fn serve(
    mut socket: WebSocket,
    router: &LiveRouter,
    mut receiver: broadcast::Receiver<Delivery>,
    keys: &(dyn PublicKeys + Sync),
    state: &AppState,
) {
    let pool = &state.pool;
    // What this connection is called in the cursors it sends, so its own
    // page can tell them from everyone else's.
    let connection = Uuid::now_v7();
    let mut last_cursor: Option<tokio::time::Instant> = None;
    let now = || chrono::Utc::now().timestamp();
    let hello = match tokio::time::timeout(HELLO_WAIT, socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => ticket_in(&text, "hello"),
        _ => None,
    };
    let Some(mut ticket) = hello.and_then(|token| ticket::verify(&token, keys, now())) else {
        let _ = send(
            &mut socket,
            json!({"type": "error", "reason": "ticket"}).to_string(),
        )
        .await;
        close(&mut socket, CLOSE_TICKET, "ticket").await;
        return;
    };
    // Signed out since the ticket was cut, on any instance: a revoke reaches
    // the window only once the log has it, and a cookie rotated at sign-in
    // stages none, so the session itself is asked once here. Fresh tickets
    // on an open connection come from `api`, which asks it too.
    match session_open(pool, ticket.session).await {
        Ok(true) => {}
        Ok(false) => {
            close(&mut socket, CLOSE_TICKET, "signed_out").await;
            return;
        }
        Err(_) => {
            close(&mut socket, CLOSE_RESTART, "try_again").await;
            return;
        }
    }
    let mut last = ticket.from;
    // While stale: when the grace runs out, and the position of the newest
    // change to what this connection may hear (a new ticket must be cut at
    // or after it).
    let mut stale_until: Option<tokio::time::Instant> = None;
    let mut stale_at: Option<i64> = None;
    // What it missed between its ticket and now, from the window, and any
    // change to its access since the ticket was cut.
    let Some(missed) = router.after(last.min(ticket.head)) else {
        let _ = send(&mut socket, wire::resync("resume_through_api", last)).await;
        close(&mut socket, CLOSE_RESTART, "resume_through_api").await;
        return;
    };
    // Signed out after the ticket was cut: nothing more, not even what came
    // before.
    if missed.iter().any(|item| {
        matches!(item.as_ref(), Publish::Revoke { session, .. } if *session == ticket.session)
    }) {
        close(&mut socket, CLOSE_TICKET, "signed_out").await;
        return;
    }
    // A frame kept to those who could open its thing then: whether this
    // account still may is `api`'s to say, so none is replayed from here.
    if missed.iter().any(|item| {
        matches!(item.as_ref(), Publish::Frame { audiences, position: Some(position), kept: true, .. }
            if *position > last && hears(&ticket, audiences))
    }) {
        let _ = send(&mut socket, wire::resync("resume_through_api", last)).await;
        close(&mut socket, CLOSE_RESTART, "resume_through_api").await;
        return;
    }
    for item in missed {
        if let Publish::Stale {
            audiences,
            position: Some(position),
        } = item.as_ref()
            && *position > ticket.head
            && hears(&ticket, audiences)
        {
            // Cut before a change to what it may hear (an older ticket
            // brought to a new connection): stale from the start.
            stale_at = stale_at.max(Some(*position));
        }
        if let Publish::Frame {
            audiences,
            position: Some(position),
            except_account,
            frame,
            ..
        } = item.as_ref()
        {
            if *position <= last {
                continue;
            }
            last = *position;
            if hears(&ticket, audiences)
                && *except_account != Some(ticket.account)
                && !send(&mut socket, frame.clone()).await
            {
                return;
            }
        }
    }
    if !send(&mut socket, wire::ready(last, connection)).await {
        return;
    }
    if stale_at.is_some() {
        stale_until = Some(tokio::time::Instant::now() + STALE_GRACE);
        if !send(&mut socket, json!({"type": "ticket.stale"}).to_string()).await {
            return;
        }
    }
    loop {
        let expires = tokio::time::Instant::now()
            + Duration::from_secs(u64::try_from(ticket.expires - now()).unwrap_or(0));
        let deadline = stale_until.map_or(expires, |stale| stale.min(expires));
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let Some(token) = ticket_in(&text, "ticket") else {
                        // A cursor in a document whose room the ticket
                        // names, relayed to that room as it is. Nothing is
                        // read to decide it, and none goes out while the
                        // ticket is stale.
                        if stale_until.is_none()
                            && let Some((document, cursor)) = cursor_in(&text)
                            && ticket.audiences.contains(&Audience::Document(document))
                            && last_cursor.is_none_or(|at| at.elapsed() >= CURSOR_EVERY)
                        {
                            last_cursor = Some(tokio::time::Instant::now());
                            relay(state, router, EphemeralFrame::Awareness {
                                document,
                                connection,
                                account: ticket.account,
                                state: cursor,
                            })
                            .await;
                        }
                        continue;
                    };
                    match ticket::verify(&token, keys, now()) {
                        // While stale, only a ticket cut at or after the
                        // change counts: an older one (its own, resent, or
                        // one cut between two changes) still verifies but
                        // may name what this account can no longer see. The
                        // client is told it is still stale, to ask again.
                        // The same goes, stale or not, for a ticket cut
                        // before the one in force: taking it back would
                        // undo what the newer one took away.
                        Some(fresh)
                            if fresh.account == ticket.account
                                && fresh.session == ticket.session
                                && (fresh.head < ticket.head
                                    || stale_at.is_some_and(|at| fresh.head < at)) =>
                        {
                            if !send(&mut socket, json!({"type": "ticket.stale"}).to_string()).await {
                                return;
                            }
                        }
                        Some(fresh)
                            if fresh.account == ticket.account && fresh.session == ticket.session =>
                        {
                            last = last.max(fresh.from);
                            ticket = fresh;
                            stale_until = None;
                            stale_at = None;
                            let accepted = json!({"type": "ticket.accepted", "position": last.to_string()});
                            if !send(&mut socket, accepted.to_string()).await {
                                return;
                            }
                        }
                        _ => {
                            close(&mut socket, CLOSE_TICKET, "ticket").await;
                            return;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if socket.send(Message::Pong(payload)).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            delivery = receiver.recv() => match delivery {
                Ok(Delivery::Item(item)) => match item.as_ref() {
                    Publish::Frame { audiences, position, except_account, frame, .. } => {
                        if let Some(position) = position {
                            if *position <= last {
                                continue;
                            }
                            last = *position;
                        } else if stale_until.is_some() {
                            // A stale ticket may name a conversation or
                            // document this account can no longer see, and
                            // a frame without a position can carry its
                            // content (streamed text, a document's changes):
                            // none goes out until a new ticket is in. Logged
                            // events carry ids only, read with access.
                            continue;
                        }
                        if hears(&ticket, audiences)
                            && *except_account != Some(ticket.account)
                            && !send(&mut socket, frame.clone()).await
                        {
                            return;
                        }
                    }
                    Publish::Stale { audiences, position } => {
                        // A change the ticket was cut after is in it already.
                        let at = position.unwrap_or(ticket.head.saturating_add(1));
                        if !hears(&ticket, audiences) || at <= ticket.head {
                            continue;
                        }
                        stale_at = stale_at.max(Some(at));
                        if stale_until.is_none() {
                            stale_until = Some(tokio::time::Instant::now() + STALE_GRACE);
                            if !send(&mut socket, json!({"type": "ticket.stale"}).to_string()).await {
                                return;
                            }
                        }
                    }
                    Publish::Revoke { session, .. } => {
                        if *session == ticket.session {
                            close(&mut socket, CLOSE_TICKET, "signed_out").await;
                            return;
                        }
                    }
                },
                Ok(Delivery::Skipped) => {
                    let _ = send(&mut socket, wire::resync("resume_through_api", last)).await;
                    close(&mut socket, CLOSE_RESTART, "resume_through_api").await;
                    return;
                }
                Ok(Delivery::Drain) => {
                    let _ = send(&mut socket, wire::reconnect(1_000, "server_draining")).await;
                    close(&mut socket, CLOSE_RESTART, "server_draining").await;
                    return;
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let _ = send(&mut socket, wire::resync("too_far_behind", last)).await;
                    close(&mut socket, CLOSE_RESTART, "too_far_behind").await;
                    return;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = tokio::time::sleep_until(deadline) => {
                let _ = send(&mut socket, json!({"type": "ticket.expired"}).to_string()).await;
                close(&mut socket, CLOSE_TICKET, "ticket").await;
                return;
            }
        }
    }
}

/// `POST /live/v1/publish`: frames from an outside publisher, signed with
/// the ticket key. Refused unless this instance's frames come from one.
pub async fn publish(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Body,
) -> Response {
    let router = state.realtime.contract();
    if !router.external() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(signature) = headers
        .get(SIGNATURE_HEADER)
        .and_then(|value| value.to_str().ok())
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    // Read only now, and with this route's own limit: nothing is held for
    // an instance that takes no publishes or a request with no signature.
    let Ok(body) = axum::body::to_bytes(body, MAX_PUBLISH_BODY_BYTES).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    if !ticket::verify_body(signature, &body, &KeyringKeys(&state.config)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(body) = serde_json::from_slice::<PublishBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if (chrono::Utc::now().timestamp() - body.sent_at).abs() > PUBLISH_MAX_AGE_SECONDS {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    for item in body.items {
        router.publish(item);
    }
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(position: i64) -> Publish {
        Publish::Frame {
            audiences: vec![Audience::Workspace(Uuid::nil())],
            position: Some(position),
            except_account: None,
            kept: false,
            frame: format!("{{\"position\":{position}}}"),
        }
    }

    #[test]
    fn the_window_catches_up_or_says_resume() {
        let router = LiveRouter::new(16, false);
        assert_eq!(router.after(0).map(|items| items.len()), Some(0));
        router.begin(0);
        for position in 1..=3 {
            router.publish(frame(position));
        }
        // Published twice: kept once.
        router.publish(frame(3));
        assert_eq!(router.after(1).map(|items| items.len()), Some(2));
        for position in 4..=(WINDOW as i64 + 10) {
            router.publish(frame(position));
        }
        assert!(router.after(1).is_none(), "fell out of the window");
        assert!(router.after(WINDOW as i64).is_some());
        // A router that started after the ticket's position can't vouch for
        // what came before it.
        let late = LiveRouter::new(16, false);
        late.begin(50);
        assert!(late.after(49).is_none());
        assert_eq!(late.after(50).map(|items| items.len()), Some(0));
    }

    #[test]
    fn the_window_keeps_a_change_to_access_beside_its_frame() {
        let router = LiveRouter::new(16, false);
        let stale = Publish::Stale {
            audiences: vec![Audience::Account(Uuid::nil())],
            position: Some(7),
        };
        router.publish(frame(7));
        router.publish(stale.clone());
        router.publish(stale.clone());
        router.publish(frame(7));
        let kept = router.after(6).expect("window");
        assert_eq!(kept.len(), 2, "the frame and the change, once each");
        assert_eq!(kept[1].as_ref(), &stale);
    }

    #[test]
    fn a_signed_out_session_stays_in_the_window_only_from_the_log() {
        let router = LiveRouter::new(16, false);
        let session = Uuid::now_v7();
        // The bus's revoke closes open connections and is not kept.
        router.publish(Publish::Revoke {
            session,
            position: None,
        });
        router.publish(frame(7));
        // The log's is kept, so a later connection with an older ticket
        // finds it.
        let logged = Publish::Revoke {
            session,
            position: Some(8),
        };
        router.publish(logged.clone());
        let kept = router.after(6).expect("window");
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].as_ref(), &logged);
        assert!(router.after(8).expect("window").is_empty());
    }

    #[test]
    fn the_client_frames_in_the_shared_fixture_are_read() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/realtime_wire_v2.json"
        ))
        .expect("fixture");
        let frames = fixture["client"].as_array().expect("client frames");
        let of = |kind: &str| {
            frames
                .iter()
                .find(|frame| frame["type"] == kind)
                .unwrap_or_else(|| panic!("no {kind} frame"))
                .to_string()
        };
        assert!(ticket_in(&of("hello"), "hello").is_some());
        assert!(ticket_in(&of("ticket"), "ticket").is_some());
        assert!(ticket_in(&of("hello"), "ticket").is_none());
        let (document, cursor) = cursor_in(&of("awareness")).expect("a cursor");
        assert_eq!(
            document.kind,
            crate::realtime::documents::DocumentKind::Whiteboard
        );
        assert!(cursor.is_object());
        // One too large to relay is dropped.
        let large = json!({
            "type": "awareness",
            "document": {"kind": "page", "id": Uuid::now_v7()},
            "state": {"text": "x".repeat(MAX_AWARENESS_BYTES)},
        });
        assert!(cursor_in(&large.to_string()).is_none());
    }

    #[test]
    fn a_skip_ends_what_the_window_vouches_for() {
        let router = LiveRouter::new(8, false);
        router.begin(0);
        router.publish(frame(1));
        // Skipped to a known position: nothing before it, everything after.
        router.skipped(Some(40));
        assert!(router.after(1).is_none());
        assert_eq!(router.after(40).map(|items| items.len()), Some(0));
        // Skipped to nobody knows where: nothing, until the next event.
        router.skipped(None);
        assert!(router.after(40).is_none());
        assert!(router.after(1_000_000).is_none());
        router.begin(59);
        router.publish(frame(60));
        assert!(router.after(58).is_none());
        assert_eq!(router.after(59).map(|items| items.len()), Some(1));
    }

    #[test]
    fn publishes_read_as_written() {
        let items = vec![
            frame(9_007_199_254_740_993),
            Publish::Stale {
                audiences: vec![Audience::Account(Uuid::now_v7())],
                position: Some(9_007_199_254_740_994),
            },
            Publish::Revoke {
                session: Uuid::now_v7(),
                position: None,
            },
            Publish::Revoke {
                session: Uuid::now_v7(),
                position: Some(9_007_199_254_740_995),
            },
        ];
        let text = serde_json::to_string(&PublishBody {
            sent_at: 1,
            items: items.clone(),
        })
        .expect("body");
        assert!(
            text.contains("\"9007199254740993\""),
            "positions are strings"
        );
        assert!(text.contains("\"type\":\"ticket.stale\""));
        let read: PublishBody = serde_json::from_str(&text).expect("read");
        assert_eq!(read.items, items);
    }
}
