//! What an agent meets on its first calls (AWD-227). The silent failures:
//! a mistyped tool name or argument answered in words that don't say what
//! to fix, a list of conversations led by comment streams with no way to
//! tell what they are about, finished tasks listed as being worked on,
//! and times written in a way a strict parser refuses.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{
    app::{mcp, tool},
    callers::Agent,
    world::WorldBuilder,
};

async fn ok(app: &axum::Router, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// A tool call's structured answer, with no check against a tool's output
/// schema (a name no tool has has none).
async fn raw(app: &axum::Router, agent: &Agent, name: &str, arguments: Value) -> Value {
    let response = mcp(
        app,
        &agent.token,
        Some(&agent.session),
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
    )
    .await;
    let bytes = to_bytes(response.into_body(), 1_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("UTF-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    let value: Value = serde_json::from_str(json).unwrap_or_else(|_| panic!("MCP JSON: {text}"));
    value
        .pointer("/result/structuredContent")
        .cloned()
        .unwrap_or_else(|| panic!("no structured content for {name}: {value}"))
}

#[tokio::test]
async fn a_wrong_name_or_argument_says_what_to_fix() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .agent("rook", "member")
        .build("awd227_errors")
        .await
    else {
        return;
    };
    let app = &world.app;
    let rook = &world.agents["rook"];

    // A name no tool has: the nearest names, whether or not it is shaped
    // like a connected module's operation.
    for (asked, near) in [("tasks_list", "task_list"), ("briefing", "briefing_get")] {
        let answer = raw(app, rook, asked, json!({})).await;
        assert_eq!(answer["outcome"], "not_found", "{asked}: {answer}");
        let message = answer["message"].as_str().expect("message");
        assert!(message.contains(asked), "{message}");
        assert!(message.contains(near), "{message}");
    }

    // A wrong type, to a hand-written tool and to an operation: the same
    // shape, naming the argument, in no decoder's words.
    for name in ["conversation_list", "task_list"] {
        let answer = tool(
            app,
            &rook.token,
            &rook.session,
            name,
            json!({"limit": "ten"}),
        )
        .await;
        assert_eq!(answer["outcome"], "invalid_request", "{name}: {answer}");
        assert_eq!(answer["field"], "limit", "{name}: {answer}");
        let message = answer["message"].as_str().expect("message");
        assert!(message.contains("whole number"), "{name}: {message}");
        assert!(
            !message.contains("u16") && !message.contains("deserialize"),
            "{name}: {message}"
        );
    }
    // A missing one, to a hand-written tool.
    let answer = tool(
        app,
        &rook.token,
        &rook.session,
        "conversation_read",
        json!({}),
    )
    .await;
    assert_eq!(answer["outcome"], "invalid_request", "{answer}");
    assert_eq!(answer["field"], "conversationId", "{answer}");
    assert_eq!(answer["message"], "`conversationId` is required.");
}

#[tokio::test]
async fn a_call_with_no_token_is_told_how_to_get_one() {
    let Some(world) = WorldBuilder::default().build("awd227_signin").await else {
        return;
    };
    for token in [None, Some("Bearer not-a-token")] {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/v1/mcp")
            .header(header::HOST, "127.0.0.1")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, token);
        }
        let response = world
            .app
            .clone()
            .oneshot(
                request
                    .body(Body::from(
                        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(response.headers().contains_key(header::WWW_AUTHENTICATE));
        let bytes = to_bytes(response.into_body(), 100_000).await.expect("body");
        let body: Value = serde_json::from_slice(&bytes).expect("a JSON body");
        assert_eq!(body["outcome"], "unauthenticated", "{body}");
        assert_eq!(body["retryCategory"], "reauthenticate", "{body}");
        assert!(
            body["guide"]
                .as_str()
                .is_some_and(|guide| guide.ends_with("/connect.md")),
            "{body}"
        );
        assert!(
            body["message"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "{body}"
        );
    }
}

#[tokio::test]
async fn lists_show_what_an_agent_can_act_on() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .agent("rook", "member")
        .build("awd227_lists")
        .await
    else {
        return;
    };
    let app = &world.app;
    let project = world.project("AX").to_owned();
    let rook = &world.agents["rook"];

    let made = ok(
        app,
        rook,
        "task_create",
        json!({
            "projectId": project,
            "title": "Check the importer",
            "clientRequestId": Uuid::now_v7().to_string(),
        }),
    )
    .await;
    let task = made["taskId"]
        .as_str()
        .or_else(|| made["id"].as_str())
        .or_else(|| made["workItemId"].as_str())
        .unwrap_or_else(|| panic!("a task id: {made}"))
        .to_owned();
    ok(
        app,
        rook,
        "task_comment_create",
        json!({
            "taskId": task,
            "text": "Starting on this.",
            "clientRequestId": Uuid::now_v7().to_string(),
        }),
    )
    .await;

    // The comments on a task are a conversation, read where the task is:
    // not in the list unless asked for, and then saying what they're about.
    let listed = ok(app, rook, "conversation_list", json!({})).await;
    let kinds = listed["conversations"]
        .as_array()
        .expect("conversations")
        .iter()
        .map(|conversation| conversation["kind"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert!(!kinds.iter().any(|kind| kind == "comments"), "{kinds:?}");
    let comments = ok(app, rook, "conversation_list", json!({"kind": "comments"})).await;
    let streams = comments["conversations"].as_array().expect("conversations");
    assert_eq!(streams.len(), 1, "{comments}");
    assert_eq!(streams[0]["about"]["kind"], "task", "{comments}");
    assert_eq!(streams[0]["about"]["id"], task.as_str(), "{comments}");

    // Every time is RFC 3339, whichever tool wrote it.
    for (name, arguments) in [
        ("task_list", json!({"projectId": project})),
        ("conversation_list", json!({"kind": "comments"})),
    ] {
        let value = ok(app, rook, name, arguments).await;
        assert_times_are_rfc3339(name, &value);
    }

    // A claimed task is in the briefing's claims while it is being worked
    // on, and not once it is done.
    ok(app, rook, "task_claim", json!({"taskId": task})).await;
    let claims = |briefing: &Value| {
        briefing["claims"]
            .as_array()
            .map(|claims| {
                claims
                    .iter()
                    .filter(|claim| claim["id"] == task.as_str())
                    .count()
            })
            .unwrap_or_default()
    };
    let briefing = ok(app, rook, "briefing_get", json!({})).await;
    assert_eq!(claims(&briefing), 1, "{briefing}");
    assert_times_are_rfc3339("briefing_get", &briefing);
    // Through the workflow to Done, a status at a time (a step the task is
    // already past is refused, and the next still applies).
    for status in ["Ready", "In Progress", "Review", "Done"] {
        let version = ok(app, rook, "task_get", json!({"taskId": task})).await["task"]["version"]
            .as_i64()
            .expect("version");
        tool(
            app,
            &rook.token,
            &rook.session,
            "task_update",
            json!({"taskId": task, "expectedVersion": version, "status": status}),
        )
        .await;
    }
    let briefing = ok(app, rook, "briefing_get", json!({})).await;
    assert_eq!(claims(&briefing), 0, "{briefing}");
}

/// The answer holds times, and each is RFC 3339.
fn assert_times_are_rfc3339(name: &str, value: &Value) {
    let mut times = Vec::new();
    collect_times(value, &mut times);
    assert!(!times.is_empty(), "{name} gave no times: {value}");
    for time in times {
        assert!(
            chrono::DateTime::parse_from_rfc3339(&time).is_ok(),
            "{name}: {time} isn't RFC 3339"
        );
    }
}

/// Every text under a key that names a time (`at`, or ending in `At`).
fn collect_times(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                match value {
                    Value::String(text) if key == "at" || key.ends_with("At") => {
                        into.push(text.clone())
                    }
                    other => collect_times(other, into),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_times(item, into)),
        _ => {}
    }
}
