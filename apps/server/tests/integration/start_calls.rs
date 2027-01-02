//! AWD-273: a connection can wake what it tells with a start call, for a
//! service that starts work when it gets an authenticated POST. Where a bug
//! would be silent and costly: the secret is kept encrypted and never comes
//! back, it is never sent to an address it wasn't given for, the call
//! carries ids and no text, and only what names the account outright wakes
//! it (each call usually starts something that costs).

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{
    app::{initialize, send, tool},
    callers::{Call, Caller},
    world::{Workspace, WorldBuilder},
};

/// Text no call may carry.
const SECRET_WORD: &str = "pangolin";
/// The receiver's secret, as its owner pastes it.
pub(super) const TOKEN: &str = "tok_start_7f3a9c";

pub(super) type Received = Arc<Mutex<Vec<(HeaderMap, String)>>>;

/// A receiver on this machine that keeps what it is sent and answers
/// `answer` (with `Retry-After` when given). Returns its origin.
pub(super) async fn receiver(
    answer: StatusCode,
    retry_after: Option<&'static str>,
) -> (String, Received) {
    let received = Received::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("address"));
    let sink = Arc::clone(&received);
    tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/start",
            axum::routing::post(move |headers: HeaderMap, body: String| {
                let sink = Arc::clone(&sink);
                async move {
                    sink.lock().expect("lock").push((headers, body));
                    let mut response = axum::response::Response::new(axum::body::Body::empty());
                    *response.status_mut() = answer;
                    if let Some(seconds) = retry_after {
                        response
                            .headers_mut()
                            .insert("retry-after", axum::http::HeaderValue::from_static(seconds));
                    }
                    response
                }
            }),
        );
        axum::serve(listener, app).await.expect("serve");
    });
    (origin, received)
}

pub(super) fn mention(text: &str, actor: Uuid) -> Value {
    json!({ "version": 1, "nodes": [
        { "type": "text", "text": text },
        { "type": "mention", "actorId": actor }
    ]})
}

