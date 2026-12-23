//! AWD-353: what the workspace says about itself stays true without anyone
//! tidying it. A mistake here costs silently: a page someone keeps archived
//! as if it were a report, a report about open work gone, a private page's
//! title told through "read this instead", a status read as today's when it
//! is weeks old, an update nobody approved, or a job that asks in a DM its
//! readers don't share.

use agent_workspace_server::docs::upkeep;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    awd340_doc_move::{id_of, ok, op, personal_space},
    support::{
        app::send,
        as_server_job, run_due_jobs,
        world::{Workspace, WorldBuilder},
    },
};

async fn entry(world: &Workspace, who: &str, space: &str, id: &str) -> Value {
    let tree = op(
        world,
        who,
        "doc_list",
        json!({ "spaceId": space, "deep": true }),
    )
    .await;
    ok(&tree)["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["id"] == json!(id))
        .cloned()
        .unwrap_or(Value::Null)
}

async fn page(world: &Workspace, who: &str, input: Value) -> String {
    id_of(&op(world, who, "page_create", input).await)
}

/// Makes a page look untouched for `days`.
async fn untouched(world: &Workspace, page: &str, days: i32) {
    sqlx::query(
        "UPDATE project_pages SET updated_at = now() - make_interval(days => $2) \
         WHERE id = $1::uuid",
    )
    .bind(page)
    .bind(days)
    .execute(world.pool())
    .await
    .expect("aged");
}

async fn archived(world: &Workspace, page: &str) -> bool {
    sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM project_pages WHERE id = $1::uuid")
        .bind(page)
        .fetch_one(world.pool())
        .await
        .expect("page")
}

#[tokio::test]
async fn a_report_files_itself_and_is_put_away_once() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("reports_filed")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let made = |title: &str, more: Value| {
        let mut input = json!({ "projectId": work, "title": title, "body": "What I found." });
        for (key, value) in more.as_object().expect("object") {
            input[key] = value.clone();
        }
        input
    };

    // A topic makes its folder once, whatever its case.
    let first = page(
        &world,
        "rook",
        made(
            "Search speed",
            json!({ "topic": "Research", "report": true }),
        ),
    )
    .await;
    let second = page(
        &world,
        "rook",
        made("Other tools", json!({ "topic": "the research" })),
    )
    .await;
    let folder = entry(&world, "rook", &work, &first).await["parentId"].clone();
    assert!(folder.is_string(), "{folder}");
    assert_eq!(
        entry(&world, "rook", &work, &second).await["parentId"],
        folder
    );
    // A report that names no topic goes where its title says; an ordinary
    // page stays where it was put.
    let titled = page(
        &world,
        "rook",
        made("Research into sign-in", json!({ "report": true })),
    )
    .await;
    assert_eq!(
        entry(&world, "rook", &work, &titled).await["parentId"],
        folder
    );
    let plain = page(&world, "rook", made("Research plan", json!({}))).await;
    assert!(entry(&world, "rook", &work, &plain).await["parentId"].is_null());
    assert_eq!(entry(&world, "rook", &work, &first).await["report"], true);
    assert!(entry(&world, "rook", &work, &second).await["report"].is_null());

    // A report about open work, one with a page inside it, one brought back
    // and a page that isn't a report all stay.
    let working = page(
        &world,
        "rook",
        made("About open work", json!({ "report": true })),
    )
    .await;
    let task = op(
        &world,
        "rook",
        "task_create",
        json!({ "projectId": work, "title": "Still open" }),
    )
    .await;
    let task = ok(&task)["taskId"].as_str().expect("a task").to_owned();
    sqlx::query(
        "INSERT INTO links (workspace_id, from_thing_id, to_thing_id, kind, origin) \
         VALUES ($3, $1::uuid, $2::uuid, 'relates_to', 'explicit')",
    )
    .bind(&working)
    .bind(&task)
    .bind(world.organization)
    .execute(world.pool())
    .await
    .expect("linked");
    let above = page(
        &world,
        "rook",
        made("With pages", json!({ "report": true })),
    )
    .await;
    page(
        &world,
        "rook",
        made("Inside", json!({ "parentPageId": above })),
    )
    .await;
    // Whoever wrote these is out of the project by the time they are old.
    let orphan = page(&world, "wren", made("Left", json!({ "report": true }))).await;
    let kept_by_rule = page(&world, "wren", made("Later", json!({ "report": true }))).await;
    sqlx::query(
        "UPDATE project_memberships SET enabled = false \
         WHERE project_id = $1::uuid AND actor_id = $2",
    )
    .bind(&work)
    .bind(world.agents["wren"].actor)
    .execute(world.pool())
    .await
    .expect("out of the project");
    for id in [&first, &second, &titled, &plain, &working, &above, &orphan] {
        untouched(&world, id, 31).await;
    }
    // Someone read this one lately and found it right.
    ok(&op(
        &world,
        "rook",
        "doc_upkeep_set",
        json!({ "id": titled, "mark": "still_right" }),
    )
    .await);
    as_server_job(upkeep::put_away(world.pool()))
        .await
        .expect("put away");
    assert!(archived(&world, &first).await, "an old report");
    for (id, why) in [
        (&second, "not a report"),
        (&titled, "found right"),
        (&plain, "not a report"),
        (&working, "about open work"),
        (&above, "holds a page"),
        (&orphan, "nobody left to archive it as"),
    ] {
        assert!(!archived(&world, id).await, "{why}");
    }
    let tree = op(&world, "owner", "doc_list", json!({ "spaceId": work })).await;
    assert_eq!(ok(&tree)["putAway"][0]["id"], json!(first), "{tree}");
    assert_eq!(ok(&tree)["reportsKeptDays"], 30);

    // Brought back, it isn't put away again.
    let version =
        sqlx::query_scalar::<_, i64>("SELECT version FROM project_pages WHERE id = $1::uuid")
            .bind(&first)
            .fetch_one(world.pool())
            .await
            .expect("version");
    op(
        &world,
        "rook",
        "page_update",
        json!({ "projectId": work, "pageId": first, "expectedVersion": version, "archived": false }),
    )
    .await;
    assert!(!archived(&world, &first).await, "brought back");
    untouched(&world, &first, 400).await;
    // A space that keeps reports for good loses none.
    ok(&op(
        &world,
        "owner",
        "doc_settings_set",
        json!({ "spaceId": work, "reportsKeptDays": null }),
    )
    .await);
    untouched(&world, &titled, 400).await;
    sqlx::query("UPDATE doc_upkeep SET checked_at = now() - interval '400 days' WHERE checked_at IS NOT NULL")
        .execute(world.pool())
        .await
        .expect("aged");
    as_server_job(upkeep::put_away(world.pool()))
        .await
        .expect("put away");
    assert!(!archived(&world, &titled).await, "kept for good");
    ok(&op(
        &world,
        "owner",
        "doc_settings_set",
        json!({ "spaceId": work, "reportsKeptDays": 7 }),
    )
    .await);
    as_server_job(upkeep::put_away(world.pool()))
        .await
        .expect("put away");
    assert!(archived(&world, &titled).await);
    // Whoever chose how long reports are kept stands in for one who left.
    untouched(&world, &kept_by_rule, 400).await;
    as_server_job(upkeep::put_away(world.pool()))
        .await
        .expect("put away");
    assert!(archived(&world, &kept_by_rule).await);
    assert!(!archived(&world, &first).await, "only once");
    // How long they are kept is for whoever runs the space.
    let refused = op(
        &world,
        "rook",
        "doc_settings_set",
        json!({ "spaceId": work, "reportsKeptDays": 7 }),
    )
    .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    world.finish().await;
}

