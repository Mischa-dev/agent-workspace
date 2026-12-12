//! AWD-283, AWD-285 and AWD-284: a task given to an account can start its
//! start call, one space at a time; the wake is claimed once; and the task
//! shows what became of it. Where a bug would be silent and costly: work
//! started twice (a replayed wake, a second delivery, two wakes for one
//! task), work started on a task that is no longer the account's, a wake
//! reaching another project's agent, and a setup called ready because an
//! address answered.

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    start_calls::{
        Received, assign, channel, id_of, mention, owner_op, post, push, receiver, start_call_for,
    },
    support::{
        app::tool,
        callers::Agent,
        world::{Workspace, WorldBuilder},
    },
};

/// The events every call so far carried.
fn told(received: &Received) -> Vec<Value> {
    received
        .lock()
        .expect("lock")
        .iter()
        .flat_map(|(_, body)| {
            let body: Value = serde_json::from_str(body).expect("call JSON");
            let text: Value =
                serde_json::from_str(body["text"].as_str().expect("text")).expect("events JSON");
            text["events"].as_array().expect("events").clone()
        })
        .collect()
}

/// Those of `events` of one type.
fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| event["type"] == kind)
        .collect()
}

/// A state that trusts the local receivers, with each connection pointed
/// at its own.
async fn pointed(world: &Workspace, calls: &[(Uuid, &str)]) -> agent_workspace_server::AppState {
    for (connection, origin) in calls {
        sqlx::query("UPDATE agent_connections SET webhook_url = $2 WHERE id = $1")
            .bind(connection)
            .bind(format!("{origin}/start"))
            .execute(world.pool())
            .await
            .expect("local receiver");
    }
    let mut config = (*world.state.config).clone();
    config.webhook_trusted_origins = calls
        .iter()
        .map(|(_, origin)| (*origin).to_owned())
        .collect();
    agent_workspace_server::AppState {
        config: Arc::new(config),
        ..world.state.clone()
    }
}

async fn as_agent(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    tool(&world.app, &agent.token, &agent.session, name, arguments).await
}

async fn version(world: &Workspace, task: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT version FROM task_rows WHERE id = $1::uuid")
        .bind(task)
        .fetch_one(world.pool())
        .await
        .expect("version")
}

/// The owner changes a task.
async fn change(world: &Workspace, task: &str, mut fields: Value) -> Value {
    fields["taskId"] = json!(task);
    fields["expectedVersion"] = json!(version(world, task).await);
    let (status, changed) = owner_op(world, "task_update", fields).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    changed
}

