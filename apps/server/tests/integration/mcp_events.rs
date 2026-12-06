//! AWD-251: event subscriptions an app sets up over the MCP endpoint (the
//! MCP events extension, webhook delivery).
//!
//! What a mistake here would cost silently: a subscription that posts what
//! its account may not see or was not addressed, one that outlives the
//! credential that made it, a callback that never asked for posts, and two
//! subscribers that hear each other's events. Each is pinned below against
//! a real receiver, with the wire shapes the extension's clients expect.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU16, Ordering},
};

use axum::{
    body::to_bytes,
    http::{HeaderMap, StatusCode},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    mcp_revisions,
    support::{
        app::{Browser, mcp, next_request_id, send},
        callers::{Call, Caller},
        world::{Workspace, WorldBuilder},
    },
};

/// Text no event may carry.
const SECRET_WORD: &str = "pangolin";
const TRUSTED: &str = "AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS";

/// A callback that keeps what it is posted, echoes a challenge (unless
/// told not to) and answers an event with the status it is set to.
#[derive(Clone)]
struct Receiver {
    origin: String,
    posts: Arc<Mutex<Vec<(HeaderMap, String)>>>,
    status: Arc<AtomicU16>,
    echoes: Arc<AtomicBool>,
}

impl Receiver {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let receiver = Self {
            origin: format!("http://{}", listener.local_addr().expect("address")),
            posts: Arc::default(),
            status: Arc::new(AtomicU16::new(204)),
            echoes: Arc::new(AtomicBool::new(true)),
        };
        let kept = receiver.clone();
        tokio::spawn(async move {
            let hook = move |headers: HeaderMap, body: String| {
                let kept = kept.clone();
                async move {
                    kept.posts
                        .lock()
                        .expect("lock")
                        .push((headers, body.clone()));
                    let posted = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
                    if posted["type"] == "verification" {
                        let challenge = if kept.echoes.load(Ordering::SeqCst) {
                            posted["challenge"].clone()
                        } else {
                            json!("something else")
                        };
                        return (
                            StatusCode::OK,
                            axum::Json(json!({ "challenge": challenge })),
                        );
                    }
                    let status =
                        StatusCode::from_u16(kept.status.load(Ordering::SeqCst)).expect("status");
                    (status, axum::Json(json!({})))
                }
            };
            let app = axum::Router::new()
                .route("/hook", axum::routing::post(hook.clone()))
                .route("/other", axum::routing::post(hook))
                .route(
                    "/broken",
                    axum::routing::post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
                )
                .route(
                    "/moved",
                    axum::routing::post(|| async {
                        (
                            StatusCode::TEMPORARY_REDIRECT,
                            [(axum::http::header::LOCATION, "/hook")],
                        )
                    }),
                );
            axum::serve(listener, app).await.expect("serve");
        });
        receiver
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    fn all(&self) -> Vec<(HeaderMap, Value, String)> {
        self.posts
            .lock()
            .expect("lock")
            .iter()
            .map(|(headers, body)| {
                (
                    headers.clone(),
                    serde_json::from_str(body).expect("a JSON post"),
                    body.clone(),
                )
            })
            .collect()
    }

    /// The challenges posted so far.
    fn challenges(&self) -> Vec<(HeaderMap, Value, String)> {
        self.all()
            .into_iter()
            .filter(|(_, body, _)| body["type"] == "verification")
            .collect()
    }

    /// The events posted so far.
    fn events(&self) -> Vec<(HeaderMap, Value, String)> {
        self.all()
            .into_iter()
            .filter(|(_, body, _)| body.get("type").is_none())
            .collect()
    }
}

