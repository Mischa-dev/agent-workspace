//! K2.3: the generated edges. The kernel's test operations, called through
//! the v2 route (a browser session with CSRF, and a bearer), MCP and an
//! automation rule, give the same envelope and leave one audit row each
//! saying which edge they came by. The route's workspace must be where the
//! target is; a caller reaching two workspaces names one, by argument or by
//! the MCP alias path, and the two can't disagree; a viewer's tool list
//! leaves out what they can't do; a request with both a cookie and a bearer
//! is refused.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use agent_workspace_server::ops::registry::register_for_tests;

use super::{
    agent_interface::{connect_app, initialize, send, tool},
    mcp_admin::{create_project, setup},
    ops_kernel::{add_echo, scratch_table},
};

fn bearer(token: &str, method: &str, uri: &str, key: Option<&str>, body: &Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    builder
        .body(Body::from(serde_json::to_vec(body).expect("body")))
        .expect("request")
}

/// One MCP request at `path`, answered as JSON (status, body).
async fn rpc(
    app: &axum::Router,
    token: &str,
    path: &str,
    session: &str,
    payload: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header(header::HOST, "127.0.0.1")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header(header::CONTENT_TYPE, "application/json")
                .header("mcp-session-id", session)
                .header("mcp-protocol-version", "2025-06-18")
                .body(Body::from(serde_json::to_vec(&payload).expect("JSON")))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    (status, serde_json::from_str(json).unwrap_or(Value::Null))
}