/// The event that told `account` about `task`, newest.
async fn wake_of(world: &Workspace, task: &str, account: Uuid) -> String {
    let event = sqlx::query_scalar::<_, Uuid>(
        "SELECT event_id FROM wake_receipts WHERE task_id = $1::uuid AND account_id = $2 \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(task)
    .bind(account)
    .fetch_one(world.pool())
    .await
    .expect("receipt");
    format!("evt_{event}")
}

async fn wakes(world: &Workspace, task: &str) -> Vec<Value> {
    let (status, listed) = owner_op(world, "task_wake_list", json!({ "taskId": task })).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["value"]["wakes"].as_array().expect("wakes").clone()
}

async fn assignments(
    world: &Workspace,
    connection: Uuid,
    project: &str,
    enabled: bool,
) -> (StatusCode, Value) {
    owner_op(
        world,
        "start_call_assignments_set",
        json!({
            "connectionId": connection,
            "space": world.project(project),
            "enabled": enabled,
        }),
    )
    .await
}

/// AWD-283 and AWD-285, the whole chain in one space: off until turned
/// on, mentions untouched either way, one delivery, one claim however
/// often the wake is replayed, and the task telling delivery, claim and
/// outcome apart.
#[tokio::test]
async fn an_assignment_starts_the_opted_in_space_once_and_the_task_shows_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_chain")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    let state = pointed(&world, &[(connection, &origin)]).await;
    let room = channel(&world, "builds").await;

    // Left to itself the start call is not started by a task: only by a
    // mention (and a reply it must give).
    let quiet = assign(&world, "WORK", rook.actor, "Before the switch").await;
    post(&world, &room, "first", mention("Look, ", rook.actor)).await;
    push(&state, &world, connection).await;
    let events = told(&received);
    assert_eq!(of_type(&events, "message.mentioned").len(), 1, "{events:?}");
    assert!(of_type(&events, "task.assigned").is_empty(), "{events:?}");
    // The task still says who was told, and that nothing was sent.
    let before = wakes(&world, &quiet).await;
    assert_eq!(before.len(), 1, "{before:?}");
    assert_eq!(before[0]["kind"], "assigned");
    assert_eq!(before[0]["account"]["id"], rook.actor.to_string());
    assert_eq!(before[0]["delivery"]["expected"], true, "{before:?}");
    assert_eq!(before[0]["delivery"]["state"], "none", "{before:?}");
    assert_eq!(before[0]["claim"]["state"], "none", "{before:?}");

    // Turned on for WORK alone. What it heard before is kept.
    let (status, on) = assignments(&world, connection, "WORK", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["value"]["enabled"], true, "{on}");
    assert_eq!(on["value"]["everywhere"], false, "{on}");
    let heard = on["value"]["connection"]["subscriptions"]
        .as_array()
        .expect("subscriptions");
    assert_eq!(heard.len(), 2, "{on}");
    assert_eq!(
        heard[0]["reasons"],
        json!(["reply_required", "mentioned"]),
        "{on}"
    );
    assert_eq!(heard[1]["spaceIds"], json!([world.project("WORK")]), "{on}");
    // Asked twice, it is one switch.
    let (_, again) = assignments(&world, connection, "WORK", true).await;
    assert_eq!(
        again["value"]["connection"]["subscriptions"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{again}"
    );

    // A task in WORK starts it; one in MORE, where it was not turned on,
    // does not.
    let task = assign(&world, "WORK", rook.actor, "Build the thing").await;
    let elsewhere = assign(&world, "MORE", rook.actor, "Another project's").await;
    push(&state, &world, connection).await;
    push(&state, &world, connection).await;
    let events = told(&received);
    let given = of_type(&events, "task.assigned");
    assert_eq!(given.len(), 1, "{events:?}");
    let wake = given[0].clone();
    assert_eq!(wake["data"]["thing"]["id"], task, "{wake}");
    let wake_id = wake["id"].as_str().expect("event id").to_owned();
    assert_eq!(wake_id, wake_of(&world, &task, rook.actor).await);
    assert_eq!(
        wakes(&world, &elsewhere).await[0]["delivery"]["state"],
        "none"
    );

    // Delivered, and nothing more is claimed for it: accepted is not
    // started.
    let delivered = wakes(&world, &task).await;
    assert_eq!(delivered.len(), 1, "{delivered:?}");
    assert_eq!(delivered[0]["eventId"], wake_id, "{delivered:?}");
    assert_eq!(
        delivered[0]["delivery"]["state"], "accepted",
        "{delivered:?}"
    );
    assert_eq!(delivered[0]["delivery"]["status"], 200, "{delivered:?}");
    assert_eq!(delivered[0]["delivery"]["attempts"], 1, "{delivered:?}");
    assert_eq!(delivered[0]["claim"]["state"], "none", "{delivered:?}");
    assert_eq!(delivered[0]["outcome"]["state"], "none", "{delivered:?}");

    // Someone else can't claim with Rook's wake.
    let not_theirs = as_agent(
        &world,
        pawn,
        "task_claim",
        json!({ "taskId": task, "wake": wake_id }),
    )
    .await;
    assert_eq!(not_theirs["outcome"], "conflict", "{not_theirs}");
    assert_eq!(not_theirs["code"], "wake_unknown", "{not_theirs}");

    // Rook claims for the wake: once.
    let claimed = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": task, "wake": wake_id }),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    // The same wake again (a second delivery, a replay, another session):
    // refused, and nothing changes.
    for _ in 0..2 {
        let replayed = as_agent(
            &world,
            rook,
            "task_claim",
            json!({ "taskId": task, "wake": wake_id }),
        )
        .await;
        assert_eq!(replayed["outcome"], "conflict", "{replayed}");
        assert_eq!(replayed["code"], "wake_claimed", "{replayed}");
    }
    let after_claim = wakes(&world, &task).await;
    assert_eq!(
        after_claim.len(),
        1,
        "one wake, one record: {after_claim:?}"
    );
    assert_eq!(
        after_claim[0]["claim"]["state"], "claimed",
        "{after_claim:?}"
    );
    assert!(after_claim[0]["claim"]["at"].is_string(), "{after_claim:?}");
    assert_eq!(
        after_claim[0]["outcome"]["state"], "none",
        "{after_claim:?}"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM work_item_activity \
             WHERE work_item_id = $1::uuid AND payload @> '{\"claim\": true}'"
        )
        .bind(&task)
        .fetch_one(world.pool())
        .await
        .expect("claims"),
        1,
        "the work was started once"
    );

    // Rook starts on it.
    for status in ["Ready", "In Progress"] {
        let moved = as_agent(
            &world,
            rook,
            "task_update",
            json!({
                "taskId": task,
                "expectedVersion": version(&world, &task).await,
                "status": status,
            }),
        )
        .await;
        assert_eq!(moved["outcome"], "ok", "{moved}");
    }
    assert_eq!(wakes(&world, &task).await[0]["outcome"]["state"], "none");
    // A claim followed by a failure looks like one: Rook marks the task
    // blocked (say its push was refused).
    let blocked = as_agent(
        &world,
        rook,
        "task_update",
        json!({
            "taskId": task,
            "expectedVersion": version(&world, &task).await,
            "blockedReason": "The repository refused the push.",
        }),
    )
    .await;
    assert_eq!(blocked["outcome"], "ok", "{blocked}");
    let with_blocker = wakes(&world, &task).await;
    assert_eq!(with_blocker[0]["claim"]["state"], "claimed");
    assert_eq!(
        with_blocker[0]["outcome"]["state"], "blocker",
        "{with_blocker:?}"
    );
    // Cleared and put up for review: a result.
    let ready = as_agent(
        &world,
        rook,
        "task_update",
        json!({
            "taskId": task,
            "expectedVersion": version(&world, &task).await,
            "readyForReview": true,
        }),
    )
    .await;
    assert_eq!(ready["outcome"], "ok", "{ready}");
    let with_result = wakes(&world, &task).await;
    assert_eq!(
        with_result[0]["outcome"]["state"], "result",
        "{with_result:?}"
    );
    // Letting the task go afterwards doesn't hide the result.
    let released = as_agent(&world, rook, "task_release", json!({ "taskId": task })).await;
    assert_eq!(released["outcome"], "ok", "{released}");
    assert_eq!(wakes(&world, &task).await[0]["outcome"]["state"], "result");

    // Turned off again: tasks no longer start it, mentions still do.
    let (status, off) = assignments(&world, connection, "WORK", false).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["value"]["enabled"], false, "{off}");
    assign(&world, "WORK", rook.actor, "After the switch").await;
    post(&world, &room, "second", mention("Again, ", rook.actor)).await;
    push(&state, &world, connection).await;
    let events = told(&received);
    assert_eq!(of_type(&events, "task.assigned").len(), 1, "{events:?}");
    assert_eq!(of_type(&events, "message.mentioned").len(), 2, "{events:?}");
    world.finish().await;
}

