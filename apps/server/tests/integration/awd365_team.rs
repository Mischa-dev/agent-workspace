//! What names nobody is heard by everyone who takes part, and each decides
//! for itself (AWD-365). Who hears what is proved in the kernel
//! (`wakes::tests`); these check what the server does around it, where a
//! mistake would be silent and costly: an agent told of a channel it can't
//! see, agents setting each other going, two answers where the second had
//! nothing new, a task with two owners, the backlog starting to move by
//! itself, work checked by whoever did it, and an agent that acts only when
//! called being woken anyway.

use std::{collections::BTreeSet, time::Duration};

use agent_workspace_server::jobs::{self, WorkerOptions};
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
    in_touch(&world).await;
    Some(world)
}

/// Every agent has been heard from lately.
async fn in_touch(world: &Workspace) {
    sqlx::query("UPDATE external_agent_connections SET last_used_at = now()")
        .execute(world.pool())
        .await
        .expect("in touch");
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

/// Everything the server put off is due now, and it runs.
async fn jobs_run(world: &Workspace) {
    let options = WorkerOptions {
        concurrency: 1,
        poll_interval: Duration::from_millis(20),
        lease: Duration::from_secs(30),
        worker_id: "awd365".to_owned(),
    };
    sqlx::query("UPDATE background_jobs SET run_at = now() WHERE kind = 'team.tell'")
        .execute(world.pool())
        .await
        .expect("due");
    jobs::run_due(&world.state, &jobs::default_registry(), &options)
        .await
        .expect("jobs");
}

/// Who was asked about a message, and how each ask stands.
async fn asked(world: &Workspace, message: Uuid) -> BTreeSet<(String, String)> {
    sqlx::query_as::<_, (Uuid, String)>(
        "SELECT agent_actor_id, status FROM reply_requests WHERE message_id = $1",
    )
    .bind(message)
    .fetch_all(world.pool())
    .await
    .expect("requests")
    .into_iter()
    .map(|(account, status)| (handle(world, account), status))
    .collect()
}

async fn hearers(world: &Workspace, message: Uuid) -> Vec<String> {
    asked(world, message)
        .await
        .into_iter()
        .map(|(handle, _)| handle)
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

/// What is said on a task, as an agent and as a person read it.
async fn comments(world: &Workspace, task: Uuid) -> Vec<String> {
    let agent = world.agents.values().next().expect("an agent");
    let read = does(world, agent, "task_get", json!({ "taskId": task })).await;
    let seen = read["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|comment| comment["text"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    let shown = sqlx::query_scalar::<_, String>(
        "SELECT comment.plain_text FROM work_item_timeline_entries entry \
         JOIN messages comment ON comment.id = entry.message_id \
         WHERE entry.work_item_id = $1 ORDER BY entry.sequence",
    )
    .bind(task)
    .fetch_all(world.pool())
    .await
    .expect("timeline");
    assert_eq!(seen, shown, "both read the same");
    seen
}

/// What the task's page says of the agents told about it.
async fn team(world: &Workspace, task: Uuid) -> Value {
    let waiting = owner_does(world, "task_waiting_list", json!({ "task": task })).await;
    waiting["tasks"][0]["team"].clone()
}

/// Each of them by name, with where it is.
fn states(team: &Value) -> Vec<(String, String)> {
    team["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|agent| {
            (
                agent["name"].as_str().unwrap_or_default().to_lowercase(),
                agent["state"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// What the server told about a task, oldest first, with why it asked.
async fn told(world: &Workspace, task: Uuid) -> Vec<(Uuid, String)> {
    sqlx::query_as::<_, (Uuid, String)>(
        "SELECT request.message_id, min(request.asked_because) FROM reply_requests request \
         JOIN conversations comments ON comments.id = request.conversation_id \
         WHERE comments.subject_id = $1 AND request.asked_because IN ('ready', 'check', 'notice') \
         GROUP BY request.message_id ORDER BY min(request.created_at)",
    )
    .bind(task)
    .fetch_all(world.pool())
    .await
    .expect("told")
}

async fn claim(world: &Workspace, message: Uuid, agent: &str) -> Value {
    let request = request_of(world, message, agent).await;
    does(
        world,
        &world.agents[agent],
        "reply_claim",
        json!({ "requestId": request }),
    )
    .await
}

async fn answers(world: &Workspace, agent: &str, claim: &Value, text: &str) -> Value {
    does(
        world,
        &world.agents[agent],
        "reply_send",
        json!({ "requestId": claim["request"]["requestId"], "generation": claim["request"]["generation"],
                "text": text, "checkFirst": true }),
    )
    .await
}

async fn timeline(world: &Workspace, place: Uuid) -> Value {
    let request = world.owner.browser.request(
        "GET",
        &format!("/api/v1/conversations/{place}/timeline"),
        None,
        Value::Null,
    );
    send(&world.app, request).await.1
}

async fn settings(world: &Workspace, agent: &str, speaks_up: &str) {
    let read = owner_does(
        world,
        "agent_settings_get",
        json!({ "agent": world.agents[agent].actor }),
    )
    .await;
    owner_does(
        world,
        "agent_settings_set",
        json!({ "agent": world.agents[agent].actor, "expectedVersion": read["version"], "speaksUp": speaks_up }),
    )
    .await;
}

fn names(handles: &[&str]) -> Vec<String> {
    handles.iter().map(|handle| (*handle).to_owned()).collect()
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
async fn everyone_hears_what_names_nobody_and_sees_what_the_others_do() {
    let Some(world) = world("team_hears", &["rook", "wren", "jay"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &[], "Why did the export fail last night?").await;
    // All of them, at once, with nothing to wait for.
    assert_eq!(
        hearers(&world, message).await,
        names(&["jay", "rook", "wren"])
    );

    let rook = claim(&world, message, "rook").await;
    assert_eq!(rook["askedBecause"], "joins_in", "{rook}");
    assert_eq!(rook["request"]["required"], false, "{rook}");
    let wren = claim(&world, message, "wren").await;
    let now = |claim: &Value, who: &str| {
        claim["teammates"]
            .as_array()
            .and_then(|mates| mates.iter().find(|mate| mate["handle"] == who).cloned())
            .unwrap_or_else(|| panic!("{who} in {claim}"))["now"]
            .clone()
    };
    assert_eq!(now(&wren, "rook"), "reading it");
    assert_eq!(now(&wren, "jay"), Value::Null);

    let posted = answers(&world, "rook", &rook, "The disk was full.").await;
    assert!(posted["messageId"].is_string(), "{posted}");
    // Wren hears of it before it says the same, and nothing is posted.
    let held = answers(&world, "wren", &wren, "The disk is full.").await;
    assert_eq!(held["status"], "not_sent", "{held}");
    assert_eq!(held["saidSince"][0]["text"], "The disk was full.", "{held}");
    assert_eq!(
        held["saidSince"].as_array().map(Vec::len),
        Some(1),
        "{held}"
    );
    assert_eq!(now(&held, "rook"), "answered");
    // What it adds then goes out, though the words are the same request's.
    let added = answers(&world, "wren", &wren, "It fills again by Sunday.").await;
    assert!(added["messageId"].is_string(), "{added}");
    // Jay reads all of it when it gets there, and stays quiet.
    let jay = claim(&world, message, "jay").await;
    assert_eq!(now(&jay, "wren"), "answered");
    assert_eq!(
        answers(&world, "jay", &jay, "`NOTHING_TO_ADD`").await["status"],
        "passed"
    );
    assert_eq!(
        asked(&world, message).await,
        [("jay", "passed"), ("rook", "replied"), ("wren", "replied")]
            .map(|(who, how)| (who.to_owned(), how.to_owned()))
            .into()
    );

    // One that says its piece and goes on without calling it the last word
    // has answered all the same.
    let message = owner_says(&world, place, &[], "And tonight?").await;
    let jay = claim(&world, message, "jay").await;
    // What was settled in the channel before comes with it.
    let before: Vec<_> = jay["channelMessages"]
        .as_array()
        .expect("what was said before")
        .iter()
        .map(|said| said["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        before[1..],
        ["The disk was full.", "It fills again by Sunday."],
        "{jay}"
    );
    let said = json!({
        "requestId": jay["request"]["requestId"], "generation": jay["request"]["generation"],
        "text": "It will fail again.", "final": false, "checkFirst": true
    });
    does(&world, &world.agents["jay"], "reply_send", said).await;
    let wren = claim(&world, message, "wren").await;
    assert_eq!(now(&wren, "jay"), "on it");
    sqlx::query(
        "UPDATE reply_requests SET lease_expires_at = now() - interval '1 second' \
         WHERE message_id = $1 AND status = 'claimed'",
    )
    .bind(message)
    .execute(world.pool())
    .await
    .expect("a while later");
    agent_workspace_server::replies::expire_leases(world.pool())
        .await
        .expect("sweep");
    let stood = asked(&world, message).await;
    for (who, how) in [("jay", "replied"), ("wren", "expired")] {
        assert!(
            stood.contains(&(who.to_owned(), how.to_owned())),
            "{stood:?}"
        );
    }
    world.finish().await;
}

/// Two that finish together each find nobody has spoken yet. The second to
/// be posted still gets to read the first.
#[tokio::test]
async fn of_two_answers_sent_at_once_the_second_is_held_back() {
    let Some(world) = world("team_at_once", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &[], "Why did the export fail?").await;
    let rook = claim(&world, message, "rook").await;
    let wren = claim(&world, message, "wren").await;

    // Nothing is posted in the channel until both have looked.
    let mut busy = world.pool().begin().await.expect("transaction");
    sqlx::query("SELECT 1 FROM conversations WHERE id = $1 FOR UPDATE")
        .bind(place)
        .fetch_one(&mut *busy)
        .await
        .expect("the channel both answer in");
    let both_looked = async {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        busy.commit().await.expect("free");
    };
    let (one, other, ()) = tokio::join!(
        answers(&world, "rook", &rook, "The disk was full."),
        answers(&world, "wren", &wren, "The disk is full."),
        both_looked,
    );
    let (posted, held) = if one["status"] == "replied" {
        (one, other)
    } else {
        (other, one)
    };
    assert_eq!(posted["status"], "replied", "{posted} {held}");
    assert_eq!(held["status"], "not_sent", "{posted} {held}");
    assert_eq!(
        held["saidSince"].as_array().map(Vec::len),
        Some(1),
        "{held}"
    );
    world.finish().await;
}

/// The lines beside a message are read with it, as long as they were shown:
/// one that a long burst pushed out still asks.
#[tokio::test]
async fn what_a_long_burst_pushed_out_still_asks() {
    let Some(world) = world("team_burst", &["rook"]).await else {
        return;
    };
    let place = channel(&world).await;
    let first = owner_says(&world, place, &[], "A few things.").await;
    let mut lines = Vec::new();
    for line in 0..17 {
        lines.push(owner_says(&world, place, &[], &format!("Thing {line}")).await);
    }
    let rook = claim(&world, first, "rook").await;
    let shown = rook["laterMessages"].as_array().expect("later messages");
    let mut left_out = 0;
    for line in lines {
        let was_shown = shown
            .iter()
            .any(|message| message["id"] == line.to_string());
        left_out += usize::from(!was_shown);
        let stands = if was_shown { "superseded" } else { "pending" };
        assert_eq!(
            asked(&world, line).await,
            [("rook".to_owned(), stands.to_owned())].into(),
            "{rook}"
        );
    }
    assert_eq!(left_out, 2, "{rook}");
    world.finish().await;
}

#[tokio::test]
async fn small_talk_goes_by_without_a_sound_and_says_who_read_it() {
    let Some(world) = world("team_quiet", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &[], "Thanks all, great week").await;
    for (agent, reason) in [("rook", "Just a thank you"), ("wren", "Nothing to do")] {
        let claimed = claim(&world, message, agent).await;
        does(
            &world,
            &world.agents[agent],
            "reply_pass",
            json!({ "requestId": claimed["request"]["requestId"], "reason": reason }),
        )
        .await;
    }
    let page = timeline(&world, place).await;
    assert_eq!(page["replyRequests"], json!([]), "{page}");
    let quiet: BTreeSet<_> = page["heard"]
        .as_array()
        .expect("who read it")
        .iter()
        .map(|read| {
            (
                read["messageId"].clone().to_string(),
                read["reason"].to_string(),
            )
        })
        .collect();
    assert_eq!(
        quiet,
        ["Just a thank you", "Nothing to do"]
            .map(|reason| (json!(message).to_string(), json!(reason).to_string()))
            .into()
    );
    // Where an answer would have gone leaves nothing behind.
    let (_, threads) = send(
        &world.app,
        world.owner.browser.request(
            "GET",
            &format!("/api/v1/conversations/{place}/threads"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(threads["threads"], json!([]), "{threads}");
    world.finish().await;
}

#[tokio::test]
async fn naming_someone_is_for_them_and_agents_dont_set_each_other_going() {
    let Some(world) = world("team_named", &["rook", "wren", "jay"]).await else {
        return;
    };
    let place = channel(&world).await;
    let named = owner_says(&world, place, &["rook"], "can you look?").await;
    assert_eq!(hearers(&world, named).await, names(&["rook"]));

    // What an agent starts in a channel is heard by the others.
    let said = |agent: &'static str, place: Uuid, text: &'static str| {
        let world = &world;
        async move {
            let sent = does(
                world,
                &world.agents[agent],
                "message_send",
                json!({ "conversationId": place, "text": text }),
            )
            .await;
            sent["messageId"]
                .as_str()
                .expect("id")
                .parse::<Uuid>()
                .expect("id")
        }
    };
    let news = said("wren", place, "The export runs again.").await;
    assert_eq!(hearers(&world, news).await, names(&["jay", "rook"]));

    // One that answers and then says a bit more doesn't start another round.
    let question = owner_says(&world, place, &[], "Did it finish?").await;
    let claimed = claim(&world, question, "jay").await;
    answers(&world, "jay", &claimed, "Yes, at nine.").await;
    let more = said("jay", place, "The file is in the usual place.").await;
    assert_eq!(hearers(&world, more).await, names(&[]));
    world.finish().await;
}

#[tokio::test]
async fn nobody_hears_of_a_channel_they_cant_see() {
    let Some(world) = world("team_private", &["rook", "wren"]).await else {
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
    assert_eq!(hearers(&world, message).await, names(&["wren"]));
    world.finish().await;
}

#[tokio::test]
async fn what_an_agent_hears_can_be_narrowed() {
    let Some(world) = world("team_narrow", &["rook", "wren", "jay"]).await else {
        return;
    };
    let place = channel(&world).await;
    let hears = |agent: &str, hears: Value| json!({ "conversation": place, "account": world.agents[agent].actor, "hearsEverything": hears });
    // Jay acts only when it is called, whatever a channel says.
    settings(&world, "jay", "only_when_tagged").await;
    let (status, refused) = owner_op(
        &world,
        "conversation_agent_settings_set",
        hears("jay", json!(true)),
    )
    .await;
    assert!(status.is_client_error(), "{refused}");
    // Wren doesn't hear this channel; one that keeps to itself does.
    owner_does(
        &world,
        "conversation_agent_settings_set",
        hears("wren", json!(false)),
    )
    .await;
    settings(&world, "rook", "when_asked").await;
    let message = owner_says(&world, place, &[], "Anyone?").await;
    assert_eq!(hearers(&world, message).await, names(&[]));
    let set = owner_does(
        &world,
        "conversation_agent_settings_set",
        hears("rook", json!(true)),
    )
    .await;
    assert_eq!(set["hearsEverything"], true, "{set}");
    let message = owner_says(&world, place, &[], "Anyone now?").await;
    assert_eq!(hearers(&world, message).await, names(&["rook"]));

    // Off for the space, its own setting stands where nothing else is said.
    for agent in ["rook", "wren"] {
        owner_does(
            &world,
            "conversation_agent_settings_set",
            hears(agent, Value::Null),
        )
        .await;
        settings(&world, agent, "joins_in").await;
    }
    owner_does(
        &world,
        "setting_update",
        json!({ "key": "team.messages", "spaceId": world.project(SPACE), "value": false }),
    )
    .await;
    let message = owner_says(&world, place, &[], "And now?").await;
    assert_eq!(hearers(&world, message).await, names(&[]));
    world.finish().await;
}

#[tokio::test]
async fn an_agent_can_leave_a_thread_until_it_is_named_there() {
    let Some(world) = world("team_steps_out", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &["rook"], "can you look at the export?").await;
    let claimed = claim(&world, message, "rook").await;
    answers(&world, "rook", &claimed, "Looking.").await;
    let thread: Uuid = claimed["request"]["replyConversationId"]
        .as_str()
        .expect("thread")
        .parse()
        .expect("id");
    // Everyone hears what a person writes in a thread too.
    let next = owner_says(&world, thread, &[], "It is the big one").await;
    assert_eq!(hearers(&world, next).await, names(&["rook", "wren"]));
    let wren = request_of(&world, next, "wren").await;
    does(
        &world,
        &world.agents["wren"],
        "reply_claim",
        json!({ "requestId": wren }),
    )
    .await;
    does(
        &world,
        &world.agents["wren"],
        "reply_pass",
        json!({ "requestId": wren, "stepOut": true }),
    )
    .await;
    let next = owner_says(&world, thread, &[], "From last week").await;
    assert_eq!(hearers(&world, next).await, names(&["rook"]));
    let next = owner_says(&world, thread, &["wren"], "you made it, no?").await;
    assert_eq!(hearers(&world, next).await, names(&["wren"]));
    let next = owner_says(&world, thread, &[], "Thanks both").await;
    assert_eq!(hearers(&world, next).await, names(&["rook", "wren"]));
    world.finish().await;
}

#[tokio::test]
async fn a_ready_task_reaches_everyone_and_has_one_owner() {
    let Some(world) = world("team_task", &["rook", "wren", "jay"]).await else {
        return;
    };
    let work = task(&world, SPACE, "Fix the export").await;
    jobs_run(&world).await;
    assert_eq!(told(&world, work).await, [], "the backlog is left alone");

    moved_by_owner(&world, work, "unstarted").await;
    jobs_run(&world).await;
    let [(note, because)] = &told(&world, work).await[..] else {
        panic!("told once");
    };
    assert_eq!(because, "ready");
    assert_eq!(
        hearers(&world, *note).await,
        names(&["jay", "rook", "wren"])
    );

    // It is the task that says so, not someone in its comments.
    assert_eq!(comments(&world, work).await, Vec::<String>::new());
    let input = json!({ "spaceId": world.project(SPACE) });
    let found = owner_does(&world, "message_list", input).await;
    assert!(!found.to_string().contains("nobody has it"), "{found}");
    let input = json!({ "query": "nobody has it", "spaceId": world.project(SPACE) });
    let found = does(&world, &world.agents["rook"], "workspace_search", input).await;
    assert_eq!(found["results"], json!([]), "{found}");
    let line = team(&world, work).await;
    assert_eq!(line["wantedFor"], "work", "{line}");
    assert_eq!(states(&line).len(), 3, "{line}");
    assert!(states(&line).iter().all(|(_, state)| state == "told"));
    // An open task page is told to read that line again.
    agent_workspace_server::events::catch_up(world.pool())
        .await
        .expect("sequence events");
    let heard = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT audience FROM events WHERE type = 'task.team_changed' AND thing_id = $1",
    )
    .bind(work)
    .fetch_all(world.pool())
    .await
    .expect("events");
    assert_eq!(heard, ["space"]);
    // An agent asked about it reads what was said, in the words its own
    // instructions may go by, and can leave it without a sound.
    let claimed = claim(&world, *note, "jay").await;
    assert_eq!(
        claimed["recentMessages"][0]["text"], "This is ready to start, and nobody has it.",
        "{claimed}"
    );
    assert_eq!(claimed["recentMessages"][0]["id"], note.to_string());
    assert!(states(&team(&world, work).await).contains(&("jay".into(), "looking".into())));
    does(
        &world,
        &world.agents["jay"],
        "reply_pass",
        json!({ "requestId": claimed["request"]["requestId"], "reason": "Not my field." }),
    )
    .await;
    assert!(states(&team(&world, work).await).contains(&("jay".into(), "left_it".into())));

    // Two reach for it: one has it, and nobody is asked any more.
    let input = json!({ "taskId": work });
    let (rook, wren) = tokio::join!(
        tool(
            &world.app,
            &world.agents["rook"].token,
            &world.agents["rook"].session,
            "task_claim",
            input.clone()
        ),
        tool(
            &world.app,
            &world.agents["wren"].token,
            &world.agents["wren"].session,
            "task_claim",
            input.clone()
        ),
    );
    let (doer, other) = if rook["outcome"] == "ok" {
        ("rook", "wren")
    } else {
        ("wren", "rook")
    };
    assert_ne!(rook["outcome"], wren["outcome"], "{rook} {wren}");
    assert!(
        asked(&world, *note)
            .await
            .iter()
            .all(|(_, status)| status != "pending"),
        "{:?}",
        asked(&world, *note).await
    );
    assert_eq!(team(&world, work).await, Value::Null, "someone has it");

    // Let go, the others hear of it; not whoever let it go.
    does(
        &world,
        &world.agents[doer],
        "task_release",
        json!({ "taskId": work, "handoff": "I have no tablet." }),
    )
    .await;
    jobs_run(&world).await;
    let (again, _) = told(&world, work).await.pop().expect("told again");
    assert_ne!(again, *note);
    let mut rest = vec![other, "jay"];
    rest.sort_unstable();
    assert_eq!(hearers(&world, again).await, names(&rest));

    // Its work is looked at by those who didn't do it.
    does(&world, &world.agents[other], "task_claim", input.clone()).await;
    does(
        &world,
        &world.agents[other],
        "task_finish",
        json!({ "taskId": work, "outcome": "review", "result": "Fixed." }),
    )
    .await;
    jobs_run(&world).await;
    let (check, because) = told(&world, work).await.pop().expect("to check");
    assert_eq!(because, "check");
    let mut rest = vec![doer, "jay"];
    rest.sort_unstable();
    assert_eq!(hearers(&world, check).await, names(&rest));
    let line = team(&world, work).await;
    assert_eq!(line["wantedFor"], "check", "{line}");
    let said = comments(&world, work).await;
    assert!(
        said.iter().all(|text| !text.contains("second look")),
        "{said:?}"
    );

    // Sent back, the check has done its job.
    let version = version(&world, work).await;
    does(
        &world,
        &world.agents[doer],
        "task_update",
        json!({ "taskId": work, "expectedVersion": version, "status": "started" }),
    )
    .await;
    assert!(
        asked(&world, check)
            .await
            .iter()
            .all(|(_, status)| status == "superseded")
    );
    world.finish().await;
}

/// What an agent writes to stay quiet is never something anyone reads.
#[tokio::test]
async fn the_word_for_staying_quiet_is_never_posted() {
    let Some(world) = world("team_quiet_word", &["rook"]).await else {
        return;
    };
    let place = channel(&world).await;
    let work = task(&world, SPACE, "Fix the export").await;
    let rook = &world.agents["rook"];
    for (name, input) in [
        (
            "message_send",
            json!({ "conversationId": place, "text": "NOTHING_TO_ADD" }),
        ),
        (
            "task_comment_create",
            json!({ "taskId": work, "text": "`NOTHING_TO_ADD`" }),
        ),
    ] {
        let answer = tool(&world.app, &rook.token, &rook.session, name, input).await;
        assert_ne!(answer["outcome"], "ok", "{name}: {answer}");
    }
    // Nor can something said be changed into it, or a task handed on with it.
    let input = json!({ "conversationId": place, "text": "The disk was full." });
    let message = does(&world, rook, "message_send", input).await["messageId"].clone();
    assert!(message.is_string());
    let input = json!({ "taskId": work, "text": "On it." });
    does(&world, rook, "task_comment_create", input).await;
    let comment = sqlx::query_scalar::<_, Uuid>("SELECT id FROM messages WHERE plain_text = $1")
        .bind("On it.")
        .fetch_one(world.pool())
        .await
        .expect("comment");
    does(&world, rook, "task_claim", json!({ "taskId": work })).await;
    for (name, input) in [
        (
            "message_update",
            json!({ "messageId": message, "text": "NOTHING_TO_ADD" }),
        ),
        (
            "task_comment_update",
            json!({ "taskId": work, "commentId": comment, "text": "NOTHING_TO_ADD" }),
        ),
        (
            "task_release",
            json!({ "taskId": work, "handoff": "NOTHING_TO_ADD" }),
        ),
    ] {
        let answer = tool(&world.app, &rook.token, &rook.session, name, input).await;
        assert!(
            answer.to_string().contains("nothing to say"),
            "{name}: {answer}"
        );
    }
    // Named, it lets go of it, and whoever asked sees that.
    let message = owner_says(&world, place, &["rook"], "can you look?").await;
    let claimed = claim(&world, message, "rook").await;
    answers(&world, "rook", &claimed, "NOTHING_TO_ADD").await;
    assert_eq!(
        asked(&world, message).await,
        BTreeSet::from([("rook".to_owned(), "released".to_owned())])
    );
    let said = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE plain_text LIKE '%NOTHING_TO_ADD%'",
    )
    .fetch_one(world.pool())
    .await
    .expect("messages");
    assert_eq!(said, 0);
    world.finish().await;
}

/// Done is settled: the line goes, whether or not anyone looked. Finished
/// straight away, it stays while someone may still look.
#[tokio::test]
async fn the_line_goes_once_the_task_is_settled() {
    let Some(world) = world("team_settled", &["rook", "wren", "jay"]).await else {
        return;
    };
    let finish = async |title: &str, outcome: &str| {
        let work = task(&world, SPACE, title).await;
        moved_by_owner(&world, work, "unstarted").await;
        let rook = &world.agents["rook"];
        does(&world, rook, "task_claim", json!({ "taskId": work })).await;
        let input = json!({ "taskId": work, "outcome": outcome, "result": "Fixed." });
        does(&world, rook, "task_finish", input).await;
        work
    };
    let pass = async |note: Uuid, agent: &str| {
        let request = request_of(&world, note, agent).await;
        let input = json!({ "requestId": request });
        does(&world, &world.agents[agent], "reply_claim", input.clone()).await;
        does(&world, &world.agents[agent], "reply_pass", input).await;
    };

    // Both leave it, or one is still at it: approved, neither is said.
    for both in [true, false] {
        let work = finish("Fix the export", "review").await;
        jobs_run(&world).await;
        let (note, _) = told(&world, work).await.pop().expect("to check");
        pass(note, "wren").await;
        if both {
            pass(note, "jay").await;
        } else {
            claim(&world, note, "jay").await;
        }
        assert_eq!(states(&team(&world, work).await).len(), 2);
        moved_by_owner(&world, work, "completed").await;
        assert_eq!(team(&world, work).await, Value::Null);
    }

    // Approved before anyone was told, nobody is.
    let work = finish("Fix the import", "review").await;
    moved_by_owner(&world, work, "completed").await;
    jobs_run(&world).await;
    assert!(
        told(&world, work)
            .await
            .iter()
            .all(|(_, because)| because != "check")
    );

    // Finished straight away by whoever did it, it is still looked at.
    let work = task(&world, SPACE, "Fix the search").await;
    let rook = &world.agents["rook"];
    let input = json!({ "taskId": work, "expectedVersion": version(&world, work).await,
        "operations": [{ "op": "add", "text": "It finds words", "completed": true }] });
    does(&world, rook, "task_criteria_update", input).await;
    moved_by_owner(&world, work, "unstarted").await;
    does(&world, rook, "task_claim", json!({ "taskId": work })).await;
    let input = json!({ "taskId": work, "outcome": "done", "result": "Fixed." });
    does(&world, rook, "task_finish", input).await;
    jobs_run(&world).await;
    let (note, because) = told(&world, work).await.pop().expect("to check");
    assert_eq!(because, "check");
    assert_eq!(team(&world, work).await["wantedFor"], "check");
    pass(note, "wren").await;
    assert!(states(&team(&world, work).await).contains(&("jay".into(), "told".into())));
    pass(note, "jay").await;
    assert_eq!(team(&world, work).await, Value::Null);
    world.finish().await;
}

#[tokio::test]
async fn told_again_an_agent_that_is_looking_still_is() {
    let Some(world) = world("team_still_looking", &["rook", "wren"]).await else {
        return;
    };
    let work = task(&world, SPACE, "Fix the export").await;
    moved_by_owner(&world, work, "unstarted").await;
    jobs_run(&world).await;
    let (note, _) = told(&world, work).await.pop().expect("told");
    claim(&world, note, "rook").await;
    jobs_run(&world).await;
    assert_eq!(told(&world, work).await.len(), 2, "brought up once more");
    assert_eq!(
        states(&team(&world, work).await),
        [("rook", "looking"), ("wren", "told")].map(|(who, how)| (who.into(), how.into()))
    );
    world.finish().await;
}

#[tokio::test]
async fn a_task_reaches_only_those_who_may_do_it_and_can_be_brought_up_again() {
    let Some(world) = WorldBuilder::default()
        .project(SPACE)
        .agent("rook", "viewer")
        .agent("wren", "member")
        .build("team_roles")
        .await
    else {
        return;
    };
    in_touch(&world).await;
    let work = task(&world, SPACE, "Fix the export").await;
    moved_by_owner(&world, work, "unstarted").await;
    jobs_run(&world).await;
    let (note, _) = told(&world, work).await.pop().expect("told");
    assert_eq!(hearers(&world, note).await, names(&["wren"]));
    // Still nobody, a while later: once more, and then it is left.
    jobs_run(&world).await;
    assert_eq!(told(&world, work).await.len(), 2);
    jobs_run(&world).await;
    assert_eq!(told(&world, work).await.len(), 2);
    let offered = owner_does(&world, "task_offer", json!({ "taskId": work })).await;
    assert_eq!(offered["started"], true, "{offered}");
    jobs_run(&world).await;
    assert_eq!(told(&world, work).await.len(), 3);
    world.finish().await;
}

#[tokio::test]
async fn an_agent_that_leads_a_project_manages_it() {
    let Some(world) = world("team_manager", &["rook", "wren", "jay"]).await else {
        return;
    };
    channel(&world).await;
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
    jobs_run(&world).await;
    let (note, because) = told(&world, work).await.pop().expect("told");
    assert_eq!(because, "notice");
    assert_eq!(hearers(&world, note).await, names(&["jay"]));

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

async fn replies(world: &Workspace, agent: &str, claim: &Value, more: Value) -> Value {
    let mut arguments = json!({
        "requestId": claim["request"]["requestId"],
        "generation": claim["request"]["generation"],
    });
    for (field, value) in more.as_object().expect("arguments") {
        arguments[field] = value.clone();
    }
    does(world, &world.agents[agent], "reply_send", arguments).await
}

/// Where a message is, and what it quotes.
async fn stands(world: &Workspace, sent: &Value) -> (Uuid, Option<Uuid>) {
    let message: Uuid = sent["messageId"]
        .as_str()
        .unwrap_or_else(|| panic!("{sent}"))
        .parse()
        .expect("id");
    sqlx::query_as("SELECT conversation_id, reply_to_message_id FROM messages WHERE id = $1")
        .bind(message)
        .fetch_one(world.pool())
        .await
        .expect("message")
}

async fn threads_of(world: &Workspace, place: Uuid) -> Vec<Value> {
    let (_, threads) = send(
        &world.app,
        world.owner.browser.request(
            "GET",
            &format!("/api/v1/conversations/{place}/threads"),
            None,
            Value::Null,
        ),
    )
    .await;
    threads["threads"].as_array().expect("threads").clone()
}

fn thread_of(claim: &Value) -> Uuid {
    claim["request"]["threadId"]
        .as_str()
        .unwrap_or_else(|| panic!("{claim}"))
        .parse()
        .expect("thread")
}

/// AWD-369: a quick answer is read where the question was, and what is said
/// back to it there reaches the agent that gave it, named or not.
#[tokio::test]
async fn a_short_answer_stands_in_the_channel_and_can_be_answered_there() {
    let Some(world) = world("place_channel", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    for agent in ["rook", "wren"] {
        settings(&world, agent, "when_asked").await;
    }
    let asked_first = owner_says(&world, place, &["rook"], "is the export fixed?").await;
    let also = owner_says(&world, place, &["rook"], "and is it live?").await;
    let first = claim(&world, asked_first, "rook").await;
    assert_eq!(first["answerGoesIn"], "channel", "{first}");
    // Its work shows in the channel while nothing is in the thread.
    let page = timeline(&world, place).await;
    let shown = page["replyRequests"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|one| one["messageId"] == asked_first.to_string())
        })
        .expect("the request");
    assert_eq!(shown["answersIn"], place.to_string(), "{shown}");

    let answered = replies(
        &world,
        "rook",
        &first,
        json!({ "text": "Yes, since noon." }),
    )
    .await;
    assert_eq!(stands(&world, &answered).await, (place, Some(asked_first)));
    assert_eq!(threads_of(&world, place).await, Vec::<Value>::new());
    // What else was asked in the channel still waits for its own answer.
    assert_eq!(
        asked(&world, also).await,
        [("rook".to_owned(), "pending".to_owned())].into()
    );
    let second = claim(&world, also, "rook").await;
    let answered = replies(&world, "rook", &second, json!({ "text": "Since one." })).await;
    let sent: Uuid = answered["messageId"]
        .as_str()
        .expect("id")
        .parse()
        .expect("id");
    // The same answer sent again is the same message, wherever things went.
    let again = replies(&world, "rook", &second, json!({ "text": "Since one." })).await;
    assert_eq!(again["messageId"], answered["messageId"]);

    // Said right after it, by who asked: for the one that answered.
    let next = owner_says(&world, place, &[], "Did anyone tell support?").await;
    assert_eq!(hearers(&world, next).await, names(&["rook"]));
    // Someone else's next line isn't.
    let other = says(&world, &world.people["lena"], place, &[], "Lunch?").await;
    assert_eq!(hearers(&world, other).await, names(&[]));
    // A quote says who it is for, however long ago that was.
    let (status, quoted) = send(
        &world.app,
        world.people["lena"].browser.request(
            "POST",
            &format!("/api/v1/conversations/{place}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": "Which release?"}]},
                   "replyToMessageId": sent}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{quoted}");
    let quoted: Uuid = quoted["message"]["id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("id");
    assert_eq!(hearers(&world, quoted).await, names(&["rook"]));
    world.finish().await;
}

/// Work opens the thread, and from then on everything about it is there.
#[tokio::test]
async fn work_goes_in_the_thread_and_stays_there() {
    let Some(world) = world("place_thread", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &["rook", "wren"], "can you two fix it?").await;
    let rook = claim(&world, message, "rook").await;
    let thread = thread_of(&rook);
    let on_it = json!({ "text": "I take the export.", "final": false });
    let sent = replies(&world, "rook", &rook, on_it).await;
    assert_eq!(stands(&world, &sent).await, (thread, None));
    assert_eq!(threads_of(&world, place).await.len(), 1);
    // The other finds it in use, and both end there.
    let wren = claim(&world, message, "wren").await;
    assert_eq!(wren["answerGoesIn"], "thread", "{wren}");
    assert_eq!(thread_of(&wren), thread);
    let sent = replies(
        &world,
        "wren",
        &wren,
        json!({ "text": "The rest is done." }),
    )
    .await;
    assert_eq!(stands(&world, &sent).await, (thread, None));
    let loud = json!({ "text": "Fixed, all of it.", "place": "channel" });
    let sent = replies(&world, "rook", &rook, loud).await;
    assert_eq!(stands(&world, &sent).await, (place, Some(message)));

    // An agent that chooses the thread gets it, and one asked something with
    // buttons there doesn't leave it out of sight.
    let message = owner_says(&world, place, &["rook"], "and the import?").await;
    let rook = claim(&world, message, "rook").await;
    let question = json!({
        "conversationId": thread_of(&rook), "title": "Drop the old rows?",
        "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
        "context": { "replyRequestId": rook["request"]["requestId"] }
    });
    does(&world, &world.agents["rook"], "request_create", question).await;
    assert_eq!(threads_of(&world, place).await.len(), 2);
    let sent = replies(&world, "rook", &rook, json!({ "text": "Done." })).await;
    assert_eq!(stands(&world, &sent).await, (thread_of(&rook), None));
    world.finish().await;
}

/// A task made or taken for what was asked and the thread it was asked in
/// lead to each other, and a private one stays with its members.
#[tokio::test]
async fn a_thread_and_its_tasks_find_each_other() {
    let Some(world) = world("place_tasks", &["rook", "wren"]).await else {
        return;
    };
    let place = channel(&world).await;
    let message = owner_says(&world, place, &["rook"], "please rework the export").await;
    let rook = claim(&world, message, "rook").await;
    assert_eq!(rook["tasks"], Value::Null, "{rook}");
    let context = json!({ "replyRequestId": rook["request"]["requestId"] });
    let mut made = Vec::new();
    for title in ["Rework the export", "Document the export"] {
        let task = does(
            &world,
            &world.agents["rook"],
            "task_create",
            json!({ "projectId": world.project(SPACE), "title": title, "context": context }),
        )
        .await;
        made.push(task["taskId"].as_str().expect("task").to_owned());
    }
    let read = async |task: &str| {
        let (status, item) = send(
            &world.app,
            world.owner.browser.request(
                "GET",
                &format!(
                    "/api/v1/projects/{}/work-items/{task}",
                    world.project(SPACE)
                ),
                None,
                Value::Null,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{item}");
        item["linkedThreads"].clone()
    };
    // Nothing is in the thread yet, so the task doesn't offer it.
    assert_eq!(read(&made[0]).await, json!([]));
    let on_it = json!({ "text": "Starting on it.", "final": false });
    replies(&world, "rook", &rook, on_it).await;
    let thread = thread_of(&rook);
    for task in &made {
        assert_eq!(read(task).await[0]["id"], thread.to_string());
    }

    // Asked there, another agent is told what the thread is about.
    let next = owner_says(&world, thread, &["wren"], "can you review?").await;
    let wren = claim(&world, next, "wren").await;
    let about: BTreeSet<_> = wren["tasks"]
        .as_array()
        .unwrap_or_else(|| panic!("{wren}"))
        .iter()
        .map(|task| task["title"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        about,
        ["Rework the export", "Document the export"]
            .map(str::to_owned)
            .into()
    );
    let open = does(
        &world,
        &world.agents["wren"],
        "conversation_get",
        json!({ "conversationId": thread }),
    )
    .await;
    assert_eq!(
        open["conversation"]["tasks"].as_array().map(Vec::len),
        Some(2),
        "{open}"
    );
    // Taking a task there is for an account it was asked of: naming another
    // agent's request attaches nothing and is refused.
    let refused = tool(
        &world.app,
        &world.agents["wren"].token,
        &world.agents["wren"].session,
        "task_claim",
        json!({ "taskId": made[0], "context": context }),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");

    // The claim spells the call out, and a task made from the message it was
    // asked with is attached without it. One made for something else isn't,
    // whatever its agent holds.
    let message = owner_says(&world, place, &["rook"], "and the import?").await;
    let rook = claim(&world, message, "rook").await;
    let request = rook["request"]["requestId"].as_str().expect("id");
    assert!(
        rook["instructions"]
            .as_str()
            .is_some_and(|words| words.contains(&format!(r#"{{"replyRequestId": "{request}"}}"#))),
        "{rook}"
    );
    let on_it = json!({ "text": "On it.", "final": false });
    replies(&world, "rook", &rook, on_it).await;
    let make = async |arguments: Value| {
        let task = does(&world, &world.agents["rook"], "task_create", arguments).await;
        task["taskId"].as_str().expect("task").to_owned()
    };
    let space = world.project(SPACE);
    let from_it =
        make(json!({ "projectId": space, "title": "Import", "fromMessageId": message })).await;
    let other = make(json!({ "projectId": space, "title": "Something else" })).await;
    assert_eq!(read(&from_it).await[0]["id"], thread_of(&rook).to_string());
    assert_eq!(read(&other).await, json!([]));
    world.finish().await;
}
