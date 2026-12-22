//! The app says only what is so (AWD-347): how an agent can be reached,
//! which spaces it works in, how many things need someone, what a
//! discussion is about, and what happened while a page was loading. Each of
//! these was wrong on screen while every call answered 200.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{Agent, Person, drain_events},
    world::{Workspace, WorldBuilder},
};

async fn ask(world: &Workspace, person: &Person, op: &str, input: Value) -> Value {
    let (status, body) = send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{op}", world.organization),
            None,
            input,
        ),
    )
    .await;
    assert!(status.is_success(), "{op}: {body}");
    body["value"].clone()
}

async fn get(world: &Workspace, person: &Person, path: &str) -> Value {
    let (status, body) = send(
        &world.app,
        person.browser.request("GET", path, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

async fn call(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

async fn run(world: &Workspace, sql: &str, id: Uuid) {
    sqlx::query(sql)
        .bind(id)
        .execute(world.pool())
        .await
        .expect("setting the scene");
}

/// Its page said "Active" with its computer off, and "isn't in any project"
/// for an agent that was in nine.
#[tokio::test]
async fn an_agents_page_says_whether_it_can_answer_and_where_it_works() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("awd347_reach")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let scope = ask(
        &world,
        &world.owner,
        "agent_scope_get",
        json!({ "account": rook.actor }),
    )
    .await;
    let work = scope["spaces"]
        .as_array()
        .expect("spaces")
        .iter()
        .find(|space| space["spaceId"] == world.project("WORK"))
        .unwrap_or_else(|| panic!("{scope}"));
    assert_eq!(work["kind"], "project", "{scope}");

    let reach = async || {
        ask(
            &world,
            &world.owner,
            "agent_settings_get",
            json!({ "agent": rook.actor }),
        )
        .await
    };
    call(&world, rook, "briefing_get", json!({})).await;
    assert_eq!(reach().await["reach"], "online");

    // A day of silence, with nothing here that could wake it.
    let quiet = "UPDATE external_agent_connections SET last_used_at = now() - interval '1 day' \
                 WHERE actor_id = $1";
    run(&world, quiet, rook.actor).await;
    run(
        &world,
        "UPDATE agent_connections SET last_seen_at = NULL, webhook_url = NULL WHERE account_id = $1",
        rook.actor,
    )
    .await;
    let offline = reach().await;
    assert_eq!(offline["reach"], "offline", "{offline}");
    assert!(offline["lastSeenAt"].is_string(), "{offline}");

    // An address to call wakes it.
    run(
        &world,
        "INSERT INTO agent_connections (id, home_workspace_id, account_id, name, webhook_url, \
                                        created_by_account_id) \
         SELECT gen_random_uuid(), membership.organization_id, $1, 'wake', \
                'https://agent.example/wake', $1 \
         FROM organization_memberships membership WHERE membership.actor_id = $1 LIMIT 1",
        rook.actor,
    )
    .await;
    assert_eq!(reach().await["reach"], "asleep");
    run(
        &world,
        "UPDATE agent_connections SET state = 'push_disabled' WHERE account_id = $1",
        rook.actor,
    )
    .await;
    assert_eq!(reach().await["reach"], "offline");
    run(
        &world,
        "UPDATE external_agent_connections SET last_used_at = NULL WHERE actor_id = $1",
        rook.actor,
    )
    .await;
    assert_eq!(reach().await["reach"], "never_connected");
    run(
        &world,
        "UPDATE external_agent_connections SET status = 'disabled', disabled_at = now() \
         WHERE actor_id = $1",
        rook.actor,
    )
    .await;
    assert_eq!(reach().await["reach"], "off");
    world.finish().await;
}

/// The inbox, the tab and the project each counted something else. And a
/// discussion was called "Comments" wherever conversations are listed.
#[tokio::test]
async fn one_count_of_what_needs_you_and_a_discussion_goes_by_its_thing() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("awd347_counts")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let lena = &world.people["lena"];
    let work = world.project("WORK").to_owned();
    let task = call(
        &world,
        rook,
        "task_create",
        json!({"spaceId": work, "title": "Split the importer", "assignee": lena.actor}),
    )
    .await["taskId"]
        .as_str()
        .expect("task")
        .to_owned();
    drain_events(&world.state).await;
    // Two comments: they are on the one task that already needs her.
    for text in ["zqfirst thought", "zqsecond thought"] {
        call(
            &world,
            rook,
            "task_comment_create",
            json!({"taskId": task, "text": text}),
        )
        .await;
        drain_events(&world.state).await;
    }

    let summary = get(&world, lena, "/api/v1/inbox/summary").await;
    assert_eq!(summary["needsYouConversations"], 1, "{summary}");
    let project = get(&world, lena, &format!("/api/v1/projects/{work}")).await;
    let attention = project["attentionCount"]
        .as_u64()
        .or_else(|| project["project"]["attentionCount"].as_u64());
    assert_eq!(attention, Some(1), "{project}");

    let listed = call(
        &world,
        rook,
        "conversation_list",
        json!({"spaceId": work, "kind": "comments"}),
    )
    .await;
    assert!(
        listed.to_string().contains("WORK-1 Split the importer"),
        "{listed}"
    );
    let found = call(
        &world,
        rook,
        "workspace_search",
        json!({"query": "zqfirst"}),
    )
    .await;
    assert!(
        found.to_string().contains("in WORK-1 Split the importer"),
        "{found}"
    );
    world.finish().await;
}

/// A page read everything, connected, and read it all again because it
/// couldn't tell what it had missed. The session now says where the event
/// log stood, and listening from there brings exactly what came since.
#[tokio::test]
async fn a_page_hears_what_changed_since_its_session_was_read() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("awd347_live_start")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let session = get(&world, &world.owner, "/api/v1/auth/session").await;
    let start = session["position"].as_str().expect("position").to_owned();
    let resume = format!("/api/v2/live/resume?after={start}");
    let quiet = get(&world, &world.owner, &resume).await;
    assert_eq!(quiet["resync"], false, "{quiet}");
    assert_eq!(quiet["events"], json!([]), "{quiet}");

    call(
        &world,
        rook,
        "task_create",
        json!({"spaceId": world.project("WORK"), "title": "Made while loading"}),
    )
    .await;
    drain_events(&world.state).await;
    let since = get(&world, &world.owner, &resume).await;
    assert_eq!(since["resync"], false, "{since}");
    assert!(
        since["events"]
            .as_array()
            .is_some_and(|events| !events.is_empty()),
        "{since}"
    );
    world.finish().await;
}
