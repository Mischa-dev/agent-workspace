//! Where an agent starts, and the names it uses (AWD-228). briefing_get
//! must give every kind of agent a clear first step with the call that
//! makes it: one with nothing to do, one with work assigned, one whose
//! work is blocked, one that was interrupted mid-answer or mid-task, and
//! one coming back to unread conversations. The agent edge speaks one
//! vocabulary (spaceId, taskId), refuses the inside names it never shows,
//! and takes a channel by its #name.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{create_agent, initialize, send, tool, tool_exact},
    callers::Agent,
    world::{Workspace, WorldBuilder},
};

async fn ok(app: &axum::Router, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// The briefing's next steps, as (tool, arguments, why).
async fn next(app: &axum::Router, agent: &Agent) -> Vec<(String, Value, String)> {
    let briefing = ok(app, agent, "briefing_get", json!({})).await;
    briefing["next"]
        .as_array()
        .unwrap_or_else(|| panic!("next steps: {briefing}"))
        .iter()
        .map(|step| {
            (
                step["tool"].as_str().expect("tool").to_owned(),
                step["arguments"].clone(),
                step["why"].as_str().expect("why").to_owned(),
            )
        })
        .collect()
}

fn has(steps: &[(String, Value, String)], tool: &str, key: &str, value: &str) -> bool {
    steps
        .iter()
        .any(|(name, arguments, _)| name == tool && arguments[key] == value)
}

/// An agent that joins `space` now, after what was said there.
async fn join_late(world: &Workspace, space: &str, handle: &str) -> Agent {
    let app = &world.app;
    let (_, direct) = send(
        app,
        world
            .owner
            .browser
            .request("GET", "/api/v1/direct", None, Value::Null),
    )
    .await;
    let home = direct["workspaceSpaceId"]
        .as_str()
        .expect("space")
        .to_owned();
    let (actor, token) = create_agent(app, &world.owner.browser, &home, handle, handle).await;
    let (status, added) = world
        .owner
        .browser
        .op_in(
            app,
            world.organization,
            "space_member_add",
            json!({"spaceId": space, "account": actor, "role": "member"}),
        )
        .await;
    assert!(status.is_success(), "{added}");
    let connection = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM external_agent_connections WHERE actor_id = $1 AND status = 'active' LIMIT 1",
    )
    .bind(actor)
    .fetch_one(world.pool())
    .await
    .expect("connection");
    let session = initialize(app, &token).await.expect("session");
    Agent {
        actor,
        connection,
        token,
        session,
    }
}