async fn call_at(
    app: &axum::Router,
    token: &str,
    path: &str,
    session: &str,
    name: &str,
    arguments: Value,
) -> Value {
    let (status, reply) = rpc(
        app,
        token,
        path,
        session,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": name, "arguments": crate::support::app::agent_names(arguments) }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    reply
        .pointer("/result/structuredContent")
        .cloned()
        .unwrap_or_else(|| panic!("no structured content: {reply}"))
}

async fn tool_names(app: &axum::Router, token: &str) -> Vec<String> {
    let session = initialize(app, token).await.expect("MCP session");
    // Every tool the caller can use, not the short list (AWD-227).
    let (status, reply) = rpc(
        app,
        token,
        "/api/v1/mcp?tools=all",
        &session,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    reply["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn every_edge_runs_the_same_operation() {
    let Some(setup) = setup("k2_ops_edges").await else {
        return;
    };
    register_for_tests(add_echo);
    scratch_table(&setup.pool).await;
    let app = &setup.app;
    let space = create_project(&setup, "EDG", "Edges").await;
    let workspace = setup.organization_id;
    let slug: String = sqlx::query_scalar("SELECT slug FROM organizations WHERE id = $1")
        .bind(workspace)
        .fetch_one(&setup.pool)
        .await
        .expect("slug");
    let route = format!("/api/v2/w/{workspace}/ops/echo_create");

    // The web app: a session with CSRF, by the workspace's id or slug.
    let (status, web) = send(
        app,
        setup.browser.request(
            "POST",
            &route,
            Some("web-1"),
            json!({ "space": space, "text": "web" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{web}");
    assert_eq!(web["outcome"], "ok", "{web}");
    assert_eq!(web["value"]["text"], "web");
    let (status, by_slug) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{slug}/ops/echo_create"),
            Some("web-2"),
            json!({ "space": space, "text": "web by slug" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{by_slug}");
    // A web write carries its request id.
    let (status, unkeyed) = send(
        app,
        setup.browser.request(
            "POST",
            &route,
            None,
            json!({ "space": space, "text": "no key" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{unkeyed}");
    assert_eq!(unkeyed["field"], "Idempotency-Key");

    // R52 from the browser: the same key and input replays, the same key
    // with other input conflicts, another key with the same input runs.
    let (_, replay) = send(
        app,
        setup.browser.request(
            "POST",
            &route,
            Some("web-1"),
            json!({ "space": space, "text": "web" }),
        ),
    )
    .await;
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["value"]["id"], web["value"]["id"]);
    let (status, reused) = send(
        app,
        setup.browser.request(
            "POST",
            &route,
            Some("web-1"),
            json!({ "space": space, "text": "other" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reused}");
    assert_eq!(reused["code"], "request_id_reused", "{reused}");
    let (_, fresh) = send(
        app,
        setup.browser.request(
            "POST",
            &route,
            Some("web-1-again"),
            json!({ "space": space, "text": "web" }),
        ),
    )
    .await;
    assert_eq!(fresh["outcome"], "ok", "{fresh}");
    assert_eq!(fresh["replayed"], false, "{fresh}");
    assert_ne!(fresh["value"]["id"], web["value"]["id"]);

    // A script: the same route with a bearer.
    let token = connect_app(app, &setup.browser, "Edge script", "full").await;
    let (status, api) = send(
        app,
        bearer(
            &token,
            "POST",
            &route,
            Some("api-1"),
            &json!({ "space": space, "text": "api" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{api}");
    assert_eq!(api["value"]["text"], "api");

    // A script's write on v2 carries a request id too.
    let (status, unkeyed_api) = send(
        app,
        bearer(
            &token,
            "POST",
            &route,
            None,
            &json!({ "space": space, "text": "api, no key" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{unkeyed_api}");
    assert_eq!(unkeyed_api["field"], "Idempotency-Key");

    // A cookie and a bearer together are refused.
    let mut both = setup.browser.request(
        "POST",
        &route,
        Some("both-1"),
        json!({ "space": space, "text": "both" }),
    );
    both.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().expect("header"),
    );
    let (status, refused) = send(app, both).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["field"], "authorization");

    // An agent's tool: the same operation over MCP, its answer matching the
    // tool's output schema.
    let session = initialize(app, &token).await.expect("MCP session");
    let mcp = tool(
        app,
        &token,
        &session,
        "echo_create",
        json!({ "space": space, "text": "mcp", "clientRequestId": "mcp-1" }),
    )
    .await;
    assert_eq!(mcp["outcome"], "ok", "{mcp}");
    assert_eq!(mcp["value"]["text"], "mcp");
    assert_eq!(mcp["requestId"], "mcp-1");

    // R52 over MCP: the same id and input replays, the same id with other
    // input conflicts; without an id a call runs once and says so, and an
    // identical second call is a second change.
    let mcp_again = tool(
        app,
        &token,
        &session,
        "echo_create",
        json!({ "space": space, "text": "mcp", "clientRequestId": "mcp-1" }),
    )
    .await;
    assert_eq!(mcp_again["replayed"], true, "{mcp_again}");
    assert_eq!(mcp_again["value"]["id"], mcp["value"]["id"]);
    let mcp_reused = tool(
        app,
        &token,
        &session,
        "echo_create",
        json!({ "space": space, "text": "other", "clientRequestId": "mcp-1" }),
    )
    .await;
    assert_eq!(mcp_reused["outcome"], "conflict", "{mcp_reused}");
    let mut unkeyed_ids = Vec::new();
    for _ in 0..2 {
        let once = tool(
            app,
            &token,
            &session,
            "echo_create",
            json!({ "space": space, "text": "mcp, no id" }),
        )
        .await;
        assert_eq!(once["outcome"], "ok", "{once}");
        assert_eq!(once["replaySafe"], false, "{once}");
        assert_eq!(once["replayed"], false, "{once}");
        unkeyed_ids.push(once["value"]["id"].clone());
    }
    assert_ne!(unkeyed_ids[0], unkeyed_ids[1]);
    assert_eq!(mcp["replaySafe"], true, "{mcp}");

    // An automation rule that runs it, run by hand.
    let (status, rule) = setup
        .browser
        .op(
            app,
            "automation_create",
            json!({
                "projectId": space,
                "name": "Echo",
                "trigger": {"kind": "task_created"},
                "actions": [{
                    "kind": "run_operation",
                    "operation": "echo_create",
                    "input": { "space": space, "text": "rule {{rule.name}}" }
                }],
            }),
        )
        .await;
    assert!(status.is_success(), "{status}: {rule}");
    let rule_id = rule["id"].as_str().expect("rule");
    let (status, run) = setup
        .browser
        .op(
            app,
            "automation_run_start",
            json!({ "projectId": space, "ruleId": rule_id }),
        )
        .await;
    assert!(status.is_success(), "{status}: {run}");
    let automated: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ops_kernel_echo WHERE text = 'rule Echo'")
            .fetch_one(&setup.pool)
            .await
            .expect("automated row");
    assert_eq!(automated, 1, "{run}");
    // A keyed try sent again finds the run it queued: the rule fires once.
    for replay in [false, true] {
        let (status, keyed) = super::support::app::send(
            app,
            setup.browser.request(
                "POST",
                "/api/v2/ops/automation_run_start",
                Some("try-rule-once"),
                json!({ "projectId": space, "ruleId": rule_id }),
            ),
        )
        .await;
        assert!(status.is_success(), "{status}: {keyed}");
        assert_eq!(keyed["replayed"], replay, "{keyed}");
        assert_eq!(keyed["replaySafe"], true, "{keyed}");
    }
    let automated: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ops_kernel_echo WHERE text = 'rule Echo'")
            .fetch_one(&setup.pool)
            .await
            .expect("automated rows");
    assert_eq!(automated, 2, "a keyed retry fires nothing more");
    // The same key for another rule is refused, not fired.
    let (status, second) = setup
        .browser
        .op(
            app,
            "automation_create",
            json!({
                "projectId": space,
                "name": "Echo again",
                "trigger": {"kind": "task_created"},
                "actions": [{
                    "kind": "run_operation",
                    "operation": "echo_create",
                    "input": { "space": space, "text": "rule {{rule.name}}" }
                }],
            }),
        )
        .await;
    assert!(status.is_success(), "{status}: {second}");
    let (status, reused) = super::support::app::send(
        app,
        setup.browser.request(
            "POST",
            "/api/v2/ops/automation_run_start",
            Some("try-rule-once"),
            json!({ "projectId": space, "ruleId": second["id"] }),
        ),
    )
    .await;
    assert_eq!(status.as_u16(), 409, "{reused}");
    let again: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ops_kernel_echo WHERE text LIKE 'rule Echo%'")
            .fetch_one(&setup.pool)
            .await
            .expect("automated rows");
    assert_eq!(again, 2, "a reused key fires no other rule");
    // An operation no rule may run is refused when the rule is saved.
    let (status, unknown) = setup
        .browser
        .op(
            app,
            "automation_create",
            json!({
                "projectId": space,
                "name": "Nothing",
                "trigger": {"kind": "task_created"},
                "actions": [{ "kind": "run_operation", "operation": "no_such_op", "input": {} }],
            }),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {unknown}");

    // One audit row per write, each naming its edge.
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT channel, request_id FROM audit_events WHERE action = 'echo_create' \
         ORDER BY occurred_at, id",
    )
    .fetch_all(&setup.pool)
    .await
    .expect("audit rows");
    let channels = rows
        .iter()
        .map(|(channel, _)| channel.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        channels,
        [
            "browser",
            "browser",
            "browser",
            "api",
            "mcp",
            "mcp",
            "mcp",
            // The rule tried by hand, then the keyed try (its retry fires nothing).
            "automation",
            "automation"
        ],
        "{rows:?}"
    );
    assert_eq!(rows[0].1.as_deref(), Some("web-1"));
    assert_eq!(rows[4].1.as_deref(), Some("mcp-1"));
    assert_eq!(rows[5].1, None, "{rows:?}");
    assert!(
        rows[7]
            .1
            .as_deref()
            .is_some_and(|id| id.starts_with("automation-")),
        "{rows:?}"
    );

    // A second workspace the owner is in.
    let other = Uuid::now_v7();
    let other_slug = format!("other-{}", other.simple());
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Other', $2)")
        .bind(other)
        .bind(&other_slug)
        .execute(&setup.pool)
        .await
        .expect("other workspace");
    let owner: Uuid = sqlx::query_scalar(
        "SELECT actor_id FROM organization_memberships WHERE organization_id = $1 AND role = 'owner'",
    )
    .bind(workspace)
    .fetch_one(&setup.pool)
    .await
    .expect("owner");
    sqlx::query(
        "INSERT INTO organization_memberships (organization_id, actor_id, role) VALUES ($1, $2, 'owner')",
    )
    .bind(other)
    .bind(owner)
    .execute(&setup.pool)
    .await
    .expect("owner joins");

    // The route's workspace must be where the target is.
    let (status, mismatch) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{other}/ops/echo_create"),
            Some("web-3"),
            json!({ "space": space, "text": "elsewhere" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{mismatch}");
    // An unknown workspace is not found either.
    let (status, _) = send(
        app,
        setup.browser.request(
            "POST",
            "/api/v2/w/no-such-workspace/ops/echo_create",
            Some("web-4"),
            json!({ "space": space, "text": "nowhere" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Reaching two workspaces, a call whose target doesn't say which must
    // name one.
    let unnamed = call_at(
        app,
        &token,
        "/api/v1/mcp",
        &session,
        "echo_note",
        json!({ "text": "where?" }),
    )
    .await;
    assert_eq!(unnamed["outcome"], "invalid_request", "{unnamed}");
    assert_eq!(unnamed["field"], "workspace");
    let named = call_at(
        app,
        &token,
        "/api/v1/mcp",
        &session,
        "echo_note",
        json!({ "text": "here", "workspace": slug }),
    )
    .await;
    assert_eq!(named["outcome"], "ok", "{named}");
    let aliased = call_at(
        app,
        &token,
        &format!("/api/v1/w/{other_slug}/mcp"),
        &session,
        "echo_note",
        json!({ "text": "there" }),
    )
    .await;
    assert_eq!(aliased["outcome"], "ok", "{aliased}");
    let workspaces: Vec<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM audit_events WHERE action = 'echo_note' ORDER BY occurred_at, id",
    )
    .fetch_all(&setup.pool)
    .await
    .expect("note rows");
    assert_eq!(workspaces, [workspace, other]);

    // The web app says which workspace is on screen with every call, so a
    // page that names none (as three did, #362) is never asked which: the
    // call acts there.
    let on_screen = |request_id: &'static str, input: Value, here: Option<&str>| {
        let mut request =
            setup
                .browser
                .request("POST", "/api/v2/ops/echo_note", Some(request_id), input);
        if let Some(here) = here {
            request
                .headers_mut()
                .insert("x-current-workspace", here.parse().expect("a header value"));
        }
        request
    };
    let (status, asked) = send(app, on_screen("web-5", json!({ "text": "where?" }), None)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{asked}");
    assert_eq!(asked["field"], "workspace", "{asked}");
    let (status, there) = send(
        app,
        on_screen("web-6", json!({ "text": "on screen" }), Some(&other_slug)),
    )
    .await;
    assert!(status.is_success(), "{status}: {there}");
    let acted_in: Uuid = sqlx::query_scalar(
        "SELECT organization_id FROM audit_events WHERE action = 'echo_note' \
         ORDER BY occurred_at DESC, id DESC LIMIT 1",
    )
    .fetch_one(&setup.pool)
    .await
    .expect("the note's row");
    assert_eq!(acted_in, other);
    // It names nothing: a workspace the caller isn't in doesn't let them in,
    // and a target elsewhere is still found where it is.
    let strangers = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Strangers', $2)")
        .bind(strangers)
        .bind(format!("strangers-{}", strangers.simple()))
        .execute(&setup.pool)
        .await
        .expect("a workspace the owner isn't in");
    let (status, refused) = send(
        app,
        on_screen(
            "web-7",
            json!({ "text": "not mine" }),
            Some(&strangers.to_string()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["field"], "workspace", "{refused}");
    let mut elsewhere = setup.browser.request(
        "POST",
        "/api/v2/ops/echo_create",
        Some("web-8"),
        json!({ "space": space, "text": "found where it is" }),
    );
    elsewhere.headers_mut().insert(
        "x-current-workspace",
        other_slug.parse().expect("a header value"),
    );
    let (status, found) = send(app, elsewhere).await;
    assert!(status.is_success(), "{status}: {found}");
    // A credential's own workspace comes before the one on screen: an app's
    // call that names none acts where the app was connected, whatever the
    // header says, and one that names the other workspace acts there. (The
    // receipt of a call on someone's own things is scoped to the workspace
    // the call acted in.)
    let acted_in = |key: &'static str| {
        sqlx::query_scalar::<_, String>("SELECT scope FROM idempotency_keys WHERE key = $1")
            .bind(key)
            .fetch_one(&setup.pool)
    };
    let mut hinted = bearer(
        &token,
        "POST",
        "/api/v2/ops/later_save",
        Some("api-home"),
        &json!({ "text": "Call the printer" }),
    );
    hinted.headers_mut().insert(
        "x-current-workspace",
        other_slug.parse().expect("a header value"),
    );
    let (status, saved) = send(app, hinted).await;
    assert!(status.is_success(), "{status}: {saved}");
    assert_eq!(
        acted_in("api-home").await.expect("its receipt"),
        format!("op.later_save.{}", workspace.simple())
    );
    let (status, saved) = send(
        app,
        bearer(
            &token,
            "POST",
            &format!("/api/v2/w/{other_slug}/ops/later_save"),
            Some("api-there"),
            &json!({ "text": "Call the binder" }),
        ),
    )
    .await;
    assert!(status.is_success(), "{status}: {saved}");
    assert_eq!(
        acted_in("api-there").await.expect("its receipt"),
        format!("op.later_save.{}", other.simple())
    );
    // Through the other workspace's path, neither an operation (a write)
    // nor a hand-written tool (a read) reaches this workspace's space;
    // through its own path it does.
    let (status, refused) = rpc(
        app,
        &token,
        &format!("/api/v1/w/{other_slug}/mcp"),
        &session,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "task_create", "arguments": { "spaceId": space, "title": "Elsewhere" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refused}");
    assert_eq!(
        refused["result"]["structuredContent"]["outcome"], "not_found",
        "{refused}"
    );
    let made: i64 = sqlx::query_scalar("SELECT count(*) FROM task_rows WHERE title = 'Elsewhere'")
        .fetch_one(&setup.pool)
        .await
        .expect("tasks");
    assert_eq!(made, 0);
    let (status, refused) = rpc(
        app,
        &token,
        &format!("/api/v1/w/{other_slug}/mcp"),
        &session,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "space_overview_get", "arguments": { "spaceId": "EDG" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refused}");
    assert_eq!(
        refused["result"]["structuredContent"]["outcome"], "not_found",
        "{refused}"
    );
    let (status, opened) = rpc(
        app,
        &token,
        &format!("/api/v1/w/{slug}/mcp"),
        &session,
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "space_overview_get", "arguments": { "spaceId": "EDG" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_ne!(opened["result"]["isError"], json!(true), "{opened}");
    // The alias path and the argument disagreeing is refused.
    let disagree = call_at(
        app,
        &token,
        &format!("/api/v1/w/{other_slug}/mcp"),
        &session,
        "echo_note",
        json!({ "text": "which?", "workspace": slug }),
    )
    .await;
    assert_eq!(disagree["outcome"], "invalid_request", "{disagree}");
    assert_eq!(disagree["field"], "workspace");
    // An alias for a workspace the credential doesn't reach is not found.
    let stranger = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Stranger', $2)")
        .bind(stranger)
        .bind(format!("stranger-{}", stranger.simple()))
        .execute(&setup.pool)
        .await
        .expect("stranger workspace");
    let (status, _) = rpc(
        app,
        &token,
        &format!("/api/v1/w/{stranger}/mcp"),
        &session,
        json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": { "name": "echo_note", "arguments": { "text": "x" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A viewer's tool list leaves out the write they can't make.
    assert!(
        tool_names(app, &token)
            .await
            .contains(&"echo_create".to_owned())
    );
    let (status, created) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/projects/{space}/external-agents"),
            None,
            json!({
                "connectionName": "Watcher",
                "displayName": "Watcher",
                "handle": "watcher",
                "role": "member",
                "scopes": ["read", "write", "events"]
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let viewer = created["oneTimeCredential"]["token"]
        .as_str()
        .expect("viewer token");
    assert!(
        tool_names(app, viewer)
            .await
            .contains(&"echo_create".to_owned())
    );
    // Its role becomes viewer; its credential can still write.
    let watcher: Uuid = created["connection"]["actorId"]
        .as_str()
        .expect("watcher")
        .parse()
        .expect("watcher id");
    let (status, readers) = setup
        .browser
        .op_in(
            app,
            workspace,
            "role_create",
            json!({"name": "Readers", "baseRole": "member", "permissions": ["tasks.view"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{readers}");
    let readers: Uuid = readers["id"]
        .as_str()
        .expect("role")
        .parse()
        .expect("role id");
    sqlx::query("UPDATE organization_memberships SET role_id = $2 WHERE actor_id = $1")
        .bind(watcher)
        .bind(readers)
        .execute(&setup.pool)
        .await
        .expect("workspace role");
    sqlx::query(
        "UPDATE project_memberships SET role = 'viewer', role_id = NULL WHERE actor_id = $1",
    )
    .bind(watcher)
    .execute(&setup.pool)
    .await
    .expect("viewer role");
    let listed = tool_names(app, viewer).await;
    assert!(!listed.is_empty());
    assert!(!listed.contains(&"echo_create".to_owned()), "{listed:?}");
}

/// K2.23: a retired old tool name runs nothing and says what to use instead,
/// on MCP and on the public API's v1 route, and isn't listed.
#[tokio::test]
async fn a_retired_name_says_what_to_use_instead() {
    let Some(setup) = setup("k2_ops_retired").await else {
        return;
    };
    let app = &setup.app;
    let space = create_project(&setup, "RET", "Retired").await;
    let token = connect_app(app, &setup.browser, "Old client", "full").await;
    let session = initialize(app, &token).await.expect("MCP session");
    let pages = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_pages WHERE title = 'Kept'")
            .fetch_one(&setup.pool)
            .await
            .expect("pages")
    };

    let (status, reply) = rpc(
        app,
        &token,
        "/api/v1/mcp",
        &session,
        json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {
                "name": "page_write",
                "arguments": { "spaceId": space, "title": "Kept", "body": "Old" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let answered = reply
        .pointer("/result/structuredContent")
        .cloned()
        .unwrap_or_else(|| panic!("no structured content: {reply}"));
    assert_eq!(answered["outcome"], "not_found", "{answered}");
    assert_eq!(
        answered["message"],
        "`page_write` was renamed: use `page_create` or `page_update` (see tools/list)."
    );
    assert_eq!(
        answered["useInstead"],
        json!(["page_create", "page_update"])
    );
    assert_eq!(pages().await, 0, "an old name runs nothing");
    let names = tool_names(app, &token).await;
    assert!(names.iter().any(|name| name == "page_create"), "{names:?}");
    assert!(!names.iter().any(|name| name == "page_write"), "{names:?}");

    // The public API's v1 route answers the same, as not found.
    let response = app
        .clone()
        .oneshot(bearer(
            &token,
            "POST",
            "/api/public/v1/page_write",
            None,
            &json!({ "projectId": space, "title": "Kept", "body": "Old" }),
        ))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let bytes = to_bytes(response.into_body(), 1_000_000)
        .await
        .expect("body");
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    assert_eq!(
        body["useInstead"],
        json!(["page_create", "page_update"]),
        "{body}"
    );
    assert_eq!(pages().await, 0);

    // A refused call changes nothing on the way: "me" doesn't make the
    // caller's personal space.
    let spaces = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
            .fetch_one(&setup.pool)
            .await
            .expect("spaces")
    };
    let before = spaces().await;
    let (status, reply) = rpc(
        app,
        &token,
        "/api/v1/mcp",
        &session,
        json!({
            "jsonrpc": "2.0", "id": 10, "method": "tools/call",
            "params": {
                "name": "page_write",
                "arguments": { "spaceId": "me", "title": "Kept", "body": "Old" }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(
        reply.pointer("/result/structuredContent/outcome"),
        Some(&json!("not_found")),
        "{reply}"
    );
    let response = app
        .clone()
        .oneshot(bearer(
            &token,
            "POST",
            "/api/public/v1/page_write",
            None,
            &json!({ "spaceId": "me", "title": "Kept", "body": "Old" }),
        ))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(spaces().await, before, "no personal space was made");
}

/// A command that keeps its own transactions reserves its request id apart
/// from its write. A retry while the first call is still unanswered waits
/// (503); once that call has had time to finish, the id is refused (409)
/// rather than run again, since its write may have been made.
#[tokio::test]
async fn an_unanswered_call_is_never_run_again() {
    let Some(setup) = setup("k2_ops_unanswered").await else {
        return;
    };
    let app = &setup.app;
    let space = create_project(&setup, "UNA", "Unanswered").await;
    let create = || {
        setup.browser.request(
            "POST",
            "/api/v2/ops/page_create",
            Some("page-once"),
            json!({ "projectId": space, "title": "Once", "body": "Made once." }),
        )
    };
    let pages = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_pages WHERE title = 'Once'")
            .fetch_one(&setup.pool)
            .await
            .expect("pages")
    };
    let (status, first) = super::support::app::send(app, create()).await;
    assert!(status.is_success(), "{status}: {first}");
    assert_eq!(pages().await, 1);

    // As if the call stopped after the page was made, before its answer
    // was kept.
    let pool = setup.pool.clone();
    let unanswer = |age: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE idempotency_keys SET response_status = NULL, response_body = NULL, \
                 created_at = now() - $1::interval WHERE key = 'page-once'",
            )
            .bind(age)
            .execute(&pool)
            .await
            .expect("unanswered");
        }
    };
    unanswer("1 minute").await;
    let (status, waiting) = super::support::app::send(app, create()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{waiting}");
    unanswer("1 hour").await;
    let (status, refused) = super::support::app::send(app, create()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(pages().await, 1, "a retry never makes it again");
}

/// A command that keeps its own transactions and fails may have committed
/// before it failed, and the dispatcher can't tell. Its request id stays
/// spent: a retry is told at once that the outcome isn't known, and the
/// command never runs a second time under that id.
#[tokio::test]
async fn a_failed_call_is_never_run_again() {
    let Some(setup) = setup("k2_ops_failed").await else {
        return;
    };
    let app = &setup.app;
    let space = create_project(&setup, "FLD", "Failed").await;
    let create = |request_id: &'static str| {
        setup.browser.request(
            "POST",
            "/api/v2/ops/page_create",
            Some(request_id),
            json!({ "projectId": space, "title": "Once", "body": "Made once." }),
        )
    };
    let pages = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_pages WHERE title = 'Once'")
            .fetch_one(&setup.pool)
            .await
            .expect("pages")
    };

    // The database fails the command partway, as a lost connection would.
    for statement in [
        "CREATE FUNCTION pages_fail() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'pages fail'; END $$",
        "CREATE TRIGGER pages_fail BEFORE INSERT ON project_pages \
         FOR EACH ROW EXECUTE FUNCTION pages_fail()",
    ] {
        sqlx::query(statement)
            .execute(&setup.pool)
            .await
            .expect("failing pages");
    }
    let (status, failed) = super::support::app::send(app, create("page-failed")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{failed}");
    sqlx::query("DROP TRIGGER pages_fail ON project_pages")
        .execute(&setup.pool)
        .await
        .expect("pages work again");

    let (status, retried) = super::support::app::send(app, create("page-failed")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{retried}");
    assert_eq!(retried["code"], "request_outcome_unknown", "{retried}");
    assert_eq!(pages().await, 0, "the retry didn't run the command");

    // Having checked, the caller sends it again under a new id.
    let (status, again) = super::support::app::send(app, create("page-again")).await;
    assert!(status.is_success(), "{status}: {again}");
    assert_eq!(pages().await, 1);
}

/// A delete removes the thing its call names, so a retry has nothing to
/// find. The caller whose first answer was lost is given it again, not "not
/// found" for a delete that worked. The answer is theirs alone, and only
/// while they may still make the call where it was made: another person
/// with the same request id, the same id on another thing, a new id on the
/// thing that is gone, and the caller herself once her role no longer
/// allows the delete all hear "not found".
#[tokio::test]
async fn a_retried_delete_is_answered_as_its_first_call_was() {
    use super::support::world::WorldBuilder;

    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("k2_ops_retried_delete")
        .await
    else {
        return;
    };
    let call = |who: &'static str, name: &'static str, key: &'static str, input: Value| {
        let browser = match who {
            "owner" => &world.owner.browser,
            other => &world.people[other].browser,
        };
        let route = format!("/api/v2/w/{}/ops/{name}", world.organization);
        super::support::app::send(
            &world.app,
            browser.request("POST", &route, Some(key), input),
        )
    };
    let board = |key: &'static str| {
        let made = call(
            "owner",
            "whiteboard_create",
            key,
            json!({"title": "Old plan", "projectId": world.project("WORK")}),
        );
        async move {
            let (status, made) = made.await;
            assert_eq!(status, StatusCode::OK, "{made}");
            let id = made["value"]["whiteboard"]["id"].as_str().expect("board");
            id.to_owned()
        }
    };
    let (gone, other) = (board("board-1").await, board("board-2").await);
    for (key, id) in [("trash-1", &gone), ("trash-2", &other)] {
        let (status, trashed) = call(
            "owner",
            "whiteboard_update",
            key,
            json!({"whiteboardId": id, "deleted": true}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{trashed}");
    }

    let delete = json!({"whiteboardId": gone});
    let (status, first) = call("owner", "whiteboard_delete", "gone-1", delete.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["replayed"], false, "{first}");
    let boards = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM whiteboards")
        .fetch_one(world.pool())
        .await
        .expect("boards");
    assert_eq!(boards, 1, "the board is gone for good");

    // The same call again: the first call's answer.
    let (status, again) = call("owner", "whiteboard_delete", "gone-1", delete.clone()).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["replayed"], true, "{again}");
    assert_eq!(again["value"], first["value"], "{again}");

    // Somebody else with the same request id and input has no answer kept.
    let (status, hers) = call("lena", "whiteboard_delete", "gone-1", delete.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{hers}");
    // Nor has a new request id on the board that is gone.
    let (status, fresh) = call("owner", "whiteboard_delete", "gone-2", delete.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{fresh}");
    // The request id on another board runs there: it answers nothing kept.
    let (status, there) = call(
        "owner",
        "whiteboard_delete",
        "gone-1",
        json!({"whiteboardId": other}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{there}");
    assert_eq!(there["replayed"], false, "{there}");
    assert_eq!(there["value"]["whiteboardId"], json!(other), "{there}");
    // Nor on a thing that never was.
    let (status, never) = call(
        "owner",
        "whiteboard_delete",
        "gone-1",
        json!({"whiteboardId": Uuid::now_v7()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{never}");
    // The answer is given again where the first call acted, to a caller
    // still allowed to make the call there: as a viewer of the project she
    // is not, and hears what she would hear without a kept answer.
    let hers = board("board-3").await;
    let (status, shared) = call(
        "owner",
        "whiteboard_update",
        "trash-3",
        json!({"whiteboardId": hers, "deleted": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    let delete_hers = json!({"whiteboardId": hers});
    let (status, first) = call("lena", "whiteboard_delete", "hers-1", delete_hers.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, again) = call("lena", "whiteboard_delete", "hers-1", delete_hers.clone()).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["replayed"], true, "{again}");
    let stands_as = |role: &'static str| {
        sqlx::query(
            "UPDATE project_memberships SET role = $3 WHERE project_id = $1 AND actor_id = $2",
        )
        .bind(world.project("WORK").parse::<Uuid>().expect("project"))
        .bind(world.people["lena"].actor)
        .bind(role)
        .execute(world.pool())
    };
    stands_as("viewer").await.expect("viewer");
    let (status, refused) = call("lena", "whiteboard_delete", "hers-1", delete_hers.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    stands_as("member").await.expect("member");
    let (status, again) = call("lena", "whiteboard_delete", "hers-1", delete_hers).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["replayed"], true, "{again}");

    // Only a call that removed the thing itself is answered this way. Her
    // rename of a board somebody else then deleted stays "not found": a
    // kept answer never stands in for a look at the thing.
    let renamed = board("board-4").await;
    let rename = json!({"whiteboardId": renamed, "title": "New plan"});
    let (status, first) = call("lena", "whiteboard_update", "rename-1", rename.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, again) = call("lena", "whiteboard_update", "rename-1", rename.clone()).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["replayed"], true, "{again}");
    for (name, key, input) in [
        (
            "whiteboard_update",
            "trash-4",
            json!({"whiteboardId": renamed, "deleted": true}),
        ),
        (
            "whiteboard_delete",
            "gone-4",
            json!({"whiteboardId": renamed}),
        ),
    ] {
        let (status, done) = call("owner", name, key, input).await;
        assert_eq!(status, StatusCode::OK, "{done}");
    }
    let (status, after) = call("lena", "whiteboard_update", "rename-1", rename).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{after}");

    // A look at what the delete would do changes nothing and replays nothing.
    let route = format!(
        "/api/v2/w/{}/ops/whiteboard_delete?preview=true",
        world.organization
    );
    let (status, preview) = super::support::app::send(
        &world.app,
        world
            .owner
            .browser
            .request("POST", &route, Some("gone-1"), delete),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{preview}");
}
