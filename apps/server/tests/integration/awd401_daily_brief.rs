//! The daily brief (AWD-401) reads across everything that is yours, so what
//! would be silent is what it says: a DM, a private channel or a task told
//! to someone who can't open it, a title named as waiting from a space the
//! reader isn't in, or somebody else's work called theirs.

use axum::http::StatusCode;
use chrono::{Days, NaiveDate, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{Agent, Person, assert_absent, drain_events},
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, who: &Person, name: &str, input: Value) -> Value {
    let (status, body) = who
        .browser
        .op_in(&world.app, world.organization, name, input)
        .await;
    assert_eq!(status, StatusCode::OK, "{name}: {body}");
    body
}

async fn agent(world: &Workspace, who: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &who.token, &who.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

async fn brief(world: &Workspace, who: &Person, input: Value) -> Value {
    op(world, who, "daily_brief_get", input).await
}

fn said(brief: &Value) -> Vec<(String, String, String)> {
    let text = |line: &Value, key: &str| line[key].as_str().unwrap_or_default().to_owned();
    brief["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|line| (text(line, "why"), text(line, "title"), text(line, "reason")))
        .collect()
}

fn line(why: &str, title: &str, reason: &str) -> (String, String, String) {
    (why.to_owned(), title.to_owned(), reason.to_owned())
}

/// A task in `space`, made and given out by the owner.
async fn task(
    world: &Workspace,
    space: &str,
    title: &str,
    to: Option<Uuid>,
    due: Option<NaiveDate>,
) -> String {
    let mut input = json!({"projectId": world.project(space), "title": title});
    if let Some(to) = to {
        input["assignee"] = json!(to.to_string());
    }
    if let Some(due) = due {
        input["dueDate"] = json!(due.to_string());
    }
    op(world, &world.owner, "task_create", input).await["workItemId"]
        .as_str()
        .expect("task")
        .to_owned()
}

async fn leave(world: &Workspace, space: &str, who: Uuid) {
    sqlx::query(
        "UPDATE project_memberships SET enabled = false WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(world.project(space).parse::<Uuid>().expect("space"))
    .bind(who)
    .execute(world.pool())
    .await
    .expect("left");
}

#[tokio::test]
async fn a_brief_ranks_what_is_yours_and_says_why() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("HOME")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("awd401_ranked")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"];
    let today = Utc::now().date_naive();
    let empty = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(said(&empty), vec![]);
    assert_eq!(empty["date"], today.to_string());
    assert_eq!(empty["more"], 0);

    let late = task(
        &world,
        "WORK",
        "Pay the host",
        Some(lena.actor),
        Some(today - Days::new(3)),
    )
    .await;
    let holding = task(&world, "WORK", "Pick a name", Some(lena.actor), None).await;
    let held = task(&world, "WORK", "Print the signs", None, None).await;
    task(
        &world,
        "HOME",
        "Water the plants",
        Some(lena.actor),
        Some(today),
    )
    .await;
    // Somebody else's, however late.
    task(
        &world,
        "WORK",
        "Mara's own errand",
        Some(world.people["mara"].actor),
        Some(today - Days::new(9)),
    )
    .await;
    op(
        &world,
        &world.owner,
        "task_link",
        json!({"taskId": held, "blockedBy": [holding]}),
    )
    .await;
    let asked = agent(
        &world,
        &world.agents["rook"],
        "request_create",
        json!({
            "spaceId": world.project("WORK"),
            "title": "Order the red ones?",
            "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
            "audience": {"accounts": ["@lena"]},
        }),
    )
    .await;
    drain_events(&world.state).await;

    let all = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(
        said(&all),
        vec![
            line(
                "waiting",
                "Order the red ones?",
                "rook is waiting for your answer"
            ),
            line("overdue", "Pay the host", "3 days late"),
            line("due_today", "Water the plants", "Due today"),
            line("holds_up", "Pick a name", "“Print the signs” waits on it"),
        ],
        "{all}"
    );
    assert_eq!(all["lines"][1]["taskId"], late.as_str());
    assert_eq!(all["from"]["tasks"], 3, "{all}");
    assert_absent(&all, &["errand"]);

    // Reading a question doesn't answer it: it stays until somebody does.
    let question = all["lines"][0]["notificationId"].as_str().expect("notice");
    op(
        &world,
        lena,
        "notification_update",
        json!({"action": "read", "ids": [question]}),
    )
    .await;
    let read = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(said(&read), said(&all), "{read}");

    // Kept to one space, and to a few lines.
    let home = brief(
        &world,
        lena,
        json!({"timeZone": "UTC", "spaceId": world.project("HOME")}),
    )
    .await;
    assert_eq!(
        said(&home),
        vec![line("due_today", "Water the plants", "Due today")]
    );
    assert_eq!(home["from"]["spaces"], 1);
    let short = brief(&world, lena, json!({"timeZone": "UTC", "limit": 1})).await;
    assert_eq!(said(&short).len(), 1);
    assert_eq!(short["more"], 3);
    let (status, refused) = lena
        .browser
        .op_in(
            &world.app,
            world.organization,
            "daily_brief_get",
            json!({"timeZone": "Mars/Olympus"}),
        )
        .await;
    assert!(status.is_client_error(), "{refused}");

    op(
        &world,
        lena,
        "request_respond",
        json!({"requestId": asked["id"], "optionId": "yes"}),
    )
    .await;
    let answered = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert!(
        !said(&answered).iter().any(|(why, ..)| why == "waiting"),
        "{answered}"
    );

    // What an agent finished for the person who asked; not for anyone else.
    agent(
        &world,
        &world.agents["rook"],
        "task_finish",
        json!({"taskId": held, "result": "Printed."}),
    )
    .await;
    let owners = brief(&world, &world.owner, json!({"timeZone": "UTC"})).await;
    assert_eq!(owners["finishedTotal"], 1, "{owners}");
    assert_eq!(owners["finished"][0]["title"], "Print the signs");
    assert_eq!(owners["finished"][0]["by"]["name"], "rook");
    let after = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(after["finishedTotal"], 0, "{after}");
    // Nothing waits on it any more.
    assert!(
        !said(&after).iter().any(|(why, ..)| why == "holds_up"),
        "{after}"
    );
    world.finish().await;
}

/// How often the log told `who`'s open pages that their notifications
/// changed.
async fn told(world: &Workspace, who: Uuid) -> i64 {
    drain_events(&world.state).await;
    sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE type = 'notification.changed' \
         AND payload->>'actorId' = $1::text",
    )
    .bind(who)
    .fetch_one(world.pool())
    .await
    .expect("events")
}

/// A question somebody waits on outlives everything newer, opens by itself
/// once it is read, for its reader only, and its answer reaches a page that
/// shows it read.
#[tokio::test]
async fn a_question_stays_until_it_is_answered() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("awd401_question")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"];
    let errand = task(&world, "WORK", "Count the chairs", None, None).await;
    let asked = agent(
        &world,
        &world.agents["rook"],
        "request_create",
        json!({
            "spaceId": world.project("WORK"),
            "title": "Order the red ones?",
            "options": [{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}],
            "audience": {"accounts": ["@lena"]},
        }),
    )
    .await;
    drain_events(&world.state).await;
    // More than a page of news, and more than a page that needs her too.
    for kind in ["task_changed", "comment_mention"] {
        sqlx::query(
            "INSERT INTO notifications (id, project_id, recipient_actor_id, kind, subject_kind, \
             subject_id, work_item_id, group_key, surfaced_at) \
             SELECT gen_random_uuid(), $1::uuid, $2, $3, 'work_item', $4::uuid, $4::uuid, \
                    $3 || n, now() + n * interval '1 second' \
             FROM generate_series(1, 120) n",
        )
        .bind(world.project("WORK"))
        .bind(lena.actor)
        .bind(kind)
        .bind(&errand)
        .execute(world.pool())
        .await
        .expect("newer notifications");
    }
    let waiting = line(
        "waiting",
        "Order the red ones?",
        "rook is waiting for your answer",
    );
    let full = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(said(&full)[0], waiting, "{full}");
    let question = full["lines"][0]["notificationId"]
        .as_str()
        .expect("notice")
        .to_owned();

    op(
        &world,
        lena,
        "notification_update",
        json!({"action": "read", "ids": [question]}),
    )
    .await;
    let read = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(said(&read)[0], waiting, "{read}");
    let path = format!("/api/v1/inbox?id={question}");
    let (status, one) = send(
        &world.app,
        lena.browser.request("GET", &path, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["notifications"][0]["request"]["status"], "open");
    assert_eq!(one["notifications"][0]["read"], true);
    for other in [&world.people["mara"], &world.owner] {
        let (_, none) = send(
            &world.app,
            other.browser.request("GET", &path, None, Value::Null),
        )
        .await;
        assert_eq!(none["notifications"], json!([]), "{none}");
    }

    let before = told(&world, lena.actor).await;
    op(
        &world,
        lena,
        "request_respond",
        json!({"requestId": asked["id"], "optionId": "yes"}),
    )
    .await;
    assert_eq!(told(&world, lena.actor).await, before + 1);
    let answered = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert!(!said(&answered).contains(&waiting), "{answered}");
    world.finish().await;
}

#[tokio::test]
async fn a_brief_says_nothing_its_reader_cannot_open() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SECRET")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .dm("lena", "mara")
        .build("awd401_private")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"];
    let mara = &world.people["mara"];
    let today = Utc::now().date_naive();
    // Lena was given work in SECRET, and work in WORK that holds some of
    // SECRET's up, before she left it. It has no date, so what waits on it is what its
    // line would say.
    let open = task(&world, "WORK", "Sign the form", Some(lena.actor), None).await;
    let hidden = task(
        &world,
        "SECRET",
        "Vault plans",
        Some(lena.actor),
        Some(today - Days::new(1)),
    )
    .await;
    op(
        &world,
        &world.owner,
        "task_link",
        json!({"taskId": hidden, "blockedBy": [open]}),
    )
    .await;
    drain_events(&world.state).await;
    leave(&world, "SECRET", lena.actor).await;
    let hers = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert_eq!(
        said(&hers),
        vec![line("assigned", "Sign the form", "Owner gave you this")],
        "{hers}"
    );
    assert_absent(&hers, &["Vault", &hidden]);

    // Mara writes to Lena: in Lena's brief, and in nobody else's, the
    // workspace's owner included.
    let dm = world.conversations.values().next().expect("dm").clone();
    op(
        &world,
        mara,
        "message_send",
        json!({"conversationId": dm, "text": "the spare key is under the pot"}),
    )
    .await;
    drain_events(&world.state).await;
    let hers = brief(&world, lena, json!({"timeZone": "UTC"})).await;
    assert!(
        said(&hers)
            .iter()
            .any(|(why, _, reason)| why == "message" && reason == "the spare key is under the pot"),
        "{hers}"
    );
    let owners = brief(&world, &world.owner, json!({"timeZone": "UTC"})).await;
    assert_absent(&owners, &["spare key"]);
    let rooks = agent(&world, &world.agents["rook"], "daily_brief_get", json!({})).await;
    assert_absent(&rooks, &["spare key", "Sign the form", "Vault"]);
    // Kept to a space, a DM isn't in it.
    let work = brief(
        &world,
        lena,
        json!({"timeZone": "UTC", "spaceId": world.project("WORK")}),
    )
    .await;
    assert_absent(&work, &["spare key"]);
    world.finish().await;
}
