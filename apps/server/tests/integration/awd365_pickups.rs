//! Work that names nobody finds someone by itself (AWD-365). Whose turn it
//! is, is proved in the kernel (`pickups::tests`); these check what the
//! server does around it, where a mistake would be silent and costly: two
//! agents set on one thing, an agent asked about a channel it can't see,
//! agents setting each other going, the backlog starting to move by itself,
//! work checked by whoever did it, and asking on after someone took it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    ci_wakes::task,
    support::{
        app::{send, tool},
        callers::{Agent, Person},
        world::{Workspace, WorldBuilder},
    },
};

const SPACE: &str = "WORK";

async fn world(name: &str, agents: &[&str]) -> Option<Workspace> {
    let mut builder = WorldBuilder::default()
        .project(SPACE)
        .person("lena", "member");
    for agent in agents {
        builder = builder.agent(agent, "member");
    }
    let world = builder.build(name).await?;
    // Every agent is in touch.
    sqlx::query("UPDATE external_agent_connections SET last_used_at = now()")
        .execute(world.pool())
        .await
        .expect("in touch");
    Some(world)
}

async fn channel(world: &Workspace) -> Uuid {
    let made = owner_does(
        world,
        "channel_create",
        json!({ "projectId": world.project(SPACE), "name": "work-talk", "autoJoin": true }),
    )
    .await;
    made["id"].as_str().expect("channel").parse().expect("id")
}

async fn owner_op(world: &Workspace, name: &str, input: Value) -> (StatusCode, Value) {
    world
        .owner
        .browser
        .op_in(&world.app, world.organization, name, input)
        .await
}

async fn owner_does(world: &Workspace, name: &str, input: Value) -> Value {
    let (status, body) = owner_op(world, name, input).await;
    assert_eq!(status, StatusCode::OK, "{name}: {body}");
    body
}

/// The owner writes by hand; `named` are mentioned first.
async fn owner_says(world: &Workspace, place: Uuid, named: &[&str], words: &str) -> Uuid {
    says(world, &world.owner, place, named, words).await
}

async fn says(world: &Workspace, who: &Person, place: Uuid, named: &[&str], words: &str) -> Uuid {
    let mut nodes = named
        .iter()
        .map(|agent| json!({"type": "mention", "actorId": world.agents[*agent].actor}))
        .collect::<Vec<_>>();
    nodes.push(json!({"type": "text", "text": format!(" {words}")}));
    let (status, sent) = send(
        &world.app,
        who.browser.request(
            "POST",
            &format!("/api/v1/conversations/{place}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": nodes}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    sent["message"]["id"]
        .as_str()
        .expect("message")
        .parse()
        .expect("message id")
}

async fn does(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// Time passes for everything that waits, and the server looks.
async fn later(world: &Workspace, seconds: i64) {
    sqlx::query(
        "UPDATE pickups SET due_at = due_at - make_interval(secs => $1), \
             wait_until = wait_until - make_interval(secs => $1) WHERE state = 'open'",
    )
    .bind(seconds as f64)
    .execute(world.pool())
    .await
    .expect("move time");
    agent_workspace_server::replies::round(&world.state).await;
}

/// What was put to whom about one message, in order: handle and status.
async fn asked(world: &Workspace, message: Uuid) -> Vec<(String, String)> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT agent_actor_id, status FROM reply_requests WHERE message_id = $1 \
         ORDER BY created_at",
    )
    .bind(message)
    .fetch_all(world.pool())
    .await
    .expect("requests");
    rows.into_iter()
        .map(|(account, status)| (handle(world, account), status))
        .collect()
}

fn handle(world: &Workspace, account: Uuid) -> String {
    world
        .agents
        .iter()
        .find(|(_, agent)| agent.actor == account)
        .map(|(handle, _)| handle.clone())
        .expect("an agent of this world")
}

async fn state_of(world: &Workspace, message: Uuid) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT state FROM pickups WHERE message_id = $1")
        .bind(message)
        .fetch_optional(world.pool())
        .await
        .expect("pickup")
}