#[tokio::test]
async fn a_document_says_when_it_is_out_of_date() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vic", "viewer")
        .build("docs_out_of_date")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let new = |title: &str| json!({ "projectId": work, "title": title, "body": "Text." });
    let old = page(&world, "owner", new("Old plan")).await;
    let better = page(&world, "owner", new("New plan")).await;
    let why = async |who: &str, id: &str| entry(&world, who, &work, id).await["outOfDate"].clone();
    assert!(why("lena", &old).await.is_null());
    untouched(&world, &old, 121).await;
    assert_eq!(why("lena", &old).await, "unchecked");
    let mark = async |who: &str, id: &str, more: Value| {
        let mut input = json!({ "id": id });
        for (key, value) in more.as_object().expect("object") {
            input[key] = value.clone();
        }
        op(&world, who, "doc_upkeep_set", input).await
    };
    // Reading isn't enough to say so.
    let refused = mark("vic", &old, json!({ "mark": "still_right" })).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    ok(&mark("lena", &old, json!({ "mark": "still_right" })).await);
    assert!(why("lena", &old).await.is_null());

    // Replaced, it points at the other one, for whoever sees that one.
    let marked = mark(
        "owner",
        &old,
        json!({ "mark": "out_of_date", "replacedBy": better }),
    )
    .await;
    assert_eq!(ok(&marked)["replacedBy"]["title"], "New plan", "{marked}");
    assert_eq!(why("lena", &old).await, "replaced");
    ok(&op(
        &world,
        "owner",
        "doc_access_set",
        json!({ "id": better, "restricted": true }),
    )
    .await);
    let read = op(&world, "lena", "page_get", json!({ "pageId": old })).await;
    assert!(read.to_string().contains("replaced"), "{read}");
    assert!(!read.to_string().contains("New plan"), "{read}");
    // One can't be pointed at a document the caller can't see.
    let refused = mark(
        "lena",
        &old,
        json!({ "mark": "out_of_date", "replacedBy": better }),
    )
    .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let loop_to_itself = mark(
        "owner",
        &old,
        json!({ "mark": "out_of_date", "replacedBy": old }),
    )
    .await;
    assert_ne!(loop_to_itself["outcome"], "ok", "{loop_to_itself}");
    ok(&mark("lena", &old, json!({ "mark": "still_right" })).await);
    assert!(why("lena", &old).await.is_null());

    // Marked wrong, an edit answers it.
    ok(&mark("owner", &better, json!({ "mark": "out_of_date" })).await);
    assert_eq!(why("owner", &better).await, "marked");
    sqlx::query(
        "UPDATE project_pages SET updated_at = now() + interval '1 second' WHERE id = $1::uuid",
    )
    .bind(&better)
    .execute(world.pool())
    .await
    .expect("edited");
    assert!(why("owner", &better).await.is_null());

    // What is known about it goes along when it moves.
    ok(&mark("owner", &better, json!({ "mark": "report" })).await);
    let mine = personal_space(&world, "owner").await;
    ok(&op(
        &world,
        "owner",
        "doc_move",
        json!({ "id": better, "toSpaceId": mine }),
    )
    .await);
    assert_eq!(entry(&world, "owner", &mine, &better).await["report"], true);
    let space: String =
        sqlx::query_scalar("SELECT space_id::text FROM doc_upkeep WHERE thing_id = $1::uuid")
            .bind(&better)
            .fetch_one(world.pool())
            .await
            .expect("upkeep");
    assert_eq!(space, mine);
    world.finish().await;
}

