//! AWD-350: an agent's answer seen as it is written, the steps behind it,
//! questions answered with a button in a DM or a group, and messages sent
//! while it works. The silent failures: words or a question of a DM
//! reaching someone outside it, a claim that ended still writing, a queued
//! message lost or answered twice, and a question put to someone who can't
//! see where it was asked.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::send,
    callers::{Agent, Call, Caller, Person, drain_events},
    world::{Workspace, WorldBuilder},
};

async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("mizu", "member")
        .dm("owner", "rook")
        .private_group("team", &["rook", "mizu"])
        .build(name)
        .await
}

async fn tool(world: &Workspace, agent: &Agent, name: &'static str, arguments: Value) -> Value {
    agent
        .call(&world.app, Call::Tool { name, arguments })
        .await
        .1
}

/// The tool's value; it must have been done.
async fn done(world: &Workspace, agent: &Agent, name: &'static str, arguments: Value) -> Value {
    let answer = tool(world, agent, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

async fn op(world: &Workspace, person: &Person, name: &str, body: Value) -> (StatusCode, Value) {
    person.browser.op(&world.app, name, body).await
}

async fn says(world: &Workspace, person: &Person, place: &str, extra: Value, text: &str) -> String {
    let mut body = json!({"conversationId": place, "text": text});
    for (key, value) in extra.as_object().expect("object") {
        body[key] = value.clone();
    }
    let (status, sent) = op(world, person, "message_send", body).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    sent["messageId"].as_str().expect("message").to_owned()
}

async fn timeline(world: &Workspace, person: &Person, place: &str) -> (StatusCode, Value) {
    send(
        &world.app,
        person.browser.request(
            "GET",
            &format!("/api/v1/conversations/{place}/timeline"),
            None,
            Value::Null,
        ),
    )
    .await
}

/// The agent's open requests.
async fn inbox(world: &Workspace, agent: &Agent) -> Vec<Value> {
    done(world, agent, "inbox_list", json!({})).await["requests"]
        .as_array()
        .expect("requests")
        .clone()
}

/// Claim the agent's only open request.
async fn claim(world: &Workspace, agent: &Agent) -> (String, Value) {
    let open = inbox(world, agent).await;
    assert_eq!(open.len(), 1, "{open:?}");
    let request = open[0]["requestId"].as_str().expect("id").to_owned();
    let claimed = done(world, agent, "reply_claim", json!({"requestId": request})).await;
    (request, claimed)
}

#[tokio::test]
async fn an_answer_is_seen_as_it_is_written_and_keeps_its_steps() {
    let Some(world) = world("awd350_live").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let dm = world.conversations["owner+rook"].clone();
    says(
        &world,
        &world.owner,
        &dm,
        json!({}),
        "How did the release go?",
    )
    .await;
    let (request, _) = claim(&world, rook).await;

    for text in ["It went", "It went well: no"] {
        done(
            &world,
            rook,
            "reply_stream",
            json!({"requestId": request, "text": text}),
        )
        .await;
    }
    done(
        &world,
        rook,
        "reply_progress_report",
        json!({"requestId": request, "steps": [
            // Already over when the agent first says anything.
            {"id": "t1", "title": "Read the release notes", "kind": "read",
             "state": "done", "detail": "docs/release.md"}]}),
    )
    .await;
    done(
        &world,
        rook,
        "reply_progress_report",
        json!({"requestId": request, "status": "Checking the logs", "steps": [
            {"id": "t1", "state": "done"},
            {"id": "t2", "title": "Check the logs", "kind": "run"}]}),
    )
    .await;

    // Whoever opens the DM meanwhile sees it as far as it is.
    let (_, page) = timeline(&world, &world.owner, &dm).await;
    let shown = &page["replyRequests"][0];
    assert_eq!(shown["draft"], "It went well: no", "{shown}");
    assert_eq!(shown["progress"], "Checking the logs");
    assert_eq!(shown["stepCount"], 2);
    assert_eq!(shown["steps"][0]["state"], "done");
    assert!(shown["steps"][0].get("detail").is_none(), "{shown}");
    let (status, work) = op(
        &world,
        &world.owner,
        "reply_work_get",
        json!({"requestId": request}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{work}");
    assert_eq!(work["steps"][0]["detail"], "docs/release.md");
    assert_eq!(work["draft"], "It went well: no");

    // Nobody outside it does, whatever their role, nor another agent.
    let lena = &world.people["lena"];
    let (status, hidden) = op(
        &world,
        lena,
        "reply_work_get",
        json!({"requestId": request}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{hidden}");
    let other = tool(
        &world,
        &world.agents["mizu"],
        "reply_stream",
        json!({"requestId": request, "text": "Not mine"}),
    )
    .await;
    assert_eq!(other["outcome"], "not_found", "{other}");

    let answered = done(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "It went well: no errors."}),
    )
    .await;
    let late = tool(
        &world,
        rook,
        "reply_stream",
        json!({"requestId": request, "text": "One more thing"}),
    )
    .await;
    assert_eq!(late["outcome"], "conflict", "{late}");
    let drafts = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM reply_drafts")
        .fetch_one(world.pool())
        .await
        .expect("drafts");
    assert_eq!(drafts, 0, "the draft goes with the claim");

    // The answer carries the work behind it.
    let (_, page) = timeline(&world, &world.owner, &dm).await;
    let answer = page["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["message"]["id"] == answered["messageId"])
        .expect("the answer");
    assert_eq!(answer["message"]["work"]["steps"], 2, "{answer}");
    assert_eq!(answer["message"]["work"]["requestId"], request.as_str());
    let (_, work) = op(
        &world,
        &world.owner,
        "reply_work_get",
        json!({"requestId": request}),
    )
    .await;
    assert_eq!(work["steps"][1]["state"], "done", "nothing runs any more");
    assert!(work.get("draft").is_none());

    // An agent held to its requester (the workspace's assistant is) tells
    // Lena nothing of what it did in someone else's DM.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(world.project("WORK"))
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("rook's role is held to its requester");
    let run = done(
        &world,
        rook,
        "run_create",
        json!({"spaceId": world.project("WORK"), "title": "For Lena", "cause": {"kind": "manual"}}),
    )
    .await;
    let run = run["run"]["runId"].as_str().expect("run").to_owned();
    sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
        .bind(&run)
        .bind(lena.actor)
        .execute(world.pool())
        .await
        .expect("Lena asked for it");
    done(
        &world,
        rook,
        "reply_work_get",
        json!({"requestId": request}),
    )
    .await;
    let for_lena = tool(
        &world,
        rook,
        "reply_work_get",
        json!({"requestId": request, "context": {"runId": run}}),
    )
    .await;
    assert_eq!(for_lena["outcome"], "not_found", "{for_lena}");
    world.finish().await;
}

#[tokio::test]
async fn a_question_in_a_dm_is_between_the_two_of_them() {
    let Some(world) = world("awd350_question").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let lena = &world.people["lena"];
    let dm = world.conversations["owner+rook"].clone();
    says(
        &world,
        &world.owner,
        &dm,
        json!({}),
        "Clean up the branches",
    )
    .await;
    let (request, _) = claim(&world, rook).await;

    let options = json!([
        {"id": "once", "label": "Allow once", "style": "approve"},
        {"id": "deny", "label": "Deny", "style": "deny"}]);
    // Only those in it can be asked, by name.
    for audience in [
        json!({"accounts": [lena.actor]}),
        json!({"roles": ["owner"]}),
    ] {
        let refused = tool(
            &world,
            rook,
            "request_create",
            json!({"conversationId": dm, "kind": "approval", "title": "Delete 4 branches?",
                   "options": options, "audience": audience}),
        )
        .await;
        assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    }
    let asked = done(
        &world,
        rook,
        "request_create",
        json!({"conversationId": dm, "kind": "approval", "title": "Delete 4 branches?",
               "options": options, "context": {"replyRequestId": request}}),
    )
    .await;
    assert_eq!(asked["addressedAccounts"], json!([world.owner.actor]));
    let id = asked["id"].as_str().expect("request").to_owned();
    drain_events(&world.state).await;

    // It shows in the DM and in the list, to the one asked.
    let (_, page) = timeline(&world, &world.owner, &dm).await;
    assert_eq!(page["requests"][0]["id"], id.as_str(), "{page}");
    assert_eq!(page["requests"][0]["mayAnswer"], true);
    let (_, listed) = op(&world, &world.owner, "request_list", json!({})).await;
    assert_eq!(listed["requests"][0]["id"], id.as_str(), "{listed}");
    let told = sqlx::query_scalar::<_, Uuid>(
        "SELECT recipient_actor_id FROM notifications WHERE kind = 'request_raised'",
    )
    .fetch_all(world.pool())
    .await
    .expect("notifications");
    assert_eq!(told, [world.owner.actor]);

    // Nobody else finds it, by any road.
    for name in ["request_get", "request_respond"] {
        let mut body = json!({"requestId": id});
        if name == "request_respond" {
            body["optionId"] = json!("once");
        }
        let (status, hidden) = op(&world, lena, name, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}: {hidden}");
    }
    let (_, listed) = op(&world, lena, "request_list", json!({})).await;
    assert_eq!(listed["requests"], json!([]));

    let (status, answered) = op(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": id, "optionId": "once"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    let read = done(&world, rook, "request_get", json!({"requestId": id})).await;
    assert_eq!(read["request"]["answer"]["optionId"], "once");
    drain_events(&world.state).await;
    let events = done(&world, rook, "event_list", json!({})).await;
    assert!(
        events["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|event| event["type"] == "request.answered"),
        "the agent hears it was answered: {events}"
    );
    world.finish().await;
}

#[tokio::test]
async fn a_question_in_a_group_asks_whoever_asked_the_agent() {
    let Some(world) = world("awd350_group_question").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let group = world.conversations["team"].clone();
    // Nobody to go by: everyone else in the group.
    let everyone = done(
        &world,
        rook,
        "request_create",
        json!({"conversationId": group, "title": "Lunch?"}),
    )
    .await;
    assert_eq!(
        everyone["addressedAccounts"].as_array().map(Vec::len),
        Some(2),
        "{everyone}"
    );
    // Someone who leaves the group no longer sees what was asked there.
    let id = everyone["id"].clone();
    let mizu = &world.agents["mizu"];
    done(&world, mizu, "request_get", json!({"requestId": id})).await;
    let (status, left) = op(
        &world,
        &world.owner,
        "conversation_members_change",
        json!({"conversationId": group, "remove": [mizu.actor]}),
    )
    .await;
    if status != StatusCode::OK {
        sqlx::query(
            "DELETE FROM conversation_members WHERE conversation_id = $1 AND actor_id = $2",
        )
        .bind(group.parse::<Uuid>().expect("group"))
        .bind(mizu.actor)
        .execute(world.pool())
        .await
        .unwrap_or_else(|error| panic!("take mizu out: {error} ({left})"));
    }
    let gone = tool(&world, mizu, "request_get", json!({"requestId": id})).await;
    assert_eq!(gone["outcome"], "not_found", "{gone}");
    world.finish().await;
}

#[tokio::test]
async fn what_is_sent_while_an_agent_works_steers_it_or_waits_its_turn() {
    let Some(world) = world("awd350_while_working").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let dm = world.conversations["owner+rook"].clone();
    // With no work going on it is an ordinary message.
    says(
        &world,
        &world.owner,
        &dm,
        json!({"whileWorking": "queue"}),
        "Fix the login bug",
    )
    .await;
    let (first, claimed) = claim(&world, rook).await;
    assert!(
        claimed["request"].get("whileWorking").is_none(),
        "{claimed}"
    );

    says(
        &world,
        &world.owner,
        &dm,
        json!({"whileWorking": "queue"}),
        "Then the sign-up one",
    )
    .await;
    says(
        &world,
        &world.owner,
        &dm,
        json!({"whileWorking": "queue"}),
        "Then write it up",
    )
    .await;
    says(
        &world,
        &world.owner,
        &dm,
        json!({"whileWorking": "steer"}),
        "Use the new API",
    )
    .await;
    let open = inbox(&world, rook).await;
    let steer = open
        .iter()
        .find(|request| request["requestId"] != first.as_str())
        .expect("the steer");
    assert_eq!(open.len(), 2, "queued ones aren't listed yet: {open:?}");
    assert_eq!(steer["whileWorking"], "steer");
    assert_eq!(steer["followsRequestId"], first.as_str());
    let (_, page) = timeline(&world, &world.owner, &dm).await;
    let queued = page["replyRequests"]
        .as_array()
        .expect("requests")
        .iter()
        .filter(|request| request["queued"] == true)
        .count();
    assert_eq!(queued, 2, "{page}");

    // The first answer takes in the steer; the queued ones follow, one at a
    // time and in order, asked afresh.
    let mut current = first;
    for next in ["Then the sign-up one", "Then write it up"] {
        done(
            &world,
            rook,
            "reply_send",
            json!({"requestId": current, "text": "Done."}),
        )
        .await;
        let (request, claimed) = claim(&world, rook).await;
        assert_eq!(claimed["request"]["messageExcerpt"], next, "{claimed}");
        assert!(
            claimed["request"]["followsRequestId"].is_null(),
            "{claimed}"
        );
        assert_ne!(request, current);
        current = request;
    }
    done(
        &world,
        rook,
        "reply_send",
        json!({"requestId": current, "text": "All done."}),
    )
    .await;
    assert!(inbox(&world, rook).await.is_empty());
    world.finish().await;
}

#[tokio::test]
async fn a_tag_in_a_channel_brings_what_was_said_before_it() {
    let Some(world) = world("awd350_channel").await else {
        return;
    };
    let rook = &world.agents["rook"];
    // Only the tag asks it: what was said around it comes with that.
    sqlx::query("UPDATE actors SET speaks_up = 'only_when_tagged' WHERE id = $1")
        .bind(rook.actor)
        .execute(world.pool())
        .await
        .expect("set when it speaks up");
    let (status, made) = op(
        &world,
        &world.owner,
        "channel_create",
        json!({"projectId": world.project("WORK"), "name": "Billing"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let channel = made["id"]
        .as_str()
        .or_else(|| made["conversationId"].as_str())
        .or_else(|| made["conversation"]["id"].as_str())
        .unwrap_or_else(|| panic!("a channel in {made}"))
        .to_owned();
    let lena = &world.people["lena"];
    says(
        &world,
        lena,
        &channel,
        json!({}),
        "The invoice page shows last year",
    )
    .await;
    says(
        &world,
        lena,
        &channel,
        json!({}),
        "Only for the Paris office",
    )
    .await;
    says(
        &world,
        &world.owner,
        &channel,
        json!({}),
        "@rook can you look at this?",
    )
    .await;
    says(&world, lena, &channel, json!({}), "Said after the tag").await;
    let (_, claimed) = claim(&world, rook).await;
    let before = claimed["channelMessages"]
        .as_array()
        .expect("the channel before it")
        .iter()
        .map(|message| message["text"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(
        before,
        [
            "The invoice page shows last year",
            "Only for the Paris office"
        ],
        "{claimed}"
    );
    world.finish().await;
}

#[tokio::test]
async fn a_claim_says_whether_whoever_asked_manages_the_agent() {
    let Some(world) = world("awd350_asked_by").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let dm = world.conversations["owner+rook"].clone();
    says(
        &world,
        &world.owner,
        &dm,
        json!({}),
        "Send me a report daily",
    )
    .await;
    let (request, claimed) = claim(&world, rook).await;
    assert_eq!(claimed["askedByManager"], true, "{claimed}");
    assert_eq!(claimed["managerConversationId"], dm, "{claimed}");
    done(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "generation": claimed["generation"], "text": "Will do."}),
    )
    .await;

    // An agent in a group with it doesn't, whoever owns that one.
    let mizu = &world.agents["mizu"];
    let group = world.conversations["team"].clone();
    done(
        &world,
        mizu,
        "message_send",
        json!({
            "conversationId": group,
            "text": "@rook can you check this?",
        }),
    )
    .await;
    let (_, claimed) = claim(&world, rook).await;
    assert_eq!(claimed["askedByManager"], false, "{claimed}");
    // Where to ask for what that one can't allow.
    assert_eq!(claimed["managerConversationId"], dm, "{claimed}");
    let asked = done(
        &world,
        rook,
        "request_create",
        json!({"conversationId": dm, "kind": "approval", "title": "Can I run this?"}),
    )
    .await;
    assert_eq!(
        asked["addressedAccounts"].as_array().map(Vec::len),
        Some(1),
        "{asked}"
    );
    let (status, answered) = op(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": asked["id"], "text": "Yes"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    world.finish().await;
}