/// The newest pickup of a kind for a task: its state and its message.
async fn for_task(world: &Workspace, task: Uuid, kind: &str) -> Option<(String, Option<Uuid>)> {
    sqlx::query_as::<_, (String, Option<Uuid>)>(
        "SELECT state, message_id FROM pickups WHERE task_id = $1 AND kind = $2 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(task)
    .bind(kind)
    .fetch_optional(world.pool())
    .await
    .expect("pickup")
}

async fn request_of(world: &Workspace, message: Uuid, agent: &str) -> Uuid {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM reply_requests WHERE message_id = $1 AND agent_actor_id = $2::uuid",
    )
    .bind(message)
    .bind(world.agents[agent].actor)
    .fetch_one(world.pool())
    .await
    .expect("request")
}

async fn moved_by_owner(world: &Workspace, task: Uuid, to: &str) {
    let version = version(world, task).await;
    owner_does(
        world,
        "task_update",
        json!({ "taskId": task, "expectedVersion": version, "status": to }),
    )
    .await;
}

async fn version(world: &Workspace, task: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT version FROM task_rows WHERE id = $1")
        .bind(task)
        .fetch_one(world.pool())
        .await
        .expect("version")
}

#[tokio::test]
async fn an_untagged_message_is_put_to_one_agent_at_a_time() {
    let Some(world) = world("pickups_message", &["rook", "wren", "jay"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &[], "The export is broken on my tablet").await;
    // It rests a moment first, and then one agent is asked.
    assert!(asked(&world, message).await.is_empty());
    later(&world, 6).await;
    let first = asked(&world, message).await;
    assert_eq!(first.len(), 1, "{first:?}");
    later(&world, 10).await;
    assert_eq!(asked(&world, message).await.len(), 1, "its time isn't up");

    // It never comes: the next one is asked, and the first is not kept
    // waiting for.
    later(&world, 60).await;
    let second = asked(&world, message).await;
    assert_eq!(second.len(), 2, "{second:?}");
    assert_eq!(second[0].1, "expired");
    assert_eq!(second[1].1, "pending");

    // It is told what its turn means and who else is there, and lets it go.
    let next = second[1].0.clone();
    let request = request_of(&world, message, &next).await;
    let claimed = does(
        &world,
        &world.agents[&next],
        "reply_claim",
        json!({ "requestId": request }),
    )
    .await;
    assert_eq!(claimed["askedBecause"], "offered", "{claimed}");
    assert!(
        claimed["instructions"]
            .as_str()
            .is_some_and(|words| words.contains("it is your turn")),
        "{claimed}"
    );
    assert_eq!(
        claimed["teammates"].as_array().map(Vec::len),
        Some(2),
        "{claimed}"
    );
    later(&world, 600).await;
    assert_eq!(asked(&world, message).await.len(), 2, "someone is looking");
    does(
        &world,
        &world.agents[&next],
        "reply_pass",
        json!({ "requestId": request }),
    )
    .await;
    later(&world, 0).await;
    let third = asked(&world, message).await;
    assert_eq!(third.len(), 3, "{third:?}");

    // The third answers, and that is the end of it.
    let last = third[2].0.clone();
    let request = request_of(&world, message, &last).await;
    let claim = does(
        &world,
        &world.agents[&last],
        "reply_claim",
        json!({ "requestId": request }),
    )
    .await;
    does(
        &world,
        &world.agents[&last],
        "reply_send",
        json!({ "requestId": request, "generation": claim["request"]["generation"], "text": "On it." }),
    )
    .await;
    later(&world, 0).await;
    assert_eq!(state_of(&world, message).await.as_deref(), Some("taken"));
    world.finish().await;
}

#[tokio::test]
async fn small_talk_wakes_one_agent_and_no_more() {
    let Some(world) = world("pickups_quiet", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &[], "Thanks all, great week").await;
    later(&world, 6).await;
    let first = asked(&world, message).await[0].0.clone();
    let request = request_of(&world, message, &first).await;
    does(
        &world,
        &world.agents[&first],
        "reply_pass",
        json!({ "requestId": request, "nobodyNeeded": true }),
    )
    .await;
    later(&world, 600).await;
    assert_eq!(asked(&world, message).await.len(), 1);
    assert_eq!(state_of(&world, message).await.as_deref(), Some("quiet"));
    // The thread it looked from leaves nothing behind under the message.
    let (_, page) = send(
        &world.app,
        world.owner.browser.request(
            "GET",
            &format!("/api/v1/conversations/{place}/threads"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(page["threads"], json!([]), "{page}");
    world.finish().await;
}

#[tokio::test]
async fn only_what_a_person_says_to_nobody_waits() {
    let Some(world) = world("pickups_waits", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let named = owner_says(&world, place, &["rook"], "can you look?").await;
    assert_eq!(state_of(&world, named).await, None);

    // An agent's own message sets nobody going.
    let said = does(
        &world,
        &world.agents["wren"],
        "message_send",
        json!({ "conversationId": place, "text": "I finished the export." }),
    )
    .await;
    let said: Uuid = said["messageId"].as_str().expect("id").parse().expect("id");
    assert_eq!(state_of(&world, said).await, None);

    // Two quick lines are one thing.
    let one = owner_says(&world, place, &[], "The export is broken").await;
    let two = owner_says(&world, place, &[], "only on my tablet").await;
    assert_eq!(state_of(&world, one).await.as_deref(), Some("withdrawn"));
    assert_eq!(state_of(&world, two).await.as_deref(), Some("open"));

    // Another person takes it before anyone is asked.
    says(&world, &world.people["lena"], place, &[], "I have this").await;
    later(&world, 6).await;
    assert_eq!(state_of(&world, two).await.as_deref(), Some("withdrawn"));
    assert!(asked(&world, two).await.is_empty());

    // Turned off, nobody is looked for.
    owner_does(
        &world,
        "setting_update",
        json!({ "key": "pickups.messages", "spaceId": world.project(SPACE), "value": false }),
    )
    .await;
    let elsewhere = owner_does(
        &world,
        "channel_create",
        json!({ "projectId": world.project(SPACE), "name": "elsewhere", "autoJoin": true }),
    )
    .await;
    let elsewhere: Uuid = elsewhere["id"].as_str().expect("id").parse().expect("id");
    let off = owner_says(&world, elsewhere, &[], "and now?").await;
    assert_eq!(state_of(&world, off).await, None);
    world.finish().await;
}

#[tokio::test]
async fn nobody_is_asked_about_a_channel_they_cant_see() {
    let Some(world) = world("pickups_private", &["rook", "wren"]).await else {
        return;
    };
    let made = owner_does(
        &world,
        "channel_create",
        json!({ "projectId": world.project(SPACE), "name": "quiet-room", "private": true }),
    )
    .await;
    let place: Uuid = made["id"].as_str().expect("channel").parse().expect("id");
    owner_does(
        &world,
        "conversation_members_update",
        json!({ "conversationId": place, "add": [world.agents["wren"].actor] }),
    )
    .await;
    let message = owner_says(&world, place, &[], "Something private").await;
    later(&world, 6).await;
    later(&world, 600).await;
    later(&world, 600).await;
    let who: Vec<String> = asked(&world, message)
        .await
        .into_iter()
        .map(|(handle, _)| handle)
        .collect();
    assert_eq!(who, ["wren"]);
    assert_eq!(state_of(&world, message).await.as_deref(), Some("nobody"));
    world.finish().await;
}

#[tokio::test]
async fn a_ready_task_finds_one_agent_and_its_work_another_to_check_it() {
    let Some(world) = world("pickups_task", &["rook", "wren"]).await else {
        return;
    };
    let work = task(&world, SPACE, "Fix the export").await;
    later(&world, 600).await;
    assert_eq!(
        for_task(&world, work, "task").await,
        None,
        "the backlog is left alone"
    );

    moved_by_owner(&world, work, "unstarted").await;
    later(&world, 21).await;
    let (state, note) = for_task(&world, work, "task").await.expect("offered");
    let note = note.expect("a note to be asked under");
    assert_eq!(state, "open");
    let first = asked(&world, note).await;
    assert_eq!(first.len(), 1, "{first:?}");
    let doer = first[0].0.clone();
    let other = if doer == "rook" { "wren" } else { "rook" };

    // Taking it ends the offer at once, for everyone.
    does(
        &world,
        &world.agents[&doer],
        "task_claim",
        json!({ "taskId": work }),
    )
    .await;
    assert_eq!(
        for_task(&world, work, "task").await.expect("offer").0,
        "taken"
    );
    later(&world, 600).await;
    assert_eq!(asked(&world, note).await.len(), 1);

    // Let go, it is put to the other one, not to whoever let it go.
    does(
        &world,
        &world.agents[&doer],
        "task_release",
        json!({ "taskId": work, "handoff": "I have no tablet." }),
    )
    .await;
    later(&world, 21).await;
    let again = for_task(&world, work, "task")
        .await
        .expect("offered again")
        .1
        .expect("note");
    assert_ne!(again, note);
    assert_eq!(asked(&world, again).await[0].0, other);

    // Its work is checked by the one who didn't do it.
    does(
        &world,
        &world.agents[other],
        "task_claim",
        json!({ "taskId": work }),
    )
    .await;
    does(
        &world,
        &world.agents[other],
        "task_finish",
        json!({ "taskId": work, "outcome": "review", "result": "Fixed." }),
    )
    .await;
    later(&world, 21).await;
    let check = for_task(&world, work, "check")
        .await
        .expect("checked")
        .1
        .expect("note");
    let checkers = asked(&world, check).await;
    assert_eq!(checkers.len(), 1, "{checkers:?}");
    assert_eq!(checkers[0].0, doer);

    // Sent back, the check has done its job.
    let version = version(&world, work).await;
    does(
        &world,
        &world.agents[&doer],
        "task_update",
        json!({ "taskId": work, "expectedVersion": version, "status": "started" }),
    )
    .await;
    assert_eq!(
        for_task(&world, work, "check").await.expect("check").0,
        "taken"
    );
    world.finish().await;
}

#[tokio::test]
async fn finished_work_nobody_checked_stays_listed() {
    let Some(world) = world("pickups_unchecked", &["rook", "wren"]).await else {
        return;
    };
    let work = task(&world, SPACE, "Fix the export").await;
    let version = version(&world, work).await;
    owner_does(
        &world,
        "task_criteria_update",
        json!({ "taskId": work, "expectedVersion": version,
                "operations": [{ "op": "add", "text": "The file opens" }] }),
    )
    .await;
    moved_by_owner(&world, work, "unstarted").await;
    let rook = &world.agents["rook"];
    does(&world, rook, "task_claim", json!({ "taskId": work })).await;
    does(
        &world,
        rook,
        "task_finish",
        json!({ "taskId": work, "outcome": "done", "result": "Fixed." }),
    )
    .await;
    later(&world, 21).await;
    let note = for_task(&world, work, "check")
        .await
        .expect("a check")
        .1
        .expect("note");
    let request = request_of(&world, note, "wren").await;
    let wren = &world.agents["wren"];
    does(&world, wren, "reply_pass", json!({ "requestId": request })).await;
    later(&world, 21).await;
    assert_eq!(
        for_task(&world, work, "check").await.expect("check").0,
        "nobody"
    );
    let listed = owner_does(
        &world,
        "task_offer_list",
        json!({ "space": world.project(SPACE) }),
    )
    .await;
    assert_eq!(listed["offers"][0]["taskId"], json!(work), "{listed}");
    assert_eq!(listed["offers"][0]["state"], "nobody", "{listed}");
    world.finish().await;
}

#[tokio::test]
async fn work_is_offered_only_to_those_who_may_do_it() {
    let Some(world) = WorldBuilder::default()
        .project(SPACE)
        .agent("rook", "viewer")
        .agent("wren", "member")
        .build("pickups_roles")
        .await
    else {
        return;
    };
    sqlx::query("UPDATE external_agent_connections SET last_used_at = now()")
        .execute(world.pool())
        .await
        .expect("in touch");
    let work = task(&world, SPACE, "Fix the export").await;
    moved_by_owner(&world, work, "unstarted").await;
    later(&world, 21).await;
    let note = for_task(&world, work, "task")
        .await
        .expect("offered")
        .1
        .expect("note");
    later(&world, 600).await;
    later(&world, 600).await;
    let who: Vec<String> = asked(&world, note)
        .await
        .into_iter()
        .map(|(handle, _)| handle)
        .collect();
    assert_eq!(who, ["wren"]);
    let listed = owner_does(&world, "task_offer_list", json!({ "task": work })).await;
    assert_eq!(listed["offers"][0]["state"], "nobody", "{listed}");
    // Someone asks again, and it starts over.
    let offered = owner_does(&world, "task_offer", json!({ "taskId": work })).await;
    assert_eq!(offered["started"], true, "{offered}");
    world.finish().await;
}

#[tokio::test]
async fn an_agent_that_leads_a_project_manages_it() {
    let Some(world) = world("pickups_manager", &["rook", "wren", "jay"]).await else {
        return;
    };
    let place = channel(&world).await;
    let space = world.project(SPACE).to_owned();
    let jobs = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM automation_rules WHERE project_id = $1::uuid AND enabled",
        )
        .bind(space.parse::<Uuid>().expect("space"))
        .fetch_one(world.pool())
        .await
        .expect("rules")
    };
    owner_does(
        &world,
        "space_status_set",
        json!({ "spaceId": space, "lead": world.agents["jay"].actor, "timeZone": "America/Denver" }),
    )
    .await;
    assert_eq!(jobs().await, 1, "it looks the project over every weekday");

    // It sees what names nobody first.
    let message = owner_says(&world, place, &[], "What is next for the export?").await;
    later(&world, 6).await;
    assert_eq!(asked(&world, message).await[0].0, "jay");

    // It hears that an agent is blocked.
    let work = task(&world, SPACE, "Fix the export").await;
    let version = version(&world, work).await;
    does(
        &world,
        &world.agents["rook"],
        "task_update",
        json!({ "taskId": work, "expectedVersion": version, "blockedReason": "No access to the code" }),
    )
    .await;
    later(&world, 6).await;
    let note = for_task(&world, work, "notice")
        .await
        .expect("told")
        .1
        .expect("note");
    assert_eq!(asked(&world, note).await[0].0, "jay");

    // Another lead, another job; none, none.
    owner_does(
        &world,
        "space_status_set",
        json!({ "spaceId": space, "lead": world.agents["wren"].actor }),
    )
    .await;
    assert_eq!(jobs().await, 1);
    owner_does(
        &world,
        "space_status_set",
        json!({ "spaceId": space, "lead": "none" }),
    )
    .await;
    assert_eq!(jobs().await, 0);

    // Changed by several at once, the one who ends up leading has the job.
    let lead = |name: &str| {
        let input = json!({ "spaceId": space, "lead": world.agents[name].actor });
        owner_does(&world, "space_status_set", input)
    };
    tokio::join!(lead("jay"), lead("wren"), lead("rook"), lead("jay"));
    assert_eq!(jobs().await, 1);
    world.finish().await;
}
