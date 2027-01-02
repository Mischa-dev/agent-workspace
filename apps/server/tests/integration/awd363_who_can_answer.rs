//! Whom to tag, and never silence (AWD-363): `agent_ready_list` says what
//! an agent is for and whether it can answer the one asking, without giving
//! away a private conversation, and a tag whose run never starts says why
//! under the message.

use std::time::Duration;

use agent_workspace_server::jobs::{self, WorkerOptions};
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::send,
    callers::{Person, assert_absent},
    world::{Workspace, WorldBuilder},
};

async fn ask(world: &Workspace, person: &Person, op: &str, input: Value) -> Value {
    let (status, body) = person
        .browser
        .op_in(&world.app, world.organization, op, input)
        .await;
    assert!(status.is_success(), "{op}: {body}");
    body
}

/// The agent as `person` could ask it now.
async fn ready(world: &Workspace, person: &Person, agent: Uuid) -> Value {
    let answer = ask(
        world,
        person,
        "agent_ready_list",
        json!({ "accounts": [agent] }),
    )
    .await;
    answer["agents"][0].clone()
}

async fn run(world: &Workspace, sql: &str, id: Uuid) {
    let done = sqlx::query(sql)
        .bind(id)
        .execute(world.pool())
        .await
        .expect("setting the scene");
    assert!(done.rows_affected() > 0, "changed nothing: {sql}");
}

async fn channel(world: &Workspace, project: &str) -> Uuid {
    ask(
        world,
        &world.owner,
        "channel_create",
        json!({"projectId": project, "name": "general"}),
    )
    .await;
    sqlx::query_scalar(
        "SELECT id FROM conversations WHERE project_id = $1::uuid AND kind = 'channel' \
         ORDER BY created_at LIMIT 1",
    )
    .bind(project)
    .fetch_one(world.pool())
    .await
    .expect("channel")
}

/// Posts "please look" naming `agent`, and gives the message's id.
async fn tag(world: &Workspace, person: &Person, conversation: Uuid, agent: Uuid) -> Uuid {
    let (status, body) = send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": agent},
                {"type": "text", "text": " please look"}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{body}");
    sqlx::query_scalar(
        "SELECT message_id FROM conversation_entries \
         WHERE conversation_id = $1 AND message_id IS NOT NULL ORDER BY sequence DESC LIMIT 1",
    )
    .bind(conversation)
    .fetch_one(world.pool())
    .await
    .expect("message")
}