#[tokio::test]
async fn an_old_status_says_so_and_an_offer_waits_for_a_person() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .person("vic", "viewer")
        .build("old_status")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let status = async |who: &str| {
        ok(&op(&world, who, "space_status_get", json!({ "spaceId": work })).await).clone()
    };
    ok(&op(
        &world,
        "owner",
        "channel_create",
        json!({ "projectId": work, "name": "updates" }),
    )
    .await);
    ok(&op(
        &world,
        "owner",
        "space_status_update_create",
        json!({ "spaceId": work, "health": "on_track", "text": "All good." }),
    )
    .await);
    let fresh = status("owner").await;
    assert!(fresh["old"].is_null(), "{fresh}");
    sqlx::query("UPDATE space_statuses SET health_at = now() - interval '20 days'")
        .execute(world.pool())
        .await
        .expect("aged");
    assert_eq!(status("vic").await["old"], true);
    // A new target date says nothing about how it's going.
    ok(&op(
        &world,
        "owner",
        "space_status_set",
        json!({ "spaceId": work, "targetDate": "2027-02-01" }),
    )
    .await);
    assert_eq!(status("owner").await["old"], true);

    for text in ["First try.", "Two things slipped."] {
        op(
            &world,
            "rook",
            "space_status_update_propose",
            json!({ "spaceId": work, "health": "at_risk", "text": text }),
        )
        .await;
    }
    let offered = status("owner").await;
    assert_eq!(offered["offer"]["text"], "Two things slipped.", "{offered}");
    assert_eq!(offered["health"], "on_track", "an offer changes nothing");
    assert_eq!(offered["old"], true);
    assert!(status("vic").await["offer"].is_null(), "not theirs to post");
    // Posting any update settles it.
    ok(&op(
        &world,
        "owner",
        "space_status_update_create",
        json!({ "spaceId": work, "health": "at_risk", "text": "Two things slipped, one is back." }),
    )
    .await);
    let posted = status("owner").await;
    assert!(
        posted["offer"].is_null() && posted["old"].is_null(),
        "{posted}"
    );
    assert_eq!(posted["health"], "at_risk");
    op(
        &world,
        "rook",
        "space_status_update_propose",
        json!({ "spaceId": work, "health": "off_track", "text": "No." }),
    )
    .await;
    let declined = op(
        &world,
        "owner",
        "space_status_update_cancel",
        json!({ "spaceId": work }),
    )
    .await;
    assert_eq!(ok(&declined)["declined"], true);
    let after = status("owner").await;
    assert!(
        after["offer"].is_null() && after["health"] == "at_risk",
        "{after}"
    );
    world.finish().await;
}