fn header(headers: &HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Whether a post is signed with `secret`, the Standard Webhooks way.
fn signed_with(headers: &HeaderMap, body: &str, secret: &str) -> bool {
    let expected = agent_workspace_server::delivery::sign::standard(
        secret,
        &header(headers, "webhook-id"),
        &header(headers, "webhook-timestamp"),
        body,
    )
    .expect("sign");
    header(headers, "webhook-signature")
        .split(' ')
        .any(|signature| signature == expected)
}

/// A signing secret as an app makes one: `whsec_` and 32 bytes in base64.
fn secret(byte: u8) -> String {
    format!("whsec_{}", STANDARD.encode([byte; 32]))
}

/// One JSON-RPC call over a session; the whole answer.
async fn rpc(world: &Workspace, token: &str, session: &str, method: &str, params: Value) -> Value {
    let response = mcp(
        &world.app,
        token,
        Some(session),
        json!({ "jsonrpc": "2.0", "id": next_request_id(), "method": method, "params": params }),
    )
    .await;
    let bytes = to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    serde_json::from_str(json).unwrap_or_else(|_| panic!("not JSON-RPC: {text}"))
}

fn subscription(event: &str, arguments: Value, url: &str, secret: &str) -> Value {
    json!({
        "name": event,
        "arguments": arguments,
        "delivery": { "mode": "webhook", "url": url, "secret": secret },
        "cursor": null,
    })
}

fn mention(text: &str, actor: Uuid) -> Value {
    json!({ "version": 1, "nodes": [
        { "type": "text", "text": text },
        { "type": "mention", "actorId": actor }
    ]})
}

async fn channel(world: &Workspace, project: &str, name: &str) -> String {
    let (status, made) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{}/channels", world.project(project)),
            Some(&format!("channel-{project}-{name}")),
            json!({ "name": name }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made["conversation"]["id"]
        .as_str()
        .or_else(|| made["id"].as_str())
        .expect("channel")
        .to_owned()
}

async fn post(world: &Workspace, author: &Browser, conversation: &str, key: &str, content: Value) {
    let (status, sent) = send(
        &world.app,
        author.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(key),
            json!({ "content": content }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
}

/// The live connection behind a subscription id.
async fn connection_of(world: &Workspace, id: &str) -> Option<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM agent_connections WHERE subscription_key = $1 AND state <> 'removed'",
    )
    .bind(id)
    .fetch_optional(world.pool())
    .await
    .expect("subscription")
}

/// Sequences the log and pushes what a connection is due, as the pusher's
/// job does.
async fn push(world: &Workspace, connection: Uuid) {
    agent_workspace_server::events::catch_up(world.pool())
        .await
        .expect("sequence events");
    agent_workspace_server::tenancy::system(
        "events.log",
        agent_workspace_server::delivery::push::push(&world.state, connection),
    )
    .await
    .expect("push");
}

/// The handshake of every revision the server speaks names the extension,
/// and the three methods answer on each, so a client that looks for
/// `capabilities.events` finds it however it connects.
#[tokio::test]
async fn every_revision_advertises_events_and_lists_them() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .connected_app("laptop")
        .build("mcp_events_revisions")
        .await
    else {
        return;
    };
    let token = &world.apps["laptop"].token;
    for revision in mcp_revisions::LEGACY {
        let (status, session, initialized) = mcp_revisions::post(
            &world.app,
            token,
            revision,
            None,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": revision,
                    "capabilities": {},
                    "clientInfo": { "name": "events-test", "version": "1" }
                }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{revision}: {initialized}");
        assert_eq!(
            initialized.pointer("/result/capabilities/events"),
            Some(&json!({})),
            "{revision}: {initialized}"
        );
        // What was there before is still there.
        assert!(
            initialized.pointer("/result/capabilities/tools").is_some(),
            "{revision}: {initialized}"
        );
        assert_eq!(
            initialized.pointer("/result/protocolVersion"),
            Some(&json!(revision)),
            "{revision}: {initialized}"
        );
        let session = session.expect("a session");
        let (status, _, _) = mcp_revisions::post(
            &world.app,
            token,
            revision,
            Some(&session),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{revision}");
        let (status, _, listed) = mcp_revisions::post(
            &world.app,
            token,
            revision,
            Some(&session),
            mcp_revisions::request(2, "events/list", json!({}), revision),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{revision}: {listed}");
        assert!(
            listed["result"]["events"]
                .as_array()
                .is_some_and(|events| !events.is_empty()),
            "{revision}: {listed}"
        );
    }
    let stateless = mcp_revisions::STATELESS;
    let (status, _, discovered) = mcp_revisions::post(
        &world.app,
        token,
        stateless,
        None,
        mcp_revisions::request(1, "server/discover", json!({}), stateless),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{discovered}");
    assert_eq!(
        discovered.pointer("/result/capabilities/events"),
        Some(&json!({})),
        "{discovered}"
    );
    assert!(
        discovered.pointer("/result/capabilities/tools").is_some(),
        "{discovered}"
    );
    let (status, _, listed) = mcp_revisions::post(
        &world.app,
        token,
        stateless,
        None,
        mcp_revisions::request(2, "events/list", json!({}), stateless),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let events = listed["result"]["events"].as_array().expect("events");
    let names = events
        .iter()
        .map(|event| event["name"].as_str().expect("name"))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        agent_workspace_server::delivery::mcp_events::offered_kinds()
    );
    for event in events {
        assert_eq!(event["delivery"], json!(["webhook"]), "{event}");
        assert_eq!(event["inputSchema"]["type"], "object", "{event}");
        assert_eq!(event["payloadSchema"]["type"], "object", "{event}");
        assert!(
            event["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
    }
    // Protocol methods, not tools: no model is handed a signing secret.
    let (_, _, tools) = mcp_revisions::post(
        &world.app,
        token,
        stateless,
        None,
        mcp_revisions::request(3, "tools/list", json!({}), stateless),
    )
    .await;
    assert!(
        !tools["result"]["tools"].to_string().contains("events/"),
        "the methods are not tools"
    );
    // Another method nobody defined is still not found.
    let (_, _, unknown) = mcp_revisions::post(
        &world.app,
        token,
        stateless,
        None,
        mcp_revisions::request(4, "events/poll", json!({}), stateless),
    )
    .await;
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");
    world.finish().await;
}

/// The whole life of one subscription: the callback is challenged once, an
/// event is posted in the extension's shape and signed with the app's own
/// secret, only the kind and the space it names are heard, a renewal keeps
/// its id and can bring a new secret, a declined event is not sent again,
/// and unsubscribing ends it.
#[tokio::test]
async fn a_subscription_is_verified_delivered_renewed_and_ended() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .agent("rook", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_life")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let owner = &world.owner.browser;
    let work = world.project("WORK").to_owned();
    let hook = receiver.url("/hook");
    let first_secret = secret(1);

    let listed = rpc(&world, &rook.token, &rook.session, "events/list", json!({})).await;
    let schema = listed["result"]["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["name"] == "message.mentioned")
        .expect("message.mentioned is offered")["payloadSchema"]
        .clone();

    let asked = subscription(
        "message.mentioned",
        json!({ "spaceId": work }),
        &hook,
        &first_secret,
    );
    let mut with_time = asked.clone();
    with_time["ttlMs"] = json!(3_600_000);
    let subscribed = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        with_time,
    )
    .await;
    let result = &subscribed["result"];
    let id = result["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{subscribed}"))
        .to_owned();
    assert!(id.starts_with("sub_") && id.len() == 36, "{id}");
    assert_eq!(result["cursor"], Value::Null, "no replay: {subscribed}");
    assert_eq!(result["truncated"], false, "{subscribed}");
    let refresh_before = chrono::DateTime::parse_from_rfc3339(
        result["refreshBefore"].as_str().expect("refreshBefore"),
    )
    .expect("an ISO 8601 time with a zone");
    let granted = refresh_before.signed_duration_since(chrono::Utc::now());
    assert!(
        granted <= chrono::Duration::hours(1) && granted > chrono::Duration::minutes(58),
        "no more than was asked: {granted}"
    );

    // The callback was asked first, signed like any post.
    let challenges = receiver.challenges();
    assert_eq!(challenges.len(), 1, "{challenges:?}");
    let (headers, challenge, raw) = &challenges[0];
    assert!(header(headers, "webhook-id").starts_with("msg_verification_"));
    assert_eq!(header(headers, "x-mcp-subscription-id"), id);
    assert!(signed_with(headers, raw, &first_secret));
    assert!(
        challenge["challenge"]
            .as_str()
            .is_some_and(|nonce| nonce.len() >= 32)
    );
    let connection = connection_of(&world, &id).await.expect("the subscription");

    // A mention in the space it names is posted; one elsewhere is not, and
    // neither is another kind addressed to the same account.
    let general = channel(&world, "WORK", "general").await;
    let elsewhere = channel(&world, "OTHER", "elsewhere").await;
    post(
        &world,
        owner,
        &general,
        "life-1",
        mention(&format!("{SECRET_WORD} for "), rook.actor),
    )
    .await;
    post(
        &world,
        owner,
        &elsewhere,
        "life-2",
        mention("elsewhere for ", rook.actor),
    )
    .await;
    push(&world, connection).await;
    let asked_to_reply = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE type = 'reply.requested' AND audience_account_id = $1",
    )
    .bind(rook.actor)
    .fetch_one(world.pool())
    .await
    .expect("events");
    assert!(asked_to_reply >= 1, "the mentions also asked Rook to reply");
    let events = receiver.events();
    assert_eq!(events.len(), 1, "one kind, one space: {events:?}");
    let (headers, event, raw) = &events[0];
    assert_eq!(event["name"], "message.mentioned", "{event}");
    assert_eq!(event["cursor"], Value::Null, "{event}");
    assert!(
        event["eventId"]
            .as_str()
            .is_some_and(|id| id.starts_with("evt_"))
    );
    assert_eq!(
        header(headers, "webhook-id"),
        event["eventId"].as_str().expect("id")
    );
    assert_eq!(header(headers, "x-mcp-subscription-id"), id);
    assert_eq!(header(headers, "content-type"), "application/json");
    assert!(signed_with(headers, raw, &first_secret));
    chrono::DateTime::parse_from_rfc3339(event["timestamp"].as_str().expect("timestamp"))
        .expect("an ISO 8601 time with a zone");
    let keys = event
        .as_object()
        .expect("object")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 5, "only the extension's fields: {keys:?}");
    let data = &event["data"];
    for required in schema["required"].as_array().expect("required") {
        let name = required.as_str().expect("name");
        let value = &data[name];
        assert!(!value.is_null(), "{name} in {data}");
        match schema["properties"][name]["type"].as_str() {
            Some("string") => assert!(value.is_string(), "{name} in {data}"),
            Some("object") => assert!(value.is_object(), "{name} in {data}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    assert_eq!(data["conversationId"], general, "{data}");
    assert_eq!(data["spaceId"], work, "{data}");
    assert_eq!(data["recipient"]["accountId"], rook.actor.to_string());
    assert_eq!(data["reason"], "mentioned", "{data}");
    assert_eq!(data["actor"]["accountId"], world.owner.actor.to_string());
    assert!(
        data.as_object()
            .expect("data")
            .values()
            .all(|value| !value.is_null()),
        "nothing empty: {data}"
    );
    assert!(!raw.contains(SECRET_WORD), "ids only: {raw}");

    // The same call again renews it: the same id, no second challenge, one
    // subscription. Key order and the id's spelling don't make another.
    let reordered = json!({
        "delivery": { "secret": first_secret, "url": hook, "mode": "webhook" },
        "arguments": { "spaceId": work.to_uppercase() },
        "name": "message.mentioned",
    });
    let renewed = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        reordered,
    )
    .await;
    assert_eq!(renewed["result"]["id"], id, "{renewed}");
    assert_eq!(receiver.challenges().len(), 1, "verified within the day");
    let live = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM agent_connections \
         WHERE subscription_key IS NOT NULL AND state <> 'removed'",
    )
    .fetch_one(world.pool())
    .await
    .expect("subscriptions");
    assert_eq!(live, 1);
    // Without a time, the server's own default.
    let default_until = chrono::DateTime::parse_from_rfc3339(
        renewed["result"]["refreshBefore"]
            .as_str()
            .expect("refreshBefore"),
    )
    .expect("time")
    .signed_duration_since(chrono::Utc::now());
    assert!(
        default_until > chrono::Duration::hours(23),
        "{default_until}"
    );

    // A renewal that brings another secret: for a short while both sign.
    let second_secret = secret(2);
    let mut replaced = asked.clone();
    replaced["delivery"]["secret"] = json!(second_secret);
    // Asking for no end is answered with one.
    replaced["ttlMs"] = Value::Null;
    let rotated = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        replaced,
    )
    .await;
    assert_eq!(rotated["result"]["id"], id, "{rotated}");
    assert!(rotated["result"]["refreshBefore"].is_string(), "{rotated}");
    post(
        &world,
        owner,
        &general,
        "life-3",
        mention("again ", rook.actor),
    )
    .await;
    push(&world, connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 2, "{events:?}");
    let (headers, _, raw) = &events[1];
    assert!(signed_with(headers, raw, &second_secret));
    assert!(
        signed_with(headers, raw, &first_secret),
        "the old one still signs"
    );
    assert_eq!(header(headers, "webhook-signature").split(' ').count(), 2);

    // It is listed with the account's webhooks, and only the app changes it.
    let (_, listed) = rook
        .call(
            &world.app,
            Call::Tool {
                name: "connection_list",
                arguments: json!({}),
            },
        )
        .await;
    let shown = listed["value"]["connections"]
        .as_array()
        .expect("connections")
        .iter()
        .find(|item| item["id"] == connection.to_string())
        .unwrap_or_else(|| panic!("{listed}"))
        .clone();
    assert_eq!(shown["eventSubscription"]["id"], id, "{shown}");
    assert!(
        shown["eventSubscription"]["expiresAt"].is_string(),
        "{shown}"
    );
    assert_eq!(shown["madeThroughApp"], false, "an agent's own: {shown}");
    for (tool, arguments) in [
        (
            "connection_update",
            json!({ "connectionId": connection, "webhookUrl": "https://elsewhere.example.test/x" }),
        ),
        (
            "connection_secret_rotate",
            json!({ "connectionId": connection }),
        ),
        ("connection_test", json!({ "connectionId": connection })),
    ] {
        let (_, refused) = rook
            .call(
                &world.app,
                Call::Tool {
                    name: tool,
                    arguments,
                },
            )
            .await;
        assert_eq!(refused["outcome"], "invalid_request", "{tool}: {refused}");
    }

    // A receiver that answers 410 has declined that event: it is not sent
    // again, and says nothing against the receiver.
    receiver.status.store(410, Ordering::SeqCst);
    post(
        &world,
        owner,
        &general,
        "life-4",
        mention("declined ", rook.actor),
    )
    .await;
    push(&world, connection).await;
    assert_eq!(receiver.events().len(), 3);
    let (state, attempts) = sqlx::query_as::<_, (String, i32)>(
        "SELECT state, attempts FROM deliveries WHERE connection_id = $1 \
         ORDER BY event_position DESC LIMIT 1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("delivery");
    assert_eq!((state.as_str(), attempts), ("failed", 1));
    let failures = sqlx::query_scalar::<_, i32>(
        "SELECT consecutive_failures FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("connection");
    assert_eq!(failures, 0);
    sqlx::query("UPDATE deliveries SET next_attempt_at = now() WHERE connection_id = $1")
        .bind(connection)
        .execute(world.pool())
        .await
        .expect("due");
    push(&world, connection).await;
    assert_eq!(receiver.events().len(), 3, "not sent again");
    receiver.status.store(204, Ordering::SeqCst);

    // Unsubscribing ends it, as often as it is asked.
    let unsubscribe = json!({
        "name": "message.mentioned",
        "arguments": { "spaceId": work },
        "delivery": { "mode": "webhook", "url": hook },
    });
    for _ in 0..2 {
        let ended = rpc(
            &world,
            &rook.token,
            &rook.session,
            "events/unsubscribe",
            unsubscribe.clone(),
        )
        .await;
        assert_eq!(ended["result"], json!({}), "{ended}");
    }
    assert!(connection_of(&world, &id).await.is_none());
    post(
        &world,
        owner,
        &general,
        "life-5",
        mention("after ", rook.actor),
    )
    .await;
    push(&world, connection).await;
    assert_eq!(receiver.events().len(), 3, "nothing after it ended");
    let secrets_left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM connection_signing_secrets WHERE connection_id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("secrets");
    assert_eq!(secrets_left, 0, "its secret is forgotten");
    world.finish().await;
}

/// What is refused, each with the code a client acts on, and none of them
/// leaves a subscription behind.
#[tokio::test]
async fn what_cannot_be_subscribed_is_refused_and_leaves_nothing() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_refused")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let hook = receiver.url("/hook");
    let good = secret(3);
    let ask = |params: Value| {
        rpc(
            &world,
            &rook.token,
            &rook.session,
            "events/subscribe",
            params,
        )
    };

    let cases: Vec<(&str, Value, i64)> = vec![
        (
            "a secret that is too short",
            subscription(
                "task.assigned",
                json!({}),
                &hook,
                &format!("whsec_{}", STANDARD.encode([1_u8; 16])),
            ),
            -32602,
        ),
        (
            "a secret that is not whsec_",
            subscription("task.assigned", json!({}), &hook, "hunter2"),
            -32602,
        ),
        (
            "an address that is not https",
            subscription(
                "task.assigned",
                json!({}),
                "http://hooks.example.test/x",
                &good,
            ),
            -32602,
        ),
        (
            "an address on a private network",
            subscription("task.assigned", json!({}), "https://10.0.0.8/x", &good),
            -32602,
        ),
        (
            "an address with a sign-in in it",
            subscription(
                "task.assigned",
                json!({}),
                "https://user:pass@hooks.example.test/x",
                &good,
            ),
            -32602,
        ),
        (
            "a filter nobody defined",
            subscription(
                "task.assigned",
                json!({ "projectId": Uuid::now_v7() }),
                &hook,
                &good,
            ),
            -32602,
        ),
        (
            "a space id that is not an id",
            subscription("task.assigned", json!({ "spaceId": "WORK" }), &hook, &good),
            -32602,
        ),
        (
            "a time that is not a number",
            {
                let mut asked = subscription("task.assigned", json!({}), &hook, &good);
                asked["ttlMs"] = json!("1h");
                asked
            },
            -32602,
        ),
        (
            "an event that is not offered",
            subscription("message.created", json!({}), &hook, &good),
            -32011,
        ),
        (
            "a space the account can't see",
            subscription(
                "task.assigned",
                json!({ "spaceId": Uuid::now_v7() }),
                &hook,
                &good,
            ),
            -32012,
        ),
        (
            "another way of delivering",
            {
                let mut asked = subscription("task.assigned", json!({}), &hook, &good);
                asked["delivery"]["mode"] = json!("poll");
                asked
            },
            -32014,
        ),
    ];
    for (what, params, code) in cases {
        let refused = ask(params).await;
        assert_eq!(refused["error"]["code"], code, "{what}: {refused}");
    }
    assert!(
        receiver.all().is_empty(),
        "none of them reached the callback"
    );
    let unknown = ask(subscription("message.created", json!({}), &hook, &good)).await;
    assert_eq!(unknown["error"]["data"]["kind"], "event", "{unknown}");

    // A callback that doesn't prove it wants the posts: each failure in the
    // extension's own words, and never what the callback answered.
    receiver.echoes.store(false, Ordering::SeqCst);
    let wrong = ask(subscription("task.assigned", json!({}), &hook, &good)).await;
    assert_eq!(wrong["error"]["code"], -32015, "{wrong}");
    assert_eq!(
        wrong["error"]["data"]["reason"], "challenge_failed",
        "{wrong}"
    );
    assert!(!wrong.to_string().contains("something else"), "{wrong}");
    receiver.echoes.store(true, Ordering::SeqCst);
    let broken = ask(subscription(
        "task.assigned",
        json!({}),
        &receiver.url("/broken"),
        &good,
    ))
    .await;
    assert_eq!(broken["error"]["data"]["reason"], "http_5xx", "{broken}");
    let missing = ask(subscription(
        "task.assigned",
        json!({}),
        &receiver.url("/nowhere"),
        &good,
    ))
    .await;
    assert_eq!(missing["error"]["data"]["reason"], "http_4xx", "{missing}");
    // A redirect is not followed, even to an address that would echo.
    let before = receiver.all().len();
    let moved = ask(subscription(
        "task.assigned",
        json!({}),
        &receiver.url("/moved"),
        &good,
    ))
    .await;
    assert_eq!(moved["error"]["code"], -32015, "{moved}");
    assert_eq!(
        moved["error"]["data"]["reason"], "challenge_failed",
        "{moved}"
    );
    assert_eq!(
        receiver.all().len(),
        before,
        "the redirect was not followed"
    );

    let left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM agent_connections WHERE subscription_key IS NOT NULL",
    )
    .fetch_one(world.pool())
    .await
    .expect("subscriptions");
    assert_eq!(left, 0, "a refused call makes nothing");

    // A short-lived token can't hold a subscription that outlives it.
    let workspace = world.organization;
    let home = world.project("WORK").parse::<Uuid>().expect("space");
    let short = agent_workspace_server::tenancy::scoped(
        agent_workspace_server::tenancy::Tenancy::Workspace {
            account: Some(rook.actor),
            workspace,
        },
        async {
            let mut transaction = agent_workspace_server::db::scoped_tx(world.pool())
                .await
                .expect("begin");
            let issued = agent_workspace_server::access::tokens::issue_scoped(
                &mut transaction,
                agent_workspace_server::access::tokens::ScopedTokenRequest {
                    account_id: rook.actor,
                    workspace_id: workspace,
                    home_space: home,
                    permissions: None,
                    spaces: Some(vec![home]),
                    minutes: 30,
                    requested_by: None,
                    run: None,
                    credential_id: None,
                    scopes: None,
                },
            )
            .await
            .expect("a short-lived token");
            transaction.commit().await.expect("commit");
            issued.token
        },
    )
    .await;
    let session = super::support::app::initialize(&world.app, &short)
        .await
        .expect("a session");
    let refused = rpc(
        &world,
        &short,
        &session,
        "events/subscribe",
        subscription("task.assigned", json!({}), &hook, &good),
    )
    .await;
    assert_eq!(refused["error"]["code"], -32012, "{refused}");
    let listed = rpc(&world, &short, &session, "events/list", json!({})).await;
    assert!(
        listed["result"]["events"].is_array(),
        "it may still look: {listed}"
    );
    world.finish().await;
}

/// Who signed in, who it acts as and who did something stay three things.
/// A person's app and an agent that subscribe to the same event at the same
/// address hold different subscriptions, each hears only what is addressed
/// to its own account, the app's stops when the person disconnects it, and
/// one nobody renews ends by itself.
#[tokio::test]
async fn each_subscription_is_its_accounts_and_ends_with_its_credential() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ada", "member")
        .agent("rook", "member")
        .connected_app("laptop")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_identity")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let laptop = &world.apps["laptop"];
    let ada = &world.people["ada"];
    let hook = receiver.url("/hook");
    let asked = |secret: &str| subscription("message.mentioned", json!({}), &hook, secret);

    let app_secret = secret(4);
    let agent_secret = secret(5);
    let for_app = rpc(
        &world,
        &laptop.token,
        &laptop.session,
        "events/subscribe",
        asked(&app_secret),
    )
    .await;
    let for_agent = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        asked(&agent_secret),
    )
    .await;
    let app_id = for_app["result"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{for_app}"))
        .to_owned();
    let agent_id = for_agent["result"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{for_agent}"))
        .to_owned();
    assert_ne!(
        app_id, agent_id,
        "the same call by another subscriber is another subscription"
    );
    // Each was challenged: a callback one subscriber proved is not proved
    // for another.
    assert_eq!(receiver.challenges().len(), 2);
    let app_connection = connection_of(&world, &app_id).await.expect("the app's");
    let agent_connection = connection_of(&world, &agent_id).await.expect("the agent's");
    let (account, through_app, grant, credential) =
        sqlx::query_as::<_, (Uuid, bool, Option<Uuid>, Option<Uuid>)>(
            "SELECT account_id, made_through_app, via_grant_id, via_credential_id \
         FROM agent_connections WHERE id = $1",
        )
        .bind(app_connection)
        .fetch_one(world.pool())
        .await
        .expect("the app's");
    assert_eq!(
        account, laptop.person,
        "it acts as the person who connected it"
    );
    assert!(through_app && grant.is_some() && credential.is_none());
    let (account, through_app, grant, credential) =
        sqlx::query_as::<_, (Uuid, bool, Option<Uuid>, Option<Uuid>)>(
            "SELECT account_id, made_through_app, via_grant_id, via_credential_id \
         FROM agent_connections WHERE id = $1",
        )
        .bind(agent_connection)
        .fetch_one(world.pool())
        .await
        .expect("the agent's");
    assert_eq!(account, rook.actor);
    assert!(!through_app && grant.is_none() && credential.is_some());

    // The agent can't end the app's subscription by naming the same call:
    // its own is the one that ends.
    let general = channel(&world, "WORK", "general").await;
    post(
        &world,
        &ada.browser,
        &general,
        "identity-1",
        json!({ "version": 1, "nodes": [
            { "type": "text", "text": format!("{SECRET_WORD} for ") },
            { "type": "mention", "actorId": laptop.person },
            { "type": "mention", "actorId": rook.actor },
        ]}),
    )
    .await;
    push(&world, app_connection).await;
    push(&world, agent_connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 2, "one each: {events:?}");
    for (headers, event, raw) in &events {
        let to = header(headers, "x-mcp-subscription-id");
        let (recipient, secret) = if to == app_id {
            (laptop.person, &app_secret)
        } else {
            assert_eq!(to, agent_id);
            (rook.actor, &agent_secret)
        };
        assert_eq!(
            event["data"]["recipient"]["accountId"],
            recipient.to_string(),
            "{event}"
        );
        // Who did it is in the event, whoever it is posted to.
        assert_eq!(
            event["data"]["actor"]["accountId"],
            ada.actor.to_string(),
            "{event}"
        );
        assert!(
            signed_with(headers, raw, secret),
            "signed with its own secret"
        );
        assert!(!raw.contains(SECRET_WORD));
    }
    let unsubscribe = json!({
        "name": "message.mentioned",
        "arguments": {},
        "delivery": { "mode": "webhook", "url": hook },
    });
    let ended = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/unsubscribe",
        unsubscribe,
    )
    .await;
    assert_eq!(ended["result"], json!({}), "{ended}");
    assert!(connection_of(&world, &agent_id).await.is_none());
    assert!(
        connection_of(&world, &app_id).await.is_some(),
        "the app's stands"
    );

    // The person disconnects the app: nothing more is posted to it, and
    // its settings row says why.
    sqlx::query("UPDATE mcp_oauth_grants SET revoked_at = now() WHERE id = $1")
        .bind(grant_of(&world, app_connection).await)
        .execute(world.pool())
        .await
        .expect("disconnect the app");
    post(
        &world,
        &ada.browser,
        &general,
        "identity-2",
        mention("after the app left ", laptop.person),
    )
    .await;
    push(&world, app_connection).await;
    assert_eq!(
        receiver.events().len(),
        2,
        "nothing after it was disconnected"
    );
    let (state, reason) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT state, disabled_reason FROM agent_connections WHERE id = $1",
    )
    .bind(app_connection)
    .fetch_one(world.pool())
    .await
    .expect("the app's");
    assert_eq!(state, "push_disabled");
    assert!(reason.unwrap_or_default().contains("disconnected"));

    // An agent's subscription whose secret was revoked stops the same way.
    let again = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        asked(&agent_secret),
    )
    .await;
    assert_eq!(
        again["result"]["id"], agent_id,
        "the same call, the same id: {again}"
    );
    assert_eq!(
        receiver.challenges().len(),
        2,
        "its callback was proved within the day"
    );
    let agent_connection = connection_of(&world, &agent_id).await.expect("the agent's");

    // One nobody renews ends by itself, and is sent nothing once it has.
    sqlx::query(
        "UPDATE agent_connections SET expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(agent_connection)
    .execute(world.pool())
    .await
    .expect("time passes");
    post(
        &world,
        &ada.browser,
        &general,
        "identity-3",
        mention("too late ", rook.actor),
    )
    .await;
    push(&world, agent_connection).await;
    assert_eq!(receiver.events().len(), 2, "nothing once its time ran out");
    agent_workspace_server::tenancy::system(
        "events.log",
        agent_workspace_server::delivery::push::sweep(world.pool()),
    )
    .await
    .expect("sweep");
    assert!(
        connection_of(&world, &agent_id).await.is_none(),
        "the sweep ended it"
    );

    // A new one for the agent, then its secret is revoked.
    let fresh = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/subscribe",
        asked(&agent_secret),
    )
    .await;
    assert_eq!(fresh["result"]["id"], agent_id, "{fresh}");
    let agent_connection = connection_of(&world, &agent_id).await.expect("the agent's");
    sqlx::query(
        "UPDATE account_credentials SET status = 'revoked', revoked_at = now() \
         WHERE id = (SELECT via_credential_id FROM agent_connections WHERE id = $1)",
    )
    .bind(agent_connection)
    .execute(world.pool())
    .await
    .expect("revoke the agent's secret");
    post(
        &world,
        &ada.browser,
        &general,
        "identity-4",
        mention("after the secret went ", rook.actor),
    )
    .await;
    push(&world, agent_connection).await;
    assert_eq!(
        receiver.events().len(),
        2,
        "nothing once its secret was revoked"
    );
    let state =
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_connections WHERE id = $1")
            .bind(agent_connection)
            .fetch_one(world.pool())
            .await
            .expect("the agent's");
    assert_eq!(state, "push_disabled");
    world.finish().await;
}

