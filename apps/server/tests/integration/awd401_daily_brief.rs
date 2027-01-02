//! The daily brief (AWD-401) reads across everything that is yours, so what
//! would be silent is what it says: a DM, a private channel or a task told
//! to someone who can't open it, a title named as waiting from a space the
//! reader isn't in, or somebody else's work called theirs.

use agent_workspace_server::{
    access::tokens::{self, ScopedTokenRequest},
    db::scoped_tx,
    tenancy::{Tenancy, scoped},
};
use axum::http::StatusCode;
use chrono::{Days, NaiveDate, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{initialize, send, tool},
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

/// The brief is off until a workspace's layout turns it on.
async fn turn_on(world: &Workspace) {
    op(
        world,
        &world.owner,
        "layout_update",
        json!({"projectId": "workspace", "wholeWorkspace": true,
               "preset": "software_team", "show": {"home.brief": true}}),
    )
    .await;
}

/// `who` asks for an answer from `to`, in the place `input` names.
async fn question(world: &Workspace, who: &Agent, to: Uuid, title: &str, mut input: Value) {
    input["title"] = json!(title);
    input["options"] = json!([{"id": "yes", "label": "Yes"}]);
    input["audience"] = json!({"accounts": [to]});
    agent(world, who, "request_create", input).await;
}

/// The brief as `account` reads it with a token of its own, made for
/// `asked_by` when somebody asked it to.
async fn brief_by_token(world: &Workspace, account: Uuid, asked_by: Option<Uuid>) -> Value {
    let request = ScopedTokenRequest {
        account_id: account,
        workspace_id: world.organization,
        home_space: world.project("WORK").parse().expect("space"),
        permissions: None,
        spaces: None,
        minutes: 30,
        requested_by: asked_by,
        run: None,
        credential_id: None,
        scopes: None,
    };
    let scope = Tenancy::Workspace {
        account: Some(account),
        workspace: world.organization,
    };
    let token = scoped(scope, async {
        let mut transaction = scoped_tx(world.pool()).await.expect("transaction");
        let issued = tokens::issue_scoped(&mut transaction, request)
            .await
            .expect("issue");
        transaction.commit().await.expect("commit");
        issued.token
    })
    .await;
    let session = initialize(&world.app, &token).await.expect("session");
    let answer = tool(&world.app, &token, &session, "daily_brief_get", json!({})).await;
    assert_eq!(answer["outcome"], "ok", "{answer}");
    answer["value"].clone()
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

    // Off until somebody turns it on, for people and agents alike.
    let rook = &world.agents["rook"];
    let ask = || {
        tool(
            &world.app,
            &rook.token,
            &rook.session,
            "daily_brief_get",
            json!({}),
        )
    };
    let (status, off) = lena
        .browser
        .op_in(&world.app, world.organization, "daily_brief_get", json!({}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{off}");
    assert_eq!(ask().await["outcome"], "permission_denied");
    turn_on(&world).await;
    assert_eq!(ask().await["outcome"], "ok");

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
    turn_on(&world).await;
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
    turn_on(&world).await;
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

/// An agent held to its requester is shared by everyone who can ask it: it
/// says only what the one asking could read.
#[tokio::test]
async fn a_held_agents_brief_says_only_what_its_asker_could_read() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SECRET")
        .person("lena", "member")
        .person("vic", "member")
        .agent("rook", "member")
        .agent("asker", "member")
        .private_group("trio", &["lena", "rook", "asker"])
        .build("awd401_held")
        .await
    else {
        return;
    };
    turn_on(&world).await;
    let rook = world.agents["rook"].actor;
    let vic = world.people["vic"].actor;
    let asker = &world.agents["asker"];
    leave(&world, "SECRET", vic).await;
    for (title, place) in [
        (
            "Zebra in the group?",
            json!({"conversationId": world.conversations["trio"]}),
        ),
        (
            "Yak in the secret space?",
            json!({"spaceId": world.project("SECRET")}),
        ),
        (
            "Xerus for the agent only?",
            json!({"spaceId": world.project("WORK")}),
        ),
        ("Open question?", json!({"spaceId": world.project("WORK")})),
    ] {
        question(&world, asker, rook, title, place).await;
    }
    // As a suggestion about a private opportunity is.
    sqlx::query("UPDATE requests SET only_addressed = true WHERE title LIKE 'Xerus%'")
        .execute(world.pool())
        .await
        .expect("only those named");
    drain_events(&world.state).await;
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id IN \
         (SELECT role_id FROM project_memberships WHERE actor_id = $1)",
    )
    .bind(rook)
    .execute(world.pool())
    .await
    .expect("held");

    // Unread, and then read but still unanswered.
    for when in ["unread", "read"] {
        // By itself it is told of all four, so the next answer means something.
        let own = brief_by_token(&world, rook, None).await;
        assert_eq!(own["from"]["notifications"], 4, "{when}: {own}");
        let asked = brief_by_token(&world, rook, Some(vic)).await;
        assert_absent(&asked, &["Zebra", "Yak", "Xerus", "trio"]);
        assert_eq!(
            said(&asked),
            vec![line(
                "waiting",
                "Open question?",
                "asker is waiting for your answer"
            )],
            "{when}: {asked}"
        );
        assert_eq!(asked["from"]["notifications"], 1, "{when}: {asked}");
        assert!(
            asked["from"]["spaces"].as_u64() < own["from"]["spaces"].as_u64(),
            "{when}: {asked}"
        );
        read_everything(&world).await;
    }
    world.finish().await;
}

async fn read_everything(world: &Workspace) {
    sqlx::query("UPDATE notifications SET read_at = now() WHERE read_at IS NULL")
        .execute(world.pool())
        .await
        .expect("read");
}

/// A token for one workspace says nothing of a group kept in another, as
/// its inbox doesn't.
#[tokio::test]
async fn a_tokens_brief_leaves_out_what_another_workspace_keeps() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("asker", "member")
        .private_group("trio", &["rook", "asker"])
        .build("awd401_kept")
        .await
    else {
        return;
    };
    turn_on(&world).await;
    let rook = world.agents["rook"].actor;
    let asker = &world.agents["asker"];
    let group: Uuid = world.conversations["trio"].parse().expect("group");
    question(
        &world,
        asker,
        rook,
        "Zebra secret?",
        json!({"conversationId": group}),
    )
    .await;
    drain_events(&world.state).await;
    let before = brief_by_token(&world, rook, None).await;
    assert_eq!(said(&before).len(), 1, "{before}");

    let second = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Second', $2)")
        .bind(second)
        .bind(format!("second-{}", second.simple()))
        .execute(world.pool())
        .await
        .expect("workspace");
    for who in [rook, asker.actor] {
        sqlx::query(
            "INSERT INTO organization_memberships (organization_id, actor_id, role, enabled) \
             VALUES ($1, $2, 'member', true)",
        )
        .bind(second)
        .bind(who)
        .execute(world.pool())
        .await
        .expect("member");
    }
    sqlx::query("UPDATE conversations SET kept = true, workspace_id = $1 WHERE id = $2")
        .bind(second)
        .bind(group)
        .execute(world.pool())
        .await
        .expect("kept");
    for when in ["unread", "read"] {
        let after = brief_by_token(&world, rook, None).await;
        assert_absent(&after, &["Zebra"]);
        assert_eq!(after["from"]["notifications"], 0, "{when}: {after}");
        read_everything(&world).await;
    }
    world.finish().await;
}

/// However much news is unread, who waits for an answer is still said.
#[tokio::test]
async fn a_busy_inbox_hides_no_question() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("awd401_busy")
        .await
    else {
        return;
    };
    turn_on(&world).await;
    let lena = &world.people["lena"];
    let work = json!({"spaceId": world.project("WORK")});
    question(
        &world,
        &world.agents["rook"],
        lena.actor,
        "Still waiting?",
        work,
    )
    .await;
    drain_events(&world.state).await;
    // News, and then more of what needs her than the brief reads.
    for (kind, count) in [("run_completed", 101), ("checks_failed", 350)] {
        sqlx::query(
            r#"
            INSERT INTO notifications (id, project_id, recipient_actor_id, kind, subject_kind,
                                       subject_id, actor_id, detail, group_key)
            SELECT gen_random_uuid(), n.project_id, n.recipient_actor_id, $2, 'project',
                   gen_random_uuid(), n.actor_id, '{}'::jsonb, $2 || i
            FROM notifications n, generate_series(1, $3) i
            WHERE n.recipient_actor_id = $1 AND n.kind = 'request_raised'
            "#,
        )
        .bind(lena.actor)
        .bind(kind)
        .bind(count)
        .execute(world.pool())
        .await
        .expect("notices");
        let busy = brief(&world, lena, json!({"timeZone": "UTC"})).await;
        assert_eq!(said(&busy)[0].1, "Still waiting?", "{kind}: {busy}");
    }
    world.finish().await;
}

/// More briefs at once than the pool has connections: none holds one while
/// it waits for another.
#[tokio::test]
async fn many_briefs_at_once_all_answer() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd401_many")
        .await
    else {
        return;
    };
    turn_on(&world).await;
    let lena = &world.people["lena"];
    let many = world.pool().options().get_max_connections() * 4;
    let calls = (0..many).map(|_| {
        lena.browser
            .op_in(&world.app, world.organization, "daily_brief_get", json!({}))
    });
    for (status, answer) in futures_util::future::join_all(calls).await {
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    world.finish().await;
}
