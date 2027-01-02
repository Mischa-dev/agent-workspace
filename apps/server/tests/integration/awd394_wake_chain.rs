//! What woke each agent (AWD-394): every wake keeps what led to it, back to
//! whoever started it, whether the agent said so or it had to be worked
//! out; two agents that keep waking each other are shown; a stop ends every
//! way of waking in that chain and nothing outside it; only someone who took
//! no turn can lift it; and a step in a private conversation is never told
//! to someone outside it.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{Agent, Person, assert_absent, drain_events},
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

async fn does(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// A channel with `wren` and `rook` in it, each hearing only what names it,
/// so who wakes whom is up to the test.
async fn world(name: &str) -> Option<(Workspace, Uuid)> {
    let world = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("wren", "member")
        .agent("rook", "member")
        .dm("lena", "wren")
        .build(name)
        .await?;
    for agent in ["wren", "rook"] {
        let agent = world.agents[agent].actor;
        sqlx::query("UPDATE actors SET speaks_up = 'when_asked' WHERE id = $1")
            .bind(agent)
            .execute(world.pool())
            .await
            .expect("when asked");
    }
    let channel = ask(
        &world,
        &world.owner,
        "channel_create",
        json!({"projectId": world.project("WORK"), "name": "building"}),
    )
    .await["id"]
        .as_str()
        .expect("channel")
        .parse()
        .expect("id");
    for agent in world.agents.values() {
        does(&world, agent, "channel_join", json!({"channelId": channel})).await;
    }
    Some((world, channel))
}

async fn latest(world: &Workspace, conversation: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT message_id FROM conversation_entries \
         WHERE conversation_id = $1 AND message_id IS NOT NULL ORDER BY sequence DESC LIMIT 1",
    )
    .bind(conversation)
    .fetch_one(world.pool())
    .await
    .expect("message")
}

/// `person` writes, naming `agent`.
async fn names(
    world: &Workspace,
    person: &Person,
    conversation: Uuid,
    agent: &str,
    words: &str,
) -> Uuid {
    let (status, body) = send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": world.agents[agent].actor},
                {"type": "text", "text": format!(" {words}")}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{body}");
    drain_events(&world.state).await;
    latest(world, conversation).await
}

/// What `agent` is asked to answer now, if anything.
async fn asked(world: &Workspace, agent: &str) -> Option<String> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM reply_requests WHERE agent_actor_id = $1 AND status = 'pending' \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(world.agents[agent].actor)
    .fetch_optional(world.pool())
    .await
    .expect("requests")
    .map(|id| id.to_string())
}

/// `agent` answers what it was asked, naming `next`.
async fn answers(world: &Workspace, agent: &str, next: &str) -> Uuid {
    let request = asked(world, agent)
        .await
        .unwrap_or_else(|| panic!("{agent} wasn't asked"));
    let agent = &world.agents[agent];
    does(world, agent, "reply_claim", json!({"requestId": request})).await;
    let sent = does(
        world,
        agent,
        "reply_send",
        json!({"requestId": request, "text": format!("@{next} your turn")}),
    )
    .await;
    drain_events(&world.state).await;
    sent["messageId"]
        .as_str()
        .expect("message")
        .parse()
        .expect("id")
}

/// Lena starts wren, and wren and rook hand it back and forth until each
/// has answered three times.
async fn circles(world: &Workspace, channel: Uuid) -> Uuid {
    names(world, &world.people["lena"], channel, "wren", "please look").await;
    let mut last = Uuid::nil();
    for _ in 0..3 {
        answers(world, "wren", "rook").await;
        last = answers(world, "rook", "wren").await;
    }
    last
}

async fn chains(world: &Workspace, person: &Person, conversation: Uuid) -> Vec<Value> {
    ask(
        world,
        person,
        "wake_chain_list",
        json!({"conversationId": conversation}),
    )
    .await["chains"]
        .as_array()
        .expect("chains")
        .clone()
}