/// One subscriber holds a set number at most, and two calls that arrive
/// together can't both take the last place.
#[tokio::test]
async fn a_subscriber_holds_no_more_than_the_most() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_most")
        .await
    else {
        return;
    };
    let most = agent_workspace_server::delivery::mcp_events::MAX_SUBSCRIPTIONS;
    let rook = &world.agents["rook"];
    let hook = receiver.url("/hook");
    let word = secret(6);
    let ask = |event: &str| subscription(event, json!({}), &hook, &word);
    let subscribe = |event: &'static str| {
        rpc(
            &world,
            &rook.token,
            &rook.session,
            "events/subscribe",
            ask(event),
        )
    };

    let first = subscribe("message.mentioned").await;
    let first_id = first["result"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{first}"))
        .to_owned();
    let connection = connection_of(&world, &first_id).await.expect("the first");
    // The same subscriber's others, written as the first was, up to one
    // short of the most.
    sqlx::query(
        "INSERT INTO agent_connections ( \
             id, home_workspace_id, account_id, reaches_all, name, webhook_url, \
             push_cursor, read_cursor, created_by_account_id, made_through_app, \
             via_grant_id, via_credential_id, subscription_key, expires_at, \
             callback_verified_at) \
         SELECT gen_random_uuid(), home_workspace_id, account_id, reaches_all, \
                name || ' ' || n, webhook_url || '?n=' || n, push_cursor, read_cursor, \
                created_by_account_id, made_through_app, via_grant_id, via_credential_id, \
                'sub_' || md5(n::text), expires_at, callback_verified_at \
         FROM agent_connections, generate_series(1, $2) AS n WHERE id = $1",
    )
    .bind(connection)
    .bind(most - 2)
    .execute(world.pool())
    .await
    .expect("the others");
    let held = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM agent_connections \
             WHERE subscription_key IS NOT NULL AND state <> 'removed'",
        )
        .fetch_one(world.pool())
        .await
        .expect("count")
    };
    assert_eq!(held().await, most - 1);

    // The callback is already proved, so neither call waits on it: they
    // reach the last place together, and one of them gets it.
    let (one, other) = tokio::join!(subscribe("task.assigned"), subscribe("reply.requested"));
    let made = [&one, &other]
        .iter()
        .filter(|answer| answer["result"]["id"].is_string())
        .count();
    let refused = [&one, &other]
        .iter()
        .filter(|answer| answer["error"]["code"] == json!(-32013))
        .count();
    assert_eq!((made, refused), (1, 1), "{one}\n{other}");
    assert_eq!(held().await, most);
    let full = subscribe("task.delegated").await;
    assert_eq!(full["error"]["code"], json!(-32013), "{full}");
    assert_eq!(
        full["error"]["data"],
        json!({ "limit": "subscriptions", "max": most })
    );
    assert_eq!(held().await, most);

    // One it already holds is renewed all the same, and ending one makes
    // room.
    let again = subscribe("message.mentioned").await;
    assert_eq!(again["result"]["id"], json!(first_id), "{again}");
    let ended = rpc(
        &world,
        &rook.token,
        &rook.session,
        "events/unsubscribe",
        ask("message.mentioned"),
    )
    .await;
    assert_eq!(ended["result"], json!({}), "{ended}");
    let room = subscribe("task.delegated").await;
    assert!(room["result"]["id"].is_string(), "{room}");
    assert_eq!(held().await, most);
    assert_eq!(receiver.challenges().len(), 1);
}

