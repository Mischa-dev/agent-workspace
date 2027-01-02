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
        .agent("wren", "member")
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

    // Every agent here has a home; a person has none.
    let (status, listed) = op(&world, lena, "agent_home_list", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        mentions(&listed, &agent) && mentions(&listed, &world.agents["wren"].actor.to_string()),
        "{listed}"
    );
    assert!(!mentions(&listed, &mara.actor.to_string()), "{listed}");

    // A pin at the last place leaves room for the next one.
    let (status, last) = op(
        &world,
        mara,
        "agent_home_pin_set",
        json!({"agent": agent, "pinned": true, "position": 999}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{last}");
    let wren = world.agents["wren"].actor.to_string();
    let (status, next) = op(
        &world,
        mara,
        "agent_home_pin_set",
        json!({"agent": wren, "pinned": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(
        next["value"]["agents"].as_array().map(Vec::len),
        Some(2),
        "{next}"
    );

    // An agent whose account is turned off drops off the list, and its pin
    // can still be taken off.
    sqlx::query("UPDATE actors SET status = 'disabled' WHERE id = $1")
        .bind(world.agents["wren"].actor)
        .execute(world.pool())
        .await
        .expect("turn wren off");
    let (_, listed) = op(&world, mara, "agent_home_pin_list", json!({})).await;
    assert!(!mentions(&listed, &wren), "{listed}");
    let (status, gone) = op(
        &world,
        mara,
        "agent_home_pin_set",
        json!({"agent": wren, "pinned": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gone}");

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

#[tokio::test]
async fn activity_holds_to_the_credentials_reach() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .agent("rook", "member")
        .build("agent_home_reach")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let work: Uuid = world.project("WORK").parse().expect("work");

    // Rook makes a task in OTHER through its own connection, which reaches it.
    let made = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "task_create",
        json!({"spaceId": "OTHER", "title": "Out of the token's reach", "clientRequestId": "agent-home-reach"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    drain_events(&world.state).await;
    let own = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "agent_activity_list",
        json!({}),
    )
    .await;
    assert_eq!(own["outcome"], "ok", "{own}");
    assert!(mentions(&own, "Out of the token's reach"), "{own}");

    // A token held to WORK reads the same Activity without it.
    let narrow = agent_workspace_server::tenancy::scoped(
        agent_workspace_server::tenancy::Tenancy::Workspace {
            account: Some(rook.actor),
            workspace: world.organization,
        },
        async {
            let mut transaction = agent_workspace_server::db::scoped_tx(world.pool())
                .await
                .expect("begin");
            let issued = agent_workspace_server::access::tokens::issue_scoped(
                &mut transaction,
                agent_workspace_server::access::tokens::ScopedTokenRequest {
                    account_id: rook.actor,
                    workspace_id: world.organization,
                    home_space: work,
                    permissions: None,
                    spaces: Some(vec![work]),
                    minutes: 30,
                    requested_by: None,
                    run: None,
                    credential_id: None,
                    scopes: None,
                },
            )
            .await
            .expect("a token held to WORK");
            transaction.commit().await.expect("commit");
            issued.token
        },
    )
    .await;
    let session = super::support::app::initialize(&world.app, &narrow)
        .await
        .expect("session");
    let held = tool(
        &world.app,
        &narrow,
        &session,
        "agent_activity_list",
        json!({}),
    )
    .await;
    assert_eq!(held["outcome"], "ok", "{held}");
    assert!(!mentions(&held, "Out of the token's reach"), "{held}");
}

#[tokio::test]
async fn a_shared_agent_shows_its_requester_only_what_they_may_see() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("vic", "member")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("agent_home_requester")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let call = |arguments: Value| {
        tool(
            &world.app,
            &rook.token,
            &rook.session,
            "agent_activity_list",
            arguments,
        )
    };
    // Rook says something in its DM with Lena and opens a task in WORK.
    let dm = world.conversations["lena+rook"].clone();
    let sent = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "message_send",
        json!({"conversationId": dm, "text": "Lena's numbers.", "clientRequestId": "home-dm"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let made = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "task_create",
        json!({"spaceId": world.project("WORK"), "title": "Shared work", "clientRequestId": "home-task"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    // Lena asks it something there, so it owes a reply in that DM.
    let (status, asked) = op(
        &world,
        &world.people["lena"],
        "message_send",
        json!({"conversationId": dm, "text": "And for March?", "clientRequestId": "home-ask"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    drain_events(&world.state).await;
    let in_dm = |body: &Value, list: &str| {
        body["value"][list]
            .as_array()
            .unwrap_or_else(|| panic!("{list}: {body}"))
            .iter()
            .any(|entry| entry["conversationId"] == dm.as_str())
    };
    let own = call(json!({})).await;
    assert_eq!(own["outcome"], "ok", "{own}");
    assert!(in_dm(&own, "entries"), "rook sees its own DM: {own}");
    assert!(in_dm(&own, "replies"), "and the reply it owes there: {own}");

    // Held to its requester and acting for Vic, who isn't in that DM, rook
    // shows what Vic could see and nothing more.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(world.project("WORK"))
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("rook's role is held to its requester");
    let run = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "run_create",
        json!({"spaceId": world.project("WORK"), "title": "For Vic", "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(run["outcome"], "ok", "{run}");
    let run_id = run["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
        .bind(&run_id)
        .bind(world.people["vic"].actor)
        .execute(world.pool())
        .await
        .expect("Vic asked for it");
    let for_vic = call(json!({"context": {"runId": run_id}})).await;
    assert_eq!(for_vic["outcome"], "ok", "{for_vic}");
    assert!(
        !in_dm(&for_vic, "entries") && !in_dm(&for_vic, "replies"),
        "Lena's DM stays out of Vic's view: {for_vic}"
    );
    assert!(!mentions(&for_vic, &dm), "anywhere: {for_vic}");
    assert!(!mentions(&for_vic, "Lena's numbers"), "{for_vic}");
    assert!(
        mentions(&for_vic, "Shared work"),
        "what Vic may see still shows: {for_vic}"
    );
    world.finish().await;
}