/// The steps that led to a message, in order.
async fn led_to(world: &Workspace, person: &Person, message: Uuid) -> (Value, Vec<Value>) {
    let chain = ask(
        world,
        person,
        "wake_chain_get",
        json!({"messageId": message}),
    )
    .await;
    let path = chain["ledHere"]
        .as_array()
        .expect("path")
        .iter()
        .map(|id| {
            chain["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .find(|step| step["eventId"] == *id)
                .unwrap_or_else(|| panic!("{id} isn't a step: {chain}"))
                .clone()
        })
        .collect();
    (chain, path)
}

#[tokio::test]
async fn a_message_leads_back_to_whoever_started_it() {
    let Some((world, channel)) = world("awd394_back").await else {
        return;
    };
    let lena = &world.people["lena"];
    let first = names(&world, lena, channel, "wren", "please look").await;
    answers(&world, "wren", "rook").await;
    let second = answers(&world, "rook", "wren").await;

    let (chain, path) = led_to(&world, lena, second).await;
    assert_eq!(chain["chain"]["startedBy"]["handle"], "lena", "{chain}");
    assert_eq!(path.len(), 2, "{chain}");
    assert_eq!(path[0]["account"]["handle"], "wren");
    assert_eq!(path[0]["by"]["handle"], "lena");
    assert_eq!(path[0]["messageId"], first.to_string());
    assert!(
        path[0]["reason"]
            .as_str()
            .is_some_and(|reason| reason.ends_with("named it.")),
        "{chain}"
    );
    assert!(path[0].get("becauseOf").is_none(), "{chain}");
    assert_eq!(path[1]["account"]["handle"], "rook");
    assert_eq!(path[1]["by"]["handle"], "wren");
    assert_eq!(path[1]["becauseOf"], path[0]["eventId"]);
    assert_eq!(path[1]["guessed"], false, "{chain}");
    // One wake for each, though each was named and asked.
    assert_eq!(chain["steps"].as_array().map(Vec::len), Some(3), "{chain}");
    // Nobody is going in circles yet.
    assert!(chains(&world, lena, channel).await.is_empty());

    // What a person writes was woken by nobody and starts a chain of its
    // own, also in the middle of theirs.
    let (own, path) = led_to(&world, lena, first).await;
    assert!(path.is_empty(), "{own}");
    let again = names(&world, lena, channel, "rook", "and you?").await;
    let (fresh, _) = led_to(&world, lena, again).await;
    assert_ne!(fresh["chain"]["chainId"], chain["chain"]["chainId"]);

    // The agent's own page.
    let wakes = ask(
        &world,
        lena,
        "wake_list",
        json!({"agent": world.agents["wren"].actor}),
    )
    .await;
    let wakes = wakes["wakes"].as_array().expect("wakes");
    assert_eq!(wakes.len(), 2, "{wakes:?}");
    assert_eq!(wakes[0]["by"]["handle"], "rook");
    assert_eq!(wakes[0]["acted"], false);
    assert_eq!(wakes[1]["by"]["handle"], "lena");
    assert_eq!(wakes[1]["acted"], true);
}

#[tokio::test]
async fn what_an_agent_leaves_unsaid_is_worked_out_and_marked() {
    let Some((world, channel)) = world("awd394_guess").await else {
        return;
    };
    let lena = &world.people["lena"];
    names(&world, lena, channel, "wren", "please look").await;
    // It writes without a word about what it is acting on.
    let wren = &world.agents["wren"];
    does(
        &world,
        wren,
        "message_send",
        json!({"conversationId": channel, "text": "@rook can you take this?"}),
    )
    .await;
    drain_events(&world.state).await;
    let message = latest(&world, channel).await;
    let (chain, path) = led_to(&world, lena, message).await;
    assert_eq!(chain["guessed"], true, "{chain}");
    assert_eq!(path.len(), 1, "{chain}");
    assert_eq!(path[0]["by"]["handle"], "lena");

    // And said, by the request it is answering.
    let request = asked(&world, "rook").await.expect("rook is asked");
    does(
        &world,
        &world.agents["rook"],
        "message_send",
        json!({"conversationId": channel, "text": "On it.",
               "context": {"replyRequestId": request}}),
    )
    .await;
    let message = latest(&world, channel).await;
    let (chain, path) = led_to(&world, lena, message).await;
    assert_eq!(chain["guessed"], false, "{chain}");
    assert_eq!(path.len(), 2, "{chain}");
    assert_eq!(path[1]["guessed"], true, "{chain}");

    // Another claim on an event that isn't theirs is not believed.
    let event = path[0]["eventId"].as_str().expect("event");
    let answer = tool(
        &world.app,
        &world.agents["rook"].token,
        &world.agents["rook"].session,
        "message_send",
        json!({"conversationId": channel, "text": "Hm.", "context": {"eventId": event}}),
    )
    .await;
    if answer["outcome"] == "ok" {
        let message = latest(&world, channel).await;
        let (chain, _) = led_to(&world, lena, message).await;
        assert!(
            !chain["ledHere"]
                .as_array()
                .expect("path")
                .last()
                .is_some_and(|last| last == event),
            "{chain}"
        );
    }
}

#[tokio::test]
async fn agents_going_in_circles_are_shown_stopped_and_let_go_on() {
    let Some((world, channel)) = world("awd394_stop").await else {
        return;
    };
    let lena = &world.people["lena"];
    circles(&world, channel).await;

    let shown = chains(&world, lena, channel).await;
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0]["goingInCircles"], true);
    assert_eq!(shown[0]["startedBy"]["handle"], "lena");
    assert_eq!(shown[0]["turns"][0]["turns"], 3, "{shown:?}");
    assert_eq!(
        shown[0]["steerIn"]["conversationId"],
        channel.to_string(),
        "{shown:?}"
    );
    // Showing it changes nothing: wren is asked all the same.
    let waiting = asked(&world, "wren").await.expect("wren is asked");

    let chain = shown[0]["chainId"].clone();
    let stop = json!({"chainId": chain, "conversationId": channel});
    let stopped = ask(&world, lena, "wake_chain_stop", stop.clone()).await;
    assert_eq!(stopped["stoppedRequestIds"], json!([waiting]), "{stopped}");
    assert_eq!(asked(&world, "wren").await, None);
    let shown = chains(&world, lena, channel).await;
    assert_eq!(shown[0]["stopped"]["by"]["handle"], "lena", "{shown:?}");

    // Nothing in it wakes anyone now: an answer that names them, a working
    // note, nor the mention itself in what wren is told.
    let rook = &world.agents["rook"];
    for note in [false, true] {
        does(
            &world,
            rook,
            "message_send",
            json!({"conversationId": channel, "note": note, "text": "@wren are you there?"}),
        )
        .await;
        drain_events(&world.state).await;
        assert_eq!(asked(&world, "wren").await, None, "note: {note}");
    }
    let unheard = latest(&world, channel).await;
    let heard = does(&world, &world.agents["wren"], "event_list", json!({})).await;
    assert_absent(&heard, &[&unheard.to_string()]);

    // What a person writes is theirs, and wakes whom it names.
    names(&world, lena, channel, "rook", "what happened?").await;
    let request = asked(&world, "rook").await.expect("rook is asked");
    does(&world, rook, "reply_claim", json!({"requestId": request})).await;
    does(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "We went round in circles."}),
    )
    .await;

    // An agent that took turns in it can't let itself go on.
    let refused = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "wake_chain_resume",
        stop.clone(),
    )
    .await;
    assert_eq!(refused["outcome"], "conflict", "{refused}");

    let resumed = ask(&world, lena, "wake_chain_resume", stop.clone()).await;
    assert_eq!(resumed["asked"], 1, "{resumed}");
    assert_eq!(asked(&world, "wren").await, Some(waiting));
    drain_events(&world.state).await;
    // Asked twice, and only the second time is still to be answered.
    let wakes = ask(
        &world,
        lena,
        "wake_list",
        json!({"agent": world.agents["wren"].actor, "limit": 2}),
    )
    .await;
    assert_eq!(wakes["wakes"][0]["waiting"], true, "{wakes}");
    assert_eq!(wakes["wakes"][1]["waiting"], false, "{wakes}");
    assert_eq!(
        wakes["wakes"][0]["messageId"], wakes["wakes"][1]["messageId"],
        "{wakes}"
    );
    // It is lena's doing: a new chain, which starts with them.
    let last = answers(&world, "wren", "rook").await;
    let (chain_now, path) = led_to(&world, lena, last).await;
    assert_ne!(chain_now["chain"]["chainId"], chain, "{chain_now}");
    assert_eq!(path.len(), 1, "{chain_now}");
    assert!(asked(&world, "rook").await.is_some());

    // Taken back once.
    let (status, twice) = lena
        .browser
        .op_in(&world.app, world.organization, "wake_chain_resume", stop)
        .await;
    assert_eq!(status.as_u16(), 409, "{twice}");
}

