//! Connecting an agent (AWD-351): it is set up once it has answered its
//! hello, and it keeps everything it has when it is renamed (AWD-324).

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use uuid::Uuid;

use agent_workspace_server::external_agents::hello;

use super::support::{
    app::{connect_app, connect_app_as, initialize, send, tool},
    callers::{Agent, Person},
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, person: &Person, op: &str, input: Value) -> (StatusCode, Value) {
    send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{op}", world.organization),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

async fn ask(world: &Workspace, person: &Person, name: &str, input: Value) -> Value {
    let (status, body) = op(world, person, name, input).await;
    assert!(status.is_success(), "{name}: {body}");
    body["value"].clone()
}

async fn call(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

async fn hello_of(world: &Workspace, account: Uuid) -> Option<hello::Hello> {
    let mut connection = world.pool().acquire().await.expect("connection");
    hello::of(&mut connection, account).await.expect("hello")
}

/// Answers the one request waiting for the agent.
async fn answer(world: &Workspace, agent: &Agent, text: &str) {
    let inbox = call(world, agent, "inbox_list", json!({})).await;
    let request = inbox["requests"][0]["requestId"]
        .as_str()
        .unwrap_or_else(|| panic!("{inbox}"))
        .to_owned();
    let claim = call(world, agent, "reply_claim", json!({ "requestId": request })).await;
    call(
        world,
        agent,
        "reply_send",
        json!({ "requestId": request, "generation": claim["request"]["generation"], "text": text }),
    )
    .await;
}

#[tokio::test]
async fn an_agent_is_set_up_when_it_answers_its_hello() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ana", "member")
        .agent("rook", "member")
        .build("awd351_hello")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    // Reading and writing isn't hearing.
    call(&world, rook, "briefing_get", json!({})).await;
    assert!(hello_of(&world, rook.actor).await.is_none());

    // Only those who manage it set it up.
    let (status, body) = op(
        &world,
        &world.people["ana"],
        "agent_hello_ask",
        json!({ "agent": rook.actor }),
    )
    .await;
    assert!(status.is_client_error(), "{body}");
    assert!(hello_of(&world, rook.actor).await.is_none());

    let asked = ask(
        &world,
        &world.owner,
        "agent_hello_ask",
        json!({ "agent": rook.actor }),
    )
    .await;
    let waiting = hello_of(&world, rook.actor).await.expect("asked");
    assert_eq!(
        waiting.message_id.map(|id| id.to_string()).as_deref(),
        asked["messageId"].as_str()
    );
    assert_eq!(waiting.asked_by, Some(world.owner.actor));
    assert!(waiting.answered_at.is_none());

    answer(&world, rook, "Hello!").await;
    let done = hello_of(&world, rook.actor).await.expect("asked");
    assert!(done.answered_at.is_some());

    // Asked again, after its connection changed: it waits for a new answer.
    ask(
        &world,
        &world.owner,
        "agent_hello_ask",
        json!({ "agent": rook.actor, "text": "Still there?" }),
    )
    .await;
    let again = hello_of(&world, rook.actor).await.expect("asked");
    assert!(again.answered_at.is_none(), "{again:?}");
    assert_eq!(again.conversation_id, waiting.conversation_id);
    answer(&world, rook, "Yes.").await;
    assert!(
        hello_of(&world, rook.actor)
            .await
            .expect("asked")
            .answered_at
            .is_some()
    );
    world.finish().await;
}

#[tokio::test]
async fn a_renamed_agent_keeps_its_messages_its_work_and_its_token() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ana", "member")
        .agent("rook", "member")
        .agent("sable", "member")
        .build("awd351_rename")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let asked = ask(
        &world,
        &world.owner,
        "agent_hello_ask",
        json!({ "agent": rook.actor }),
    )
    .await;
    answer(&world, rook, "Hello from before.").await;
    let task = call(
        &world,
        rook,
        "task_create",
        json!({ "spaceId": world.project("WORK"), "title": "Sweep the hall", "assignee": "@rook" }),
    )
    .await;
    call(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": task["taskId"] }),
    )
    .await;

    // Someone who doesn't manage it can't, and a taken handle is refused in
    // words with nothing changed.
    let rename = json!({ "account": rook.actor, "name": "Lunar", "handle": "@lunar" });
    let (status, _) = op(
        &world,
        &world.people["ana"],
        "profile_update",
        rename.clone(),
    )
    .await;
    assert!(status.is_client_error());
    let (status, body) = op(
        &world,
        &world.owner,
        "profile_update",
        json!({ "account": rook.actor, "name": "Lunar", "handle": "sable" }),
    )
    .await;
    assert!(status.is_client_error());
    assert!(
        body.to_string().contains("already has that handle"),
        "{body}"
    );

    let profile = ask(&world, &world.owner, "profile_update", rename).await;
    assert_eq!(
        (&profile["name"], &profile["handle"]),
        (&json!("Lunar"), &json!("lunar"))
    );

    // The same token, session, claim and conversation, under the new name.
    let briefing = call(&world, rook, "briefing_get", json!({})).await;
    assert_eq!(briefing["you"]["handle"], "lunar", "{briefing}");
    let held = call(
        &world,
        rook,
        "task_get",
        json!({ "taskId": task["taskId"] }),
    )
    .await;
    assert!(held.to_string().contains("Lunar"), "{held}");
    assert!(!held.to_string().contains("\"rook\""), "{held}");
    let messages = call(
        &world,
        rook,
        "conversation_get",
        json!({ "conversationId": asked["conversationId"] }),
    )
    .await
    .to_string();
    assert!(messages.contains("Hello from before."), "{messages}");
    assert!(messages.contains("Lunar"), "{messages}");
    assert!(!messages.contains("\"rook\""), "{messages}");

    // Who, from what, to what; and only for those who manage it.
    let history = ask(
        &world,
        &world.owner,
        "agent_history_list",
        json!({ "agent": rook.actor }),
    )
    .await;
    let renamed = history["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .find(|change| change["renamed"].is_object())
        .unwrap_or_else(|| panic!("{history}"));
    assert_eq!(renamed["by"], json!(world.owner.actor));
    assert_eq!(renamed["renamed"]["fromHandle"], "rook");
    assert_eq!(renamed["renamed"]["toHandle"], "lunar");
    let (status, _) = op(
        &world,
        &world.people["ana"],
        "agent_history_list",
        json!({ "agent": rook.actor }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    world.finish().await;
}

// ------------------------------------------------------ linked computers

/// A call a linked computer makes, with its own token.
async fn from_computer(
    world: &Workspace,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("aw-host-protocol", "2026-11")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    send(
        &world.app,
        request
            .body(Body::from(body.to_string()))
            .expect("computer request"),
    )
    .await
}

struct Computer {
    id: Uuid,
    token: String,
}

/// `person` links a computer of their own, which says what is on it.
async fn link_computer(world: &Workspace, person: &Person, relink: Option<&str>) -> Computer {
    let enrolment = ask(
        world,
        person,
        "host_enrolment_create",
        json!({ "owner": "person" }),
    )
    .await;
    let waiting = json!({ "enrolmentId": enrolment["enrolmentId"] });
    let before = ask(world, person, "host_enrolment_get", waiting.clone()).await;
    assert_eq!(before["state"], "waiting", "{before}");
    let command = enrolment["command"].as_str().expect("a line to paste");
    assert!(command.contains("/link.sh"), "{command}");
    let mut request = json!({
        "code": enrolment["code"],
        "host": { "name": "Ana's laptop \u{1f4bb}", "software": "agent-workspace-link", "version": "1" },
        "protocolVersions": ["2026-11"],
    });
    if let Some(token) = relink {
        request["relink"] = json!(token);
    }
    let (status, linked) = from_computer(world, None, "POST", "/api/v1/hosts/enrol", request).await;
    assert!(status.is_success(), "{linked}");
    let computer = Computer {
        id: linked["hostId"]
            .as_str()
            .expect("host")
            .parse()
            .expect("id"),
        token: linked["credential"]["token"]
            .as_str()
            .expect("token")
            .to_owned(),
    };
    let after = ask(world, person, "host_enrolment_get", waiting).await;
    assert_eq!(after["state"], "linked", "{after}");
    let described = |reference: &str| {
        json!({
            "hostAgentRef": reference, "name": "Coder", "hears": "requests",
            "program": { "id": "coder", "title": "Coder", "version": "1.2" },
            "actions": [{ "id": "controls_get", "label": "Read its settings", "needs": "panel" }],
        })
    };
    let (status, body) = from_computer(
        world,
        Some(&computer.token),
        "POST",
        "/api/v1/host/describe",
        json!({
            "capabilities": { "linkedComputer": true },
            "agents": [described("coder"), described("coder-2")],
        }),
    )
    .await;
    assert!(status.is_success(), "{body}");
    computer
}

async fn given(world: &Workspace, computer: &Computer) -> Value {
    let (status, body) = from_computer(
        world,
        Some(&computer.token),
        "GET",
        "/api/v1/host/agents",
        json!({}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    body["agents"].clone()
}

async fn take_sign_in(
    world: &Workspace,
    computer: &Computer,
    reference: &str,
) -> (StatusCode, Value) {
    from_computer(
        world,
        Some(&computer.token),
        "POST",
        "/api/v1/host/agents/credential",
        json!({ "hostAgentRef": reference }),
    )
    .await
}

async fn works(world: &Workspace, token: &str) -> bool {
    initialize(&world.app, token).await.is_some()
}

#[tokio::test]
async fn a_linked_computer_signs_in_the_agents_it_is_given_and_no_others() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ana", "member")
        .agent("rook", "member")
        .build("awd351_computer")
        .await
    else {
        return;
    };
    let owner = &world.owner;
    let ana = &world.people["ana"];
    let rook = &world.agents["rook"];
    let mine = link_computer(&world, owner, None).await;
    let hers = link_computer(&world, ana, None).await;

    // One press makes the agent and puts it on the computer; nobody is
    // shown a token.
    let on_mine = json!({ "computer": { "hostId": mine.id, "hostAgentRef": "coder" } });
    let made = ask(
        &world,
        owner,
        "agent_create",
        json!({ "displayName": "Otto", "handle": "otto", "setup": on_mine }),
    )
    .await;
    assert!(made.get("credential").is_none(), "{made}");
    let otto: Uuid = made["accountId"].as_str().expect("id").parse().expect("id");
    // It works with its person's files, so at first only they can ask it.
    let settings = ask(
        &world,
        owner,
        "agent_settings_get",
        json!({ "agent": otto }),
    )
    .await;
    assert_eq!(settings["whoCanAsk"], "owner", "{settings}");

    // The computer is told to look, and finds it.
    let (_, commands) = from_computer(
        &world,
        Some(&mine.token),
        "GET",
        "/api/v1/host/commands?after=0&wait=0",
        json!({}),
    )
    .await;
    assert_eq!(commands["commands"][0]["kind"], "action", "{commands}");
    let (_, told) = from_computer(
        &world,
        Some(&mine.token),
        "GET",
        &format!(
            "/api/v1/host/commands/{}",
            commands["commands"][0]["commandId"]
                .as_str()
                .expect("an id")
        ),
        json!({}),
    )
    .await;
    assert_eq!(told["action"], "agents.sync", "{told}");
    let list = given(&world, &mine).await;
    assert_eq!(list[0]["handle"], "otto", "{list}");
    assert_eq!(list[0]["signedIn"], false);
    assert_eq!(given(&world, &hers).await, json!([]));

    // It takes a sign-in for it; a second replaces the first.
    let (status, first) = take_sign_in(&world, &mine, "coder").await;
    assert!(status.is_success(), "{first}");
    let first = first["token"].as_str().expect("token").to_owned();
    assert!(works(&world, &first).await);
    let (_, second) = take_sign_in(&world, &mine, "coder").await;
    let second = second["token"].as_str().expect("token").to_owned();
    assert!(works(&world, &second).await);
    assert!(!works(&world, &first).await);
    assert_eq!(given(&world, &mine).await[0]["signedIn"], true);
    // Not for a place nobody was put in, nor from another computer.
    assert!(!take_sign_in(&world, &mine, "coder-2").await.0.is_success());
    assert!(!take_sign_in(&world, &hers, "coder").await.0.is_success());

    // A member can't put someone else's agent on their own computer: it
    // would act as that agent.
    let on_hers = json!({ "computer": { "hostId": hers.id, "hostAgentRef": "coder" } });
    let (status, refused) = op(
        &world,
        ana,
        "agent_place_set",
        json!({ "agent": rook.actor, "setup": on_hers }),
    )
    .await;
    assert!(status.is_client_error(), "{refused}");
    // Nor by holding its token there.
    let adopt = |computer: &Computer| {
        let token = computer.token.clone();
        let body = json!({ "hostAgentRef": "coder-2", "token": rook.token });
        let world = &world;
        async move {
            from_computer(
                world,
                Some(&token),
                "POST",
                "/api/v1/host/agents/adopt",
                body,
            )
            .await
        }
    };
    assert!(!adopt(&hers).await.0.is_success());
    let (status, adopted) = adopt(&mine).await;
    assert!(status.is_success(), "{adopted}");
    assert_eq!(adopted["accountId"], json!(rook.actor));
    assert!(works(&world, &rook.token).await, "it stays signed in");

    // Moved to an app: the computer's sign-in stops at once.
    let moved = ask(
        &world,
        owner,
        "agent_place_set",
        json!({ "agent": otto, "setup": { "app": "claude_code" } }),
    )
    .await;
    assert!(
        moved["link"]["url"]
            .as_str()
            .expect("link")
            .contains("/connect/agent/"),
        "{moved}"
    );
    assert!(!works(&world, &second).await);
    assert_eq!(given(&world, &mine).await.as_array().map(Vec::len), Some(1));

    // Back on the computer, which is then linked again: it stays the same
    // computer with the same agents, and its old token stops.
    ask(
        &world,
        owner,
        "agent_place_set",
        json!({ "agent": otto, "setup": on_mine }),
    )
    .await;
    let again = link_computer(&world, owner, Some(&mine.token)).await;
    assert_eq!(again.id, mine.id);
    assert_eq!(
        given(&world, &again).await.as_array().map(Vec::len),
        Some(2)
    );
    let (status, _) = from_computer(
        &world,
        Some(&mine.token),
        "GET",
        "/api/v1/host/agents",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Someone else's code doesn't take the computer over.
    let taken = link_computer(&world, ana, Some(&again.token)).await;
    assert_ne!(taken.id, again.id);

    // The computer leaves: everything it held stops.
    let (_, last) = take_sign_in(&world, &again, "coder").await;
    let last = last["token"].as_str().expect("token").to_owned();
    assert!(works(&world, &last).await);
    let (status, body) = from_computer(
        &world,
        Some(&again.token),
        "POST",
        "/api/v1/host/leave",
        json!({}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert!(!works(&world, &last).await);
    let (status, body) = take_sign_in(&world, &again, "coder").await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::UNAUTHORIZED, &json!("host_revoked")),
        "{body}"
    );
    world.finish().await;
}

#[tokio::test]
async fn an_agent_can_be_asked_by_exactly_who_was_chosen() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ana", "member")
        .person("ben", "member")
        .agent("rook", "member")
        .agent("sable", "member")
        .dm("ana", "rook")
        .dm("ben", "rook")
        .build("awd351_chosen")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let sable = &world.agents["sable"];
    let ana = &world.people["ana"];
    let before = ask(
        &world,
        &world.owner,
        "agent_settings_get",
        json!({ "agent": rook.actor }),
    )
    .await;
    let set = |askers: Value| {
        json!({
            "agent": rook.actor, "expectedVersion": before["version"],
            "whoCanAsk": "chosen", "askers": askers,
        })
    };
    let (status, refused) = op(&world, ana, "agent_settings_set", set(json!([ana.actor]))).await;
    assert!(status.is_client_error(), "{refused}");
    let (status, refused) = op(
        &world,
        &world.owner,
        "agent_settings_set",
        set(json!([Uuid::now_v7()])),
    )
    .await;
    assert!(status.is_client_error(), "{refused}");
    let after = ask(
        &world,
        &world.owner,
        "agent_settings_set",
        set(json!([ana.actor, sable.actor])),
    )
    .await;
    assert_eq!(after["askers"].as_array().map(Vec::len), Some(2), "{after}");
    // Whom it answers is its managers' business.
    let seen = ask(
        &world,
        ana,
        "agent_settings_get",
        json!({ "agent": rook.actor }),
    )
    .await;
    assert_eq!(seen["whoCanAsk"], "chosen");
    assert!(seen.get("askers").is_none(), "{seen}");

    let waiting = || async {
        call(&world, rook, "inbox_list", json!({})).await["requests"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let say = |person: &'static str| {
        let world = &world;
        async move {
            ask(
                world,
                &world.people[person],
                "conversation_start",
                json!({ "people": ["@rook"], "text": "Are you there?" }),
            )
            .await
        }
    };
    say("ben").await;
    assert_eq!(waiting().await, 0);
    say("ana").await;
    assert_eq!(waiting().await, 1);
    // A chosen agent may ask it too.
    call(
        &world,
        sable,
        "conversation_start",
        json!({ "people": ["@rook"], "text": "Can you look?" }),
    )
    .await;
    assert_eq!(waiting().await, 2);
    // Neither manages it, and a claim says so: being allowed to ask is not
    // being allowed to say what it may do on its computer.
    ask(
        &world,
        &world.owner,
        "conversation_start",
        json!({ "people": ["@rook"], "text": "How is it going?" }),
    )
    .await;
    let inbox = call(&world, rook, "inbox_list", json!({})).await;
    let mut by_manager = 0;
    for request in inbox["requests"].as_array().expect("requests") {
        let claim = call(
            &world,
            rook,
            "reply_claim",
            json!({ "requestId": request["requestId"] }),
        )
        .await;
        let asked_by_owner = request["messageExcerpt"] == "How is it going?";
        assert_eq!(claim["askedByManager"], json!(asked_by_owner), "{claim}");
        by_manager += usize::from(asked_by_owner);
    }
    assert_eq!(by_manager, 1, "{inbox}");
    world.finish().await;
}

// ------------------------------------------------------ apps someone connects

/// Who the holder of an app's token is.
async fn who(world: &Workspace, token: &str) -> Value {
    let session = initialize(&world.app, token).await.expect("a session");
    let answer = tool(&world.app, token, &session, "briefing_get", json!({})).await;
    assert_eq!(answer["outcome"], "ok", "{answer}");
    answer["value"]["you"].clone()
}

async fn apps_of(world: &Workspace, person: &Person) -> Vec<Value> {
    let (status, body) = send(
        &world.app,
        person
            .browser
            .request("GET", "/api/v1/account/connected-apps", None, Value::Null),
    )
    .await;
    assert!(status.is_success(), "{body}");
    body["apps"].as_array().expect("apps").clone()
}

#[tokio::test]
async fn an_app_works_as_its_own_agent_and_its_person_can_change_that() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SIDE")
        .person("ana", "member")
        .build("awd351_apps")
        .await
    else {
        return;
    };
    let owner = &world.owner;
    let token = connect_app_as(
        &world.app,
        &owner.browser,
        "Desk",
        "full",
        &[
            ("connect_as", "own"),
            ("agent_name", "Desk"),
            ("join_projects", "on"),
        ],
    )
    .await;
    let desk = who(&world, &token).await;
    assert_eq!(desk["handle"], "desk", "{desk}");
    assert_ne!(desk["accountId"], json!(owner.actor));
    // It was let into the projects its person runs, and signs what it makes.
    let session = initialize(&world.app, &token).await.expect("a session");
    let task = tool(
        &world.app,
        &token,
        &session,
        "task_create",
        json!({ "spaceId": world.project("SIDE"), "title": "File the papers" }),
    )
    .await;
    assert_eq!(task["outcome"], "ok", "{task}");
    let made_by = sqlx::query_scalar::<_, Uuid>(
        "SELECT created_by_actor_id FROM collection_records WHERE title = 'File the papers'",
    )
    .fetch_one(world.pool())
    .await
    .expect("the task");
    assert_eq!(json!(made_by), desk["accountId"]);

    // Its person turns it into themselves and back; the app keeps its token.
    let app = apps_of(&world, owner).await.remove(0);
    assert_eq!(
        (&app["yours"], &app["actingAs"]),
        (&json!(true), &json!("Desk"))
    );
    // Nobody else's to change.
    let (status, _) = op(
        &world,
        &world.people["ana"],
        "connected_app_account_set",
        json!({ "appId": app["id"] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let me = ask(
        &world,
        owner,
        "connected_app_account_set",
        json!({ "appId": app["id"] }),
    )
    .await;
    assert_eq!(who(&world, &token).await["accountId"], json!(owner.actor));
    let listed = apps_of(&world, owner).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["actingAs"], "you");
    let choices = ask(
        &world,
        owner,
        "connected_app_agent_list",
        json!({ "appId": me["appId"] }),
    )
    .await;
    let connection = &choices["available"][0]["agentConnectionId"];
    ask(
        &world,
        owner,
        "connected_app_account_set",
        json!({ "appId": me["appId"], "agentConnectionId": connection }),
    )
    .await;
    assert_eq!(who(&world, &token).await["accountId"], desk["accountId"]);

    // One connected as a person can't be moved by that app itself.
    let hers = connect_app(&world.app, &world.people["ana"].browser, "Pad", "full").await;
    assert_eq!(
        who(&world, &hers).await["accountId"],
        json!(world.people["ana"].actor)
    );
    let pad = apps_of(&world, &world.people["ana"]).await.remove(0);
    let session = initialize(&world.app, &hers).await.expect("a session");
    let refused = tool(
        &world.app,
        &hers,
        &session,
        "tool_run",
        json!({ "name": "connected_app_account_set", "arguments": { "appId": pad["id"] } }),
    )
    .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    world.finish().await;
}
