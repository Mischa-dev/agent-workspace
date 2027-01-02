//! AWD-251, ruling R59: one connected app acting as its person or as an
//! agent the person bound to it, as each call says.
//!
//! What is held here: only the person, signed in, binds an agent; a call
//! names its account explicitly once there is a choice; a call as the agent
//! has the agent's access and never the person's; what it writes is the
//! agent's, recorded with the app and marked as named by it; and removing
//! the binding stops the next call.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{connect_app, initialize, mcp, next_request_id, send, tool_exact},
    as_member,
    callers::ConnectedApp,
    two_workspaces::two_workspaces,
    world::{Workspace, WorldBuilder},
};

/// The world: the owner's app "laptop", the agents rook and pike (the owner
/// manages both), and grace, who has a DM with the owner.
async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .project("WORK")
        .person("grace", "member")
        .agent("rook", "member")
        .agent("pike", "member")
        .connected_app("laptop")
        .build(name)
        .await
}

async fn grant_of(world: &Workspace, person: Uuid) -> Uuid {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM mcp_oauth_grants WHERE actor_id = $1 AND revoked_at IS NULL \
         ORDER BY created_at LIMIT 1",
    )
    .bind(person)
    .fetch_one(world.pool())
    .await
    .expect("the app's grant")
}

/// The owner, signed in, runs one of the three operations.
async fn as_owner(world: &Workspace, name: &str, input: Value) -> (StatusCode, Value) {
    world
        .owner
        .browser
        .op_in(&world.app, world.organization, name, input)
        .await
}

async fn call(world: &Workspace, app: &ConnectedApp, name: &str, arguments: Value) -> Value {
    tool_exact(&world.app, &app.token, &app.session, name, arguments).await
}