pub(super) async fn post(world: &Workspace, conversation: &str, key: &str, content: Value) {
    let (status, sent) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(key),
            json!({ "content": content }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
}

pub(super) async fn channel(world: &Workspace, name: &str) -> String {
    let (status, made) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{}/channels", world.project("WORK")),
            Some(&format!("channel-{name}")),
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

/// One operation as the workspace's owner; its status and answer.
pub(super) async fn owner_op(world: &Workspace, name: &str, input: Value) -> (StatusCode, Value) {
    send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{name}", world.organization),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

/// Points a connection at the local receiver, which only an origin the
/// operator trusts reaches, and returns a state that trusts it.
pub(super) async fn point_at(
    world: &Workspace,
    connection: Uuid,
    origin: &str,
) -> agent_workspace_server::AppState {
    sqlx::query("UPDATE agent_connections SET webhook_url = $2 WHERE id = $1")
        .bind(connection)
        .bind(format!("{origin}/start"))
        .execute(world.pool())
        .await
        .expect("local receiver");
    let mut config = (*world.state.config).clone();
    config.webhook_trusted_origins = vec![origin.to_owned()];
    agent_workspace_server::AppState {
        config: Arc::new(config),
        ..world.state.clone()
    }
}

pub(super) async fn push(
    state: &agent_workspace_server::AppState,
    world: &Workspace,
    connection: Uuid,
) {
    agent_workspace_server::events::catch_up(world.pool())
        .await
        .expect("sequence events");
    agent_workspace_server::tenancy::system(
        "events.log",
        agent_workspace_server::delivery::push::push(state, connection),
    )
    .await
    .expect("push");
}

/// A start call for `account`, made by the owner; its answer.
pub(super) async fn start_call_for(world: &Workspace, account: Uuid) -> Value {
    let (status, made) = owner_op(
        world,
        "connection_create",
        json!({
            "account": account,
            "name": "Builder",
            "webhookUrl": "https://start.example.test/run",
            "startCall": {
                "secret": TOKEN,
                "headers": { "X-Api-Version": "2026-10-21" },
            },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["value"].clone()
}

pub(super) fn id_of(written: &Value) -> Uuid {
    written["connection"]["id"]
        .as_str()
        .expect("connection")
        .parse()
        .expect("UUID")
}

#[tokio::test]
async fn a_start_call_sends_its_secret_in_a_header_and_ids_only() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("start_call_push")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, received) = receiver(StatusCode::OK, None).await;

    let written = start_call_for(&world, rook.actor).await;
    let connection = id_of(&written);
    // What comes back says how the call is made and never its secret.
    assert_eq!(written["connection"]["webhookShape"], "call", "{written}");
    assert_eq!(
        written["connection"]["startCall"],
        json!({ "authHeader": "authorization", "headers": { "x-api-version": "2026-10-21" } }),
        "{written}"
    );
    assert!(written.get("webhookSecret").is_none(), "{written}");
    assert!(!written.to_string().contains(TOKEN), "{written}");
    // Left to itself, it hears every request its account is asked and a
    // task given to it: the account's own settings decide what it is asked.
    assert_eq!(
        written["connection"]["subscriptions"][0]["reasons"],
        json!(["reply_required", "reply_welcome", "assigned"]),
        "{written}"
    );
    // The secret is in no column of the connection.
    let row = sqlx::query_scalar::<_, String>(
        "SELECT row_to_json(c)::text FROM agent_connections c WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("row");
    assert!(!row.contains(TOKEN), "{row}");

    // The header changes and the kept secret follows it: under a header of
    // its own it is sent as it was given, with no scheme added.
    let (status, moved) = owner_op(
        &world,
        "connection_update",
        json!({ "connectionId": connection, "startCall": { "authHeader": "X-Api-Key" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(
        moved["value"]["connection"]["startCall"]["authHeader"], "x-api-key",
        "{moved}"
    );

    // Narrowed to mentions, it isn't called for the reply a mention asks
    // for as well.
    let (status, narrowed) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{ "reasons": ["mentioned"] }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{narrowed}");
    let (_, unknown) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{ "reasons": ["whenever"] }],
        }),
    )
    .await;
    assert_eq!(unknown["outcome"], "invalid_request", "{unknown}");

    let state = point_at(&world, connection, &origin).await;
    let general = channel(&world, "general").await;
    // Two mentions before the pusher runs: one call carries both.
    for key in ["call-1", "call-2"] {
        post(
            &world,
            &general,
            key,
            mention(&format!("{SECRET_WORD} for "), rook.actor),
        )
        .await;
    }
    push(&state, &world, connection).await;

    let calls = received.lock().expect("lock").clone();
    assert_eq!(calls.len(), 1, "one call for what came together: {calls:?}");
    let (headers, body) = &calls[0];
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(header("x-api-key"), TOKEN);
    assert!(headers.get("authorization").is_none(), "{headers:?}");
    assert_eq!(header("x-api-version"), "2026-10-21");
    assert_eq!(header("content-type"), "application/json");
    // Not a signed webhook: the receiver knows the caller by the secret.
    assert!(headers.get("webhook-signature").is_none(), "{headers:?}");
    let body: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(
        body.as_object().map(|fields| fields.len()),
        Some(1),
        "the body is the text alone: {body}"
    );
    let text = body["text"].as_str().expect("text");
    assert!(!text.contains(SECRET_WORD), "ids only: {text}");
    let events: Value = serde_json::from_str(text).expect("the text is JSON");
    let events = events["events"].as_array().expect("events").clone();
    let heard = events
        .iter()
        .map(|event| {
            (
                event["type"].as_str().unwrap_or_default(),
                event["reason"].as_str().unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(heard, [("message.mentioned", "mentioned"); 2], "{events:?}");
    for event in &events {
        assert_eq!(event["recipient"]["accountId"], rook.actor.to_string());
    }
    // The reply those mentions ask for didn't go in the call, though Rook's
    // own reads still hear it.
    let (_, page) = rook
        .call(
            &world.app,
            Call::Tool {
                name: "event_list",
                arguments: json!({}),
            },
        )
        .await;
    assert!(
        page["value"]["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|event| event["type"] == "reply.requested"),
        "{page}"
    );
    let delivered = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM deliveries WHERE connection_id = $1 AND state = 'delivered'",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("deliveries");
    assert_eq!(delivered, 2);

    // Listing it later shows no secret either.
    let (_, listed) = owner_op(&world, "connection_list", json!({ "account": rook.actor })).await;
    assert!(!listed.to_string().contains(TOKEN), "{listed}");
    world.finish().await;
}

/// Assigns a task through the same operation a person uses in the workspace.
pub(super) async fn assign(world: &Workspace, project: &str, account: Uuid, title: &str) -> String {
    let (status, made) = owner_op(
        world,
        "task_create",
        json!({
            "projectId": world.project(project),
            "title": title,
            "assignee": account,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["value"]["workItemId"]
        .as_str()
        .expect("task")
        .to_owned()
}

#[tokio::test]
async fn a_start_call_hears_addressed_events_only_where_it_asked() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .build("start_call_scope")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook).await);
    let selected_channel = channel(&world, "selected").await;
    let other_channel = channel(&world, "other").await;
    let (status, dm) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": rook }),
        ),
    )
    .await;
    assert!(status.is_success(), "{dm}");
    let dm = dm["conversation"]["id"].as_str().expect("DM");
    let (status, scoped) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [
                {
                    "kinds": ["task.assigned"],
                    "reasons": ["assigned"],
                    "workspaceIds": [world.organization],
                    "spaceIds": [world.project("WORK")],
                    "includesDms": false,
                },
                {
                    "kinds": ["message.mentioned"],
                    "reasons": ["mentioned"],
                    "conversationIds": [selected_channel],
                },
                {
                    "kinds": ["reply.requested"],
                    "reasons": ["reply_required"],
                    "conversationIds": [dm],
                },
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let state = point_at(&world, connection, &origin).await;
    let assigned = assign(&world, "WORK", rook, "In scope").await;
    let other = assign(&world, "MORE", rook, "Outside scope").await;
    post(&world, &selected_channel, "selected", mention("For ", rook)).await;
    post(&world, &other_channel, "other", mention("For ", rook)).await;
    post(&world, dm, "dm", mention("For ", rook)).await;
    push(&state, &world, connection).await;

    let calls = received.lock().expect("lock").clone();
    let events = calls
        .iter()
        .flat_map(|(_, body)| {
            let body: Value = serde_json::from_str(body).expect("call JSON");
            let text: Value =
                serde_json::from_str(body["text"].as_str().expect("text")).expect("events JSON");
            text["events"].as_array().expect("events").clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 3, "{events:?}");
    assert!(events.iter().any(|event| {
        event["type"] == "task.assigned" && event["data"]["thing"]["id"] == assigned
    }));
    assert!(
        !events
            .iter()
            .any(|event| event["data"]["thing"]["id"] == other)
    );
    assert!(events.iter().any(|event| {
        event["type"] == "message.mentioned" && event["data"]["conversationId"] == selected_channel
    }));
    assert!(events.iter().any(|event| {
        event["type"] == "reply.requested"
            && event["reason"] == "reply_required"
            && event["data"]["conversationId"] == dm
    }));
    world.finish().await;
}

async fn direct_dm(world: &Workspace, account: Uuid) -> String {
    let (status, dm) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": account }),
        ),
    )
    .await;
    assert!(status.is_success(), "{dm}");
    dm["conversation"]["id"].as_str().expect("DM").to_owned()
}

async fn thread(world: &Workspace, conversation: &str) -> String {
    let (status, made) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/threads"),
            Some(&format!("thread-{conversation}")),
            json!({ "name": "Follow up" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made["conversation"]["id"]
        .as_str()
        .expect("thread")
        .to_owned()
}

#[tokio::test]
async fn a_start_call_can_exclude_dms_groups_and_their_threads() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .private_group("group", &["lena", "rook"])
        .build("start_call_without_direct")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook).await);
    let (status, scoped) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "kinds": ["message.mentioned", "reply.requested"],
                "reasons": ["mentioned", "reply_required"],
                "includesDms": false,
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let state = point_at(&world, connection, &origin).await;
    let dm = direct_dm(&world, rook).await;
    let group = &world.conversations["group"];
    let dm_thread = thread(&world, &dm).await;
    let group_thread = thread(&world, group).await;
    let channel = channel(&world, "team").await;
    for (key, conversation) in [
        ("direct", &dm),
        ("direct-thread", &dm_thread),
        ("group", group),
        ("group-thread", &group_thread),
        ("channel", &channel),
    ] {
        post(&world, conversation, key, mention("Check in ", rook)).await;
    }
    push(&state, &world, connection).await;

    let calls = received.lock().expect("lock").clone();
    let events = calls
        .iter()
        .flat_map(|(_, body)| {
            let body: Value = serde_json::from_str(body).expect("call JSON");
            let text: Value =
                serde_json::from_str(body["text"].as_str().expect("text")).expect("events JSON");
            text["events"].as_array().expect("events").clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(
        events
            .iter()
            .all(|event| event["data"]["conversationId"] == channel)
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "message.mentioned")
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "reply.requested")
    );
    world.finish().await;
}

#[tokio::test]
async fn a_start_call_does_not_retry_a_direct_thread_after_dms_are_disabled() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("start_call_retry_without_direct")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::SERVICE_UNAVAILABLE, None).await;
    let connection = id_of(&start_call_for(&world, rook).await);
    let state = point_at(&world, connection, &origin).await;
    let subscription = |includes_dms| {
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "kinds": ["message.mentioned"],
                "reasons": ["mentioned"],
                "includesDms": includes_dms,
            }],
        })
    };
    let (status, scoped) = owner_op(&world, "connection_update", subscription(true)).await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let dm = direct_dm(&world, rook).await;
    let thread = thread(&world, &dm).await;
    post(&world, &thread, "direct-thread", mention("Check in ", rook)).await;
    push(&state, &world, connection).await;
    assert_eq!(received.lock().expect("lock").len(), 1);

    let (status, scoped) = owner_op(&world, "connection_update", subscription(false)).await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let made_due = sqlx::query(
        "UPDATE deliveries SET next_attempt_at = now() WHERE connection_id = $1 AND state = 'pending'",
    )
    .bind(connection)
    .execute(world.pool())
    .await
    .expect("make retry due");
    assert_eq!(made_due.rows_affected(), 1);
    push(&state, &world, connection).await;
    assert_eq!(received.lock().expect("lock").len(), 1, "no second call");
    let state_now = sqlx::query_scalar::<_, String>(
        "SELECT state FROM deliveries WHERE connection_id = $1 AND event_type = 'message.mentioned'",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("direct delivery state");
    assert_eq!(state_now, "skipped");
    world.finish().await;
}

#[tokio::test]
async fn a_start_call_does_not_retry_an_assignment_outside_its_new_scope() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .build("start_call_retry_scope")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::SERVICE_UNAVAILABLE, None).await;
    let connection = id_of(&start_call_for(&world, rook).await);
    let state = point_at(&world, connection, &origin).await;
    // Assigned tasks start a call only where they were asked for.
    let (status, heard) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "spaceIds": [world.project("WORK")],
                "kinds": ["task.assigned"],
                "reasons": ["assigned"],
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{heard}");
    assign(&world, "WORK", rook, "Originally in scope").await;
    push(&state, &world, connection).await;
    assert_eq!(received.lock().expect("lock").len(), 1);

    let (status, scoped) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "spaceIds": [world.project("MORE")],
                "kinds": ["task.assigned"],
                "reasons": ["assigned"],
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let made_due = sqlx::query(
        "UPDATE deliveries SET next_attempt_at = now() WHERE connection_id = $1 AND state = 'pending'",
    )
    .bind(connection)
    .execute(world.pool())
    .await
    .expect("make retry due");
    assert_eq!(made_due.rows_affected(), 1);
    push(&state, &world, connection).await;
    assert_eq!(received.lock().expect("lock").len(), 1, "no second call");
    let state_now = sqlx::query_scalar::<_, String>(
        "SELECT state FROM deliveries WHERE connection_id = $1 AND event_type = 'task.assigned'",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("assignment delivery state");
    assert_eq!(state_now, "skipped");
    world.finish().await;
}