async fn refused(world: &Workspace, agent: &Agent, task: &str, wake: &str) -> String {
    let answer = as_agent(
        world,
        agent,
        "task_claim",
        json!({ "taskId": task, "wake": wake }),
    )
    .await;
    assert_eq!(answer["outcome"], "conflict", "{answer}");
    answer["code"].as_str().expect("code").to_owned()
}

/// AWD-283: a wake that no longer stands claims nothing. Reassignment,
/// delegation, a task someone else holds, a blocked or finished task,
/// another task's wake, an older wake, and a task the account already
/// holds: each is refused, with nothing started, and the refusal shows on
/// the task.
#[tokio::test]
async fn a_wake_that_no_longer_stands_claims_nothing() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_stale")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];

    // Reassigned: the first assignee's wake is dead, the new one's works.
    let moved = assign(&world, "WORK", rook.actor, "Reassigned").await;
    let first = wake_of(&world, &moved, rook.actor).await;
    change(&world, &moved, json!({ "assignee": pawn.actor })).await;
    assert_eq!(
        refused(&world, rook, &moved, &first).await,
        "wake_reassigned"
    );
    let shown = wakes(&world, &moved).await;
    assert_eq!(shown.len(), 2, "{shown:?}");
    let rooks = shown
        .iter()
        .find(|wake| wake["account"]["id"] == rook.actor.to_string())
        .expect("rook's wake");
    // A refused claim changed nothing, so the wake shows unclaimed.
    assert_eq!(rooks["claim"]["state"], "none", "{shown:?}");
    let pawns = wake_of(&world, &moved, pawn.actor).await;
    let taken = as_agent(
        &world,
        pawn,
        "task_claim",
        json!({ "taskId": moved, "wake": pawns }),
    )
    .await;
    assert_eq!(taken["outcome"], "ok", "{taken}");

    // Handed on: the assignee's wake is dead, the delegate's works once.
    let handed = assign(&world, "WORK", rook.actor, "Handed on").await;
    let owners = wake_of(&world, &handed, rook.actor).await;
    change(&world, &handed, json!({ "delegate": pawn.actor })).await;
    assert_eq!(
        refused(&world, rook, &handed, &owners).await,
        "wake_reassigned"
    );
    let delegates = wake_of(&world, &handed, pawn.actor).await;
    let kinds = wakes(&world, &handed).await;
    assert!(
        kinds.iter().any(|wake| wake["kind"] == "delegated"),
        "{kinds:?}"
    );
    let taken = as_agent(
        &world,
        pawn,
        "task_claim",
        json!({ "taskId": handed, "wake": delegates }),
    )
    .await;
    assert_eq!(taken["outcome"], "ok", "{taken}");
    assert_eq!(
        refused(&world, pawn, &handed, &delegates).await,
        "wake_claimed"
    );

    // Someone else already holds it.
    let held = assign(&world, "WORK", rook.actor, "Held by another").await;
    let wake = wake_of(&world, &held, rook.actor).await;
    let theirs = as_agent(&world, pawn, "task_claim", json!({ "taskId": held })).await;
    assert_eq!(theirs["outcome"], "ok", "{theirs}");
    assert_eq!(refused(&world, rook, &held, &wake).await, "claimed");
    let shown = wakes(&world, &held).await;
    assert_eq!(shown[0]["claim"]["state"], "none", "{shown:?}");

    // Blocked, then finished.
    let stuck = assign(&world, "WORK", rook.actor, "Blocked").await;
    let wake = wake_of(&world, &stuck, rook.actor).await;
    change(
        &world,
        &stuck,
        json!({ "blockedReason": "Waiting on a decision." }),
    )
    .await;
    assert_eq!(refused(&world, rook, &stuck, &wake).await, "task_blocked");

    // Another task's wake, and another project's.
    let here = assign(&world, "WORK", rook.actor, "This one").await;
    let there = assign(&world, "MORE", rook.actor, "Another project's").await;
    let other = wake_of(&world, &there, rook.actor).await;
    assert_eq!(
        refused(&world, rook, &here, &other).await,
        "wake_other_task"
    );

    // Told twice: only the newer wake works, and only once.
    let twice = assign(&world, "WORK", rook.actor, "Told twice").await;
    let older = wake_of(&world, &twice, rook.actor).await;
    change(&world, &twice, json!({ "assignee": "none" })).await;
    change(&world, &twice, json!({ "assignee": rook.actor })).await;
    let newer = wake_of(&world, &twice, rook.actor).await;
    assert_ne!(older, newer);
    assert_eq!(
        refused(&world, rook, &twice, &older).await,
        "wake_superseded"
    );
    let taken = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": twice, "wake": newer }),
    )
    .await;
    assert_eq!(taken["outcome"], "ok", "{taken}");

    // Already working on it by a claim that named no wake: the wake
    // starts nothing new, and the task says the link is unverified.
    let plain = assign(&world, "WORK", rook.actor, "Claimed without the wake").await;
    let wake = wake_of(&world, &plain, rook.actor).await;
    let taken = as_agent(&world, rook, "task_claim", json!({ "taskId": plain })).await;
    assert_eq!(taken["outcome"], "ok", "{taken}");
    assert_eq!(refused(&world, rook, &plain, &wake).await, "already_yours");
    let shown = wakes(&world, &plain).await;
    assert_eq!(shown[0]["claim"]["state"], "unverified", "{shown:?}");
    // Let go with a note: said on the wake.
    let released = as_agent(
        &world,
        rook,
        "task_release",
        json!({ "taskId": plain, "handoff": "Half done; the branch is pushed." }),
    )
    .await;
    assert_eq!(released["outcome"], "ok", "{released}");
    let shown = wakes(&world, &plain).await;
    assert_eq!(shown[0]["outcome"]["state"], "handed_off", "{shown:?}");

    // A wake that isn't one.
    let nonsense = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": here, "wake": "not-an-event" }),
    )
    .await;
    assert_eq!(nonsense["outcome"], "invalid_request", "{nonsense}");
    world.finish().await;
}

