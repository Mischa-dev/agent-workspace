//! Agent homes: what an agent did reaches a reader only as far as they may
//! see it (a DM between the agent and one person stays theirs), pins are
//! each person's own, and only the agent or whoever manages it declares
//! its views. A person has no home here.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{Person, drain_events},
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, who: &Person, name: &str, input: Value) -> (StatusCode, Value) {
    send(
        &world.app,
        who.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{name}", world.organization),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

fn mentions(body: &Value, needle: &str) -> bool {
    body.to_string().contains(needle)
}

#[tokio::test]
async fn an_agents_home_shows_each_reader_only_what_they_may_see() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("agent_home_privacy")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let lena = &world.people["lena"];
    let mara = &world.people["mara"];
    let dm = world.conversations["lena+rook"].clone();
    let agent = rook.actor.to_string();

    // The agent says something in its DM with Lena.
    let said = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "message_send",
        json!({"conversationId": dm, "text": "only for lena", "clientRequestId": "agent-home-dm"}),
    )
    .await;
    assert_eq!(said["outcome"], "ok", "{said}");
    agent_workspace_server::events::catch_up(world.pool())
        .await
        .expect("catch up");

    // Lena sees it in the agent's Activity, and the DM is its chat.
    let (status, hers) = op(&world, lena, "agent_activity_list", json!({"agent": agent})).await;
    assert_eq!(status, StatusCode::OK, "{hers}");
    let entries = hers["value"]["entries"].as_array().expect("entries");
    assert!(
        entries
            .iter()
            .any(|entry| entry["type"] == "message.created"
                && entry["conversationId"] == dm.as_str()),
        "{hers}"
    );
    let (_, home) = op(&world, lena, "agent_home_get", json!({"agent": agent})).await;
    assert_eq!(home["value"]["chatId"], dm.as_str(), "{home}");
    assert_eq!(home["value"]["mayDeclareViews"], false, "{home}");

    // Mara, in the same workspace and project, sees nothing of that DM.
    let (status, theirs) = op(&world, mara, "agent_activity_list", json!({"agent": agent})).await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    assert!(!mentions(&theirs, &dm), "{theirs}");
    let (_, home) = op(&world, mara, "agent_home_get", json!({"agent": agent})).await;
    assert!(home["value"]["chatId"].is_null(), "{home}");

    // The agent reads its own Activity too, over MCP.
    let own = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "agent_activity_list",
        json!({}),
    )
    .await;
    assert_eq!(own["outcome"], "ok", "{own}");
    assert_eq!(own["value"]["agent"]["id"], agent.as_str(), "{own}");

    // A person has no home.
    let (status, person) = op(&world, mara, "agent_home_get", json!({"agent": lena.actor})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{person}");

    drain_events(&world.state).await;
    world.finish().await;
}

#[tokio::test]
async fn pins_are_ones_own_and_views_are_the_agents() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("agent_home_pins_views")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let lena = &world.people["lena"];
    let mara = &world.people["mara"];
    let agent = rook.actor.to_string();

    let (status, pinned) = op(
        &world,
        lena,
        "agent_home_pin_set",
        json!({"agent": agent, "pinned": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert_eq!(
        pinned["value"]["agents"][0]["agentId"],
        agent.as_str(),
        "{pinned}"
    );
    let (_, others) = op(&world, mara, "agent_home_pin_list", json!({})).await;
    assert_eq!(others["value"]["agents"], json!([]), "{others}");
    let (_, home) = op(&world, lena, "agent_home_get", json!({"agent": agent})).await;
    assert_eq!(home["value"]["pinned"], true, "{home}");

    // Someone who doesn't manage the agent can't set its views.
    let views = json!([{"key": "plan", "label": "Plan", "icon": "list", "href": "/tasks"}]);
    let (status, refused) = op(
        &world,
        mara,
        "agent_home_views_set",
        json!({"agent": agent, "views": views}),
    )
    .await;
    assert!(status.is_client_error(), "{status} {refused}");

    // The agent sets its own; an address off the app is refused.
    let set = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "agent_home_views_set",
        json!({"views": views, "expectedVersion": 0}),
    )
    .await;
    assert_eq!(set["outcome"], "ok", "{set}");
    assert_eq!(set["value"]["viewsVersion"], 1, "{set}");
    let off = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "agent_home_views_set",
        json!({"views": [{"key": "x", "label": "X", "href": "https://elsewhere.example/"}]}),
    )
    .await;
    assert_ne!(off["outcome"], "ok", "{off}");

    // Whoever manages it may too, and a stale version is a conflict.
    let (status, stale) = op(
        &world,
        &world.owner,
        "agent_home_views_set",
        json!({"agent": agent, "views": [], "expectedVersion": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    let (status, managed) = op(
        &world,
        &world.owner,
        "agent_home_views_set",
        json!({"agent": agent, "views": [], "expectedVersion": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{managed}");

    let (_, unpinned) = op(
        &world,
        lena,
        "agent_home_pin_set",
        json!({"agent": agent, "pinned": false}),
    )
    .await;
    assert_eq!(unpinned["value"]["agents"], json!([]), "{unpinned}");

    drain_events(&world.state).await;
    world.finish().await;
}