async fn status_lines(world: &Workspace, person: &Person, conversation: Uuid) -> Vec<Value> {
    let (status, body) = send(
        &world.app,
        person.browser.request(
            "GET",
            &format!("/api/v1/conversations/{conversation}/timeline"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert!(status.is_success(), "{body}");
    body["replyRequests"].as_array().expect("requests").clone()
}

async fn run_jobs(world: &Workspace) {
    for _ in 0..3 {
        jobs::run_due(
            &world.state,
            &jobs::default_registry(),
            &WorkerOptions {
                concurrency: 1,
                poll_interval: Duration::from_millis(20),
                lease: Duration::from_secs(30),
                worker_id: "awd363".to_owned(),
            },
        )
        .await
        .expect("run jobs");
    }
}

#[tokio::test]
async fn the_list_says_what_each_agent_is_for_and_who_can_answer_whom() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("anvil", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("awd363_ready")
        .await
    else {
        return;
    };
    let (anvil, rook) = (world.agents["anvil"].actor, world.agents["rook"].actor);
    let lena = &world.people["lena"];
    ask(
        &world,
        &world.owner,
        "profile_update",
        json!({"account": rook, "title": "Reviews pull requests"}),
    )
    .await;
    run(
        &world,
        "UPDATE external_agent_connections SET last_used_at = now() WHERE actor_id = $1",
        rook,
    )
    .await;
    run(
        &world,
        "UPDATE external_agent_connections SET last_used_at = now() - interval '2 days' \
         WHERE actor_id = $1",
        anvil,
    )
    .await;

    // The whole space: those that can answer first, though by name they
    // come after.
    let listed = ask(
        &world,
        lena,
        "agent_ready_list",
        json!({ "spaceId": world.project("WORK") }),
    )
    .await;
    let agents = listed["agents"].as_array().expect("agents");
    let place = |id: Uuid| {
        agents
            .iter()
            .position(|agent| agent["accountId"] == json!(id))
            .unwrap_or_else(|| panic!("{id} in {listed}"))
    };
    assert!(place(rook) < place(anvil), "{listed}");
    assert_eq!(
        agents[place(rook)]["about"],
        "Reviews pull requests",
        "{listed}"
    );
    assert_eq!(agents[place(rook)]["canAnswer"], true, "{listed}");
    assert_eq!(agents[place(anvil)]["why"], "not_running", "{listed}");
    assert!(
        !agents
            .iter()
            .any(|agent| agent["accountId"] == json!(lena.actor)),
        "a person is no agent: {listed}"
    );

    // Whom it answers is about who asks.
    run(
        &world,
        "UPDATE actors SET who_can_ask = 'owner' WHERE id = $1",
        rook,
    )
    .await;
    assert_eq!(ready(&world, lena, rook).await["why"], "not_for_you");
    assert_eq!(ready(&world, &world.owner, rook).await["canAnswer"], true);
    run(
        &world,
        "UPDATE actors SET who_can_ask = 'anyone' WHERE id = $1",
        rook,
    )
    .await;

    // It is woken by a call, and never picked up what Lena wrote to it in
    // their DM. She is told; nobody else learns there was anything.
    run(
        &world,
        "UPDATE external_agent_connections SET last_used_at = now() - interval '1 day' \
         WHERE actor_id = $1",
        rook,
    )
    .await;
    run(
        &world,
        "INSERT INTO agent_connections (id, home_workspace_id, account_id, name, webhook_url, \
                                        created_by_account_id) \
         SELECT gen_random_uuid(), membership.organization_id, $1, 'wake', \
                'https://agent.example/wake', $1 \
         FROM organization_memberships membership WHERE membership.actor_id = $1 LIMIT 1",
        rook,
    )
    .await;
    assert_eq!(ready(&world, lena, rook).await["canAnswer"], true);
    let dm: Uuid = world.conversations["lena+rook"].parse().expect("DM");
    tag(&world, lena, dm, rook).await;
    run(
        &world,
        "UPDATE reply_requests SET status = 'expired' WHERE agent_actor_id = $1",
        rook,
    )
    .await;
    let hers = ready(&world, lena, rook).await;
    assert_eq!(hers["why"], "not_picking_up", "{hers}");
    let owners = ready(&world, &world.owner, rook).await;
    assert_eq!(owners["canAnswer"], true, "{owners}");
    assert_absent(&owners, &["pick up", "please look"]);
    world.finish().await;
}

#[tokio::test]
async fn a_tag_that_starts_nothing_says_why_under_the_message() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("otto", "member")
        .person("nico", "member")
        .custom_role("Talkers", &["projects.view", "channels.post"])
        .build("awd363_tags")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let (lena, otto) = (&world.people["lena"], &world.people["otto"]);
    sqlx::query(
        "UPDATE project_memberships SET role = 'member', role_id = $3::uuid \
         WHERE project_id = $1::uuid AND actor_id = $2",
    )
    .bind(&work)
    .bind(otto.actor)
    .bind(&world.roles["Talkers"])
    .execute(world.pool())
    .await
    .expect("otto's role");
    run(
        &world,
        "DELETE FROM project_memberships WHERE actor_id = $1 \
         AND project_id IN (SELECT id FROM projects WHERE project_key = 'WORK')",
        world.people["nico"].actor,
    )
    .await;
    let general = channel(&world, &work).await;
    // Its worker, which nobody has signed in an account for yet.
    let (status, registered) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/execution-profiles"),
            Some("awd363-profile"),
            json!({}),
        ),
    )
    .await;
    assert!(status.is_success(), "{registered}");
    let worker = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM execution_workers WHERE project_id = $1::uuid AND pending_setup",
    )
    .bind(&work)
    .fetch_one(world.pool())
    .await
    .expect("the project's worker");
    let hers = ready(&world, lena, worker).await;
    assert_eq!(hers["why"], "no_account", "{hers}");
    assert_eq!(hers["name"], "Agent Workspace Worker", "{hers}");
    // Someone who isn't in the project learns nothing of its worker.
    let nobodys = ready(&world, &world.people["nico"], worker).await;
    assert!(nobodys.is_null(), "{nobodys}");
    says_why(&world, &world.owner, general, worker, "isn't set up yet").await;

    // Somebody else has since: it runs for them.
    run(
        &world,
        "UPDATE execution_profiles SET status = 'available' WHERE owner_actor_id = $1",
        world.owner.actor,
    )
    .await;
    run(
        &world,
        "UPDATE execution_workers SET enabled = true, pending_setup = false WHERE actor_id = $1",
        worker,
    )
    .await;

    // Its runs work in a repository, and the project has none.
    let hers = ready(&world, lena, worker).await;
    assert_eq!(hers["why"], "no_repository", "{hers}");
    says_why(&world, lena, general, worker, "has no code repository").await;
    sqlx::query(
        "INSERT INTO repositories (id, project_id, github_repository_id, owner, name, clone_url, \
             default_branch, mirror_path, enabled, trusted, preparation_state, prepared_at) \
         VALUES ($1, $2::uuid, 363, 'fixture', 'app', 'https://example.test/app.git', 'main', \
             '/tmp/agent-workspace-test-' || $1::text || '.git', true, true, 'ready', now())",
    )
    .bind(Uuid::now_v7())
    .bind(&work)
    .execute(world.pool())
    .await
    .expect("repository");

    // Said before anyone tags it: no account to run on, or no right to.
    let hers = ready(&world, lena, worker).await;
    assert_eq!(hers["why"], "no_account", "{hers}");
    assert_eq!(hers["about"], "Starts a coding run in WORK", "{hers}");
    assert_eq!(ready(&world, otto, worker).await["why"], "cant_start_runs");

    // And said after, to everyone who reads the channel.
    says_why(
        &world,
        lena,
        general,
        worker,
        "No signed-in provider account",
    )
    .await;
    says_why(&world, otto, general, worker, "can't start runs").await;

    own_agent_is_switched_off_and_on(&world, lena, &work, general, worker).await;
    world.finish().await;
}

