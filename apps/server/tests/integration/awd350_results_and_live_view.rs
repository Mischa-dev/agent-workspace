//! AWD-350: work handed in to be checked, and who is working now. The silent
//! failures: a "Send back" whose words reach nobody, a task that stays in
//! review after it was approved, an answer given in the name of someone who
//! may not give it, and a DM's work shown to someone outside it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    callers::{Agent, Call, Caller, Person},
    run_due_jobs,
    world::{Workspace, WorldBuilder},
};

async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("mizu", "member")
        .dm("owner", "rook")
        .dm("lena", "mizu")
        .build(name)
        .await
}

/// The tool's value; it must have been done.
async fn done(world: &Workspace, agent: &Agent, name: &'static str, arguments: Value) -> Value {
    let answer = agent
        .call(&world.app, Call::Tool { name, arguments })
        .await
        .1;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// The operation's answer, as someone in the web app; it must have been done.
async fn does(world: &Workspace, person: &Person, name: &str, body: Value) -> Value {
    let (status, answer) = person.browser.op(&world.app, name, body).await;
    assert_eq!(status, StatusCode::OK, "{name}: {answer}");
    answer
}

/// The agent's only open request, claimed.
async fn claim(world: &Workspace, agent: &Agent) -> (String, Value) {
    let open = done(world, agent, "inbox_list", json!({})).await;
    let open = open["requests"].as_array().expect("requests").clone();
    assert_eq!(open.len(), 1, "{open:?}");
    let request = open[0]["requestId"].as_str().expect("id").to_owned();
    let claimed = done(world, agent, "reply_claim", json!({"requestId": request})).await;
    (request, claimed)
}

async fn status_of(world: &Workspace, task: &str) -> String {
    sqlx::query_scalar::<_, String>(
        "SELECT status.semantic_category FROM task_rows task \
         JOIN work_item_statuses status ON status.id = task.status_id WHERE task.id = $1::uuid",
    )
    .bind(task)
    .fetch_one(world.pool())
    .await
    .expect("status")
}

#[tokio::test]
async fn work_sent_back_in_a_dm_reaches_the_agent_as_the_persons_words() {
    let Some(world) = world("awd350_result_dm").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let dm = world.conversations["owner+rook"].clone();
    does(
        &world,
        &world.owner,
        "message_send",
        json!({"conversationId": dm, "text": "Draw me a cover"}),
    )
    .await;
    let (request, _) = claim(&world, rook).await;
    let sent = done(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "**Here** is the cover.\nTwo sizes.",
               "links": [{"url": "https://example.com/cover.png", "title": "Cover"}],
               "review": {"changes": ["A new cover", "A small one for phones"]}}),
    )
    .await;
    let card = sent["reviewRequestId"].as_str().expect("card").to_owned();

    let shown = does(
        &world,
        &world.owner,
        "request_get",
        json!({"requestId": card}),
    )
    .await;
    assert_eq!(shown["mayAnswer"], true, "{shown}");
    assert_eq!(shown["request"]["kind"], "result");
    assert_eq!(shown["request"]["title"], "Here is the cover.");
    assert_eq!(
        shown["request"]["changes"],
        json!(["A new cover", "A small one for phones"])
    );
    assert_eq!(shown["request"]["messageId"], sent["messageId"]);
    assert_eq!(shown["request"]["options"][0]["style"], "approve");
    assert_eq!(shown["request"]["options"][1]["style"], "deny");
    assert_eq!(
        shown["work"]["links"][0]["url"],
        "https://example.com/cover.png"
    );
    // Nobody outside the DM sees the card or the work.
    let (status, _) = world.people["lena"]
        .browser
        .op(&world.app, "request_get", json!({"requestId": card}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    does(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": card, "optionId": "send_back", "text": "Use the blue one"}),
    )
    .await;
    // Doing it again (a job tried twice) says it once.
    run_due_jobs(&world.state).await;
    run_due_jobs(&world.state).await;
    let (request, claimed) = claim(&world, rook).await;
    assert_eq!(
        claimed["request"]["messageExcerpt"], "Sent back: Use the blue one",
        "{claimed}"
    );
    let said = sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT author_actor_id, reply_to_message_id FROM messages \
         WHERE conversation_id = $1::uuid AND plain_text LIKE 'Sent back%'",
    )
    .bind(&dm)
    .fetch_all(world.pool())
    .await
    .expect("messages");
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].0.to_string(), world.owner.actor.to_string());
    assert_eq!(
        said[0].1.map(|id| id.to_string()).as_deref(),
        sent["messageId"].as_str()
    );

    // An agent whose answer is sent for it hands the work in first: the
    // answer that follows holds it.
    let raised = done(
        &world,
        rook,
        "request_create",
        json!({"kind": "result", "conversationId": dm, "title": "The blue cover",
               "changes": ["Blue"], "audience": {"accounts": [world.owner.actor]}}),
    )
    .await;
    let card = raised["request"]["id"]
        .as_str()
        .or(raised["id"].as_str())
        .unwrap_or_else(|| panic!("card: {raised}"))
        .to_owned();
    let sent = done(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "Here is the blue one."}),
    )
    .await;
    let shown = does(
        &world,
        &world.owner,
        "request_get",
        json!({"requestId": card}),
    )
    .await;
    assert_eq!(shown["request"]["status"], "open", "{shown}");
    assert_eq!(shown["request"]["messageId"], sent["messageId"], "{shown}");
    assert_eq!(shown["raiser"]["handle"], "rook", "{shown}");
    world.finish().await;
}