#[tokio::test]
async fn a_kept_secret_is_never_sent_to_a_new_address() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("start_call_address")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let written = start_call_for(&world, rook.actor).await;
    let connection = id_of(&written);
    let secrets = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM connection_signing_secrets WHERE connection_id = $1",
        )
        .bind(connection)
        .fetch_one(world.pool())
        .await
        .expect("secrets")
    };
    assert_eq!(secrets().await, 1);

    // Someone who manages the connection but never knew the secret can't
    // have it sent somewhere of their own: a new address needs it again.
    let (_, refused) = owner_op(
        &world,
        "connection_update",
        json!({ "connectionId": connection, "webhookUrl": "https://elsewhere.example.test/take" }),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert_eq!(refused["field"], "startCall.secret", "{refused}");
    let address = sqlx::query_scalar::<_, Option<String>>(
        "SELECT webhook_url FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("address");
    assert_eq!(address.as_deref(), Some("https://start.example.test/run"));

    // The same address again keeps the secret (this is how stopped pushes
    // are turned back on), and so does a change of its plain headers.
    let (status, same) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "webhookUrl": "https://start.example.test/run",
            "startCall": { "headers": { "x-api-version": "2027-01-01" } },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{same}");
    assert_eq!(
        same["value"]["connection"]["startCall"]["headers"]["x-api-version"], "2027-01-01",
        "{same}"
    );
    assert_eq!(secrets().await, 1);

    // With the secret, the address moves, and the old secret is gone.
    let (status, moved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "webhookUrl": "https://elsewhere.example.test/run",
            "startCall": { "secret": "Token other" },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(secrets().await, 1);

    // A start call has no signing secret to rotate.
    let (_, no_rotate) = owner_op(
        &world,
        "connection_secret_rotate",
        json!({ "connectionId": connection }),
    )
    .await;
    assert_eq!(no_rotate["outcome"], "invalid_request", "{no_rotate}");

    // A header can't smuggle a second line, and can't be one the call sets.
    for headers in [
        json!({ "x-one": "a\r\nx-two: b" }),
        json!({ "content-type": "text/plain" }),
        json!({ "authorization": "Bearer other" }),
    ] {
        let (_, bad) = owner_op(
            &world,
            "connection_update",
            json!({ "connectionId": connection, "startCall": { "headers": headers } }),
        )
        .await;
        assert_eq!(bad["outcome"], "invalid_request", "{bad}");
        assert_eq!(bad["field"], "startCall.headers", "{bad}");
    }

    // Back to signed posts: a signing secret is made and shown once, and
    // the call's secret is deleted with its headers.
    let (status, signed) = owner_op(
        &world,
        "connection_update",
        json!({ "connectionId": connection, "webhookShape": "signed" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{signed}");
    assert_eq!(signed["value"]["connection"]["webhookShape"], "signed");
    assert!(signed["value"]["connection"].get("startCall").is_none());
    assert!(
        signed["value"]["webhookSecret"]
            .as_str()
            .is_some_and(|secret| secret.starts_with("whsec_")),
        "{signed}"
    );
    assert_eq!(secrets().await, 1);

    world.finish().await;
}

#[tokio::test]
async fn a_rate_limited_call_waits_as_long_as_it_was_asked_to() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("start_call_limit")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, received) = receiver(StatusCode::TOO_MANY_REQUESTS, Some("1200")).await;
    let written = start_call_for(&world, rook.actor).await;
    let connection = id_of(&written);
    // To a header of its own and back: the kept secret is shaped for the
    // header it goes in when it is sent.
    for header in ["x-api-key", "authorization"] {
        let (status, changed) = owner_op(
            &world,
            "connection_update",
            json!({ "connectionId": connection, "startCall": { "authHeader": header } }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{changed}");
    }
    let state = point_at(&world, connection, &origin).await;
    let general = channel(&world, "general").await;
    post(&world, &general, "limited-1", mention("for ", rook.actor)).await;
    push(&state, &world, connection).await;

    {
        let calls = received.lock().expect("lock");
        assert_eq!(calls.len(), 1);
        // A bare token under Authorization goes as a Bearer token.
        assert_eq!(
            calls[0]
                .0
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some(format!("Bearer {TOKEN}").as_str())
        );
    }
    let (state_now, wait, error) = sqlx::query_as::<_, (String, f64, Option<String>)>(
        "SELECT state, extract(epoch FROM next_attempt_at - now())::float8, last_error \
         FROM deliveries WHERE connection_id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("delivery");
    assert_eq!(state_now, "pending");
    // The schedule alone would try again in five seconds.
    assert!((1_100.0..=1_200.0).contains(&wait), "waits {wait} s");
    assert_eq!(
        error.as_deref(),
        Some("the receiver answered the call with an error status")
    );

    // The limit is the receiver's, not one call's: what comes next waits
    // with it, spends no attempt, and one failed call counts once against
    // the receiver however many events it carried.
    post(
        &world,
        &general,
        "limited-2",
        mention("again for ", rook.actor),
    )
    .await;
    push(&state, &world, connection).await;
    assert_eq!(received.lock().expect("lock").len(), 1);
    let (failures, waiting) = sqlx::query_as::<_, (i32, bool)>(
        "SELECT consecutive_failures, push_wait_until > now() + interval '1000 seconds'          FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("connection");
    assert_eq!(failures, 1);
    assert!(waiting);
    let untried = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM deliveries          WHERE connection_id = $1 AND state = 'pending' AND attempts = 0",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("deliveries");
    assert!(untried >= 1, "what came during the wait is still to send");

    // Saving the call again (its owner fixed the receiver) ends the wait.
    let (status, saved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "webhookUrl": "https://start.example.test/run",
            "startCall": { "secret": TOKEN },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let waiting = sqlx::query_scalar::<_, bool>(
        "SELECT push_wait_until IS NOT NULL FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("connection");
    assert!(!waiting);

    // A wait belongs to the receiver that asked for it: pointing the
    // connection somewhere else as a signed webhook ends it too.
    sqlx::query(
        "UPDATE agent_connections SET push_wait_until = now() + interval '1 hour' WHERE id = $1",
    )
    .bind(connection)
    .execute(world.pool())
    .await
    .expect("a wait");
    let (status, signed) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "webhookShape": "signed",
            "webhookUrl": "https://hooks.example.test/in",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{signed}");
    let waiting = sqlx::query_scalar::<_, bool>(
        "SELECT push_wait_until IS NOT NULL FROM agent_connections WHERE id = $1",
    )
    .bind(connection)
    .fetch_one(world.pool())
    .await
    .expect("connection");
    assert!(!waiting);
    world.finish().await;
}

/// What the workspace says about where an account runs.
async fn runs_on(world: &Workspace, account: Uuid) -> Value {
    let (status, settings) =
        owner_op(world, "agent_settings_get", json!({ "agent": account })).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    settings["value"]["runsOn"].clone()
}

/// AWD-384: an app that only runs when it's called is set up once a call has
/// started it and it answered, not when it answered while someone was
/// talking to it there.
#[tokio::test]
async fn an_app_that_runs_when_called_is_set_up_when_a_call_started_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("start_call_app")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    assert!(runs_on(&world, rook.actor).await.get("startCall").is_none());

    let (status, moved) = owner_op(
        &world,
        "agent_place_set",
        json!({ "agent": rook.actor, "setup": { "app": "grok_bot" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let url = moved["value"]["link"]["url"].as_str().expect("link");
    let path = &url[url.find("/connect/agent/").expect("link path")..];
    // Said before it ever signed in, so the page can ask for the call.
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["kind"], "nothing", "{on}");
    assert_eq!(on["startCall"]["set"], false, "{on}");

    let response = world
        .app
        .clone()
        .oneshot(
            axum::http::Request::get(path)
                .body(axum::body::Body::empty())
                .expect("request"),
        )
        .await
        .expect("page");
    let page = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let page = String::from_utf8(page.to_vec()).expect("text");
    let token = page
        .split("Authorization: Bearer ")
        .nth(1)
        .and_then(|rest| rest.split('`').next())
        .expect("token")
        .to_owned();
    assert!(
        page.contains(&format!("actAs \"{}\"", rook.actor)),
        "{page}"
    );

    // It connects and answers a hello: someone had it open.
    let session = initialize(&world.app, &token).await.expect("signed in");
    let hello = json!({ "agent": rook.actor });
    let (status, asked) = owner_op(&world, "agent_hello_ask", hello.clone()).await;
    assert!(status.is_success(), "{asked}");
    answer_all(&world, &token, &session).await;
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["kind"], "app", "{on}");
    assert!(on["helloAnsweredAt"].is_string(), "{on}");
    assert_eq!(on["startCall"]["proven"], false, "{on}");
    let (_, check) = owner_op(
        &world,
        "agent_connection_get",
        json!({ "agent": rook.actor }),
    )
    .await;
    assert_eq!(check["value"]["state"], "problem", "{check}");

    // A hello it never picked up, from before anything could call it,
    // doesn't keep the next one from calling it.
    let (status, asked) = owner_op(&world, "agent_hello_ask", hello.clone()).await;
    assert!(status.is_success(), "{asked}");

    // A call that is refused proves nothing, and says why.
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    let (refusing, _) = receiver(StatusCode::UNAUTHORIZED, None).await;
    let state = point_at(&world, connection, &refusing).await;
    let (status, asked) = owner_op(&world, "agent_hello_ask", hello.clone()).await;
    assert!(status.is_success(), "{asked}");
    push(&state, &world, connection).await;
    answer_all(&world, &token, &session).await;
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["startCall"]["set"], true, "{on}");
    assert_eq!(on["startCall"]["proven"], false, "{on}");
    assert!(
        on["startCall"]["problem"]
            .as_str()
            .is_some_and(|problem| problem.contains("refused")),
        "{on}"
    );

    // Called, and then it answered.
    let (answering, received) = receiver(StatusCode::OK, None).await;
    let state = point_at(&world, connection, &answering).await;
    sqlx::query("UPDATE agent_connections SET push_wait_until = NULL WHERE id = $1")
        .bind(connection)
        .execute(world.pool())
        .await
        .expect("no waiting");
    sqlx::query("UPDATE deliveries SET next_attempt_at = now() WHERE connection_id = $1")
        .bind(connection)
        .execute(world.pool())
        .await
        .expect("no waiting");
    // Someone using the app answered first, and the call that went through
    // after it got nothing back.
    let (status, asked) = owner_op(&world, "agent_hello_ask", hello.clone()).await;
    assert!(status.is_success(), "{asked}");
    answer_all(&world, &token, &session).await;
    let dm = asked["value"]["conversationId"].as_str().expect("DM");
    let more = json!({ "version": 1, "nodes": [{ "type": "text", "text": "And now?" }] });
    post(&world, dm, "after-hello", more).await;
    push(&state, &world, connection).await;
    assert!(!received.lock().expect("lock").is_empty());
    let on = runs_on(&world, rook.actor).await;
    assert!(on["helloAnsweredAt"].is_string(), "{on}");
    assert!(on["startCall"].get("problem").is_none(), "{on}");
    assert_eq!(on["startCall"]["proven"], false, "{on}");

    let (status, asked) = owner_op(&world, "agent_hello_ask", hello).await;
    assert!(status.is_success(), "{asked}");
    push(&state, &world, connection).await;
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["startCall"]["proven"], false, "not answered yet: {on}");
    answer_all(&world, &token, &session).await;
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["startCall"]["proven"], true, "{on}");

    // Another address: what the old one proved doesn't count for it, not
    // even once it has taken a call nobody answered.
    let (status, changed) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "webhookUrl": "https://elsewhere.example.test/run",
            "startCall": { "secret": TOKEN },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let (elsewhere, received) = receiver(StatusCode::OK, None).await;
    let state = point_at(&world, connection, &elsewhere).await;
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["startCall"]["proven"], false, "{on}");
    let more = json!({ "version": 1, "nodes": [{ "type": "text", "text": "Still there?" }] });
    post(&world, dm, "after-move", more).await;
    push(&state, &world, connection).await;
    assert!(!received.lock().expect("lock").is_empty());
    let on = runs_on(&world, rook.actor).await;
    assert_eq!(on["startCall"]["proven"], false, "{on}");
    world.finish().await;
}

/// Answers what waits for whoever `token` signs in, one at a time: an answer
/// in a conversation can settle the others waiting there.
async fn answer_all(world: &Workspace, token: &str, session: &str) {
    let mut answered = 0;
    loop {
        let inbox = tool(&world.app, token, session, "inbox_list", json!({})).await;
        let Some(request) = inbox["value"]["requests"][0]["requestId"].as_str() else {
            assert!(answered > 0, "{inbox}");
            return;
        };
        let claim = tool(
            &world.app,
            token,
            session,
            "reply_claim",
            json!({ "requestId": request }),
        )
        .await;
        let sent = tool(
            &world.app,
            token,
            session,
            "reply_send",
            json!({
                "requestId": request,
                "generation": claim["value"]["request"]["generation"],
                "text": "Hello!",
            }),
        )
        .await;
        assert_eq!(sent["outcome"], "ok", "{claim} {sent}");
        answered += 1;
    }
}