/// A person's app is woken for a mention in the person's own DM, which is
/// in no workspace: the app's limit there is what it allows anywhere. And a
/// subscription whose grant is gone altogether is posted nothing more.
#[tokio::test]
async fn a_persons_app_hears_their_dms_until_its_grant_is_gone() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("grace", "member")
        .connected_app("laptop")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_dms")
        .await
    else {
        return;
    };
    // The app is the owner's; grace opens a DM with them.
    let laptop = &world.apps["laptop"];
    let grace = &world.people["grace"];
    let (status, opened) = send(
        &world.app,
        grace.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": laptop.person }),
        ),
    )
    .await;
    assert!(status.is_success(), "{opened}");
    let dm = opened["conversation"]["id"]
        .as_str()
        .expect("DM")
        .to_owned();
    let hook = receiver.url("/hook");
    let made = rpc(
        &world,
        &laptop.token,
        &laptop.session,
        "events/subscribe",
        subscription("message.mentioned", json!({}), &hook, &secret(7)),
    )
    .await;
    let id = made["result"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    let connection = connection_of(&world, &id).await.expect("the app's");

    post(
        &world,
        &grace.browser,
        &dm,
        "dm-mention-1",
        mention(&format!("{SECRET_WORD} "), laptop.person),
    )
    .await;
    push(&world, connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 1, "the DM's mention reaches the person's app");
    let (_, body, raw) = &events[0];
    assert_eq!(body["name"], json!("message.mentioned"));
    assert_eq!(body["data"]["conversationId"], json!(dm));
    assert!(!raw.contains(SECRET_WORD), "ids only");

    // The grant's row goes, as when a workspace is deleted: the
    // subscription now names nothing it was set up through.
    let grant = grant_of(&world, connection).await;
    for removal in [
        "DELETE FROM mcp_oauth_access_tokens WHERE grant_id = $1",
        "DELETE FROM mcp_oauth_refresh_tokens WHERE grant_id = $1",
        "DELETE FROM mcp_oauth_grants WHERE id = $1",
    ] {
        sqlx::query(removal)
            .bind(grant)
            .execute(world.pool())
            .await
            .expect("the grant's rows");
    }
    post(
        &world,
        &grace.browser,
        &dm,
        "dm-mention-2",
        mention("again ", laptop.person),
    )
    .await;
    push(&world, connection).await;
    assert_eq!(receiver.events().len(), 1, "nothing more is posted");
    let state =
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_connections WHERE id = $1")
            .bind(connection)
            .fetch_one(world.pool())
            .await
            .expect("state");
    assert_eq!(state, "push_disabled");
}