#[tokio::test]
async fn a_tasks_result_is_approved_or_goes_back_to_work() {
    let Some(world) = world("awd350_result_task").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let project = world.project("WORK").to_owned();
    let made = does(
        &world,
        &world.owner,
        "task_create",
        json!({"projectId": project, "title": "Fix the footer"}),
    )
    .await;
    let task = made["workItemId"].as_str().expect("task").to_owned();
    done(
        &world,
        rook,
        "task_claim",
        json!({"taskId": task, "note": "Reading the footer"}),
    )
    .await;

    // While it is claimed, whoever sees the task sees who is on it.
    let working = does(
        &world,
        &world.people["lena"],
        "working_list",
        json!({"taskId": task}),
    )
    .await;
    assert_eq!(working["tasks"][0]["worker"]["handle"], "rook", "{working}");
    assert_eq!(working["tasks"][0]["note"], "Reading the footer");

    let finished = done(
        &world,
        rook,
        "task_finish",
        json!({"taskId": task, "outcome": "review", "result": "The footer lines up now.",
               "changes": ["Footer links share one column"]}),
    )
    .await;
    let first = finished["reviewRequestId"]
        .as_str()
        .expect("card")
        .to_owned();
    assert_eq!(status_of(&world, &task).await, "review");
    let working = does(
        &world,
        &world.people["lena"],
        "working_list",
        json!({"taskId": task}),
    )
    .await;
    assert_eq!(working["tasks"], json!([]), "the work is handed in");

    // It is the owner's to check, who made the task: not a colleague's.
    let (status, _) = world.people["lena"]
        .browser
        .op(
            &world.app,
            "request_respond",
            json!({"requestId": first, "optionId": "approve"}),
        )
        .await;
    assert_ne!(status, StatusCode::OK);

    does(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": first, "optionId": "send_back", "text": "Phones still wrap"}),
    )
    .await;
    run_due_jobs(&world.state).await;
    assert_eq!(status_of(&world, &task).await, "started");
    let (_, claimed) = claim(&world, rook).await;
    let heard = claimed["request"]["messageExcerpt"]
        .as_str()
        .unwrap_or_default();
    assert!(heard.contains("Sent back: Phones still wrap"), "{claimed}");

    let again = done(
        &world,
        rook,
        "task_finish",
        json!({"taskId": task, "outcome": "review", "result": "Phones too."}),
    )
    .await;
    let second = again["reviewRequestId"].as_str().expect("card").to_owned();
    does(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": second, "optionId": "approve"}),
    )
    .await;
    run_due_jobs(&world.state).await;
    assert_eq!(status_of(&world, &task).await, "completed");
    let comments = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages message JOIN conversations place \
         ON place.id = message.conversation_id \
         WHERE place.subject_kind = 'task' AND place.subject_id = $1::uuid \
           AND message.author_actor_id = $2",
    )
    .bind(&task)
    .bind(world.owner.actor)
    .fetch_one(world.pool())
    .await
    .expect("comments");
    assert_eq!(comments, 1, "an approval without words says nothing");

    // Handed in where it was talked about, it finishes the task all the same.
    let channel = done(
        &world,
        rook,
        "channel_create",
        json!({"projectId": project, "name": "site-work"}),
    )
    .await;
    let made = does(
        &world,
        &world.owner,
        "task_create",
        json!({"projectId": project, "title": "Fix the menu"}),
    )
    .await;
    let task = made["workItemId"].as_str().expect("task").to_owned();
    done(&world, rook, "task_claim", json!({"taskId": task})).await;
    let card = done(
        &world,
        rook,
        "request_create",
        json!({"kind": "result", "conversationId": channel["id"], "taskId": task,
               "title": "The menu opens on phones", "changes": ["Taps count"],
               "audience": {"accounts": [world.owner.actor]}, "clientRequestId": "menu-1"}),
    )
    .await;
    does(
        &world,
        &world.owner,
        "request_respond",
        json!({"requestId": card["id"], "optionId": "approve"}),
    )
    .await;
    run_due_jobs(&world.state).await;
    assert_eq!(status_of(&world, &task).await, "completed");
    world.finish().await;
}