#[tokio::test]
async fn every_kind_of_agent_gets_a_first_step() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .person("mara", "member")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("awd228_next")
        .await
    else {
        return;
    };
    let app = &world.app;
    let space = world.project("AX").to_owned();
    let rook = &world.agents["rook"];
    let wren = &world.agents["wren"];
    let mara = &world.people["mara"];

    let mut keys = Vec::new();
    for (title, assignee) in [
        ("Map the columns", Some(rook.actor)),
        ("Wait for the export", Some(rook.actor)),
        ("Write the rows", None),
        ("Check the totals", None),
    ] {
        let mut input = json!({"projectId": space, "title": title,
            "description": "Read the export, map each column, and write the rows."});
        if let Some(actor) = assignee {
            input["assigneeActorId"] = actor.to_string().into();
        }
        let (status, made) = world
            .owner
            .browser
            .op_in(app, world.organization, "task_create", input)
            .await;
        assert!(status.is_success(), "{made}");
        let id = ["id", "workItemId", "taskId"]
            .iter()
            .find_map(|key| made[*key].as_str())
            .unwrap_or_else(|| panic!("an id: {made}"))
            .to_owned();
        let version = made["version"].as_i64().unwrap_or(1);
        keys.push((made["key"].as_str().expect("key").to_owned(), id, version));
    }
    let (assigned, blocked) = (&keys[0], &keys[1]);
    let (status, marked) = world
        .owner
        .browser
        .op_in(
            app,
            world.organization,
            "task_update",
            json!({"taskId": blocked.1, "expectedVersion": blocked.2,
                "blockedReason": "Waiting for the export file"}),
        )
        .await;
    assert!(status.is_success(), "{marked}");

    // Nothing assigned: the queue, by its space.
    let steps = next(app, wren).await;
    assert!(
        has(&steps, "task_claim_next", "spaceId", &space),
        "{steps:#?}"
    );

    // Work assigned: claim it; blocked work: see what it waits on.
    let steps = next(app, rook).await;
    assert!(
        has(&steps, "task_claim", "taskId", &assigned.0),
        "{steps:#?}"
    );
    let waits = steps
        .iter()
        .find(|(tool, arguments, _)| tool == "task_get" && arguments["taskId"] == blocked.0)
        .unwrap_or_else(|| panic!("blocked step: {steps:#?}"));
    assert!(waits.2.contains("Waiting for the export file"), "{waits:?}");
    // With work of its own, rook isn't sent to the queue before it.
    let first = &steps[0];
    assert_ne!(first.0, "task_claim_next", "{steps:#?}");

    // Interrupted mid-task: carrying on comes first.
    ok(app, rook, "task_claim", json!({"taskId": assigned.0})).await;
    let steps = next(app, rook).await;
    assert_eq!(steps[0].0, "task_get", "{steps:#?}");
    assert_eq!(steps[0].1["taskId"], assigned.0);
    assert!(
        !steps.iter().any(|(tool, _, _)| tool == "task_claim_next"),
        "{steps:#?}"
    );

    // Someone asks: their request comes before your own work.
    let channel = ok(
        app,
        rook,
        "channel_create",
        json!({"spaceId": space, "name": "importer"}),
    )
    .await["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    ok(app, rook, "channel_join", json!({"channelId": channel})).await;
    let (status, asked) = send(
        app,
        mara.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/messages"),
            None,
            json!({"content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": rook.actor.to_string()},
                {"type": "text", "text": " are empty rows kept?"}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{asked}");
    let steps = next(app, rook).await;
    assert_eq!(steps[0].0, "reply_claim", "{steps:#?}");
    let request = steps[0].1["requestId"]
        .as_str()
        .expect("request")
        .to_owned();
    // The mention is that request, not a second step.
    assert!(
        !steps
            .iter()
            .any(|(tool, arguments, _)| tool == "conversation_get"
                && arguments.get("aroundMessageId").is_some()),
        "{steps:#?}"
    );

    // Interrupted mid-answer: finish it first. No generation needed.
    ok(app, rook, "reply_claim", json!({"requestId": request})).await;
    let steps = next(app, rook).await;
    assert_eq!(steps[0].0, "reply_send", "{steps:#?}");
    assert_eq!(steps[0].1["requestId"], request);
    let answer = json!({"requestId": request, "text": "Yes, with every field blank."});
    let sent = ok(app, rook, "reply_send", answer.clone()).await;
    // Its answer lost, the same call again is answered with the same reply,
    // not refused for want of a claim, and nothing is sent twice.
    let again = ok(app, rook, "reply_send", answer).await;
    assert_eq!(again["messageId"], sent["messageId"], "{again}");

    // Coming back to unread talk: read it, marking it read.
    let (status, sent) = send(
        app,
        mara.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/messages"),
            None,
            json!({"content": {"version": 1, "nodes": [
                {"type": "text", "text": "The export landed."}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{sent}");
    let steps = next(app, rook).await;
    let read = steps
        .iter()
        .find(|(tool, arguments, _)| {
            tool == "conversation_get"
                && arguments["conversationId"] == channel
                && arguments["markRead"] == true
        })
        .unwrap_or_else(|| panic!("unread step: {steps:#?}"));
    ok(app, rook, &read.0, read.1.clone()).await;
    let steps = next(app, rook).await;
    assert!(
        !steps
            .iter()
            .any(|(_, arguments, _)| arguments["conversationId"] == channel),
        "{steps:#?}"
    );

    world.finish().await;
}

#[tokio::test]
async fn an_agent_with_nothing_to_do_is_told_how_to_wait() {
    let Some(world) = WorldBuilder::default()
        .project("QZ")
        .agent("idle", "member")
        .build("awd228_idle")
        .await
    else {
        return;
    };
    let app = &world.app;
    let idle = &world.agents["idle"];
    let steps = next(app, idle).await;
    // A new space with a guide says to read it; past that, wait for events.
    assert!(
        steps
            .iter()
            .all(|(tool, _, _)| tool == "space_overview_get" || tool == "event_list"),
        "{steps:#?}"
    );
    if steps
        .iter()
        .all(|(tool, _, _)| tool != "space_overview_get")
    {
        assert_eq!(steps.len(), 1, "{steps:#?}");
        assert_eq!(steps[0].0, "event_list");
    }
    world.finish().await;
}

#[tokio::test]
async fn agents_use_one_vocabulary() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .agent("rook", "member")
        .build("awd228_words")
        .await
    else {
        return;
    };
    let app = &world.app;
    let space = world.project("AX").to_owned();
    let rook = &world.agents["rook"];

    // The inside name is refused with the one to use, for a hand-written
    // tool and an operation alike.
    for (name, arguments) in [
        ("task_ready_list", json!({"projectId": space})),
        ("page_list", json!({"projectId": space})),
    ] {
        let answer = tool_exact(app, &rook.token, &rook.session, name, arguments).await;
        assert_eq!(answer["outcome"], "invalid_request", "{name}: {answer}");
        assert_eq!(answer["field"], "spaceId", "{name}: {answer}");
        let message = answer["message"].as_str().expect("message");
        assert!(message.contains("spaceId"), "{message}");
    }

    // The agents' name works, and answers use it too.
    let made = ok(
        app,
        rook,
        "task_create",
        json!({"spaceId": "AX", "title": "Spell it out",
            "clientRequestId": Uuid::now_v7().to_string()}),
    )
    .await;
    let text = made.to_string();
    assert!(!text.contains("\"projectId\""), "{text}");
    assert!(!text.contains("\"workItemId\""), "{text}");
    let key = made["key"].as_str().expect("key").to_owned();
    let version = made["version"].as_i64().expect("version");
    let taken = tool_exact(
        app,
        &rook.token,
        &rook.session,
        "task_release",
        json!({"workItemId": key}),
    )
    .await;
    assert_eq!(taken["field"], "taskId", "{taken}");

    // A walk that is refused at its end moves nothing: placed in Done
    // before a task that isn't there, the task stays where it was.
    let anchor = ok(
        app,
        rook,
        "task_create",
        json!({"spaceId": "AX", "title": "Stay put",
            "clientRequestId": Uuid::now_v7().to_string()}),
    )
    .await;
    let before = ok(app, rook, "task_get", json!({"taskId": key})).await;
    let refused = tool(
        app,
        &rook.token,
        &rook.session,
        "task_update",
        json!({"taskId": key, "expectedVersion": version, "status": "Done",
            "beforeTaskId": anchor["key"]}),
    )
    .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let after = ok(app, rook, "task_get", json!({"taskId": key})).await;
    assert_eq!(after["task"]["version"], version, "{after}");
    assert_eq!(
        after["task"]["status"]["name"], before["task"]["status"]["name"],
        "{after}"
    );

    // A status several steps along is reached in one call, through the
    // ones between, and a retry is answered from that call.
    let walk = json!({"taskId": key, "expectedVersion": version, "status": "Done",
        "clientRequestId": Uuid::now_v7().to_string()});
    let done = ok(app, rook, "task_update", walk.clone()).await;
    assert!(
        done["version"].as_i64().expect("version") > version + 1,
        "{done}"
    );
    let again = ok(app, rook, "task_update", walk).await;
    assert_eq!(again["version"], done["version"], "{again}");
    let task = ok(app, rook, "task_get", json!({"taskId": key})).await;
    assert_eq!(task["task"]["status"]["name"], "Done", "{task}");

    // A channel by its #name.
    ok(
        app,
        rook,
        "channel_create",
        json!({"spaceId": space, "name": "releases"}),
    )
    .await;
    let opened = ok(
        app,
        rook,
        "conversation_get",
        json!({"conversationId": "#releases"}),
    )
    .await;
    assert_eq!(opened["conversation"]["name"], "releases", "{opened}");
    let scoped = ok(
        app,
        rook,
        "conversation_get",
        json!({"conversationId": "#releases", "spaceId": space}),
    )
    .await;
    assert_eq!(scoped["conversation"]["name"], "releases", "{scoped}");
    let missing = tool(
        app,
        &rook.token,
        &rook.session,
        "conversation_get",
        json!({"conversationId": "#nowhere"}),
    )
    .await;
    assert_eq!(missing["outcome"], "invalid_request", "{missing}");
    assert_eq!(missing["field"], "conversationId", "{missing}");

    // A create doesn't offer an update's arguments, and refuses them.
    let refused = tool(
        app,
        &rook.token,
        &rook.session,
        "page_create",
        json!({"spaceId": space, "title": "Notes", "body": "x", "expectedVersion": 3}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert_eq!(refused["field"], "expectedVersion", "{refused}");

    // A write answers with what it made, not the text it was sent.
    let body = "A line that is long enough to notice if it came back. ".repeat(40);
    let page = ok(
        app,
        rook,
        "page_create",
        json!({"spaceId": space, "title": "Runbook", "body": body,
            "clientRequestId": Uuid::now_v7().to_string()}),
    )
    .await;
    assert!(page.get("body").is_none(), "{page}");
    assert!(page["version"].is_i64(), "{page}");

    world.finish().await;
}

#[tokio::test]
async fn history_from_before_joining_is_readable_but_not_unread() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .person("mara", "member")
        .build("awd228_joined")
        .await
    else {
        return;
    };
    let app = &world.app;
    let space = world.project("AX").to_owned();
    let mara = &world.people["mara"];
    let (status, made) = world
        .owner
        .browser
        .op_in(
            app,
            world.organization,
            "channel_create",
            json!({"projectId": space, "name": "history"}),
        )
        .await;
    assert!(status.is_success(), "{made}");
    let channel = made["id"].as_str().expect("channel").to_owned();
    for number in 0..3 {
        let (status, sent) = send(
            app,
            mara.browser.request(
                "POST",
                &format!("/api/v1/channels/{channel}/messages"),
                None,
                json!({"content": {"version": 1, "nodes": [
                    {"type": "text", "text": format!("Old news {number}")}
                ]}}),
            ),
        )
        .await;
        assert!(status.is_success(), "{sent}");
    }

    // An agent added afterwards.
    let late = join_late(&world, &space, "late").await;
    let briefing = ok(app, &late, "briefing_get", json!({})).await;
    let unread = briefing["unread"].as_array().cloned().unwrap_or_default();
    assert!(
        !unread.iter().any(|line| line["conversationId"] == channel),
        "{briefing}"
    );
    // Still readable.
    let opened = ok(
        app,
        &late,
        "conversation_get",
        json!({"conversationId": channel}),
    )
    .await;
    let messages = opened["messages"].as_array().expect("messages");
    assert!(
        messages
            .iter()
            .any(|message| message["text"] == "Old news 0"),
        "{opened}"
    );
    world.finish().await;
}