/// R59: an app that may also act as an agent subscribes as the account it
/// names, each subscription hears its own account's events only, and the
/// agent's stops when the agent is unbound.
#[tokio::test]
async fn an_app_subscribes_as_the_account_it_names() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("grace", "member")
        .agent("rook", "member")
        .connected_app("laptop")
        .config(TRUSTED, receiver.origin.clone())
        .build("mcp_events_acting")
        .await
    else {
        return;
    };
    let laptop = &world.apps["laptop"];
    let rook = &world.agents["rook"];
    let grace = &world.people["grace"];
    let grant = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM mcp_oauth_grants WHERE actor_id = $1 AND revoked_at IS NULL",
    )
    .bind(laptop.person)
    .fetch_one(world.pool())
    .await
    .expect("the app's grant");
    let bind = |operation: &'static str| {
        world.owner.browser.op_in(
            &world.app,
            world.organization,
            operation,
            json!({ "appId": grant, "agentConnectionId": rook.connection }),
        )
    };
    let (status, bound) = bind("connected_app_agent_add").await;
    assert_eq!(status, StatusCode::OK, "{bound}");

    // The list says the account is to be named, and a subscription that
    // names none is refused before anything is asked of the callback.
    let listed = rpc(
        &world,
        &laptop.token,
        &laptop.session,
        "events/list",
        json!({}),
    )
    .await;
    let offered = listed["result"]["events"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"));
    assert!(!offered.is_empty());
    for event in offered {
        assert_eq!(
            event["inputSchema"]["properties"]["actAs"]["enum"],
            json!(["me", "rook"]),
            "{event}"
        );
        assert!(
            event["inputSchema"]["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!("actAs"))),
            "{event}"
        );
    }
    let subscribe = |arguments: Value, path: &'static str, byte: u8| {
        rpc(
            &world,
            &laptop.token,
            &laptop.session,
            "events/subscribe",
            subscription(
                "message.mentioned",
                arguments,
                &receiver.url(path),
                &secret(byte),
            ),
        )
    };
    let unsaid = subscribe(json!({}), "/hook", 1).await;
    assert_eq!(unsaid["error"]["code"], json!(-32602), "{unsaid}");
    let stranger = subscribe(json!({ "actAs": "nobody" }), "/hook", 1).await;
    assert_eq!(stranger["error"]["code"], json!(-32602), "{stranger}");
    assert!(receiver.all().is_empty(), "no callback was asked anything");

    let id_of = |made: &Value| {
        made["result"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{made}"))
            .to_owned()
    };
    let mine = id_of(&subscribe(json!({ "actAs": "me" }), "/hook", 2).await);
    let rooks = id_of(&subscribe(json!({ "actAs": "rook" }), "/other", 3).await);
    assert_ne!(mine, rooks, "two accounts, two subscriptions");
    let my_connection = connection_of(&world, &mine).await.expect("the person's");
    let rooks_connection = connection_of(&world, &rooks).await.expect("the agent's");
    let accounts = sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT account_id, via_grant_id FROM agent_connections WHERE id = ANY($1) ORDER BY id",
    )
    .bind(vec![my_connection, rooks_connection])
    .fetch_all(world.pool())
    .await
    .expect("subscriptions");
    assert_eq!(
        accounts,
        [(laptop.person, Some(grant)), (rook.actor, Some(grant))]
    );

    // A mention of the agent reaches the agent's subscription only, and one
    // of the person the person's only.
    let general = channel(&world, "WORK", "acting").await;
    post(
        &world,
        &grace.browser,
        &general,
        "acting-mention-rook",
        mention(&format!("{SECRET_WORD} "), rook.actor),
    )
    .await;
    push(&world, my_connection).await;
    push(&world, rooks_connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 1, "only the agent was mentioned");
    assert!(signed_with(&events[0].0, &events[0].2, &secret(3)));
    assert!(!events[0].2.contains(SECRET_WORD), "ids only");

    post(
        &world,
        &grace.browser,
        &general,
        "acting-mention-owner",
        mention("and you ", laptop.person),
    )
    .await;
    push(&world, my_connection).await;
    push(&world, rooks_connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 2, "only the person was mentioned");
    assert!(signed_with(&events[1].0, &events[1].2, &secret(2)));

    // The agent is unbound: its subscription stops at the next push, and
    // the person's goes on.
    let (status, unbound) = bind("connected_app_agent_remove").await;
    assert_eq!(status, StatusCode::OK, "{unbound}");
    post(
        &world,
        &grace.browser,
        &general,
        "acting-mention-rook-again",
        mention("still there? ", rook.actor),
    )
    .await;
    post(
        &world,
        &grace.browser,
        &general,
        "acting-mention-owner-again",
        mention("and you again ", laptop.person),
    )
    .await;
    push(&world, rooks_connection).await;
    push(&world, my_connection).await;
    let events = receiver.events();
    assert_eq!(events.len(), 3, "nothing more for the agent");
    assert!(signed_with(&events[2].0, &events[2].2, &secret(2)));
    let state =
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_connections WHERE id = $1")
            .bind(rooks_connection)
            .fetch_one(world.pool())
            .await
            .expect("state");
    assert_eq!(state, "push_disabled");

    // Bound again, the app subscribes again. It is the same subscription,
    // now standing on the binding's new credential: it hears what comes
    // from here on, and not what came while it could not act as the agent.
    // Something was still waiting to be pushed when it stopped.
    let waiting = sqlx::query(
        "UPDATE deliveries SET state = 'pending', next_attempt_at = now(), lease_until = NULL \
         WHERE connection_id = $1",
    )
    .bind(rooks_connection)
    .execute(world.pool())
    .await
    .expect("a delivery left waiting");
    assert!(waiting.rows_affected() > 0);
    let (status, rebound) = bind("connected_app_agent_add").await;
    assert_eq!(status, StatusCode::OK, "{rebound}");
    let again = id_of(&subscribe(json!({ "actAs": "rook" }), "/other", 3).await);
    assert_eq!(again, rooks, "the same subscription, renewed");
    post(
        &world,
        &grace.browser,
        &general,
        "acting-mention-rook-back",
        mention("welcome back ", rook.actor),
    )
    .await;
    push(&world, rooks_connection).await;
    let events = receiver.events();
    assert_eq!(
        events.len(),
        4,
        "one push, for the mention after it was bound again"
    );
    assert!(signed_with(&events[3].0, &events[3].2, &secret(3)));
    let state =
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_connections WHERE id = $1")
            .bind(rooks_connection)
            .fetch_one(world.pool())
            .await
            .expect("state");
    assert_eq!(state, "active");
    let waiting = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM deliveries WHERE connection_id = $1 AND state = 'pending'",
    )
    .bind(rooks_connection)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(
        waiting, 0,
        "what waited for the old credential was given up"
    );
}

async fn grant_of(world: &Workspace, connection: Uuid) -> Uuid {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT via_grant_id FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("connection")
    .expect("a grant")
}