#[tokio::test]
async fn what_was_written_while_stopped_is_asked_once_they_go_on() {
    let Some((world, channel)) = world("awd394_held").await else {
        return;
    };
    let lena = &world.people["lena"];
    names(&world, lena, channel, "wren", "please look").await;
    let request = asked(&world, "wren").await.expect("asked");
    let wren = &world.agents["wren"];
    does(&world, wren, "reply_claim", json!({"requestId": request})).await;
    let first = latest(&world, channel).await;
    let chain = led_to(&world, lena, first).await.0["chain"]["chainId"].clone();
    // Stopped elsewhere while wren works, and its answer comes all the same.
    sqlx::query(
        "INSERT INTO chain_stops (id, workspace_id, chain_id, conversation_id, stopped_by) \
         VALUES ($1, $2, ($3::text)::uuid, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(world.organization)
    .bind(chain.as_str())
    .bind(channel)
    .bind(lena.actor)
    .execute(world.pool())
    .await
    .expect("stop");
    does(
        &world,
        wren,
        "reply_send",
        json!({"requestId": request, "text": "@rook over to you"}),
    )
    .await;
    drain_events(&world.state).await;
    assert_eq!(asked(&world, "rook").await, None);

    let resumed = ask(
        &world,
        lena,
        "wake_chain_resume",
        json!({"chainId": chain, "conversationId": channel}),
    )
    .await;
    assert_eq!(resumed["asked"], 1, "{resumed}");
    assert!(asked(&world, "rook").await.is_some());
}

#[tokio::test]
async fn a_private_step_is_not_told_outside_it() {
    let Some((world, channel)) = world("awd394_private").await else {
        return;
    };
    let lena = &world.people["lena"];
    let dm = world.conversations["lena+wren"].parse().expect("dm");
    let secret = names(&world, lena, dm, "wren", "the secret plan").await;
    let request = asked(&world, "wren").await.expect("asked");
    does(
        &world,
        &world.agents["wren"],
        "message_send",
        json!({"conversationId": channel, "text": "@rook please check",
               "context": {"replyRequestId": request}}),
    )
    .await;
    drain_events(&world.state).await;
    let message = latest(&world, channel).await;

    // Lena wrote the DM and sees the way back to it.
    let (chain, path) = led_to(&world, lena, message).await;
    assert_eq!(path.len(), 1, "{chain}");
    assert_eq!(
        path[0]["excerpt"]
            .as_str()
            .map(|text| text.contains("secret")),
        Some(true)
    );

    // The owner isn't in it: there is a step, and nothing about it.
    let (chain, path) = led_to(&world, &world.owner, message).await;
    assert_eq!(path.len(), 1, "{chain}");
    assert_eq!(path[0]["hidden"], true);
    for step in &path {
        for told in [
            "account",
            "by",
            "reason",
            "conversationId",
            "messageId",
            "excerpt",
            "href",
        ] {
            assert!(step.get(told).is_none(), "{told}: {step}");
        }
    }
    assert_absent(
        &chain,
        &[
            "secret",
            &secret.to_string(),
            &dm.to_string(),
            &lena.actor.to_string(),
        ],
    );
    // Nor on wren's own page, nor by naming the DM.
    let wakes = ask(
        &world,
        &world.owner,
        "wake_list",
        json!({"agent": world.agents["wren"].actor}),
    )
    .await;
    assert_eq!(wakes["wakes"], json!([]), "{wakes}");
    let (status, body) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "wake_chain_stop",
            json!({"chainId": chain["chain"]["chainId"], "conversationId": dm}),
        )
        .await;
    assert_eq!(status.as_u16(), 404, "{body}");
}
