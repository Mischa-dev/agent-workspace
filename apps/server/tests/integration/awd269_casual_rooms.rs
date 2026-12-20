//! Casual rooms (AWD-269): a group where a few agents join in after a
//! person speaks. The rules themselves are proved on generated runs in the
//! kernel (`room::tests`); these check what the server does around them,
//! where a mistake would be silent and costly: an agent's own message
//! setting the room going, a wake after Stop, more wakes than the round
//! may make, an on-call agent woken without being named, an answer in
//! progress lost when the person writes again, and the settings open to
//! someone outside the group.
//!
//! Who notices is drawn by chance, so every room here is set up so that
//! the outcome isn't: everyone at chattiness 100 in a normal room (all
//! notice), or named.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::support::{
    app::send,
    callers::{Agent, Call, Caller},
    world::{Workspace, WorldBuilder},
};

const GROUP: &str = "hangout";

/// The owner and these agents in one group.
async fn hangout(name: &str, agents: &[&str]) -> Option<Workspace> {
    let mut builder = WorldBuilder::default().person("lena", "member");
    for agent in agents {
        builder = builder.agent(agent, "member");
    }
    builder.private_group(GROUP, agents).build(name).await
}

fn group(world: &Workspace) -> Uuid {
    world.conversations[GROUP].parse().expect("group id")
}