/// The project's own agent leaves the @ list and starts nothing until it is
/// turned on again (AWD-399).
async fn own_agent_is_switched_off_and_on(
    world: &Workspace,
    lena: &Person,
    work: &str,
    general: Uuid,
    worker: Uuid,
) {
    let switch = async |person: &Person, more: Value| {
        let mut input = json!({"projectId": work, "profile": "@agent"});
        input
            .as_object_mut()
            .expect("input")
            .extend(more.as_object().expect("more").clone());
        person
            .browser
            .op_in(&world.app, world.organization, "agent_profile_set", input)
            .await
    };
    let offered = async || {
        let (status, body) = send(
            &world.app,
            lena.browser.request(
                "GET",
                &format!("/api/v1/projects/{work}/mentionable-actors?q=agent"),
                None,
                Value::Null,
            ),
        )
        .await;
        assert!(status.is_success(), "{body}");
        let ready = ask(world, lena, "agent_ready_list", json!({"spaceId": work})).await;
        let named = |list: &Value, key: &str| {
            list.as_array()
                .expect("agents")
                .iter()
                .any(|agent| agent[key] == json!(worker))
        };
        let (mentions, ready) = (
            named(&body["actors"], "id"),
            named(&ready["agents"], "accountId"),
        );
        assert_eq!(mentions, ready, "the two lists differ: {body}");
        mentions
    };
    assert!(offered().await);

    // Whoever manages the project's settings decides, and only on or off.
    let (status, body) = switch(lena, json!({"enabled": false})).await;
    assert!(status.is_client_error(), "a member turned it off: {body}");
    let (status, body) = switch(&world.owner, json!({"enabled": false, "name": "Robot"})).await;
    assert!(status.is_client_error(), "{body}");
    let (status, body) = switch(&world.owner, json!({"remove": true})).await;
    assert!(status.is_client_error(), "{body}");
    assert!(offered().await, "a refused change did something");

    let (status, body) = switch(&world.owner, json!({"enabled": false})).await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["profile"]["enabled"], false, "{body}");
    assert!(!offered().await, "still offered");
    let listed = ask(
        world,
        &world.owner,
        "agent_profile_list",
        json!({"projectId": work}),
    )
    .await;
    assert_eq!(listed["builtIn"]["enabled"], false, "{listed}");

    // Typed by hand all the same, it starts nothing, and a run nobody picked
    // an agent for says why it can't.
    let launches = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM launches")
            .fetch_one(world.pool())
            .await
            .expect("launches")
    };
    let before = launches().await;
    let _ = lena
        .browser
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({"conversationId": general, "text": "@agent please look"}),
        )
        .await;
    run_jobs(world).await;
    assert_eq!(launches().await, before, "a tag of it launched");
    let (status, thread) = lena
        .browser
        .op_in(
            &world.app,
            world.organization,
            "thread_start",
            json!({"conversationId": general, "name": "Parser", "text": "Where the parser stands"}),
        )
        .await;
    assert!(status.is_success(), "{thread}");
    let (status, body) = lena
        .browser
        .op_in(
            &world.app,
            world.organization,
            "run_start",
            json!({"threadId": thread["id"], "prompt": "Look at the parser"}),
        )
        .await;
    assert!(
        status.is_client_error() && body.to_string().contains("turned off"),
        "{body}"
    );

    // Someone connecting an account later doesn't turn it back on.
    let (status, body) = send(
        &world.app,
        lena.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/execution-profiles"),
            Some("awd399-profile"),
            json!({}),
        ),
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert!(!offered().await, "an account turned it back on");

    let (status, body) = switch(&world.owner, json!({"enabled": true})).await;
    assert!(status.is_success(), "{body}");
    assert!(offered().await, "not offered again");
}