/// The standing jobs `who` sees.
async fn jobs(world: &Workspace, who: &str) -> Vec<Value> {
    let answer = op(world, who, "automation_job_list", json!({})).await;
    ok(&answer)["jobs"].as_array().expect("jobs").clone()
}

#[tokio::test]
async fn a_standing_job_asks_in_a_dm_only_from_your_own_space() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("standing_jobs")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;
    let rook = world.agents["rook"].actor;
    let (status, dm) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": rook }),
        ),
    )
    .await;
    assert!(status.is_success(), "{dm}");
    let dm = dm["conversation"]["id"].as_str().expect("a DM").to_owned();
    let morning = |space: &str, conversation: &str| {
        json!({
            "projectId": space,
            "name": "What changed",
            "trigger": { "kind": "schedule", "frequency": "daily", "every": 1,
                         "time": "08:00", "timezone": "UTC" },
            "actions": [{ "kind": "ask_agent", "accountId": rook,
                          "conversationId": conversation, "prompt": "What changed since yesterday?" }],
        })
    };
    // From a project, whose rules every member reads, a DM stays closed.
    let refused = op(&world, "owner", "automation_create", morning(&work, &dm)).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let made = op(&world, "owner", "automation_create", morning(&mine, &dm)).await;
    let job = id_of(&made);
    // Someone who isn't in the DM can't ask there from their own space.
    let hers = personal_space(&world, "lena").await;
    let refused = op(&world, "lena", "automation_create", morning(&hers, &dm)).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");

    let listed = jobs(&world, "owner").await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["state"], "new");
    assert_eq!(listed[0]["space"]["yours"], true);
    assert_eq!(listed[0]["conversation"]["kind"], "dm");
    assert!(
        jobs(&world, "lena").await.is_empty(),
        "it is the owner's own"
    );

    // It runs, and the page follows the answer.
    sqlx::query(
        "UPDATE automation_rules SET next_run_at = now() - interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(&job)
    .execute(world.pool())
    .await
    .expect("due");
    agent_workspace_server::jobs::ensure_recurring(
        world.pool(),
        &agent_workspace_server::jobs::default_registry(),
    )
    .await
    .expect("recurring jobs");
    sqlx::query(
        "UPDATE background_jobs SET run_at = now() WHERE kind = 'automations.schedule_sweep'",
    )
    .execute(world.pool())
    .await
    .expect("sweep due");
    run_due_jobs(&world.state).await;
    run_due_jobs(&world.state).await;
    let ran = jobs(&world, "owner").await;
    assert_eq!(ran[0]["state"], "working", "{ran:?}");
    let message: Uuid = ran[0]["lastRun"]["messageId"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("asked in {ran:?}"));
    let sent =
        sqlx::query_scalar::<_, String>("SELECT conversation_id::text FROM messages WHERE id = $1")
            .bind(message)
            .fetch_one(world.pool())
            .await
            .expect("message");
    assert_eq!(sent, dm);
    sqlx::query(
        "UPDATE reply_requests SET status = 'released', lease_expires_at = NULL, \
         reason = 'No access.' WHERE message_id = $1",
    )
    .bind(message)
    .execute(world.pool())
    .await
    .expect("handed back");
    let failed = jobs(&world, "owner").await;
    assert_eq!(failed[0]["state"], "failed", "{failed:?}");
    assert!(
        failed[0]["problem"]
            .as_str()
            .is_some_and(|why| why.contains("No access.")),
        "{failed:?}"
    );
    world.finish().await;
}