#[tokio::test]
async fn a_result_nobody_needs_to_check_any_more_goes_away() {
    let Some(world) = world("awd350_result_gone").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let project = world.project("WORK").to_owned();
    let made = does(
        &world,
        &world.owner,
        "task_create",
        json!({"projectId": project, "title": "Fix the header"}),
    )
    .await;
    let task = made["workItemId"].as_str().expect("task").to_owned();
    let mut cards = Vec::new();
    for result in ["First try.", "Second try."] {
        let finished = done(
            &world,
            rook,
            "task_finish",
            json!({"taskId": task, "outcome": "review", "result": result}),
        )
        .await;
        cards.push(
            finished["reviewRequestId"]
                .as_str()
                .expect("card")
                .to_owned(),
        );
    }
    let state = async |card: &str| {
        does(
            &world,
            &world.owner,
            "request_get",
            json!({"requestId": card}),
        )
        .await["request"]["status"]
            .clone()
    };
    assert_eq!(state(&cards[0]).await, "cancelled", "the newer one is it");
    assert_eq!(state(&cards[1]).await, "open");
    // Finished by hand: the card has nothing left to ask.
    done(
        &world,
        rook,
        "task_finish",
        json!({"taskId": task, "result": "Settled in the call."}),
    )
    .await;
    assert_eq!(state(&cards[1]).await, "cancelled");
    world.finish().await;
}

#[tokio::test]
async fn live_work_is_listed_only_where_it_can_be_seen() {
    let Some(world) = world("awd350_working").await else {
        return;
    };
    let rook = &world.agents["rook"];
    let mizu = &world.agents["mizu"];
    let lena = &world.people["lena"];
    does(
        &world,
        &world.owner,
        "message_send",
        json!({"conversationId": world.conversations["owner+rook"], "text": "How are sales?"}),
    )
    .await;
    does(
        &world,
        lena,
        "message_send",
        json!({"conversationId": world.conversations["lena+mizu"], "text": "Plan my trip"}),
    )
    .await;
    let nobody = does(&world, &world.owner, "working_list", json!({})).await;
    assert_eq!(nobody["answers"], json!([]), "asked is not yet working");
    let (request, _) = claim(&world, rook).await;
    claim(&world, mizu).await;
    done(
        &world,
        rook,
        "reply_progress_report",
        json!({"requestId": request, "steps": [
            {"id": "a", "title": "Reading the sales sheet", "kind": "read"}]}),
    )
    .await;

    let mine = does(&world, &world.owner, "working_list", json!({})).await;
    let answers = mine["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{mine}");
    assert_eq!(answers[0]["requestId"], json!(request));
    assert_eq!(answers[0]["agent"]["handle"], "rook");
    assert_eq!(answers[0]["asked"]["text"], "How are sales?");
    assert_eq!(answers[0]["stepCount"], 1);
    assert_eq!(answers[0]["waiting"], false);
    assert_eq!(answers[0]["mayPost"], true);

    done(
        &world,
        rook,
        "request_create",
        json!({"conversationId": world.conversations["owner+rook"], "title": "Which year?",
               "options": [{"id": "a", "label": "This one"}, {"id": "b", "label": "Last"}]}),
    )
    .await;
    let mine = does(&world, &world.owner, "working_list", json!({})).await;
    assert_eq!(mine["answers"][0]["waiting"], true, "{mine}");

    let hers = does(&world, lena, "working_list", json!({})).await;
    let answers = hers["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{hers}");
    assert_eq!(answers[0]["agent"]["handle"], "mizu");
    assert_eq!(answers[0]["asked"]["text"], "Plan my trip");
    world.finish().await;
}