/// An agent switched off or removed before anyone signed in an account
/// keeps waiting, without undoing the setup of the owner's other projects,
/// and finishes its own once it is on again (AWD-399).
#[tokio::test]
async fn a_switched_off_agent_holds_up_nobody_elses_setup() {
    let Some(world) = WorldBuilder::default()
        .project("OFF")
        .project("WAIT")
        .project("NEXT")
        .build("awd399_setup")
        .await
    else {
        return;
    };
    let connect = async |project: &str| {
        send(
            &world.app,
            world.owner.browser.request(
                "POST",
                &format!(
                    "/api/v1/projects/{}/execution-profiles",
                    world.project(project)
                ),
                Some(&format!("awd399-{project}")),
                json!({}),
            ),
        )
        .await
    };
    let set = async |more: Value| {
        let mut input = json!({"projectId": world.project("OFF")});
        input
            .as_object_mut()
            .expect("input")
            .extend(more.as_object().expect("more").clone());
        ask(&world, &world.owner, "agent_profile_set", input).await
    };
    // Whether the agent is set up, and whether it still waits to be.
    let setup = async |project: &str, handle: &str| {
        sqlx::query_as::<_, (bool, bool)>(
            "SELECT worker.enabled, worker.pending_setup FROM execution_workers worker \
             JOIN project_memberships seat ON seat.project_id = worker.project_id \
                                          AND seat.actor_id = worker.actor_id \
             WHERE worker.project_id = $1::uuid AND seat.handle = $2",
        )
        .bind(world.project(project))
        .bind(handle)
        .fetch_one(world.pool())
        .await
        .expect("worker")
    };
    let (waiting, ready) = ((false, true), (true, false));

    for project in ["OFF", "WAIT"] {
        let (status, body) = connect(project).await;
        assert!(status.is_success(), "{body}");
    }
    for handle in ["paused", "gone"] {
        set(json!({"name": handle, "handle": handle})).await;
    }
    // One that was spoken to is hidden when it's removed, not deleted.
    let general = channel(&world, world.project("OFF")).await;
    let gone = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM project_memberships WHERE handle = 'gone' AND role = 'worker'",
    )
    .fetch_one(world.pool())
    .await
    .expect("gone");
    tag(&world, &world.owner, general, gone).await;
    set(json!({"profile": "@gone", "remove": true})).await;
    set(json!({"profile": "@paused", "enabled": false})).await;
    set(json!({"profile": "@agent", "enabled": false})).await;
    for handle in ["agent", "paused", "gone"] {
        assert_eq!(setup("OFF", handle).await, waiting, "{handle}");
    }

    // The owner signs in, then connects the account in a third project.
    run(
        &world,
        "UPDATE provider_accounts SET status = 'available', account_state = 'authenticated' \
         WHERE owner_actor_id = $1",
        world.owner.actor,
    )
    .await;
    let (status, body) = connect("NEXT").await;
    assert!(status.is_success(), "{body}");
    assert_eq!(setup("NEXT", "agent").await, ready);
    assert_eq!(setup("WAIT", "agent").await, ready);
    for handle in ["agent", "paused", "gone"] {
        assert_eq!(setup("OFF", handle).await, waiting, "{handle}");
    }

    // Each finishes its own setup when it's switched on, and only its own.
    set(json!({"profile": "@agent", "enabled": true})).await;
    assert_eq!(setup("OFF", "agent").await, ready);
    assert_eq!(setup("OFF", "paused").await, waiting);
    set(json!({"profile": "@paused", "enabled": true})).await;
    assert_eq!(setup("OFF", "paused").await, ready);
    assert_eq!(setup("OFF", "gone").await, waiting);
    world.finish().await;
}

/// `person` tags the worker: everyone who reads the channel sees why
/// nothing came, and "Why?" says the same.
async fn says_why(world: &Workspace, person: &Person, general: Uuid, worker: Uuid, words: &str) {
    let message = tag(world, person, general, worker).await;
    run_jobs(world).await;
    let lines = status_lines(world, &world.owner, general).await;
    let line = lines
        .iter()
        .find(|line| line["messageId"] == json!(message))
        .unwrap_or_else(|| panic!("nothing under the message: {lines:?}"));
    assert_eq!(line["status"], "not_started", "{line}");
    assert_eq!(line["agent"]["id"], json!(worker), "{line}");
    assert!(
        line["reason"].as_str().expect("reason").contains(words),
        "{line}"
    );
    let why = ask(
        world,
        &world.owner,
        "reply_reason_get",
        json!({"conversationId": general, "messageId": message, "agent": worker}),
    )
    .await;
    assert!(
        why["summary"].as_str().expect("summary").contains(words),
        "{why}"
    );
}