/// AWD-284: two agents, each with its own start call and its own space.
/// A task or a mention reaches its own agent only; a setup is ready only
/// once the agent itself reported it can read the repository the setup
/// names; another project's repository is out of scope; and removing the
/// second connection changes nothing for the first.
#[tokio::test]
async fn two_project_agents_are_each_started_by_their_own_space_only() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SECOND")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_two_projects")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let work = world.project("WORK").to_owned();
    let second = world.project("SECOND").to_owned();
    // Each identity belongs to its own space.
    for (space, outsider) in [(&work, pawn.actor), (&second, rook.actor)] {
        sqlx::query(
            "UPDATE project_memberships SET enabled = false \
             WHERE project_id = $1::uuid AND actor_id = $2",
        )
        .bind(space)
        .bind(outsider)
        .execute(world.pool())
        .await
        .expect("one space each");
    }
    let (rook_origin, rook_received) = receiver(StatusCode::OK, None).await;
    let (pawn_origin, pawn_received) = receiver(StatusCode::OK, None).await;
    let rooks = id_of(&start_call_for(&world, rook.actor).await);
    let pawns = id_of(&start_call_for(&world, pawn.actor).await);
    let state = pointed(&world, &[(rooks, &rook_origin), (pawns, &pawn_origin)]).await;

    // Assignment wakes: each in its own space. Not where it isn't a member.
    let (status, on) = assignments(&world, rooks, "WORK", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    let (status, on) = assignments(&world, pawns, "SECOND", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    let (_, outside) = assignments(&world, pawns, "WORK", true).await;
    assert_eq!(outside["outcome"], "invalid_request", "{outside}");

    let rooks_task = assign(&world, "WORK", rook.actor, "The first project's").await;
    let pawns_task = assign(&world, "SECOND", pawn.actor, "The second project's").await;
    let room = channel(&world, "builds").await;
    post(&world, &room, "to-rook", mention("Look, ", rook.actor)).await;
    for connection in [rooks, pawns] {
        push(&state, &world, connection).await;
    }
    let to_rook = told(&rook_received);
    let to_pawn = told(&pawn_received);
    let rooks_tasks = of_type(&to_rook, "task.assigned");
    assert_eq!(rooks_tasks.len(), 1, "{to_rook:?}");
    assert_eq!(rooks_tasks[0]["data"]["thing"]["id"], rooks_task);
    assert_eq!(
        of_type(&to_rook, "message.mentioned").len(),
        1,
        "{to_rook:?}"
    );
    assert_eq!(to_pawn.len(), 1, "{to_pawn:?}");
    assert_eq!(to_pawn[0]["type"], "task.assigned", "{to_pawn:?}");
    assert_eq!(to_pawn[0]["data"]["thing"]["id"], pawns_task, "{to_pawn:?}");

    // The second project's setup. Its start call has answered, and that
    // alone doesn't make it ready.
    let setup = |account: Uuid, space: String| {
        let world = &world;
        async move {
            let (status, got) = owner_op(
                world,
                "agent_setup_get",
                json!({ "account": account, "space": space }),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{got}");
            got["value"].clone()
        }
    };
    let bare = setup(pawn.actor, second.clone()).await;
    assert_eq!(bare["startCall"]["answered"], true, "{bare}");
    assert_eq!(bare["wakes"]["assignments"], true, "{bare}");
    assert_eq!(bare["wakes"]["mentions"], true, "{bare}");
    assert_eq!(bare["ready"], false, "{bare}");
    // The repository it is meant to work in is named; nothing is granted.
    let (status, named) = owner_op(
        &world,
        "agent_setup_set",
        json!({
            "account": pawn.actor, "space": second,
            "repositories": ["octo-org/second"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{named}");
    assert_eq!(named["value"]["ready"], false, "{named}");
    assert_eq!(
        named["value"]["repositories"],
        json!([{ "repository": "octo-org/second", "read": "not_tested", "write": "not_tested" }]),
        "{named}"
    );
    // The missing-repository case: the agent's own project can't see it.
    let missing = as_agent(
        &world,
        pawn,
        "agent_setup_report",
        json!({ "space": second, "repository": "octo-org/second", "read": "refused" }),
    )
    .await;
    assert_eq!(missing["outcome"], "ok", "{missing}");
    assert_eq!(missing["value"]["ready"], false, "{missing}");
    assert!(
        missing["value"]["notReadyBecause"][0]
            .as_str()
            .is_some_and(|why| why.contains("octo-org/second") && why.contains("can't read")),
        "{missing}"
    );
    // Another project's repository is not its to report on, and nobody
    // reports for it.
    let out_of_scope = as_agent(
        &world,
        pawn,
        "agent_setup_report",
        json!({ "space": second, "repository": "octo-org/app", "read": "verified" }),
    )
    .await;
    assert_eq!(out_of_scope["outcome"], "invalid_request", "{out_of_scope}");
    let not_rooks = as_agent(
        &world,
        rook,
        "agent_setup_report",
        json!({ "space": second, "repository": "octo-org/second", "read": "verified" }),
    )
    .await;
    assert_ne!(not_rooks["outcome"], "ok", "{not_rooks}");
    // Fixed where the agent runs, and reported: read verified, write not
    // tried and shown as such.
    let reported = as_agent(
        &world,
        pawn,
        "agent_setup_report",
        json!({ "space": second, "repository": "octo-org/second", "read": "verified" }),
    )
    .await;
    assert_eq!(reported["outcome"], "ok", "{reported}");
    assert_eq!(reported["value"]["ready"], true, "{reported}");
    assert_eq!(
        reported["value"]["repositories"][0]["write"], "not_tested",
        "{reported}"
    );
    // A refused push makes it not ready again.
    let no_push = as_agent(
        &world,
        pawn,
        "agent_setup_report",
        json!({
            "space": second, "repository": "octo-org/second",
            "read": "verified", "write": "refused",
        }),
    )
    .await;
    assert_eq!(no_push["value"]["ready"], false, "{no_push}");

    // The second connection is removed: the first is as it was.
    let before = setup(rook.actor, work.clone()).await;
    let (status, removed) = owner_op(
        &world,
        "connection_remove",
        json!({ "connectionId": pawns }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    let after = setup(rook.actor, work.clone()).await;
    assert_eq!(before, after);
    assert_eq!(after["wakes"]["assignments"], true, "{after}");
    let gone = setup(pawn.actor, second.clone()).await;
    assert!(gone.get("startCall").is_none(), "{gone}");
    assert_eq!(gone["ready"], false, "{gone}");
    let next = assign(&world, "WORK", rook.actor, "After the second was removed").await;
    assign(&world, "SECOND", pawn.actor, "Nobody is started for this").await;
    push(&state, &world, rooks).await;
    let to_rook = told(&rook_received);
    let rooks_tasks = of_type(&to_rook, "task.assigned");
    assert_eq!(rooks_tasks.len(), 2, "{to_rook:?}");
    assert_eq!(rooks_tasks[1]["data"]["thing"]["id"], next, "{to_rook:?}");
    assert_eq!(told(&pawn_received).len(), 1, "the second stays quiet");
    world.finish().await;
}

/// AWD-283: what a wake that went wrong looks like on the task. A call the
/// address refused reads as retrying with its status, then as failed once
/// the delivery gives up; a claim that lapsed with nothing left on the
/// task reads as expired, never as a result.
#[tokio::test]
async fn a_failed_delivery_and_a_lapsed_claim_show_on_the_task() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_failed")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, received) = receiver(StatusCode::INTERNAL_SERVER_ERROR, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    let state = pointed(&world, &[(connection, &origin)]).await;
    let (status, on) = assignments(&world, connection, "WORK", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");

    let task = assign(&world, "WORK", rook.actor, "Fix the export").await;
    push(&state, &world, connection).await;
    assert_eq!(of_type(&told(&received), "task.assigned").len(), 1);
    let retrying = wakes(&world, &task).await;
    assert_eq!(retrying[0]["delivery"]["state"], "retrying", "{retrying:?}");
    assert_eq!(retrying[0]["delivery"]["status"], 500, "{retrying:?}");
    assert_eq!(retrying[0]["delivery"]["attempts"], 1, "{retrying:?}");

    // The delivery gives up: failed, and it stays failed.
    sqlx::query(
        "UPDATE deliveries SET state = 'failed' \
         WHERE event_type = 'task.assigned' AND state = 'pending'",
    )
    .execute(world.pool())
    .await
    .expect("given up");
    let failed = wakes(&world, &task).await;
    assert_eq!(failed[0]["delivery"]["state"], "failed", "{failed:?}");
    assert_eq!(failed[0]["claim"]["state"], "none", "{failed:?}");

    // The agent read its feed and claimed for the wake anyway; the claim
    // then ran out with nothing left on the task.
    let wake = wake_of(&world, &task, rook.actor).await;
    let claimed = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": task, "wake": wake }),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    assert_eq!(wakes(&world, &task).await[0]["outcome"]["state"], "none");
    sqlx::query(
        "UPDATE work_item_claims SET claimed_at = now() - interval '2 minutes', \
                expires_at = now() - interval '1 minute' \
         WHERE work_item_id = $1::uuid",
    )
    .bind(&task)
    .execute(world.pool())
    .await
    .expect("lapsed");
    let lapsed = wakes(&world, &task).await;
    assert_eq!(lapsed[0]["claim"]["state"], "claimed", "{lapsed:?}");
    assert_eq!(lapsed[0]["outcome"]["state"], "expired", "{lapsed:?}");
    // A lapsed wake is still used: it starts nothing a second time.
    assert_eq!(refused(&world, rook, &task, &wake).await, "wake_claimed");

    // Given to Pawn while Rook's lapsed claim is still on file: Pawn's
    // wake takes the task over. Replacing a lapsed claim is not holding it
    // already.
    change(
        &world,
        &task,
        json!({ "assignee": world.agents["pawn"].actor }),
    )
    .await;
    let pawn = &world.agents["pawn"];
    let theirs = wake_of(&world, &task, pawn.actor).await;
    let taken = as_agent(
        &world,
        pawn,
        "task_claim",
        json!({ "taskId": task, "wake": theirs }),
    )
    .await;
    assert_eq!(taken["outcome"], "ok", "{taken}");
    assert_eq!(wakes(&world, &task).await[0]["claim"]["state"], "claimed");
    // Taking over a lapsed claim starts work as a new claim does: said on
    // the task, so open screens hear it.
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM work_item_activity \
             WHERE work_item_id = $1::uuid AND actor_id = $2 \
               AND payload @> '{\"claim\": true}'"
        )
        .bind(&task)
        .bind(pawn.actor)
        .fetch_one(world.pool())
        .await
        .expect("activity"),
        1
    );

    // Pawn's claim lapses, and Pawn is given the task again: the new
    // wake's claim replaces Pawn's own lapsed one and starts afresh, so
    // the task reads as held by it, not as expired.
    sqlx::query(
        "UPDATE work_item_claims SET claimed_at = now() - interval '2 minutes', \
                expires_at = now() - interval '1 minute' \
         WHERE work_item_id = $1::uuid",
    )
    .bind(&task)
    .execute(world.pool())
    .await
    .expect("lapsed again");
    change(&world, &task, json!({ "assignee": rook.actor })).await;
    change(&world, &task, json!({ "assignee": pawn.actor })).await;
    let again = wake_of(&world, &task, pawn.actor).await;
    assert_ne!(again, theirs, "a second assignment is a second wake");
    let retaken = as_agent(
        &world,
        pawn,
        "task_claim",
        json!({ "taskId": task, "wake": again }),
    )
    .await;
    assert_eq!(retaken["outcome"], "ok", "{retaken}");
    let held = wakes(&world, &task).await;
    assert_eq!(held[0]["claim"]["state"], "claimed", "{held:?}");
    assert_eq!(held[0]["outcome"]["state"], "none", "{held:?}");
    world.finish().await;
}

/// AWD-283: the switch is about this space, and about both ways of being
/// given a task. A subscription of the start call's own that names several
/// spaces keeps hearing assignments in the others when one is switched
/// off; a row that hears assignments but not handovers doesn't count as
/// on, and turning it on makes a handover start the call too.
#[tokio::test]
async fn the_switch_keeps_other_spaces_and_counts_handovers() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_switch_edges")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    let state = pointed(&world, &[(connection, &origin)]).await;
    // Its own subscription: mentions and assignments, in both spaces.
    let (status, saved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "kinds": ["task.assigned", "message.mentioned"],
                "reasons": ["assigned", "mentioned"],
                "spaceIds": [world.project("WORK"), world.project("MORE")],
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    // It hears assignments but not handovers: not on.
    let (_, setup) = owner_op(
        &world,
        "agent_setup_get",
        json!({ "account": rook.actor, "space": world.project("WORK") }),
    )
    .await;
    assert_eq!(setup["value"]["wakes"]["assignments"], false, "{setup}");

    // Off in WORK: MORE keeps hearing assignments.
    let (status, off) = assignments(&world, connection, "WORK", false).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["value"]["wasEverywhere"], false, "{off}");
    let here = assign(&world, "WORK", rook.actor, "Switched off here").await;
    let there = assign(&world, "MORE", rook.actor, "Still on there").await;
    push(&state, &world, connection).await;
    let events = told(&received);
    let given = of_type(&events, "task.assigned");
    assert_eq!(given.len(), 1, "{events:?}");
    assert_eq!(given[0]["data"]["thing"]["id"], there, "{events:?}");
    assert_ne!(given[0]["data"]["thing"]["id"], here);

    // On in MORE: now a handover there starts it too.
    let (status, on) = assignments(&world, connection, "MORE", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["value"]["enabled"], true, "{on}");
    let handed = assign(&world, "MORE", pawn.actor, "Handed to Rook").await;
    change(&world, &handed, json!({ "delegate": rook.actor })).await;
    push(&state, &world, connection).await;
    let events = told(&received);
    let handovers = of_type(&events, "task.delegated");
    assert_eq!(handovers.len(), 1, "{events:?}");
    assert_eq!(handovers[0]["data"]["thing"]["id"], handed, "{events:?}");
    world.finish().await;
}

/// What an agent's setup in WORK says about its wakes.
async fn setup_wakes(world: &Workspace, account: Uuid) -> Value {
    let (status, setup) = owner_op(
        world,
        "agent_setup_get",
        json!({ "account": account, "space": world.project("WORK") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    setup["value"]["wakes"].clone()
}

/// AWD-283: the setup says turning the switch off here reaches every space
/// when either way of being given a task is heard by a row that names no
/// space, even with the other heard here alone; and a subscription kept to
/// some conversations hears no task by its space, so it doesn't count as
/// the switch being on, and turning it on still starts the call.
#[tokio::test]
async fn the_switch_warns_before_reaching_every_space_and_skips_conversation_rows() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("assignment_wakes_switch_scope")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    let state = pointed(&world, &[(connection, &origin)]).await;

    // Assignments everywhere, handovers in WORK alone.
    let (status, saved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [
                { "kinds": ["task.assigned"], "reasons": ["assigned"] },
                {
                    "kinds": ["task.delegated"],
                    "reasons": ["assigned"],
                    "spaceIds": [world.project("WORK")],
                },
            ],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let wakes = setup_wakes(&world, rook.actor).await;
    assert_eq!(wakes["assignments"], true, "{wakes}");
    assert_eq!(wakes["assignmentsEverywhere"], true, "{wakes}");
    assert_eq!(
        wakes["calls"][0]["connectionId"],
        json!(connection),
        "{wakes}"
    );
    assert_eq!(wakes["calls"][0]["assignmentsEverywhere"], true, "{wakes}");

    // Kept to one channel: no task is heard by its space.
    let room = channel(&world, "room").await;
    let (status, saved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "kinds": ["*"],
                "reasons": ["assigned", "mentioned"],
                "conversationIds": [room],
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let wakes = setup_wakes(&world, rook.actor).await;
    assert_eq!(wakes["assignments"], false, "{wakes}");
    assert_eq!(wakes["assignmentsEverywhere"], false, "{wakes}");
    let (status, on) = assignments(&world, connection, "WORK", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["value"]["enabled"], true, "{on}");
    let task = assign(&world, "WORK", rook.actor, "Heard by the switch").await;
    push(&state, &world, connection).await;
    let events = told(&received);
    let given = of_type(&events, "task.assigned");
    assert_eq!(given.len(), 1, "{given:?}");
    assert_eq!(given[0]["data"]["thing"]["id"], task, "{given:?}");
    world.finish().await;
}

/// AWD-283: what an account leaves on a task goes on the wake of its
/// current work. Once the claim a wake took is let go, a later wake is the
/// one a blocker or result belongs to, even if no claim named it.
#[tokio::test]
async fn a_let_go_claim_no_longer_takes_the_outcome() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("assignment_wakes_attempts")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, _received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    pointed(&world, &[(connection, &origin)]).await;
    let (status, on) = assignments(&world, connection, "WORK", true).await;
    assert_eq!(status, StatusCode::OK, "{on}");

    let task = assign(&world, "WORK", rook.actor, "Two attempts").await;
    let first = wake_of(&world, &task, rook.actor).await;
    let claimed = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": task, "wake": first }),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    let released = as_agent(&world, rook, "task_release", json!({ "taskId": task })).await;
    assert_eq!(released["outcome"], "ok", "{released}");
    assert_eq!(
        wakes(&world, &task).await[0]["outcome"]["state"],
        "released"
    );

    // Given away and back: a second wake. Rook works without claiming it.
    change(
        &world,
        &task,
        json!({ "assignee": world.agents["pawn"].actor }),
    )
    .await;
    change(&world, &task, json!({ "assignee": rook.actor })).await;
    let second = wake_of(&world, &task, rook.actor).await;
    assert_ne!(second, first);
    let blocked = as_agent(
        &world,
        rook,
        "task_update",
        json!({
            "taskId": task,
            "expectedVersion": version(&world, &task).await,
            "blockedReason": "The repository refused the push.",
        }),
    )
    .await;
    assert_eq!(blocked["outcome"], "ok", "{blocked}");
    let rooks = wakes(&world, &task)
        .await
        .into_iter()
        .filter(|wake| wake["account"]["id"] == json!(rook.actor))
        .collect::<Vec<_>>();
    assert_eq!(rooks.len(), 2, "{rooks:?}");
    assert_eq!(rooks[0]["outcome"]["state"], "blocker", "{rooks:?}");
    assert_eq!(rooks[1]["outcome"]["state"], "released", "{rooks:?}");
    world.finish().await;
}

/// AWD-283: turning the switch off never leaves a start call with no
/// subscription of its own, which would make it hear its wider default;
/// and a task an agent gives itself is sent to its address with a receipt
/// a claim can name.
#[tokio::test]
async fn the_switch_keeps_a_last_subscription_and_a_self_assignment_keeps_a_receipt() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("assignment_wakes_last_row")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let (origin, _received) = receiver(StatusCode::OK, None).await;
    let connection = id_of(&start_call_for(&world, rook.actor).await);
    pointed(&world, &[(connection, &origin)]).await;
    let (status, saved) = owner_op(
        &world,
        "connection_update",
        json!({
            "connectionId": connection,
            "subscriptions": [{
                "kinds": ["task.assigned", "task.delegated"],
                "reasons": ["assigned"],
                "spaceIds": [world.project("WORK")],
            }],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let rows = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM event_subscriptions WHERE connection_id = $1",
        )
        .bind(connection)
        .fetch_one(world.pool())
        .await
        .expect("rows")
    };
    let (status, off) = assignments(&world, connection, "WORK", false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{off}");
    assert_eq!(rows().await, 1, "nothing changed");
    assert_eq!(
        setup_wakes(&world, rook.actor).await["assignments"],
        true,
        "still on"
    );

    // Rook gives itself a task: its address hears it, and the wake keeps
    // a receipt its claim names.
    let task = assign(&world, "WORK", world.owner.actor, "Rook's own").await;
    let taken = as_agent(
        &world,
        rook,
        "task_update",
        json!({
            "taskId": task,
            "expectedVersion": version(&world, &task).await,
            "assignee": rook.actor,
        }),
    )
    .await;
    assert_eq!(taken["outcome"], "ok", "{taken}");
    let wake = wake_of(&world, &task, rook.actor).await;
    let claimed = as_agent(
        &world,
        rook,
        "task_claim",
        json!({ "taskId": task, "wake": wake }),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    world.finish().await;
}