/// Make the group a room with everyone at this chattiness.
async fn make_room(world: &Workspace, mood: &str, chattiness: &[(&str, u8)]) -> Value {
    let chattiness = chattiness
        .iter()
        .map(|(agent, value)| json!({"account": world.agents[*agent].actor, "chattiness": value}))
        .collect::<Vec<_>>();
    let (status, room) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_room_set",
            json!({"conversation": group(world), "mood": mood, "chattiness": chattiness}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{room}");
    room
}

async fn room_of(world: &Workspace) -> Value {
    let (status, room) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_room_get",
            json!({"conversation": group(world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{room}");
    room
}

/// The owner writes in the group; `named` are mentioned first.
async fn owner_says(world: &Workspace, key: &str, named: &[&str], words: &str) -> Uuid {
    let mut nodes = named
        .iter()
        .map(|agent| json!({"type": "mention", "actorId": world.agents[*agent].actor}))
        .collect::<Vec<_>>();
    nodes.push(json!({"type": "text", "text": format!(" {words}")}));
    let (status, sent) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/conversations/{}/messages", group(world)),
            Some(key),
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

/// Time passes in the room: everything it measures from moves back.
async fn later(world: &Workspace, seconds: i64) {
    let milliseconds = seconds * 1000;
    sqlx::query(
        r#"
        UPDATE conversations
        SET room_due_at = room_due_at - make_interval(secs => $2),
            room = CASE WHEN room ? 'round' THEN jsonb_set(room, '{round}',
                (room->'round')
                || jsonb_build_object('expires_at', (room#>>'{round,expires_at}')::bigint - $3)
                || CASE WHEN jsonb_typeof(room#>'{round,settle_at}') = 'number'
                        THEN jsonb_build_object('settle_at', (room#>>'{round,settle_at}')::bigint - $3)
                        ELSE '{}'::jsonb END)
                ELSE room END
        WHERE id = $1
        "#,
    )
    .bind(group(world))
    .bind(seconds as f64)
    .bind(milliseconds)
    .execute(world.pool())
    .await
    .expect("move the room back");
    sqlx::query(
        "UPDATE reply_requests SET created_at = created_at - make_interval(secs => $2), \
         updated_at = updated_at - make_interval(secs => $2) WHERE conversation_id = $1",
    )
    .bind(group(world))
    .bind(seconds as f64)
    .execute(world.pool())
    .await
    .expect("move the requests back");
    agent_workspace_server::replies::round(&world.state).await;
}

#[derive(Debug, sqlx::FromRow)]
struct WakeRow {
    id: Uuid,
    agent_actor_id: Uuid,
    message_id: Uuid,
    status: String,
    required: bool,
    mentioned: bool,
    chain_depth: i16,
    room_round: Option<i32>,
    generation: i32,
}

/// Every request the group ever handed out, oldest first.
async fn wakes(pool: &PgPool, group: Uuid) -> Vec<WakeRow> {
    sqlx::query_as::<_, WakeRow>(
        "SELECT id, agent_actor_id, message_id, status, required, mentioned, chain_depth, \
                room_round, generation \
         FROM reply_requests WHERE conversation_id = $1 ORDER BY created_at, id",
    )
    .bind(group)
    .fetch_all(pool)
    .await
    .expect("requests")
}

async fn open_wakes(world: &Workspace) -> Vec<WakeRow> {
    wakes(world.pool(), group(world))
        .await
        .into_iter()
        .filter(|wake| matches!(wake.status.as_str(), "pending" | "claimed"))
        .collect()
}

fn agent_of<'a>(world: &'a Workspace, wake: &WakeRow) -> &'a Agent {
    world
        .agents
        .values()
        .find(|agent| agent.actor == wake.agent_actor_id)
        .expect("the woken agent")
}

async fn call(world: &Workspace, agent: &Agent, name: &'static str, arguments: Value) -> Value {
    agent
        .call(&world.app, Call::Tool { name, arguments })
        .await
        .1
}

async fn claim(world: &Workspace, wake: &WakeRow) -> Value {
    let claimed = call(
        world,
        agent_of(world, wake),
        "reply_claim",
        json!({"requestId": wake.id}),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    claimed
}

async fn pass(world: &Workspace, wake: &WakeRow) {
    let passed = call(
        world,
        agent_of(world, wake),
        "reply_pass",
        json!({"requestId": wake.id}),
    )
    .await;
    assert_eq!(passed["outcome"], "ok", "{passed}");
}

async fn answer(world: &Workspace, wake: &WakeRow, words: &str) -> Value {
    claim(world, wake).await;
    call(
        world,
        agent_of(world, wake),
        "reply_send",
        json!({"requestId": wake.id, "text": words}),
    )
    .await
}

async fn due(world: &Workspace) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT room_due_at IS NOT NULL FROM conversations WHERE id = $1")
        .bind(group(world))
        .fetch_one(world.pool())
        .await
        .expect("due")
}

/// An agent changes its own settings (who can ask it, when it speaks up).
async fn set_own(world: &Workspace, agent: &str, change: Value) {
    let agent = &world.agents[agent];
    let own = call(
        world,
        agent,
        "agent_settings_get",
        json!({"agent": agent.actor}),
    )
    .await;
    assert_eq!(own["outcome"], "ok", "{own}");
    let mut arguments = json!({"agent": agent.actor, "expectedVersion": own["value"]["version"]});
    for (key, value) in change.as_object().expect("settings") {
        arguments[key] = value.clone();
    }
    let saved = call(world, agent, "agent_settings_set", arguments).await;
    assert_eq!(saved["outcome"], "ok", "{saved}");
}

/// Three messages sent close together are one burst: nobody is told until
/// it settles, then one agent at a time, each about the room as it stands.
/// When each has had its look the round closes and nothing is left due.
#[tokio::test]
async fn a_burst_settles_then_they_look_one_at_a_time() {
    let Some(world) = hangout("rooms_burst", &["juno", "rook", "pixel"]).await else {
        return;
    };
    let room = make_room(
        &world,
        "normal",
        &[("juno", 100), ("rook", 100), ("pixel", 100)],
    )
    .await;
    assert_eq!(room["mood"], "normal");
    assert_eq!(
        (room["wakes"].as_u64(), room["answers"].as_u64()),
        (Some(8), Some(6))
    );
    assert_eq!(room["members"].as_array().map(Vec::len), Some(3), "{room}");

    owner_says(&world, "one", &[], "ok so").await;
    owner_says(&world, "two", &[], "you will not believe this").await;
    let third = owner_says(&world, "three", &[], "the build is green").await;
    assert!(
        wakes(world.pool(), group(&world)).await.is_empty(),
        "nobody is told yet"
    );
    assert!(due(&world).await && room_of(&world).await["open"] == true);

    // Not settled yet: looking changes nothing.
    later(&world, 2).await;
    assert!(wakes(world.pool(), group(&world)).await.is_empty());

    later(&world, 4).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "one at a time: {open:?}");
    let first = &open[0];
    assert_eq!(first.message_id, third, "about the newest message");
    assert_eq!(first.room_round, Some(1));
    assert_eq!(
        (first.required, first.mentioned, first.chain_depth),
        (false, false, 1)
    );
    // Looking again while it has the floor tells nobody else.
    later(&world, 1).await;
    later(&world, 1).await;
    assert_eq!(open_wakes(&world).await.len(), 1);

    let claimed = claim(&world, first).await;
    let instructions = claimed["value"]["instructions"]
        .as_str()
        .unwrap_or_default();
    assert!(instructions.contains("casual group chat"), "{claimed}");
    assert!(instructions.contains("reply_pass"), "{claimed}");
    let sent = call(
        &world,
        agent_of(&world, first),
        "reply_send",
        json!({"requestId": first.id, "text": "finally"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");

    // The answer is in: the next one is told at once, about that answer.
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    let second = &open[0];
    assert_ne!(second.agent_actor_id, first.agent_actor_id);
    assert_ne!(second.message_id, third);
    pass(&world, second).await;

    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    let last = &open[0];
    pass(&world, last).await;

    assert!(open_wakes(&world).await.is_empty());
    assert_eq!(wakes(world.pool(), group(&world)).await.len(), 3);
    assert_eq!(room_of(&world).await["open"], false);
    assert!(!due(&world).await, "a closed round leaves nothing due");
    world.finish().await;
}

/// Nothing an agent posts by itself sets the room going: not a message out
/// of the blue, not one that names another agent, not a working note.
#[tokio::test]
async fn an_agents_own_message_wakes_nobody() {
    let Some(world) = hangout("rooms_agent_posts", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "lively", &[("juno", 100), ("rook", 100)]).await;
    let juno = &world.agents["juno"];
    for arguments in [
        json!({"conversationId": group(&world), "text": "anyone around?"}),
        json!({"conversationId": group(&world), "text": "@rook you there?"}),
        json!({"conversationId": group(&world), "text": "@rook a note for you", "note": true}),
    ] {
        let sent = call(&world, juno, "message_send", arguments).await;
        assert_eq!(sent["outcome"], "ok", "{sent}");
    }
    assert!(!due(&world).await);
    later(&world, 6).await;
    assert!(wakes(world.pool(), group(&world)).await.is_empty());
    assert_eq!(room_of(&world).await["open"], false);

    // In the same group with the room off, an agent's message that names
    // Rook asks it, as in any group (one that names nobody asks nobody
    // there either: agents in a group don't all answer each other).
    let (status, off) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_room_set",
            json!({"conversation": group(&world), "mood": "off"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["mood"], "off");
    let sent = call(
        &world,
        juno,
        "message_send",
        json!({"conversationId": group(&world), "text": "@rook and now?"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let asked = wakes(world.pool(), group(&world)).await;
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].agent_actor_id, world.agents["rook"].actor);
    assert_eq!(asked[0].room_round, None);
    world.finish().await;
}

/// What an app sends for a person is in the room and opens no round: an
/// agent that holds the person's connection can't keep the room going by
/// answering as them. The person's own message still does, and Continue is
/// the app's explicit way to ask.
#[tokio::test]
async fn a_message_an_app_sends_for_a_person_opens_no_round() {
    let Some(world) = WorldBuilder::default()
        .agent("juno", "member")
        .agent("rook", "member")
        .connected_app("pocket")
        .private_group(GROUP, &["juno", "rook"])
        .build("rooms_app_sends")
        .await
    else {
        return;
    };
    make_room(&world, "lively", &[("juno", 100), ("rook", 100)]).await;
    let pocket = &world.apps["pocket"];
    for text in ["posting this for you", "@juno and this"] {
        let (_, sent) = pocket
            .call(
                &world.app,
                Call::Tool {
                    name: "message_send",
                    arguments: json!({"conversationId": group(&world), "text": text}),
                },
            )
            .await;
        assert_eq!(sent["outcome"], "ok", "{sent}");
    }
    // Nor does a working note, even one the person sends by hand.
    let (status, note) = world
        .owner
        .browser
        .op(
            &world.app,
            "message_send",
            json!({"conversationId": group(&world), "text": "a note to self", "note": true}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{note}");
    assert!(!due(&world).await);
    later(&world, 6).await;
    assert!(wakes(world.pool(), group(&world)).await.is_empty());
    assert_eq!(room_of(&world).await["open"], false);

    owner_says(&world, "by-hand", &[], "now it is me").await;
    later(&world, 6).await;
    assert_eq!(open_wakes(&world).await.len(), 1);
    world.finish().await;
}

/// Stop all ends the round: the agent that was writing is refused, its
/// message is not posted, and nobody else is told afterwards.
#[tokio::test]
async fn stop_all_ends_the_round() {
    let Some(world) = hangout("rooms_stop", &["juno", "rook", "pixel"]).await else {
        return;
    };
    make_room(
        &world,
        "normal",
        &[("juno", 100), ("rook", 100), ("pixel", 100)],
    )
    .await;
    owner_says(&world, "one", &[], "thoughts?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1);
    claim(&world, &open[0]).await;

    let (status, stopped) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_stop_all",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(room_of(&world).await["open"], false);

    let late = call(
        &world,
        agent_of(&world, &open[0]),
        "reply_send",
        json!({"requestId": open[0].id, "text": "too late"}),
    )
    .await;
    assert_ne!(late["outcome"], "ok", "{late}");
    let posted = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE conversation_id = $1 AND author_actor_id = $2",
    )
    .bind(group(&world))
    .bind(open[0].agent_actor_id)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(posted, 0);

    later(&world, 600).await;
    assert!(open_wakes(&world).await.is_empty());
    assert_eq!(
        wakes(world.pool(), group(&world)).await.len(),
        1,
        "nobody else was told"
    );
    world.finish().await;
}

/// The person writes again after agents have started. A wake nobody picked
/// up is taken back (whoever looks next reads the room as it is now); an
/// answer already being written still lands, and counts in the new round.
#[tokio::test]
async fn writing_again_keeps_an_answer_in_progress_and_takes_back_the_rest() {
    let Some(world) = hangout("rooms_again", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;

    // Round 1: the first one told doesn't pick it up.
    owner_says(&world, "one", &[], "first thing").await;
    later(&world, 6).await;
    let unclaimed = open_wakes(&world).await;
    assert_eq!(unclaimed.len(), 1);
    owner_says(&world, "two", &[], "second thing").await;
    let all = wakes(world.pool(), group(&world)).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].status, "superseded", "taken back: {all:?}");

    // Round 2: this one picks it up, and the person writes again meanwhile.
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].room_round, Some(2));
    claim(&world, &open[0]).await;
    owner_says(&world, "three", &[], "third thing").await;
    let carried = open_wakes(&world).await;
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0].id, open[0].id);
    assert_eq!(
        carried[0].room_round,
        Some(3),
        "it answers in the new round"
    );
    let sent = call(
        &world,
        agent_of(&world, &open[0]),
        "reply_send",
        json!({"requestId": open[0].id, "text": "about the second thing"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");

    // The burst hasn't settled, so nobody else has been told yet. When it
    // does, one of the two is: the one who just answered hasn't seen the
    // third message either.
    assert!(open_wakes(&world).await.is_empty());
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_ne!(open[0].id, carried[0].id);
    assert_eq!(open[0].room_round, Some(3));
    world.finish().await;
}

/// An agent at chattiness 0 is on call: it is never told by chance, not
/// even when nobody else answers, and is told first when a person names it.
#[tokio::test]
async fn an_on_call_agent_is_told_only_when_a_person_names_it() {
    let Some(world) = hangout("rooms_on_call", &["forge", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("forge", 0), ("rook", 100)]).await;
    let forge = world.agents["forge"].actor;

    owner_says(&world, "one", &[], "long day").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].agent_actor_id, world.agents["rook"].actor);
    // Rook lets it go, and names Forge while it is at it? It can't: a pass
    // says nothing. Nobody has answered, and Forge still isn't the extra look.
    pass(&world, &open[0]).await;
    assert!(open_wakes(&world).await.is_empty());
    assert_eq!(room_of(&world).await["open"], false);

    // An agent naming Forge doesn't wake it either.
    owner_says(&world, "two", &[], "rook?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1);
    let sent = answer(&world, &open[0], "@forge can you check the build").await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    assert!(open_wakes(&world).await.is_empty());
    assert!(
        wakes(world.pool(), group(&world))
            .await
            .iter()
            .all(|wake| wake.agent_actor_id != forge)
    );

    // The person names it: it goes first, and is told it was named.
    owner_says(&world, "three", &["forge"], "can you check the build").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].agent_actor_id, forge);
    assert!(open[0].mentioned);
    let claimed = claim(&world, &open[0]).await;
    assert!(
        claimed["value"]["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("turned to you by name"),
        "{claimed}"
    );
    // Nobody waits for it: Rook may be told while Forge works.
    later(&world, 1).await;
    let open = open_wakes(&world).await;
    assert!(open.len() <= 2);
    assert!(open.iter().any(|wake| wake.agent_actor_id == forge));
    world.finish().await;
}

/// A round wakes no more accounts than its mood allows, however many are
/// lined up: a quiet room tells four, even with six named.
#[tokio::test]
async fn a_round_wakes_no_more_than_its_allowance() {
    let agents = ["a1", "a2", "a3", "a4", "a5", "a6"];
    let Some(world) = hangout("rooms_allowance", &agents).await else {
        return;
    };
    make_room(&world, "quiet", &[]).await;
    owner_says(&world, "one", &agents, "all of you").await;
    later(&world, 6).await;
    for _ in 0..10 {
        let open = open_wakes(&world).await;
        let Some(wake) = open.first() else { break };
        assert_eq!(open.len(), 1, "one at a time");
        pass(&world, wake).await;
    }
    let all = wakes(world.pool(), group(&world)).await;
    assert_eq!(all.len(), 4, "{all:?}");
    assert_eq!(room_of(&world).await["open"], false);
    later(&world, 600).await;
    assert_eq!(wakes(world.pool(), group(&world)).await.len(), 4);
    world.finish().await;
}

/// A quiet room stops once two answers are in, and answers there draw
/// nobody in.
#[tokio::test]
async fn a_quiet_room_stops_after_two_answers() {
    let agents = ["a1", "a2", "a3", "a4"];
    let Some(world) = hangout("rooms_quiet", &agents).await else {
        return;
    };
    make_room(&world, "quiet", &[]).await;
    owner_says(&world, "one", &agents, "all of you").await;
    later(&world, 6).await;
    for index in 0..10 {
        let open = open_wakes(&world).await;
        let Some(wake) = open.first() else { break };
        let sent = answer(&world, wake, &format!("answer {index} @a1 @a2 @a3 @a4")).await;
        assert_eq!(sent["outcome"], "ok", "{sent}");
    }
    let all = wakes(world.pool(), group(&world)).await;
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all.iter().all(|wake| wake.status == "replied"));
    world.finish().await;
}

/// Continue in a room is "anyone else?": two more are told, one at a time,
/// those who let it go included.
#[tokio::test]
async fn continue_asks_two_more() {
    let Some(world) = hangout("rooms_more", &["juno", "rook", "pixel"]).await else {
        return;
    };
    make_room(
        &world,
        "normal",
        &[("juno", 100), ("rook", 100), ("pixel", 100)],
    )
    .await;
    owner_says(&world, "one", &[], "anyone?").await;
    later(&world, 6).await;
    for _ in 0..3 {
        let open = open_wakes(&world).await;
        assert_eq!(open.len(), 1);
        pass(&world, &open[0]).await;
    }
    assert_eq!(room_of(&world).await["open"], false);

    let (status, continued) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_continue",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{continued}");
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        open[0].generation, 1,
        "its request about the same message is open again"
    );
    pass(&world, &open[0]).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    pass(&world, &open[0]).await;
    assert!(open_wakes(&world).await.is_empty(), "two, not three");
    assert_eq!(room_of(&world).await["open"], false);
    assert_eq!(wakes(world.pool(), group(&world)).await.len(), 3);
    world.finish().await;
}

/// An agent that never comes holds the floor for twenty seconds, not for
/// good: then the next one is told, and the round still ends by itself.
#[tokio::test]
async fn an_agent_that_never_comes_holds_nobody_up_for_long() {
    let Some(world) = hangout("rooms_no_show", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    owner_says(&world, "one", &[], "hello?").await;
    later(&world, 6).await;
    assert_eq!(open_wakes(&world).await.len(), 1);
    later(&world, 10).await;
    assert_eq!(open_wakes(&world).await.len(), 1, "still its turn");
    later(&world, 11).await;
    assert_eq!(open_wakes(&world).await.len(), 2, "the next one is told");
    // Neither ever answers: the round closes and both wakes are taken back.
    later(&world, 100).await;
    assert!(open_wakes(&world).await.is_empty());
    let all = wakes(world.pool(), group(&world)).await;
    assert!(
        all.iter().all(|wake| wake.status == "superseded"),
        "{all:?}"
    );
    let room = room_of(&world).await;
    assert_eq!(room["open"], false);
    // The room says nobody picked it up, not that they chose to stay quiet.
    assert_eq!(room["lastRound"], "unreached", "{room}");
    assert!(!due(&world).await);

    // Next time both look and have nothing to add; then one answers.
    owner_says(&world, "two", &[], "anyone?").await;
    later(&world, 6).await;
    assert!(room_of(&world).await.get("lastRound").is_none());
    for _ in 0..2 {
        let open = open_wakes(&world).await;
        assert_eq!(open.len(), 1, "{open:?}");
        pass(&world, &open[0]).await;
    }
    let room = room_of(&world).await;
    assert_eq!(room["open"], false, "{room}");
    assert_eq!(room["lastRound"], "passed", "{room}");
    owner_says(&world, "three", &[], "really nobody?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    let said = answer(&world, &open[0], "ok ok, hi").await;
    assert_eq!(said["outcome"], "ok", "{said}");
    for wake in open_wakes(&world).await {
        pass(&world, &wake).await;
    }
    let room = room_of(&world).await;
    assert_eq!(room["open"], false, "{room}");
    assert_eq!(room["lastRound"], "answered", "{room}");
    world.finish().await;
}

/// The only agent that noticed picks its wake up and then stalls: when its
/// time to answer is over, one who hasn't looked gets the chance, well
/// before the round runs out.
#[tokio::test]
async fn an_agent_that_stalls_while_writing_does_not_cost_the_others_their_look() {
    let Some(world) = hangout("rooms_stalled", &["juno", "rook"]).await else {
        return;
    };
    // So quiet that neither notices by chance: exactly one is told.
    make_room(&world, "quiet", &[("juno", 1), ("rook", 1)]).await;
    owner_says(&world, "one", &[], "hello?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    claim(&world, &open[0]).await;
    later(&world, 21).await;
    assert_eq!(open_wakes(&world).await.len(), 1, "it is writing");
    later(&world, 25).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 2, "the other one is told: {open:?}");
    assert_ne!(open[0].agent_actor_id, open[1].agent_actor_id);
    world.finish().await;
}

/// Reporting progress doesn't keep the floor: an agent that keeps saying
/// it is working has the same time to answer as a silent one, and then the
/// next one looks.
#[tokio::test]
async fn reporting_progress_does_not_keep_the_floor() {
    let Some(world) = hangout("rooms_progress", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "quiet", &[("juno", 1), ("rook", 1)]).await;
    owner_says(&world, "one", &[], "hello?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    claim(&world, &open[0]).await;
    for wait in [21, 25] {
        later(&world, wait).await;
        let reported = call(
            &world,
            agent_of(&world, &open[0]),
            "reply_progress_report",
            json!({"requestId": open[0].id, "status": "still thinking"}),
        )
        .await;
        assert_eq!(reported["outcome"], "ok", "{reported}");
        assert_eq!(open_wakes(&world).await.len(), 1, "it is writing");
    }
    later(&world, 20).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 2, "the other one is told: {open:?}");
    world.finish().await;
}

/// The settings are the group's: someone outside it can't read or change
/// them, and only members who take reply requests have a chattiness.
#[tokio::test]
async fn the_settings_are_for_the_groups_members() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("juno", "member")
        .agent("rook", "member")
        .private_group(GROUP, &["juno"])
        .build("rooms_settings")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"];
    for (name, input) in [
        (
            "conversation_room_get",
            json!({"conversation": group(&world)}),
        ),
        (
            "conversation_room_set",
            json!({"conversation": group(&world), "mood": "lively"}),
        ),
    ] {
        let (status, refused) = lena.browser.op(&world.app, name, input).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}: {refused}");
    }
    assert_eq!(room_of(&world).await["mood"], "off");

    // Not a member of the group, and a person: neither has a chattiness.
    for account in [world.agents["rook"].actor, world.owner.actor] {
        let (status, refused) = world
            .owner
            .browser
            .op(
                &world.app,
                "conversation_room_set",
                json!({"conversation": group(&world), "mood": "normal",
                       "chattiness": [{"account": account, "chattiness": 10}]}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    }
    assert_eq!(
        room_of(&world).await["mood"],
        "off",
        "a refused change changes nothing"
    );

    // Chattiness without a mood, in a group that isn't a room.
    let (status, refused) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_room_set",
            json!({"conversation": group(&world),
                   "chattiness": [{"account": world.agents["juno"].actor, "chattiness": 10}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");

    // An agent in the group may set it, as it may press Stop all or Continue.
    let by_agent = call(
        &world,
        &world.agents["juno"],
        "conversation_room_set",
        json!({"conversation": group(&world), "mood": "quiet",
               "chattiness": [{"account": world.agents["juno"].actor, "chattiness": 80}]}),
    )
    .await;
    assert_eq!(by_agent["outcome"], "ok", "{by_agent}");
    let room = room_of(&world).await;
    assert_eq!(room["mood"], "quiet");
    assert_eq!(room["members"][0]["chattiness"], 80);
    world.finish().await;
}

/// An agent that speaks only when tagged is on call in a room whatever the
/// room has for it: a message for everyone leaves it be, its name wakes it.
#[tokio::test]
async fn an_agent_that_speaks_only_when_tagged_is_on_call_in_a_room() {
    let Some(world) = hangout("rooms_only_tagged", &["forge", "rook"]).await else {
        return;
    };
    make_room(&world, "lively", &[("forge", 100), ("rook", 100)]).await;
    set_own(&world, "forge", json!({"speaksUp": "only_when_tagged"})).await;
    let forge = world.agents["forge"].actor;
    let rook = world.agents["rook"].actor;

    // The settings say how the room treats it, not what was saved for it.
    let room = room_of(&world).await;
    let shown = |account: Uuid| {
        room["members"]
            .as_array()
            .expect("members")
            .iter()
            .find(|member| member["accountId"] == json!(account))
            .expect("the member")["chattiness"]
            .clone()
    };
    assert_eq!(shown(forge), 0, "{room}");
    assert_eq!(shown(rook), 100, "{room}");

    owner_says(&world, "one", &[], "long day").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].agent_actor_id, rook);
    pass(&world, &open[0]).await;
    later(&world, 100).await;
    assert!(
        wakes(world.pool(), group(&world))
            .await
            .iter()
            .all(|wake| wake.agent_actor_id != forge),
        "nobody named it"
    );

    owner_says(&world, "two", &["forge"], "can you check the build").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert!(
        open.iter()
            .any(|wake| wake.agent_actor_id == forge && wake.mentioned),
        "{open:?}"
    );
    // Why it was asked is kept on the request, as for any other wake.
    let reasons = sqlx::query_as::<_, (Uuid, Option<String>)>(
        "SELECT agent_actor_id, asked_because FROM reply_requests \
         WHERE conversation_id = $1 AND room_round IS NOT NULL",
    )
    .bind(group(&world))
    .fetch_all(world.pool())
    .await
    .expect("reasons");
    assert!(!reasons.is_empty());
    for (account, because) in reasons {
        let expected = if account == forge { "named" } else { "group" };
        assert_eq!(because.as_deref(), Some(expected), "{account}");
    }
    world.finish().await;
}

/// Who may ask an agent is the agent's to say, in a room too: one that only
/// people can ask is not drawn in by another agent's answer, even by name,
/// and is once it lets anyone ask.
#[tokio::test]
async fn an_agent_only_people_can_ask_is_not_drawn_in_by_an_agent() {
    let Some(world) = hangout("rooms_who_can_ask", &["forge", "rook"]).await else {
        return;
    };
    make_room(&world, "lively", &[("forge", 100), ("rook", 100)]).await;
    set_own(&world, "forge", json!({"whoCanAsk": "people"})).await;
    let forge = world.agents["forge"].actor;
    let rook = world.agents["rook"].actor;

    // Rook is named, so it looks first; its answer names Forge. Whatever
    // Forge was told about the person's own message it lets go, so only
    // the answer could bring it in.
    async fn rook_names_forge(world: &Workspace, key: &str, forge: Uuid, rook: Uuid) -> Uuid {
        let said = owner_says(world, key, &["rook"], "the build is red again").await;
        later(world, 6).await;
        for _ in 0..4 {
            let open = open_wakes(world).await;
            for wake in open.iter().filter(|wake| wake.agent_actor_id == forge) {
                pass(world, wake).await;
            }
            if open.iter().any(|wake| wake.agent_actor_id == rook) {
                break;
            }
            later(world, 1).await;
        }
        let open = open_wakes(world).await;
        let asked = open
            .iter()
            .find(|wake| wake.agent_actor_id == rook)
            .expect("Rook was named");
        let sent = answer(world, asked, "@forge can you check the build").await;
        assert_eq!(sent["outcome"], "ok", "{sent}");
        later(world, 1).await;
        said
    }

    let said = rook_names_forge(&world, "one", forge, rook).await;
    assert!(
        wakes(world.pool(), group(&world))
            .await
            .iter()
            .filter(|wake| wake.agent_actor_id == forge)
            .all(|wake| wake.message_id == said),
        "an agent's answer asked it"
    );
    for wake in open_wakes(&world).await {
        pass(&world, &wake).await;
    }
    later(&world, 100).await;

    // Once anyone may ask it, the same answer brings it in, by name.
    set_own(&world, "forge", json!({"whoCanAsk": "anyone"})).await;
    let said = rook_names_forge(&world, "two", forge, rook).await;
    let open = open_wakes(&world).await;
    assert!(
        open.iter()
            .any(|wake| wake.agent_actor_id == forge && wake.message_id != said && wake.mentioned),
        "{open:?}"
    );
    world.finish().await;
}

/// "Why?" for an agent the room left alone says so, not that the ordinary
/// group rules would have asked it.
#[tokio::test]
async fn why_says_an_agent_was_not_picked() {
    let Some(world) = hangout("rooms_why", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    let said = owner_says(&world, "one", &[], "thoughts?").await;
    // Stopped while the burst is still settling: nobody was told to look.
    let (status, stopped) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_stop_all",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert!(wakes(world.pool(), group(&world)).await.is_empty());

    let (status, why) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_reason_get",
            json!({
                "conversationId": group(&world),
                "messageId": said,
                "agent": world.agents["rook"].actor,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    assert_eq!(why["asked"], false, "{why}");
    assert!(
        why["summary"]
            .as_str()
            .unwrap_or_default()
            .contains("wasn't picked this time"),
        "{why}"
    );
    world.finish().await;
}

/// The messages that started an agent a host runs, by a name: one row for
/// each queued start, as (message, agent).
async fn starts(world: &Workspace) -> Vec<(Uuid, Uuid)> {
    sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT (payload->>'messageId')::uuid, (payload->>'workerActorId')::uuid \
         FROM background_jobs WHERE kind = 'launch.tag' ORDER BY created_at, id",
    )
    .fetch_all(world.pool())
    .await
    .expect("queued starts")
}

/// An agent a host runs is started by the room, not by the name: only when
/// the room tells it to look. So nothing starts while the person may still
/// be writing, Stop in that time means it never starts, and it starts on
/// the message its request is about, which is how Stop and its answer find
/// the run.
#[tokio::test]
async fn an_agent_a_host_runs_starts_when_the_room_tells_it() {
    use super::{a1_host_protocol::host_op, support::test_host::TestHost};

    let Some(world) = hangout("rooms_host_agent", &["fixer", "rook"]).await else {
        return;
    };
    let fixer = world.agents["fixer"].actor;
    let host = TestHost::enrol(
        &world.app,
        &world.owner.browser,
        world.organization,
        "Team host",
        json!({"connection": "dial_out"}),
    )
    .await;
    host.describe(
        json!({"start": true, "cancel": true, "idempotentStart": true}),
        json!([{"hostAgentRef": "fixer", "name": "Fixer"}]),
    )
    .await;
    let (status, bound) = host_op(
        &world.app,
        &world.owner.browser,
        world.organization,
        "host_agent_bind",
        json!({"hostId": host.id, "accountId": fixer, "hostAgentRef": "fixer"}),
    )
    .await;
    assert!(status.is_success(), "{bound}");
    make_room(&world, "normal", &[("fixer", 100), ("rook", 100)]).await;

    // Named, then stopped before the burst settled: it never starts.
    owner_says(&world, "one", &["fixer"], "are you there?").await;
    assert_eq!(starts(&world).await, vec![], "started before it was told");
    let (status, stopped) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_stop_all",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    later(&world, 6).await;
    assert_eq!(starts(&world).await, vec![], "started after Stop");
    assert!(open_wakes(&world).await.is_empty());

    // Named, and one more message before it settles: told once, about the
    // message that named it, and started on that same message.
    let named = owner_says(&world, "two", &["fixer"], "what broke?").await;
    owner_says(&world, "three", &[], "the login test, I think").await;
    assert_eq!(starts(&world).await, vec![], "started before it was told");
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        (
            open[0].agent_actor_id,
            open[0].message_id,
            open[0].mentioned
        ),
        (fixer, named, true)
    );
    assert_eq!(starts(&world).await, vec![(named, fixer)]);

    // Answering its message asks it without starting it: only a name does.
    let said = answer(&world, &open[0], "The login test waits on a timer.").await;
    assert_eq!(said["outcome"], "ok", "{said}");
    let its_message = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM messages WHERE conversation_id = $1 AND author_actor_id = $2",
    )
    .bind(group(&world))
    .bind(fixer)
    .fetch_one(world.pool())
    .await
    .expect("its answer");
    for _ in 0..4 {
        for wake in open_wakes(&world).await {
            pass(&world, &wake).await;
        }
    }
    later(&world, 100).await;
    let (status, thanked) = world
        .owner
        .browser
        .op(
            &world.app,
            "message_send",
            json!({"conversationId": group(&world), "text": "Thanks!",
                   "replyToMessageId": its_message}),
        )
        .await;
    assert!(status.is_success(), "{thanked}");
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].agent_actor_id, fixer, "the answer was put to it");
    assert_eq!(
        starts(&world).await,
        vec![(named, fixer)],
        "an answer started it"
    );
    for _ in 0..4 {
        for wake in open_wakes(&world).await {
            pass(&world, &wake).await;
        }
    }
    later(&world, 100).await;

    // The person names both; the other answers first and names it again.
    // The person's name still stands: it is asked about the person's
    // message and started on it.
    let both = owner_says(&world, "four", &["rook", "fixer"], "you two, ideas?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].agent_actor_id, world.agents["rook"].actor);
    let said = answer(&world, &open[0], "@fixer any ideas?").await;
    assert_eq!(said["outcome"], "ok", "{said}");
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        (
            open[0].agent_actor_id,
            open[0].message_id,
            open[0].mentioned
        ),
        (fixer, both, true)
    );
    assert_eq!(starts(&world).await, vec![(named, fixer), (both, fixer)]);
    world.finish().await;
}

/// Whom the person named is asked by the person, whoever answered first:
/// the second of two named agents is asked about the person's message, so
/// one that only people may ask is still asked.
#[tokio::test]
async fn whom_the_person_named_is_asked_about_what_the_person_said() {
    let Some(world) = hangout("rooms_named_second", &["rook", "forge"]).await else {
        return;
    };
    make_room(&world, "normal", &[("rook", 100), ("forge", 100)]).await;
    set_own(&world, "forge", json!({"whoCanAsk": "people"})).await;
    let said = owner_says(&world, "one", &["rook", "forge"], "you two, thoughts?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(open[0].agent_actor_id, world.agents["rook"].actor);
    let answered = answer(&world, &open[0], "I think it is fine.").await;
    assert_eq!(answered["outcome"], "ok", "{answered}");

    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        (
            open[0].agent_actor_id,
            open[0].message_id,
            open[0].mentioned
        ),
        (world.agents["forge"].actor, said, true),
        "the person asked it, not the agent that answered first"
    );
    world.finish().await;
}

/// Forge answers its first wake by naming Rook, and everything else is let
/// go, until the room is quiet. Which of the two the room tells first is
/// chance, and the outcome must not depend on it.
async fn forge_names_rook(world: &Workspace) {
    let forge = world.agents["forge"].actor;
    let mut asked = false;
    for _ in 0..6 {
        for wake in open_wakes(world).await {
            if wake.agent_actor_id == forge && !asked {
                asked = true;
                let said = answer(world, &wake, "@rook what do you see?").await;
                assert_eq!(said["outcome"], "ok", "{said}");
            } else {
                pass(world, &wake).await;
            }
        }
    }
    assert!(asked, "forge was never told");
}

/// A person's name for an account is for the round it was said in, and
/// ends with Stop: when nobody told the account, an agent that names it
/// afterwards is the one who asks it, about its own answer.
#[tokio::test]
async fn a_name_nobody_was_told_about_is_not_used_later() {
    let Some(world) = hangout("rooms_unused_name", &["rook", "forge"]).await else {
        return;
    };
    make_room(&world, "normal", &[("rook", 100), ("forge", 100)]).await;
    let rook = world.agents["rook"].actor;
    let by_name = |rows: &[WakeRow]| -> Vec<Uuid> {
        rows.iter()
            .filter(|wake| wake.agent_actor_id == rook && wake.mentioned)
            .map(|wake| wake.message_id)
            .collect()
    };

    // Named, then stopped before the burst settled.
    let stopped = owner_says(&world, "one", &["rook"], "rook, look at this").await;
    let (status, done) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_stop_all",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    later(&world, 6).await;
    assert!(open_wakes(&world).await.is_empty());
    let (status, continued) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_continue",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{continued}");
    forge_names_rook(&world).await;
    let first = by_name(&wakes(world.pool(), group(&world)).await);
    assert_eq!(first.len(), 1, "forge's answer put it to rook: {first:?}");
    assert_ne!(first[0], stopped, "the stopped name was used");
    later(&world, 100).await;

    // Named, and the round ran out before anyone was told.
    let lapsed = owner_says(&world, "two", &["rook"], "rook?").await;
    later(&world, 600).await;
    assert!(open_wakes(&world).await.is_empty());
    owner_says(&world, "three", &[], "anyone around?").await;
    later(&world, 6).await;
    forge_names_rook(&world).await;
    let all = by_name(&wakes(world.pool(), group(&world)).await);
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(
        !all.contains(&lapsed) && !all.contains(&stopped),
        "a name from an earlier round was used"
    );
    world.finish().await;
}

/// The group with one more person in it, beside the owner.
async fn shared_hangout(name: &str, agents: &[&str]) -> Option<Workspace> {
    let mut builder = WorldBuilder::default().person("lena", "member");
    let mut members = vec!["lena"];
    for agent in agents {
        builder = builder.agent(agent, "member");
        members.push(agent);
    }
    builder.private_group(GROUP, &members).build(name).await
}

/// Whoever named an account is who asks it, whoever else wrote before the
/// burst settled: an agent only its owner may ask is still asked when
/// another person in the group writes last.
#[tokio::test]
async fn whoever_named_it_asks_it_whoever_writes_last() {
    let Some(world) = shared_hangout("rooms_two_people", &["juno"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100)]).await;
    set_own(&world, "juno", json!({"whoCanAsk": "owner"})).await;
    let asked = owner_says(&world, "one", &["juno"], "what do you make of this?").await;
    let (status, sent) = send(
        &world.app,
        world.people["lena"].browser.request(
            "POST",
            &format!("/api/v1/conversations/{}/messages", group(&world)),
            Some("lena-one"),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": "one more thing"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(
        (
            open[0].agent_actor_id,
            open[0].message_id,
            open[0].mentioned
        ),
        (world.agents["juno"].actor, asked, true)
    );
    world.finish().await;
}

/// Those the room picks are asked by the person who set it going, also
/// once an agent has answered, and by whoever asks "anyone else?": agents
/// only people may ask still get their look.
#[tokio::test]
async fn the_person_asks_those_the_room_picks_and_anyone_else() {
    let Some(world) = hangout("rooms_person_asks", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    set_own(&world, "juno", json!({"whoCanAsk": "people"})).await;
    set_own(&world, "rook", json!({"whoCanAsk": "people"})).await;
    owner_says(&world, "one", &[], "long day").await;
    later(&world, 6).await;
    let first = open_wakes(&world).await;
    assert_eq!(first.len(), 1, "{first:?}");
    let answered = answer(&world, &first[0], "Tell us about it.").await;
    assert_eq!(answered["outcome"], "ok", "{answered}");
    // The other one looks next, at an agent's answer, asked by the person.
    let second = open_wakes(&world).await;
    assert_eq!(second.len(), 1, "{second:?}");
    assert_ne!(second[0].agent_actor_id, first[0].agent_actor_id);
    pass(&world, &second[0]).await;
    for _ in 0..4 {
        for wake in open_wakes(&world).await {
            pass(&world, &wake).await;
        }
    }
    later(&world, 100).await;
    assert_eq!(room_of(&world).await["open"], false);

    let before = wakes(world.pool(), group(&world)).await.len();
    let (status, continued) = world
        .owner
        .browser
        .op(
            &world.app,
            "conversation_continue",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{continued}");
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "anyone else? asked nobody: {open:?}");
    let all = wakes(world.pool(), group(&world)).await;
    assert!(
        all.len() > before || open[0].generation > 0,
        "anyone else? asked nobody new"
    );
    world.finish().await;
}

/// A message a person scheduled is not sent by hand: it is in the room and
/// sets nobody going, so nothing wakes agents on a timer.
#[tokio::test]
async fn a_scheduled_message_opens_no_round() {
    use agent_workspace_server::jobs;

    let Some(world) = hangout("rooms_scheduled", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    let (status, scheduled) = world
        .owner
        .browser
        .op(
            &world.app,
            "message_schedule",
            json!({
                "conversationId": group(&world),
                "content": {"version": 1, "nodes": [{"type": "text", "text": "good morning"}]},
                "sendAt": (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{scheduled}");
    sqlx::query("UPDATE background_jobs SET run_at = now() WHERE state = 'queued'")
        .execute(world.pool())
        .await
        .expect("make jobs due");
    jobs::run_due(
        &world.state,
        &jobs::default_registry(),
        &jobs::WorkerOptions::default(),
    )
    .await
    .expect("run jobs");
    let sent = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE conversation_id = $1 AND plain_text = 'good morning'",
    )
    .bind(group(&world))
    .fetch_one(world.pool())
    .await
    .expect("sent");
    assert_eq!(sent, 1, "the scheduled message was sent");
    assert!(!due(&world).await, "a scheduled message set the room going");
    later(&world, 6).await;
    assert!(wakes(world.pool(), group(&world)).await.is_empty());
    world.finish().await;
}

/// A message taken back before the burst settles asks nobody about what
/// was said before it.
#[tokio::test]
async fn a_message_removed_before_it_settles_asks_nobody() {
    let Some(world) = hangout("rooms_removed", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    owner_says(&world, "one", &[], "first thing").await;
    later(&world, 6).await;
    for _ in 0..4 {
        for wake in open_wakes(&world).await {
            pass(&world, &wake).await;
        }
    }
    later(&world, 100).await;
    let before = wakes(world.pool(), group(&world)).await.len();

    let said = owner_says(&world, "two", &[], "wrong chat, sorry").await;
    let (status, removed) = send(
        &world.app,
        world.owner.browser.request(
            "DELETE",
            &format!("/api/v1/conversations/{}/messages/{said}", group(&world)),
            None,
            Value::Null,
        ),
    )
    .await;
    assert!(status.is_success(), "{removed}");
    later(&world, 6).await;
    assert!(open_wakes(&world).await.is_empty());
    assert_eq!(
        wakes(world.pool(), group(&world)).await.len(),
        before,
        "asked about a message from before the round"
    );
    world.finish().await;
}

/// An account set to "only when named" after the room lined it up is not
/// told to look.
#[tokio::test]
async fn an_agent_set_on_call_while_it_waits_is_left_alone() {
    let Some(world) = hangout("rooms_on_call_late", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    owner_says(&world, "one", &[], "thoughts?").await;
    later(&world, 6).await;
    let first = open_wakes(&world).await;
    assert_eq!(first.len(), 1, "{first:?}");
    let waiting = if first[0].agent_actor_id == world.agents["juno"].actor {
        "rook"
    } else {
        "juno"
    };
    make_room(&world, "normal", &[(waiting, 0)]).await;
    pass(&world, &first[0]).await;
    later(&world, 1).await;
    let all = wakes(world.pool(), group(&world)).await;
    assert!(
        all.iter()
            .all(|wake| wake.agent_actor_id != world.agents[waiting].actor),
        "{all:?}"
    );
    world.finish().await;
}

/// Stop before anyone was asked still tells the page the round is over,
/// and a room switched off and on again starts with no history: what was
/// asked before no longer counts as any round's.
#[tokio::test]
async fn stop_before_anyone_is_asked_is_announced_and_off_forgets_rounds() {
    let Some(world) = hangout("rooms_stop_early", &["juno", "rook"]).await else {
        return;
    };
    make_room(&world, "normal", &[("juno", 100), ("rook", 100)]).await;
    let announced = || async {
        agent_workspace_server::events::catch_up(world.pool())
            .await
            .expect("sequence events");
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM events \
             WHERE type = 'conversation.reply_requests_changed' AND thing_id = $1",
        )
        .bind(group(&world))
        .fetch_one(world.pool())
        .await
        .expect("events")
    };
    owner_says(&world, "one", &[], "never mind").await;
    assert_eq!(room_of(&world).await["open"], true);
    let before = announced().await;
    let (status, stopped) = world
        .owner
        .browser
        .op(
            &world.app,
            "reply_stop_all",
            json!({"conversationId": group(&world)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(room_of(&world).await["open"], false);
    assert!(announced().await > before, "nothing said the round ended");

    owner_says(&world, "two", &[], "actually, thoughts?").await;
    later(&world, 6).await;
    let open = open_wakes(&world).await;
    assert_eq!(open.len(), 1, "{open:?}");
    pass(&world, &open[0]).await;
    make_room(&world, "off", &[]).await;
    assert!(
        wakes(world.pool(), group(&world))
            .await
            .iter()
            .all(|wake| wake.room_round.is_none()),
        "requests from before still count as a round's"
    );
    world.finish().await;
}