/// The tools a session is listed, by name.
async fn listed(world: &Workspace, token: &str, session: &str) -> Vec<Value> {
    let response = mcp(
        &world.app,
        token,
        Some(session),
        json!({ "jsonrpc": "2.0", "id": next_request_id(), "method": "tools/list" }),
    )
    .await;
    let bytes = axum::body::to_bytes(response.into_body(), 8_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    let answer: Value = serde_json::from_str(json).unwrap_or_else(|_| panic!("{text}"));
    answer["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("{answer}"))
        .clone()
}

async fn channel(world: &Workspace) -> String {
    let (status, made) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{}/channels", world.project("WORK")),
            Some("channel-acting"),
            json!({ "name": "acting" }),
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

async fn author_and_app(world: &Workspace, message: &str) -> (Uuid, Option<Uuid>) {
    sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT author_actor_id, via_oauth_grant_id FROM messages WHERE id = $1",
    )
    .bind(Uuid::parse_str(message).expect("message id"))
    .fetch_one(world.pool())
    .await
    .expect("message")
}

#[tokio::test]
async fn a_call_acts_as_the_account_it_names_and_only_a_bound_one() {
    let Some(world) = world("acting_as_names").await else {
        return;
    };
    let laptop = &world.apps["laptop"];
    let rook = &world.agents["rook"];
    let pike = &world.agents["pike"];
    let grant = grant_of(&world, laptop.person).await;
    let general = channel(&world).await;
    let say = |text: &str| json!({ "conversationId": general, "text": text });
    let with = |mut arguments: Value, account: &str| {
        arguments["actAs"] = json!(account);
        arguments
    };

    // With no agent bound there is no choice: the tool list says nothing of
    // it, a call may say "me" or nothing, and naming anyone else is refused.
    let tools = listed(&world, &laptop.token, &laptop.session).await;
    assert!(
        tools
            .iter()
            .all(|tool| tool["inputSchema"]["properties"]["actAs"].is_null()),
        "no actAs before there is a choice"
    );
    let plain = call(&world, laptop, "message_send", say("as before")).await;
    assert_eq!(plain["outcome"], "ok", "{plain}");
    let me = call(&world, laptop, "message_send", with(say("as me"), "me")).await;
    assert_eq!(me["outcome"], "ok", "{me}");
    let early = call(
        &world,
        laptop,
        "message_send",
        with(say("too soon"), "rook"),
    )
    .await;
    assert_eq!(early["outcome"], "invalid_request", "{early}");
    assert_eq!(early["field"], "actAs", "{early}");

    // The app can read who it acts as, but can't add an agent to itself.
    let seen = call(
        &world,
        laptop,
        "connected_app_agent_list",
        json!({ "appId": grant }),
    )
    .await;
    assert_eq!(seen["outcome"], "ok", "{seen}");
    assert_eq!(seen["value"]["agents"], json!([]));
    let handles = |agents: &Value| {
        agents
            .as_array()
            .expect("agents")
            .iter()
            .map(|agent| agent["handle"].as_str().expect("handle").to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(handles(&seen["value"]["available"]), ["pike", "rook"]);
    let own_try = call(
        &world,
        laptop,
        "connected_app_agent_add",
        json!({ "appId": grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(own_try["outcome"], "permission_denied", "{own_try}");
    // Nor can grace bind the owner's app, or the owner an app that isn't
    // theirs.
    let (_, graces) = world.people["grace"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "connected_app_agent_add",
            json!({ "appId": grant, "agentConnectionId": rook.connection }),
        )
        .await;
    assert_eq!(graces["outcome"], "not_found", "{graces}");
    let (_, stray) = as_owner(
        &world,
        "connected_app_agent_add",
        json!({ "appId": Uuid::now_v7(), "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(stray["outcome"], "not_found", "{stray}");
    let bound = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM connected_app_agents")
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(bound, 0, "nothing was bound by any of those");

    // The owner, signed in, binds rook.
    let (status, now) = as_owner(
        &world,
        "connected_app_agent_add",
        json!({ "appId": grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{now}");
    assert_eq!(handles(&now["agents"]), ["rook"]);
    assert_eq!(handles(&now["available"]), ["pike"]);

    // Now every tool takes actAs and requires it, for this app only.
    let tools = listed(&world, &laptop.token, &laptop.session).await;
    assert!(!tools.is_empty());
    for tool in &tools {
        assert_eq!(
            tool["inputSchema"]["properties"]["actAs"]["enum"],
            json!(["me", "rook"]),
            "{tool}"
        );
        assert!(
            tool["inputSchema"]["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!("actAs"))),
            "{tool}"
        );
    }
    let rooks_own = listed(&world, &rook.token, &rook.session).await;
    assert!(
        rooks_own
            .iter()
            .all(|tool| tool["inputSchema"]["properties"]["actAs"].is_null()),
        "an agent's own sign-in has no choice to make"
    );

    // A call that doesn't say is refused, and nothing is posted as anyone.
    let unsaid = call(&world, laptop, "message_send", say("as whom?")).await;
    assert_eq!(unsaid["outcome"], "invalid_request", "{unsaid}");
    assert_eq!(unsaid["field"], "actAs", "{unsaid}");
    let words = unsaid["message"].as_str().expect("message");
    assert!(
        words.contains("\"me\"") && words.contains("\"rook\""),
        "{words}"
    );
    let posted = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE conversation_id = $1 AND author_actor_id = ANY($2)",
    )
    .bind(Uuid::parse_str(&general).expect("channel id"))
    .bind(vec![laptop.person, rook.actor])
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(posted, 2, "only the two from before");

    // Several requests in one body, where none could say its own account,
    // are not read at all.
    let several = mcp(
        &world.app,
        &laptop.token,
        Some(&laptop.session),
        json!([{ "jsonrpc": "2.0", "id": next_request_id(), "method": "tools/call",
                 "params": { "name": "message_send", "arguments": say("in a batch") } }]),
    )
    .await;
    assert_eq!(several.status(), StatusCode::BAD_REQUEST);

    // As the person: theirs, through the app.
    let mine = call(&world, laptop, "message_send", with(say("mine"), "me")).await;
    assert_eq!(mine["outcome"], "ok", "{mine}");
    let message = mine["value"]["messageId"].as_str().expect("message");
    assert_eq!(
        author_and_app(&world, message).await,
        (laptop.person, Some(grant))
    );

    // As rook: rook's, through the same app, by handle, @handle or id, and
    // through tool_run with the account said inside or beside.
    for (key, account) in [
        ("handle", "rook".to_owned()),
        ("at", "@Rook".to_owned()),
        ("id", rook.actor.to_string()),
    ] {
        let rooks = call(
            &world,
            laptop,
            "message_send",
            with(say(&format!("rook by {key}")), &account),
        )
        .await;
        assert_eq!(rooks["outcome"], "ok", "{rooks}");
        let message = rooks["value"]["messageId"].as_str().expect("message");
        assert_eq!(
            author_and_app(&world, message).await,
            (rook.actor, Some(grant)),
            "by {key}"
        );
    }
    let inside = call(
        &world,
        laptop,
        "tool_run",
        json!({ "name": "message_send", "arguments": with(say("run inside"), "rook") }),
    )
    .await;
    assert_eq!(inside["outcome"], "ok", "{inside}");
    let beside = call(
        &world,
        laptop,
        "tool_run",
        json!({ "name": "message_send", "arguments": say("run beside"), "actAs": "rook" }),
    )
    .await;
    assert_eq!(beside["outcome"], "ok", "{beside}");
    for answer in [&inside, &beside] {
        let message = answer["value"]["messageId"].as_str().expect("message");
        assert_eq!(author_and_app(&world, message).await.0, rook.actor);
    }
    let twice = call(
        &world,
        laptop,
        "tool_run",
        json!({ "name": "message_send", "arguments": with(say("which?"), "me"), "actAs": "rook" }),
    )
    .await;
    assert_eq!(twice["outcome"], "invalid_request", "{twice}");

    // The audit trail has the app, the account it named, and that the app
    // named it.
    let (class, audited_grant, audited_connection, credential) =
        sqlx::query_as::<_, (String, Option<Uuid>, Option<Uuid>, Option<Uuid>)>(
            "SELECT authentication_class, mcp_oauth_grant_id, external_agent_connection_id, \
                    mcp_credential_id \
             FROM audit_events WHERE actor_id = $1 ORDER BY id DESC LIMIT 1",
        )
        .bind(rook.actor)
        .fetch_one(world.pool())
        .await
        .expect("rook's audit row");
    assert_eq!(class, "mcp_oauth_claimed");
    assert_eq!(audited_grant, Some(grant));
    assert_eq!(audited_connection, Some(rook.connection));
    // The credential is the binding's own, an agent credential whose secret
    // was never issued, not one of rook's tokens.
    let binding = sqlx::query_scalar::<_, Uuid>(
        "SELECT backing_credential_id FROM connected_app_agents WHERE grant_id = $1",
    )
    .bind(grant)
    .fetch_one(world.pool())
    .await
    .expect("the binding's credential");
    assert_eq!(credential, Some(binding));

    // An agent that isn't bound and one that doesn't exist read the same.
    let unbound = call(&world, laptop, "message_send", with(say("pike?"), "pike")).await;
    let nobody = call(&world, laptop, "message_send", with(say("who?"), "nobody")).await;
    let by_id = call(
        &world,
        laptop,
        "message_send",
        with(say("pike by id?"), &pike.actor.to_string()),
    )
    .await;
    assert_eq!(unbound["outcome"], "invalid_request", "{unbound}");
    assert_eq!(unbound["message"], nobody["message"]);
    assert_eq!(unbound["message"], by_id["message"]);

    // Unbinding stops the next call as rook; the app still acts as its
    // person, and with no choice left needn't say so.
    let (status, after) = as_owner(
        &world,
        "connected_app_agent_remove",
        json!({ "appId": grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["agents"], json!([]));
    let gone = call(
        &world,
        laptop,
        "message_send",
        with(say("still rook?"), "rook"),
    )
    .await;
    assert_eq!(gone["outcome"], "invalid_request", "{gone}");
    let plain = call(&world, laptop, "message_send", say("me again")).await;
    assert_eq!(plain["outcome"], "ok", "{plain}");
}

#[tokio::test]
async fn a_call_as_an_agent_has_the_agents_access_not_the_persons() {
    let Some(world) = world("acting_as_access").await else {
        return;
    };
    let laptop = &world.apps["laptop"];
    let rook = &world.agents["rook"];
    let grace = &world.people["grace"];
    let grant = grant_of(&world, laptop.person).await;
    let (status, bound) = as_owner(
        &world,
        "connected_app_agent_add",
        json!({ "appId": grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bound}");

    // The owner's DM with grace: the app reads it as the owner, never as
    // rook, who isn't in it.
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
    let read = |account: &'static str| {
        call(
            &world,
            laptop,
            "conversation_get",
            json!({ "conversationId": dm, "actAs": account }),
        )
    };
    let as_me = read("me").await;
    assert_eq!(as_me["outcome"], "ok", "{as_me}");
    let as_rook = read("rook").await;
    assert_eq!(as_rook["outcome"], "not_found", "{as_rook}");
    let said = call(
        &world,
        laptop,
        "message_send",
        json!({ "conversationId": dm, "text": "hello", "actAs": "rook" }),
    )
    .await;
    assert_eq!(said["outcome"], "not_found", "{said}");

    // A member's reach, not an owner's: rook can't change the project
    // through the owner's app, though the owner can.
    let describe = |account: &'static str| {
        call(
            &world,
            laptop,
            "space_update",
            json!({ "spaceId": world.project("WORK"),
                    "description": format!("Described by {account}"), "actAs": account }),
        )
    };
    let rooks = describe("rook").await;
    assert_eq!(rooks["outcome"], "permission_denied", "{rooks}");
    let owners = describe("me").await;
    assert_eq!(owners["outcome"], "ok", "{owners}");

    // An app given read only stays read only as the agent, whose own
    // connection could write.
    let token = connect_app(&world.app, &world.owner.browser, "reader", "read").await;
    let session = initialize(&world.app, &token).await.expect("session");
    let reader = ConnectedApp {
        person: laptop.person,
        token,
        session,
    };
    let reader_grant = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM mcp_oauth_grants WHERE actor_id = $1 AND id <> $2 AND revoked_at IS NULL",
    )
    .bind(laptop.person)
    .bind(grant)
    .fetch_one(world.pool())
    .await
    .expect("the reader's grant");
    let (status, bound) = as_owner(
        &world,
        "connected_app_agent_add",
        json!({ "appId": reader_grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bound}");
    let general = channel(&world).await;
    let write = call(
        &world,
        &reader,
        "message_send",
        json!({ "conversationId": general, "text": "no", "actAs": "rook" }),
    )
    .await;
    assert_eq!(write["outcome"], "permission_denied", "{write}");
    let look = call(
        &world,
        &reader,
        "conversation_get",
        json!({ "conversationId": general, "actAs": "rook" }),
    )
    .await;
    assert_eq!(look["outcome"], "ok", "{look}");

    // Rotating the agent's token ends everything that acted as it, this
    // too: the binding names no one at the next call, until the owner adds
    // the agent again.
    let (home, version) = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT project_id, version FROM external_agent_connections WHERE id = $1",
    )
    .bind(rook.connection)
    .fetch_one(world.pool())
    .await
    .expect("rook's connection");
    let (status, rotated) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!(
                "/api/v1/projects/{home}/external-agents/{}/credentials/rotate",
                rook.connection
            ),
            None,
            json!({ "expectedVersion": version }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let off = read("rook").await;
    assert_eq!(off["outcome"], "invalid_request", "{off}");
    let (status, again) = as_owner(
        &world,
        "connected_app_agent_add",
        json!({ "appId": grant, "agentConnectionId": rook.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    let back = call(
        &world,
        laptop,
        "conversation_get",
        json!({ "conversationId": general, "actAs": "rook" }),
    )
    .await;
    assert_eq!(back["outcome"], "ok", "{back}");
    let live = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM account_credentials credential \
         JOIN connected_app_agents bound ON bound.backing_credential_id = credential.id \
         WHERE bound.grant_id = $1 AND credential.status = 'active'",
    )
    .bind(grant)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(live, 1, "one live credential for the one binding");

    // An app connected for one project is held to that project, so it
    // acts as nobody else: with the same binding on file, a call can't name
    // the agent, and the owner can't list or add agents for it.
    sqlx::query("UPDATE mcp_oauth_grants SET account_wide = false WHERE id = $1")
        .bind(grant)
        .execute(world.pool())
        .await
        .expect("one project only");
    let held = call(
        &world,
        laptop,
        "conversation_get",
        json!({ "conversationId": general, "actAs": "rook" }),
    )
    .await;
    assert_eq!(held["outcome"], "invalid_request", "{held}");
    assert_eq!(held["field"], "actAs", "{held}");
    let tools = listed(&world, &laptop.token, &laptop.session).await;
    assert!(
        tools
            .iter()
            .all(|tool| tool["inputSchema"]["properties"]["actAs"].is_null()),
        "a one-project app has no choice of account"
    );
    for (operation, input) in [
        ("connected_app_agent_list", json!({ "appId": grant })),
        (
            "connected_app_agent_add",
            json!({ "appId": grant, "agentConnectionId": world.agents["pike"].connection }),
        ),
    ] {
        let (_, refused) = as_owner(&world, operation, input).await;
        assert_eq!(refused["outcome"], "not_found", "{operation}: {refused}");
    }

    // Disconnecting the app takes its agents with it.
    let (status, gone) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/account/connected-apps/{grant}/revoke"),
            None,
            json!({}),
        ),
    )
    .await;
    assert!(status.is_success(), "{gone}");
    let left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM connected_app_agents WHERE grant_id = $1",
    )
    .bind(grant)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(left, 0);
}

/// Managing an agent is not holding its role. A manager's app acts as an
/// agent only while the agent's role where it works is within what the
/// manager holds there, as issuing the agent's token requires.
#[tokio::test]
async fn an_app_acts_only_as_an_agent_that_holds_no_more_than_its_person() {
    let Some(world) = world("acting_as_within").await else {
        return;
    };
    let grace = &world.people["grace"];
    let pike = &world.agents["pike"];
    // Grace is a workspace admin, and an admin in the project, so holds
    // "manage agents" in both; she is named a manager of pike, a member.
    sqlx::query(
        "UPDATE organization_memberships SET role = 'admin' \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(grace.actor)
    .execute(world.pool())
    .await
    .expect("make grace a workspace admin");
    let graces_role = |role_id: Option<Uuid>| {
        let pool = world.pool().clone();
        let (pike, grace) = (pike.connection, grace.actor);
        async move {
            let changed = sqlx::query(
                "UPDATE project_memberships SET role = 'admin', role_id = $3 \
                 WHERE actor_id = $2 AND project_id = \
                   (SELECT project_id FROM external_agent_connections WHERE id = $1)",
            )
            .bind(pike)
            .bind(grace)
            .bind(role_id)
            .execute(&pool)
            .await
            .expect("grace's role in pike's project");
            assert_eq!(changed.rows_affected(), 1, "grace is in pike's project");
        }
    };
    graces_role(None).await;
    let (status, named) = as_owner(
        &world,
        "agent_managers_set",
        json!({ "agent": pike.actor, "add": [grace.actor] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{named}");
    let token = connect_app(&world.app, &grace.browser, "graces", "full").await;
    let session = initialize(&world.app, &token).await.expect("session");
    let graces = ConnectedApp {
        person: grace.actor,
        token,
        session,
    };
    let grant = grant_of(&world, grace.actor).await;
    let bind = json!({ "appId": grant, "agentConnectionId": pike.connection });
    let as_grace = |operation: &'static str, input: Value| {
        grace
            .browser
            .op_in(&world.app, world.organization, operation, input)
    };
    let (status, bound) = as_grace("connected_app_agent_add", bind.clone()).await;
    assert_eq!(status, StatusCode::OK, "{bound}");
    let general = channel(&world).await;
    let look = || {
        call(
            &world,
            &graces,
            "conversation_get",
            json!({ "conversationId": general, "actAs": "pike" }),
        )
    };
    let seen = look().await;
    assert_eq!(seen["outcome"], "ok", "{seen}");

    // Grace's role in the project is narrowed to one that still manages
    // agents but can't write there, as pike can. Her app can't act as pike
    // from the next call on, the list no longer offers it, and it can't be
    // added again.
    let (status, keepers) = as_owner(
        &world,
        "role_create",
        json!({
            "name": "Agent keepers",
            "baseRole": "admin",
            "permissions": ["agents.manage", "tasks.view"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{keepers}");
    let keepers = keepers["id"]
        .as_str()
        .and_then(|id| id.parse::<Uuid>().ok())
        .expect("the role's id");
    graces_role(Some(keepers)).await;
    let refused = look().await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert_eq!(refused["field"], "actAs", "{refused}");
    let (status, listed) = as_grace("connected_app_agent_list", json!({ "appId": grant })).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    // Still listed, as paused, so she can take it off.
    assert_eq!(
        listed["agents"][0]["accountId"],
        json!(pike.actor),
        "{listed}"
    );
    assert_eq!(listed["agents"][0]["paused"], json!(true), "{listed}");
    assert!(
        !listed["available"]
            .to_string()
            .contains(&pike.actor.to_string()),
        "{listed}"
    );
    let (_, again) = as_grace("connected_app_agent_add", bind.clone()).await;
    assert_eq!(again["outcome"], "not_found", "{again}");

    // With her role back, the same binding serves again.
    graces_role(None).await;
    let back = look().await;
    assert_eq!(back["outcome"], "ok", "{back}");

    // A long call made while she could, and run once she can't, doesn't
    // run: the job asks again, as a fresh call would be asked.
    let batch = |request: &'static str| {
        call(
            &world,
            &graces,
            "task_create_many",
            json!({
                "spaceId": world.project("WORK"),
                "clientRequestId": request,
                "actAs": "pike",
                "tasks": (0..26)
                    .map(|index| json!({ "title": format!("Kept {index}") }))
                    .collect::<Vec<_>>(),
            }),
        )
    };
    let started = batch("kept-while-she-could").await;
    assert_eq!(started["outcome"], "started", "{started}");
    let done = super::support::long::finished(world.pool(), started).await;
    assert_eq!(done["outcome"], "ok", "{done}");
    let started = batch("kept-then-narrowed").await;
    assert_eq!(started["outcome"], "started", "{started}");
    graces_role(Some(keepers)).await;
    let refused = super::support::long::finished(world.pool(), started).await;
    assert_eq!(refused["outcome"], "unauthenticated", "{refused}");

    // Taken off while paused, it doesn't come back with her role.
    let (status, removed) = as_grace("connected_app_agent_remove", bind).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["agents"], json!([]), "{removed}");
    graces_role(None).await;
    let gone = look().await;
    assert_eq!(gone["outcome"], "invalid_request", "{gone}");
}

/// Where an account's roles are set straight in the tables, for the two
/// tests of ruling R60 below.
async fn workspace_role(world: &Workspace, account: Uuid, role: &str) {
    let changed = sqlx::query(
        "UPDATE organization_memberships SET role = $3, role_id = NULL \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(account)
    .bind(role)
    .execute(world.pool())
    .await
    .expect("workspace role");
    assert_eq!(changed.rows_affected(), 1, "in the workspace");
}

async fn space_role(world: &Workspace, space: Uuid, account: Uuid, role: &str) {
    let changed = sqlx::query(
        "UPDATE project_memberships SET role = $3, role_id = NULL \
         WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(space)
    .bind(account)
    .bind(role)
    .execute(world.pool())
    .await
    .expect("space role");
    assert_eq!(changed.rows_affected(), 1, "in the space");
}

/// A project nobody but the owner is in.
async fn side_project(world: &Workspace) -> Uuid {
    let (status, side) = as_owner(
        world,
        "space_create",
        json!({ "key": "SIDE", "name": "Side", "shape": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{side}");
    side["id"]
        .as_str()
        .and_then(|id| id.parse::<Uuid>().ok())
        .expect("the side project")
}

/// A project nobody but the owner is in, with `agent` added to it.
async fn side_project_with(world: &Workspace, agent: Uuid) -> Uuid {
    let side = side_project(world).await;
    add_to(world, side, agent).await;
    side
}

async fn add_to(world: &Workspace, side: Uuid, agent: Uuid) {
    let (status, added) = as_owner(
        world,
        "space_member_add",
        json!({ "spaceId": side, "account": agent, "role": "member" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
}

/// Ruling R60, the rule itself (`access::may_run_agent`): someone runs an
/// agent only while they hold what it holds in its workspace and in its
/// home space, its groups' roles there included. What it was given in a
/// space they aren't in is not asked of them.
#[tokio::test]
async fn running_an_agent_takes_what_it_holds_in_its_workspace_and_home_space() {
    use agent_workspace_server::{
        access::{self, Running},
        db::scoped_tx,
        error::AppError,
    };

    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("grace", "member")
        .agent("pike", "member")
        .custom_role_on("Leads", "admin", &["projects.view", "members.manage"])
        .build("acting_as_rule")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let grace = world.people["grace"].actor;
    let pike = world.agents["pike"].actor;
    let home = sqlx::query_scalar::<_, Uuid>(
        "SELECT project_id FROM external_agent_connections WHERE id = $1",
    )
    .bind(world.agents["pike"].connection)
    .fetch_one(pool)
    .await
    .expect("pike's home space");
    let asked = |agent: Option<Uuid>, given: Option<(&'static str, Option<Uuid>)>| async move {
        as_member(grace, async {
            let mut connection = scoped_tx(pool).await.expect("begin");
            let running = Running {
                workspace: world.organization,
                home,
                agent,
                given,
            };
            access::may_run_agent(&mut connection, grace, running).await
        })
        .await
    };
    let runs = |given| async move { asked(Some(pike), given).await.expect("the rule") };

    // Equals: members of the workspace and of pike's home space.
    for account in [grace, pike] {
        workspace_role(&world, account, "member").await;
        space_role(&world, home, account, "member").await;
    }
    assert!(runs(None).await);

    // Pike is added to a project grace isn't in, and made an admin there.
    // That comes with pike: whoever gave it held it, and it is not asked
    // of grace.
    let side = side_project_with(&world, pike).await;
    space_role(&world, side, pike, "admin").await;
    let grace_there = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(side)
    .bind(grace)
    .fetch_one(pool)
    .await
    .expect("count");
    assert_eq!(grace_there, 0, "grace isn't in the side project");
    assert!(runs(None).await);

    // More than grace in the workspace: not run by her.
    workspace_role(&world, pike, "admin").await;
    assert!(!runs(None).await);
    workspace_role(&world, pike, "member").await;
    assert!(runs(None).await);

    // More than grace in its home space: not run by her either. A role it
    // is being given stands in for the one it holds.
    space_role(&world, home, pike, "admin").await;
    assert!(!runs(None).await);
    assert!(runs(Some(("viewer", None))).await);
    space_role(&world, home, pike, "member").await;
    assert!(runs(None).await);
    assert!(!runs(Some(("admin", None))).await);
    assert!(matches!(
        asked(Some(pike), Some(("no such role", None))).await,
        Err(AppError::Validation(_))
    ));

    // A role given to one of pike's groups in its home space counts as
    // pike's own does.
    let leads: Uuid = world.roles["Leads"].parse().expect("role");
    let group = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO account_groups (id, workspace_id, handle, name) \
         VALUES (gen_random_uuid(), $1, 'leads', 'Leads') RETURNING id",
    )
    .bind(world.organization)
    .fetch_one(pool)
    .await
    .expect("group");
    sqlx::query(
        "INSERT INTO account_group_members (group_id, workspace_id, account_id) VALUES ($1, $2, $3)",
    )
    .bind(group)
    .bind(world.organization)
    .bind(pike)
    .execute(pool)
    .await
    .expect("group member");
    assert!(runs(None).await);
    sqlx::query(
        "INSERT INTO role_grants (id, workspace_id, space_id, group_id, role_id, granted_by_actor_id) \
         VALUES (gen_random_uuid(), $1, $2, $3, $4, $5)",
    )
    .bind(world.organization)
    .bind(home)
    .bind(group)
    .bind(leads)
    .bind(world.owner.actor)
    .execute(pool)
    .await
    .expect("the group's role in pike's home space");
    assert!(!runs(None).await);
    sqlx::query("DELETE FROM role_grants WHERE group_id = $1")
        .bind(group)
        .execute(pool)
        .await
        .expect("take the group's role back");
    assert!(runs(None).await);

    // An agent about to be made: the role it is given, and the workspace's
    // role for new agents.
    assert!(asked(None, Some(("member", None))).await.expect("the rule"));
    assert!(!asked(None, Some(("admin", None))).await.expect("the rule"));

    // Its home space is archived: pike goes on working elsewhere, so grace
    // can still take a new token for it. The two are compared as the
    // archive kept them.
    let archive = async |archived: bool| {
        sqlx::query(
            "UPDATE projects SET archived_at = CASE WHEN $2 THEN now() END, \
                    archived_by_actor_id = CASE WHEN $2 THEN $3 END \
             WHERE id = $1",
        )
        .bind(home)
        .bind(archived)
        .bind(world.owner.actor)
        .execute(pool)
        .await
        .expect("archive pike's home space");
    };
    archive(true).await;
    assert!(runs(None).await);
    space_role(&world, home, pike, "admin").await;
    assert!(!runs(None).await);
    space_role(&world, home, pike, "member").await;
    archive(false).await;

    // Someone who isn't in its home space runs nothing there.
    sqlx::query(
        "UPDATE project_memberships SET enabled = false WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(home)
    .bind(grace)
    .execute(pool)
    .await
    .expect("grace leaves pike's home space");
    assert!(!runs(None).await);
}

/// The add-member list names everyone who manages an agent, not only its
/// named managers: the account that owns it, and for an agent a workspace
/// owns, whoever manages every agent there. The person looking is left out.
#[tokio::test]
async fn the_add_member_list_names_everyone_who_manages_an_agent() {
    let Some(world) = world("acting_as_named").await else {
        return;
    };
    let grace = &world.people["grace"];
    let pike = world.agents["pike"].actor;
    let side = side_project(&world).await;
    // Grace manages members, in the workspace and in the side project; as
    // an admin she doesn't manage every agent.
    workspace_role(&world, grace.actor, "admin").await;
    add_to(&world, side, grace.actor).await;
    space_role(&world, side, grace.actor, "admin").await;
    let owners_name = sqlx::query_scalar::<_, String>(
        "SELECT display_name FROM organization_actor_profiles \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(world.owner.actor)
    .fetch_one(world.pool())
    .await
    .expect("the owner's name");
    let owned_by = async |account: Option<Uuid>, workspace: Option<Uuid>| {
        sqlx::query(
            "UPDATE actors SET owner_account_id = $2, owner_workspace_id = $3 WHERE id = $1",
        )
        .bind(pike)
        .bind(account)
        .bind(workspace)
        .execute(world.pool())
        .await
        .expect("pike's owner");
    };
    let managers = async || {
        let (status, candidates) = send(
            &world.app,
            grace.browser.request(
                "GET",
                &format!("/api/v1/projects/{side}/member-candidates"),
                None,
                Value::Null,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{candidates}");
        candidates
            .as_array()
            .expect("candidates")
            .iter()
            .find(|candidate| candidate["actorId"] == json!(pike))
            .map(|pike| {
                (
                    pike["managedBy"].clone(),
                    pike["managedElsewhere"] == json!(true),
                )
            })
            .expect("pike can be added")
    };

    // Nobody is named as pike's manager.
    sqlx::query("DELETE FROM account_managers WHERE account_id = $1")
        .bind(pike)
        .execute(world.pool())
        .await
        .expect("no named managers");
    // The workspace owns pike: its owner manages every agent in it.
    owned_by(None, Some(world.organization)).await;
    assert_eq!(managers().await, (json!([owners_name]), false));
    // The owner's own account owns pike.
    owned_by(Some(world.owner.actor), None).await;
    assert_eq!(managers().await, (json!([owners_name]), false));
    // Grace owns pike: she is the one looking, so nobody else is named.
    owned_by(Some(grace.actor), None).await;
    assert_eq!(managers().await, (json!([]), false));

    // AWD-261: another workspace's person or the workspace itself is said to
    // be there, and never named, to someone who is only in this one.
    let (elsewhere, stranger) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Elsewhere', $2)")
        .bind(elsewhere)
        .bind(format!("elsewhere-{}", elsewhere.simple()))
        .execute(world.pool())
        .await
        .expect("another workspace");
    sqlx::query("INSERT INTO actors (id, kind) VALUES ($1, 'human')")
        .bind(stranger)
        .execute(world.pool())
        .await
        .expect("someone in it");
    sqlx::query(
        "INSERT INTO users (id, actor_id, login_name, display_name) \
         VALUES ($1, $1, $2, 'Not From Here')",
    )
    .bind(stranger)
    .bind(format!("stranger-{}", stranger.simple()))
    .execute(world.pool())
    .await
    .expect("their sign-in");
    owned_by(None, Some(elsewhere)).await;
    assert_eq!(managers().await, (json!([]), true));
    owned_by(Some(stranger), None).await;
    assert_eq!(managers().await, (json!([]), true));
    owned_by(None, Some(world.organization)).await;
    sqlx::query(
        "INSERT INTO account_managers (account_id, manager_account_id, added_by_actor_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(pike)
    .bind(stranger)
    .bind(world.owner.actor)
    .execute(world.pool())
    .await
    .expect("a named manager from elsewhere");
    assert_eq!(managers().await, (json!([owners_name]), true));
}

/// Ruling R60 through the paths that hand an agent out. An agent added to
/// a space its manager isn't in brings that space to whoever runs it: the
/// manager's app reads it as the agent (and not as the manager), and the
/// manager may take a new token for it. An agent that holds more than its
/// manager in the workspace is refused on both paths.
#[tokio::test]
async fn what_an_agent_was_given_elsewhere_comes_with_it_to_whoever_runs_it() {
    let Some(world) = world("acting_as_elsewhere").await else {
        return;
    };
    let grace = &world.people["grace"];
    let pike = &world.agents["pike"];
    let (home, _) = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT project_id, version FROM external_agent_connections WHERE id = $1",
    )
    .bind(pike.connection)
    .fetch_one(world.pool())
    .await
    .expect("pike's connection");
    // Grace is an admin of the workspace and of pike's home space, and a
    // named manager of pike.
    workspace_role(&world, grace.actor, "admin").await;
    space_role(&world, home, grace.actor, "admin").await;
    let (status, named) = as_owner(
        &world,
        "agent_managers_set",
        json!({ "agent": pike.actor, "add": [grace.actor] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{named}");
    let token = connect_app(&world.app, &grace.browser, "graces", "full").await;
    let session = initialize(&world.app, &token).await.expect("session");
    let graces = ConnectedApp {
        person: grace.actor,
        token,
        session,
    };
    let grant = grant_of(&world, grace.actor).await;
    let as_grace = |operation: &'static str, input: Value| {
        grace
            .browser
            .op_in(&world.app, world.organization, operation, input)
    };
    let (status, bound) = as_grace(
        "connected_app_agent_add",
        json!({ "appId": grant, "agentConnectionId": pike.connection }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bound}");

    // The owner adds pike to a project grace isn't in. The list they pick
    // pike from says who else runs it: grace, and so who the project is
    // shared with.
    let side = side_project(&world).await;
    let (status, candidates) = send(
        &world.app,
        world.owner.browser.request(
            "GET",
            &format!("/api/v1/projects/{side}/member-candidates"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{candidates}");
    let graces_name = sqlx::query_scalar::<_, String>(
        "SELECT display_name FROM organization_actor_profiles \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(grace.actor)
    .fetch_one(world.pool())
    .await
    .expect("grace's name");
    for candidate in candidates.as_array().expect("candidates") {
        let expected = if candidate["actorId"] == json!(pike.actor) {
            json!([graces_name])
        } else {
            json!([])
        };
        assert_eq!(candidate["managedBy"], expected, "{candidate}");
    }
    add_to(&world, side, pike.actor).await;
    let look = |account: &'static str| {
        call(
            &world,
            &graces,
            "task_list",
            json!({ "spaceId": side, "actAs": account }),
        )
    };
    let as_pike = look("pike").await;
    assert_eq!(as_pike["outcome"], "ok", "{as_pike}");
    let as_herself = look("me").await;
    assert_ne!(as_herself["outcome"], "ok", "{as_herself}");

    // Pike is given more than grace holds in the workspace. Her app no
    // longer acts as it, and she can't take a new token for it.
    let rotate = || async {
        let version = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM external_agent_connections WHERE id = $1",
        )
        .bind(pike.connection)
        .fetch_one(world.pool())
        .await
        .expect("version");
        send(
            &world.app,
            grace.browser.request(
                "POST",
                &format!(
                    "/api/v1/projects/{home}/external-agents/{}/credentials/rotate",
                    pike.connection
                ),
                None,
                json!({ "expectedVersion": version }),
            ),
        )
        .await
    };
    workspace_role(&world, pike.actor, "owner").await;
    let refused = look("pike").await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert_eq!(refused["field"], "actAs", "{refused}");
    let (status, listed) = as_grace("connected_app_agent_list", json!({ "appId": grant })).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["agents"][0]["paused"], json!(true), "{listed}");
    let (status, refused) = rotate().await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    // Nor a secret, which signs in as pike just the same.
    let secret = || {
        as_grace(
            "credential_create",
            json!({ "account": pike.actor, "name": "graces-way-in" }),
        )
    };
    let (status, refused) = secret().await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(refused.to_string().find("aw_").is_none(), "{refused}");

    // Back within what she holds, both work again, the side project
    // included.
    workspace_role(&world, pike.actor, "member").await;
    let back = look("pike").await;
    assert_eq!(back["outcome"], "ok", "{back}");
    let (status, made) = secret().await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let (status, rotated) = rotate().await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
}

/// The app and the agent it acts as may live in different workspaces of
/// the person's. Under row rules a call sees only the workspaces it is
/// scoped to, so binding from one workspace an agent in another, and then
/// acting as it, has to reach both.
#[tokio::test]
async fn an_app_acts_as_an_agent_in_another_workspace_of_its_persons() {
    let Some(worlds) = two_workspaces("acting_as_across").await else {
        return;
    };
    let (a, b) = (&worlds.a, &worlds.b);
    let owner =
        sqlx::query_scalar::<_, Uuid>("SELECT actor_id FROM users WHERE login_name = 'owner'")
            .fetch_one(&worlds.pool)
            .await
            .expect("A's owner");
    // A's owner is an owner of B too, and in the space B's agent lives in.
    sqlx::query(
        "INSERT INTO organization_memberships (organization_id, actor_id, role, enabled) \
         VALUES ($1, $2, 'owner', true)",
    )
    .bind(b.organization)
    .bind(owner)
    .execute(&worlds.pool)
    .await
    .expect("membership of B");
    sqlx::query(
        "INSERT INTO organization_actor_profiles (organization_id, actor_id, display_name, handle) \
         VALUES ($1, $2, 'Owner of both', 'both') ON CONFLICT (organization_id, actor_id) DO NOTHING",
    )
    .bind(b.organization)
    .bind(owner)
    .execute(&worlds.pool)
    .await
    .expect("profile in B");
    sqlx::query(
        "INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle) \
         SELECT $1, connection.project_id, $2, 'member', 'Owner of both', 'both' \
         FROM external_agent_connections connection WHERE connection.id = $3 \
         ON CONFLICT (project_id, actor_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(owner)
    .bind(b.agent_connection)
    .execute(&worlds.pool)
    .await
    .expect("membership of the agent's space");

    let token = connect_app(&worlds.app, &a.browser, "across", "full").await;
    let session = initialize(&worlds.app, &token).await.expect("session");
    let grant = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM mcp_oauth_grants WHERE actor_id = $1 AND revoked_at IS NULL \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(owner)
    .fetch_one(&worlds.pool)
    .await
    .expect("the app's grant");

    // Signed in, in workspace A, the owner binds B's agent, and sees it.
    let bind = json!({ "appId": grant, "agentConnectionId": b.agent_connection });
    let (status, bound) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_add",
            bind.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{bound}");
    assert_eq!(bound["agents"][0]["accountId"], json!(b.agent), "{bound}");
    let (status, seen) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_list",
            json!({ "appId": grant }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen["agents"][0]["accountId"], json!(b.agent), "{seen}");

    // The app, connected in A, writes in B as B's agent.
    let said = tool_exact(
        &worlds.app,
        &token,
        &session,
        "message_send",
        json!({ "conversationId": b.channel, "text": "from the other workspace",
                "actAs": b.agent.to_string() }),
    )
    .await;
    assert_eq!(said["outcome"], "ok", "{said}");
    let author =
        sqlx::query_scalar::<_, Uuid>("SELECT author_actor_id FROM messages WHERE id = $1")
            .bind(
                Uuid::parse_str(said["value"]["messageId"].as_str().expect("message")).expect("id"),
            )
            .fetch_one(&worlds.pool)
            .await
            .expect("message");
    assert_eq!(author, b.agent);
    // A long call as the agent is finished by a job in B, which checks
    // again what the call was made through: the app's grant, kept in A.
    let started = tool_exact(
        &worlds.app,
        &token,
        &session,
        "task_create_many",
        json!({
            "spaceId": b.project,
            "clientRequestId": "across-long",
            "actAs": b.agent.to_string(),
            "tasks": (0..26)
                .map(|index| json!({ "title": format!("Across {index}") }))
                .collect::<Vec<_>>(),
        }),
    )
    .await;
    assert_eq!(started["outcome"], "started", "{started}");
    let done = super::support::long::finished(&worlds.pool, started).await;
    assert_eq!(done["outcome"], "ok", "{done}");
    // And never as it where it isn't: A's channel is not B's agent's.
    let stray = tool_exact(
        &worlds.app,
        &token,
        &session,
        "message_send",
        json!({ "conversationId": a.channel, "text": "not here", "actAs": b.agent.to_string() }),
    )
    .await;
    assert_eq!(stray["outcome"], "not_found", "{stray}");

    // A subscription the app made as B's agent is pushed in the agent's
    // own scope, which can't see workspace A, where the app's grant is
    // kept. It stands all the same, and stops once the agent is unbound.
    let subscription = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_connections ( \
             id, home_workspace_id, account_id, reaches_all, name, webhook_url, push_cursor, \
             read_cursor, created_by_account_id, made_through_app, via_grant_id, \
             via_credential_id, subscription_key, expires_at, callback_verified_at) \
         SELECT $1, $2, $3, true, 'across', 'https://example.invalid/hook', \
                counter.next_position - 1, counter.next_position - 1, $3, false, $4, \
                bound.backing_credential_id, 'sub_0123456789abcdef0123456789abcdef', now() + interval '1 day', now() \
         FROM event_position_counter counter, connected_app_agents bound \
         WHERE bound.grant_id = $4 AND bound.account_id = $3",
    )
    .bind(subscription)
    .bind(b.organization)
    .bind(b.agent)
    .bind(grant)
    .execute(&worlds.pool)
    .await
    .expect("a subscription as B's agent");
    let pushed_state = || async {
        as_member(
            b.agent,
            agent_workspace_server::delivery::push::push(&worlds.state, subscription),
        )
        .await
        .expect("push");
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_connections WHERE id = $1")
            .bind(subscription)
            .fetch_one(&worlds.pool)
            .await
            .expect("state")
    };
    assert_eq!(
        pushed_state().await,
        "active",
        "the grant in A still counts"
    );
    let (status, _) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_remove",
            bind.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pushed_state().await, "push_disabled", "unbound, it stops");
    let (status, _) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_add",
            bind.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Two agents with one handle. A's agent has the same handle as B's, so
    // it can't be added beside it; but with B's switched off for a while it
    // can, and once B's is back the handle names neither: the tool list
    // gives both by account id, and a call says which that way.
    let (_, twin) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_add",
            json!({ "appId": grant, "agentConnectionId": a.agent_connection }),
        )
        .await;
    assert_eq!(twin["outcome"], "invalid_request", "{twin}");
    let switch = |enabled: bool| {
        sqlx::query(
            "UPDATE project_memberships membership SET enabled = $2 \
             FROM external_agent_connections connection \
             WHERE connection.id = $1 AND membership.project_id = connection.project_id \
               AND membership.actor_id = connection.actor_id",
        )
        .bind(b.agent_connection)
        .bind(enabled)
        .execute(&worlds.pool)
    };
    switch(false).await.expect("B's agent off");
    let (status, both) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_add",
            json!({ "appId": grant, "agentConnectionId": a.agent_connection }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{both}");
    switch(true).await.expect("B's agent back");
    let tools = mcp(
        &worlds.app,
        &token,
        Some(&session),
        json!({ "jsonrpc": "2.0", "id": next_request_id(), "method": "tools/list" }),
    )
    .await;
    let bytes = axum::body::to_bytes(tools.into_body(), 8_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
    let mut ids = vec![a.agent.to_string(), b.agent.to_string()];
    ids.sort();
    for id in &ids {
        assert!(text.contains(&format!("\"{id}\"")), "listed by account id");
    }
    let by_handle = tool_exact(
        &worlds.app,
        &token,
        &session,
        "message_send",
        json!({ "conversationId": a.channel, "text": "which mara?", "actAs": "mara" }),
    )
    .await;
    assert_eq!(by_handle["outcome"], "invalid_request", "{by_handle}");
    assert_eq!(by_handle["field"], "actAs", "{by_handle}");
    // The owner's list says what a call names each by, too.
    let (_, listed) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_list",
            json!({ "appId": grant }),
        )
        .await;
    let mut named = listed["agents"]
        .as_array()
        .expect("agents")
        .iter()
        .map(|agent| agent["actAs"].as_str().expect("actAs").to_owned())
        .collect::<Vec<_>>();
    named.sort();
    assert_eq!(named, ids, "{listed}");
    let by_id = tool_exact(
        &worlds.app,
        &token,
        &session,
        "message_send",
        json!({ "conversationId": a.channel, "text": "A's mara", "actAs": a.agent.to_string() }),
    )
    .await;
    assert_eq!(by_id["outcome"], "ok", "{by_id}");

    // Unbound from A again.
    let (status, after) = a
        .browser
        .op_in(
            &worlds.app,
            a.organization,
            "connected_app_agent_remove",
            bind,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["agents"].as_array().map(Vec::len), Some(1), "{after}");
    worlds.finish().await;
}
