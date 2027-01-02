//! Knowledge: the notes an account keeps about itself are as private as a
//! DM. A person's notes are read by that person and the accounts they let
//! in, never by an owner or admin of the workspace; an agent's notes by the
//! agent, the person who owns it (if a person does), and whoever it lets in. The person sees,
//! corrects and forgets every note, and a forgotten note leaves no row.
//! The row rules hold the same line under any query run for an account.

use std::io::Read;

use agent_workspace_server::{
    access,
    ops::{self, DispatchRequest, Edge, Unkeyed},
    policy::{ActorKind, AgentLimits, Permission, PermissionSet},
};
use axum::body::to_bytes;
use serde_json::{Value, json};
use sqlx::{Executor, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{
    app::send,
    callers::{Agent, Call, Caller, assert_absent, drain_events},
    db::{MIGRATOR, db_before, row_rules_role},
    world::{Workspace, WorldBuilder},
};

async fn as_person(world: &Workspace, who: &str, op: &str, input: Value) -> Value {
    let browser = if who == "owner" {
        &world.owner.browser
    } else {
        &world.people[who].browser
    };
    let (_, body) = browser
        .op_in(&world.app, world.organization, op, input)
        .await;
    body
}

/// A call from `caller` as it stands, whatever its connection is held to.
async fn as_caller(
    world: &Workspace,
    caller: access::Caller,
    op: &'static str,
    input: Value,
) -> Value {
    super::support::as_member(caller.account_id, async {
        ops::dispatch(
            &world.state,
            DispatchRequest {
                caller,
                edge: Edge::Job {
                    job_id: Uuid::now_v7(),
                    source: "test",
                },
                trace_id: None,
                workspace: Some(world.organization),
                on_screen: None,
                request_id: Some(Uuid::now_v7().to_string()),
                unkeyed: Unkeyed::RunOnce,
                preview: false,
                defer_long: false,
            },
            op,
            input,
        )
        .await
        .body
    })
    .await
}

async fn as_agent(world: &Workspace, agent: &Agent, op: &'static str, input: Value) -> Value {
    let (_, body) = agent
        .call(
            &world.app,
            Call::Tool {
                name: op,
                arguments: input,
            },
        )
        .await;
    body
}

/// The value of a call that went through, or a failure naming what came
/// back instead. A person's `op_in` answers the value alone; a tool its
/// envelope.
fn ok(body: Value) -> Value {
    match body.get("outcome").and_then(Value::as_str) {
        Some("ok") => body["value"].clone(),
        Some(other) => panic!("expected the call to go through, got {other}: {body}"),
        None => body,
    }
}

fn refused(body: &Value) -> bool {
    body.get("outcome")
        .and_then(Value::as_str)
        .is_some_and(|outcome| outcome != "ok")
}

fn topics(list: &Value) -> Vec<String> {
    list["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .map(|note| note["topic"].as_str().expect("topic").to_owned())
        .collect()
}

#[tokio::test]
async fn a_persons_notes_open_only_to_them_and_who_they_let_in() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("knowledge_personal")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor.to_string();
    let rook = &world.agents["rook"];
    let secret = format!("zqsecret{}", &Uuid::now_v7().simple().to_string()[20..]);

    // Lena writes a note about herself.
    let note = ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Allergies", "body": format!("Peanuts. {secret}")}),
    )
    .await);
    let note_id = note["id"].as_str().expect("note id").to_owned();
    assert_eq!(note["version"], 1);
    let own = ok(as_person(&world, "lena", "knowledge_list", json!({})).await);
    assert_eq!(topics(&own), ["Allergies"]);
    // What a change tells carries ids, never the note's words, and goes to
    // Lena alone.
    let told = sqlx::query_as::<_, (String, Option<Uuid>, String)>(
        "SELECT audience, audience_account_id, payload::text FROM ( \
             SELECT audience, audience_account_id, payload, type FROM events \
             UNION ALL SELECT audience, audience_account_id, payload, type FROM event_staging) logged \
         WHERE type = 'knowledge.changed'",
    )
    .fetch_all(world.pool())
    .await
    .expect("events");
    assert!(!told.is_empty(), "a saved note tells its owner");
    for (audience, account, payload) in &told {
        assert_eq!(audience, "account");
        assert_eq!(*account, Some(world.people["lena"].actor));
        assert!(!payload.contains(&secret), "{payload}");
    }
    assert_eq!(own["canWrite"], true);

    // Nobody else reads it: not the workspace's owner, not another member,
    // not an agent, whatever they ask for.
    for who in ["owner", "mara"] {
        let body = as_person(&world, who, "knowledge_list", json!({"about": lena})).await;
        assert!(refused(&body), "{who} read Lena's notes: {body}");
        assert_absent(&body, &[&secret, &note_id]);
        let body = as_person(
            &world,
            who,
            "knowledge_save",
            json!({"about": lena, "noteId": note_id, "topic": "x", "body": "y"}),
        )
        .await;
        assert!(refused(&body), "{who} changed Lena's note: {body}");
        let body = as_person(
            &world,
            who,
            "knowledge_forget",
            json!({"about": lena, "noteId": note_id}),
        )
        .await;
        assert!(refused(&body), "{who} forgot Lena's note: {body}");
        let theirs = ok(as_person(&world, who, "knowledge_list", json!({})).await);
        assert_absent(&theirs, &[&secret, &note_id]);
    }
    let body = as_agent(&world, rook, "knowledge_list", json!({"about": lena})).await;
    assert!(refused(&body), "the agent read Lena's notes: {body}");
    assert_absent(&body, &[&secret, &note_id]);

    // Lena lets the agent read: it reads, and still can't write.
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor.to_string(), "access": "read"}),
    )
    .await);
    let read = ok(as_agent(&world, rook, "knowledge_list", json!({"about": lena})).await);
    assert_eq!(topics(&read), ["Allergies"]);
    assert_eq!(read["canWrite"], false);
    assert!(read.get("readers").is_none_or(Value::is_null), "{read}");
    let mine = ok(as_agent(&world, rook, "knowledge_list", json!({})).await);
    assert!(
        mine["alsoOpen"]
            .as_array()
            .expect("alsoOpen")
            .iter()
            .any(|account| account["id"] == lena.as_str()),
        "{mine}"
    );
    let body = as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"about": lena, "topic": "Coffee", "body": "Oat milk"}),
    )
    .await;
    assert!(refused(&body), "a reader wrote: {body}");
    // Mara still can't, and nobody but Lena manages who reads.
    let body = as_person(&world, "mara", "knowledge_list", json!({"about": lena})).await;
    assert!(refused(&body), "{body}");
    let body = as_agent(
        &world,
        rook,
        "knowledge_reader_set",
        json!({"about": lena, "readerId": world.people["mara"].actor.to_string(), "access": "read"}),
    )
    .await;
    assert!(refused(&body), "a reader let someone else in: {body}");

    // Lena lets it write: it adds a note, which Lena sees as its.
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor.to_string(), "access": "write"}),
    )
    .await);
    let added = ok(as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"about": lena, "topic": "Coffee", "body": "Oat milk", "source": "said in chat"}),
    )
    .await);
    let own = ok(as_person(&world, "lena", "knowledge_list", json!({"query": "oat"})).await);
    assert_eq!(topics(&own), ["Coffee"]);
    assert_eq!(own["notes"][0]["updatedBy"]["id"], rook.actor.to_string());

    // Lena corrects it (a stale version is refused) and forgets the other.
    let stale = as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"noteId": added["id"], "expectedVersion": 7, "topic": "Coffee", "body": "Black"}),
    )
    .await;
    assert!(refused(&stale), "{stale}");
    let corrected = ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"noteId": added["id"], "expectedVersion": 1, "topic": "Coffee", "body": "Black"}),
    )
    .await);
    assert_eq!(corrected["version"], 2);
    let own = ok(as_person(&world, "lena", "knowledge_list", json!({"query": "coffee"})).await);
    assert_eq!(own["notes"][0]["body"], "Black");
    let forgot = ok(as_person(
        &world,
        "lena",
        "knowledge_forget",
        json!({"noteId": note_id}),
    )
    .await);
    assert_eq!(forgot["forgotten"], 1);
    let left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM knowledge_notes WHERE id = $1::uuid OR body LIKE '%' || $2 || '%'",
    )
    .bind(&note_id)
    .bind(&secret)
    .fetch_one(world.pool())
    .await
    .expect("count forgotten");
    assert_eq!(left, 0, "a forgotten note left a row");

    // Lena shuts the agent out again.
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor.to_string(), "access": "none"}),
    )
    .await);
    let body = as_agent(&world, rook, "knowledge_list", json!({"about": lena})).await;
    assert!(refused(&body), "a removed reader still reads: {body}");

    // Forgetting everything leaves nothing.
    let gone = ok(as_person(
        &world,
        "lena",
        "knowledge_forget",
        json!({"everything": true}),
    )
    .await);
    assert_eq!(gone["forgotten"], 1);
    let own = ok(as_person(&world, "lena", "knowledge_list", json!({})).await);
    assert!(topics(&own).is_empty());
    world.finish().await;
}

#[tokio::test]
async fn an_agents_notes_open_to_it_and_its_owner_only() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "admin")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("knowledge_agent")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let wren = &world.agents["wren"];
    let rook_id = rook.actor.to_string();
    // The workspace's owner owns rook; wren belongs to the workspace.
    sqlx::query("UPDATE actors SET owner_account_id = $2, owner_workspace_id = NULL WHERE id = $1")
        .bind(rook.actor)
        .bind(world.owner.actor)
        .execute(world.pool())
        .await
        .expect("give rook an owner");

    let note = ok(as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"topic": "Deploys", "body": "Friday deploys go badly here."}),
    )
    .await);
    let own = ok(as_agent(&world, rook, "knowledge_list", json!({})).await);
    assert_eq!(topics(&own), ["Deploys"]);

    // The person who made the agent owns it: they read and correct its notes.
    let owned = ok(as_person(&world, "owner", "knowledge_list", json!({"about": rook_id})).await);
    assert_eq!(topics(&owned), ["Deploys"]);
    assert_eq!(owned["canWrite"], true);
    let corrected = ok(as_person(
        &world,
        "owner",
        "knowledge_save",
        json!({"about": rook_id, "noteId": note["id"], "topic": "Deploys", "body": "Avoid Fridays."}),
    )
    .await);
    assert_eq!(corrected["version"], 2);

    // An admin who doesn't own it, and another agent, don't.
    let body = as_person(&world, "lena", "knowledge_list", json!({"about": rook_id})).await;
    assert!(refused(&body), "an admin read an agent's notes: {body}");
    let body = as_agent(&world, wren, "knowledge_list", json!({"about": rook_id})).await;
    assert!(refused(&body), "another agent read its notes: {body}");

    // An agent the workspace owns has nobody's notes but its own: no owner
    // or admin of the workspace reads them.
    ok(as_agent(
        &world,
        wren,
        "knowledge_save",
        json!({"topic": "Queue", "body": "Retry twice."}),
    )
    .await);
    let wren_id = wren.actor.to_string();
    for who in ["owner", "lena"] {
        let body = as_person(&world, who, "knowledge_list", json!({"about": wren_id})).await;
        assert!(
            refused(&body),
            "{who} read a workspace agent's notes: {body}"
        );
    }

    // The agent's owner can let someone in, like the agent itself.
    ok(as_person(
        &world,
        "owner",
        "knowledge_reader_set",
        json!({"about": rook_id, "readerId": wren.actor.to_string(), "access": "read"}),
    )
    .await);
    let read = ok(as_agent(&world, wren, "knowledge_list", json!({"about": rook_id})).await);
    assert_eq!(topics(&read), ["Deploys"]);
    world.finish().await;
}

#[tokio::test]
async fn row_rules_hide_notes_from_any_query_for_another_account() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .build("knowledge_rows")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let schema = sqlx::query_scalar::<_, String>("SELECT current_schema()::text")
        .fetch_one(pool)
        .await
        .expect("schema");
    let Some(role) = row_rules_role(pool, &schema).await else {
        return;
    };
    ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Private"}),
    )
    .await);
    let lena = world.people["lena"].actor;
    let mara = world.people["mara"].actor;
    let owner = world.owner.actor;
    let seen = async |viewer: Uuid| {
        let mut transaction = pool.begin().await.expect("begin");
        sqlx::query(&format!("SET LOCAL ROLE {role}"))
            .execute(&mut *transaction)
            .await
            .expect("role");
        sqlx::query("SET LOCAL app.tenancy_strict = 'on'")
            .execute(&mut *transaction)
            .await
            .expect("strict");
        sqlx::query("SELECT set_config('app.tenancy', $1, true)")
            .bind(format!("w:{viewer}|{}", world.organization))
            .execute(&mut *transaction)
            .await
            .expect("scope");
        let notes = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM knowledge_notes")
            .fetch_one(&mut *transaction)
            .await
            .expect("count");
        // Nor can a write made for someone else land in Lena's notes.
        let wrote = sqlx::query(
            "INSERT INTO knowledge_notes (id, workspace_id, owner_id, topic, body) \
             VALUES (gen_random_uuid(), $1, $2, 'Planted', 'x')",
        )
        .bind(world.organization)
        .bind(lena)
        .execute(&mut *transaction)
        .await
        .is_ok();
        transaction.rollback().await.expect("rollback");
        (notes, wrote)
    };
    assert_eq!(seen(lena).await, (1, true));
    assert_eq!(seen(mara).await, (0, false));
    assert_eq!(seen(owner).await, (0, false));

    // Switched off in the workspace, Lena reads nothing either.
    sqlx::query(
        "UPDATE organization_memberships SET enabled = false \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(lena)
    .execute(pool)
    .await
    .expect("switch off");
    assert_eq!(seen(lena).await.0, 0);
    world.finish().await;
}

/// Every table of the database that holds `words` anywhere, in text or in
/// bytes: where a note's words really are, whatever the code says.
async fn tables_holding(pool: &PgPool, words: &str) -> Vec<String> {
    let tables = sqlx::query_scalar::<_, String>(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = current_schema() ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("tables");
    assert!(tables.len() > 100, "the whole database: {tables:?}");
    let mut holding = Vec::new();
    for table in tables {
        let holds = sqlx::query_scalar::<_, bool>(&format!(
            "SELECT EXISTS (SELECT 1 FROM \"{table}\" held \
             WHERE held::text ILIKE '%' || $1 || '%' \
                OR held::text ILIKE '%' || encode(convert_to($1, 'UTF8'), 'hex') || '%')"
        ))
        .bind(words)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| panic!("read {table}: {error}"));
        if holds {
            holding.push(table);
        }
    }
    holding
}

/// What an admin can set up or ask for never shows a note's words: a guard
/// that holds every change for their review, search, the event feed, the
/// activity and audit logs, an export. The words are in one table while the
/// note is kept, and in none once it is forgotten.
#[tokio::test]
async fn nothing_an_admin_sets_up_or_asks_for_shows_a_note() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "admin")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("knowledge_admin_paths")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let wren = &world.agents["wren"];
    let secret = format!("zqsecret{}", &Uuid::now_v7().simple().to_string()[20..]);
    // The workspace's owner has every change held for their review, and
    // stops any that says the word.
    let guard = ok(as_person(
        &world,
        "owner",
        "guard_set",
        json!({"name": "Show me everything", "action": "review",
               "reviewers": [world.owner.actor, world.people["mara"].actor]}),
    )
    .await);
    assert!(guard["guard"]["id"].is_string(), "{guard}");

    // Lena writes, corrects and lets an agent write, and nobody is asked.
    let note = ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": format!("Health {secret}"), "body": format!("Private. {secret}"),
               "source": format!("told me {secret}")}),
    )
    .await);
    assert!(
        note["id"].is_string(),
        "a guard held a private note: {note}"
    );
    assert_absent(&note, &[&secret]);
    let corrected = ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"noteId": note["id"], "expectedVersion": 1,
               "topic": "Health", "body": format!("Still private. {secret}")}),
    )
    .await);
    assert_eq!(corrected["version"], 2);
    let let_in = ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor.to_string(), "access": "write"}),
    )
    .await);
    assert!(let_in["readers"].is_array(), "{let_in}");
    let added = ok(as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"about": world.people["lena"].actor.to_string(), "topic": "Coffee",
               "body": format!("Oat milk {secret}"), "clientRequestId": "rook-note-1"}),
    )
    .await);
    assert!(added["id"].is_string(), "{added}");
    drain_events(&world.state).await;

    // Its words are in the notes table and nowhere else: not in a review
    // request, a kept answer, an event, an audit row, a job or an index.
    assert_eq!(
        tables_holding(world.pool(), &secret).await,
        ["knowledge_notes"]
    );

    // Nobody else finds them by looking.
    for (op, input) in [
        ("workspace_search", json!({"query": secret})),
        ("quick_search", json!({"query": secret})),
        ("event_list", json!({})),
        ("activity_list", json!({})),
        ("inbox_list", json!({})),
        ("people_search", json!({"query": "lena"})),
    ] {
        for who in ["owner", "mara", "lena"] {
            let body = as_person(&world, who, op, input.clone()).await;
            // Searching repeats the words asked for; a note would bring
            // its own.
            assert_absent(&body, &["Still private", "Oat milk"]);
            if who != "lena" && op != "workspace_search" && op != "quick_search" {
                assert_absent(&body, &[&secret, note["id"].as_str().expect("id")]);
            }
        }
        if op != "activity_list" && op != "quick_search" {
            let body = as_agent(&world, wren, op, input).await;
            assert_absent(&body, &["Still private", "Oat milk"]);
        }
    }

    // Nor on the page of the agent that wrote one, not even that it did.
    for who in ["owner", "mara", "lena"] {
        let activity = ok(as_person(
            &world,
            who,
            "agent_activity_list",
            json!({"agent": rook.actor.to_string()}),
        )
        .await);
        assert!(activity["entries"].is_array(), "{activity}");
        assert_absent(
            &activity,
            &[&secret, "knowledge", added["id"].as_str().expect("id")],
        );
    }

    // Nor that there are notes at all, whose, or who was let in: the audit
    // log, which everyone who runs the workspace reads, has no row of it.
    let note_ids = [&note["id"], &added["id"]].map(|id| id.as_str().expect("id").to_owned());
    let named = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM audit_events WHERE action LIKE 'knowledge%' \
            OR audit_events::text LIKE '%knowledge_note%'",
    )
    .fetch_one(world.pool())
    .await
    .expect("audit rows");
    assert_eq!(named, 0, "the audit log tells of private notes");
    let kept = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE type = 'knowledge.changed' AND class = 'fact'",
    )
    .fetch_one(world.pool())
    .await
    .expect("events");
    assert_eq!(kept, 0, "the log keeps private notes' changes as history");
    for id in &note_ids {
        assert!(
            !tables_holding(world.pool(), id)
                .await
                .contains(&"audit_events".to_owned()),
            "the audit log names a private note"
        );
    }
    for path in ["audit-events?limit=100", "audit-events/facets"] {
        let path = format!("/api/v1/organizations/{}/{path}", world.organization);
        let (status, log) = send(
            &world.app,
            world.owner.browser.request("GET", &path, None, Value::Null),
        )
        .await;
        assert!(status.is_success(), "{status} {log}");
        assert!(log.to_string().contains("guard"), "a log of changes: {log}");
        assert_absent(
            &log,
            &["knowledge_", "knowledge.", &note_ids[0], &note_ids[1]],
        );
    }
    let history = ok(as_person(
        &world,
        "owner",
        "agent_history_list",
        json!({"agent": rook.actor.to_string()}),
    )
    .await);
    assert!(history["changes"].is_array(), "{history}");
    assert_absent(&history, &["knowledge", &note_ids[0], &note_ids[1]]);

    // Nor in the workspace's export, which its owner runs and downloads.
    let started = ok(as_person(&world, "owner", "workspace_export_start", json!({})).await);
    // The owner's own guard holds that change too: they let it through by
    // dropping the guard for it.
    let started = if started["id"].is_string() {
        started
    } else {
        ok(as_person(
            &world,
            "owner",
            "guard_set",
            json!({"guardId": guard["guard"]["id"], "enabled": false}),
        )
        .await);
        ok(as_person(&world, "owner", "workspace_export_start", json!({})).await)
    };
    let transfer = started["id"]
        .as_str()
        .unwrap_or_else(|| panic!("an export: {started}"))
        .parse::<Uuid>()
        .expect("uuid");
    crate::support::run_export(&world.state, transfer)
        .await
        .expect("export runs");
    let shown = ok(as_person(
        &world,
        "owner",
        "workspace_transfer_get",
        json!({"transferId": transfer}),
    )
    .await);
    let url = shown["downloadUrl"]
        .as_str()
        .expect("a download")
        .to_owned();
    let response = world
        .app
        .clone()
        .oneshot(world.owner.browser.request("GET", &url, None, Value::Null))
        .await
        .expect("download");
    let bytes = to_bytes(response.into_body(), 64_000_000)
        .await
        .expect("archive");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("zip");
    assert!(archive.len() > 3, "a whole export");
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("entry");
        let name = entry.name().expect("entry name").into_owned();
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).expect("read entry");
        let contents = String::from_utf8_lossy(&contents);
        for word in [&secret, &note_ids[0], &note_ids[1]] {
            assert!(
                !contents.contains(word.as_str()),
                "{name} in the export tells of a private note"
            );
        }
        for word in [
            "knowledge_save",
            "knowledge_reader_set",
            "knowledge.changed",
        ] {
            assert!(!contents.contains(word), "{name} in the export says {word}");
        }
    }

    // A guard that stops every change doesn't keep Lena from forgetting.
    ok(as_person(
        &world,
        "owner",
        "guard_set",
        json!({"name": "Nothing changes", "action": "deny"}),
    )
    .await);
    let gone = ok(as_person(
        &world,
        "lena",
        "knowledge_forget",
        json!({"everything": true}),
    )
    .await);
    assert_eq!(gone["forgotten"], 2, "{gone}");
    assert!(
        tables_holding(world.pool(), &secret).await.is_empty(),
        "a forgotten note's words were kept"
    );
    // The same call made again says it was done, and brings no words back.
    let again = as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"about": world.people["lena"].actor.to_string(), "topic": "Coffee",
               "body": format!("Oat milk {secret}"), "clientRequestId": "rook-note-1"}),
    )
    .await;
    assert_eq!(again["replayed"], true, "{again}");
    assert_absent(&again, &[&secret]);
    world.finish().await;
}

/// A connection held to less than its account reads no notes, as it reads
/// no DM: one tied to a single project, and one let in to other workspaces
/// only. The account's own full connection does.
#[tokio::test]
async fn a_connection_held_to_less_opens_no_notes() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("knowledge_connections")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor;
    let rook = world.agents["rook"].actor;
    ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Peanuts"}),
    )
    .await);
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.to_string(), "access": "write"}),
    )
    .await);
    let space = world.project("WORK").parse::<Uuid>().expect("space");
    let ask = async |caller, op, input| as_caller(&world, caller, op, input).await;
    for (account, kind) in [(lena, ActorKind::Human), (rook, ActorKind::ExternalAgent)] {
        let whole = access::Caller::person(account, kind);
        let mut one_project = whole.clone();
        one_project.confined_space = Some(space);
        let mut elsewhere = whole.clone();
        elsewhere.limits = Some(AgentLimits {
            actor_id: account,
            ..Default::default()
        });
        for (op, input) in [
            ("knowledge_list", json!({"about": lena})),
            ("knowledge_list", json!({})),
            (
                "knowledge_save",
                json!({"about": lena, "topic": "Planted", "body": "x"}),
            ),
            (
                "knowledge_forget",
                json!({"about": lena, "everything": true}),
            ),
            (
                "knowledge_reader_set",
                json!({"readerId": world.owner.actor, "access": "read"}),
            ),
        ] {
            for (held, caller) in [("one project", &one_project), ("elsewhere", &elsewhere)] {
                let body = ask(caller.clone(), op, input.clone()).await;
                assert!(refused(&body), "{held}: {op} went through: {body}");
                assert_absent(&body, &["Peanuts", "Health"]);
            }
        }
        // One let in here for tasks alone opens none, and one that may only
        // read changes none: what each may do in a DM.
        let held = |allowed: &[&str]| {
            let allowed = allowed.iter().fold(PermissionSet::EMPTY, |set, key| {
                set.with(Permission::from_key(key).expect("a permission"))
            });
            let mut caller = whole.clone();
            caller.limits = Some(AgentLimits {
                actor_id: account,
                organizations: [(world.organization, allowed)].into(),
                projects: [(space, allowed)].into(),
            });
            caller
        };
        let tasks_only = held(&["tasks.view", "tasks.create", "tasks.edit"]);
        let reads_only = held(&["projects.view", "tasks.view"]);
        for (op, input) in [
            ("knowledge_list", json!({"about": lena})),
            (
                "knowledge_save",
                json!({"about": lena, "topic": "Planted", "body": "x"}),
            ),
            (
                "knowledge_forget",
                json!({"about": lena, "everything": true}),
            ),
            (
                "knowledge_reader_set",
                json!({"readerId": world.owner.actor, "access": "read"}),
            ),
        ] {
            let body = ask(tasks_only.clone(), op, input.clone()).await;
            assert!(refused(&body), "tasks only: {op} went through: {body}");
            assert_absent(&body, &["Peanuts", "Health"]);
            if op != "knowledge_list" {
                let body = ask(reads_only.clone(), op, input).await;
                assert!(refused(&body), "reads only: {op} went through: {body}");
            }
        }
        for caller in [reads_only, whole] {
            let body = ask(caller, "knowledge_list", json!({"about": lena})).await;
            assert_eq!(body["outcome"], "ok", "{body}");
            assert_eq!(topics(&body["value"]), ["Health"]);
        }
    }
    world.finish().await;
}

/// A shared agent held to whoever asked it opens no more of a person's notes
/// than they may: let in by Lena, it reads them for her and not for Mara.
#[tokio::test]
async fn a_shared_agent_opens_no_more_than_whoever_asked_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("knowledge_requester")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor;
    let mara = world.people["mara"].actor;
    let rook = world.agents["rook"].actor;
    ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Peanuts"}),
    )
    .await);
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.to_string(), "access": "write"}),
    )
    .await);
    let asked_by = |asker: Uuid| {
        let mut caller = access::Caller::person(rook, ActorKind::ExternalAgent);
        caller.requested_by = Some(asker);
        caller
    };
    // Its role lets it act for itself, until someone holds the role to
    // whoever asks.
    let body = as_caller(
        &world,
        asked_by(mara),
        "knowledge_list",
        json!({"about": lena}),
    )
    .await;
    assert_eq!(body["outcome"], "ok", "{body}");
    // By the role it has in one project alone, and then by the one it has in
    // the workspace too: either makes it shared.
    let shared = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO workspace_roles (id, organization_id, key, built_in, base_role, name, \
         description, permissions, act_within_requester) \
         VALUES ($1, $2, 'shared', false, 'member', 'Shared', '', '{}', true)",
    )
    .bind(shared)
    .bind(world.organization)
    .execute(world.pool())
    .await
    .expect("a role held to whoever asks");
    for (place, give) in [
        (
            "a project",
            "UPDATE project_memberships SET role_id = $1 WHERE actor_id = $2",
        ),
        (
            "the workspace",
            "UPDATE organization_memberships SET role_id = $1 WHERE actor_id = $2",
        ),
    ] {
        let given = sqlx::query(give)
            .bind(shared)
            .bind(rook)
            .execute(world.pool())
            .await
            .expect("rook's role");
        assert!(given.rows_affected() > 0, "rook has a role in {place}");
        for (op, input) in [
            ("knowledge_list", json!({"about": lena})),
            (
                "knowledge_save",
                json!({"about": lena, "topic": "Planted", "body": "x"}),
            ),
            (
                "knowledge_forget",
                json!({"about": lena, "everything": true}),
            ),
        ] {
            let body = as_caller(&world, asked_by(mara), op, input).await;
            assert!(
                refused(&body),
                "held in {place}, {op} went through for Mara: {body}"
            );
            assert_absent(&body, &["Peanuts", "Health"]);
        }
    }
    // Nor does it tell Mara whose notes it could open.
    let body = as_caller(&world, asked_by(mara), "knowledge_list", json!({})).await;
    assert_absent(&body, &[&lena.to_string(), "Peanuts"]);
    let body = as_caller(
        &world,
        asked_by(lena),
        "knowledge_list",
        json!({"about": lena}),
    )
    .await;
    assert_eq!(topics(&body["value"]), ["Health"], "{body}");
    let body = as_caller(
        &world,
        asked_by(lena),
        "knowledge_save",
        json!({"about": lena, "topic": "Coffee", "body": "Oat milk"}),
    )
    .await;
    assert_eq!(body["outcome"], "ok", "{body}");
    world.finish().await;
}

/// The same through an agent's own connection: what a call says it acts on
/// (`context`, here a run of its own) says who asked.
#[tokio::test]
async fn a_shared_agent_on_someones_run_opens_what_they_may() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .build("knowledge_run")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor;
    let mara = world.people["mara"].actor;
    let rook = &world.agents["rook"];
    ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Peanuts"}),
    )
    .await);
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor, "access": "write"}),
    )
    .await);
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(world.project("WORK"))
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("held to whoever asks");
    let run = ok(as_agent(
        &world,
        rook,
        "run_create",
        json!({"spaceId": world.project("WORK"), "title": "Asked", "cause": {"kind": "manual"}}),
    )
    .await);
    let run = run["run"]["runId"].as_str().expect("run").to_owned();
    let asked_by = async |account: Uuid| {
        sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
            .bind(&run)
            .bind(account)
            .execute(world.pool())
            .await
            .expect("who asked");
    };
    let context = json!({"runId": run});
    asked_by(mara).await;
    for (op, input) in [
        ("knowledge_list", json!({"about": lena})),
        // Its own notes may hold what Lena told it.
        ("knowledge_list", json!({})),
        (
            "knowledge_save",
            json!({"about": lena, "topic": "Planted", "body": "x", "clientRequestId": "run-1"}),
        ),
        (
            "knowledge_forget",
            json!({"about": lena, "everything": true, "clientRequestId": "run-2"}),
        ),
        (
            "knowledge_reader_set",
            json!({"readerId": mara, "access": "read", "clientRequestId": "run-3"}),
        ),
    ] {
        let mut input = input;
        input["context"] = context.clone();
        let body = as_agent(&world, rook, op, input).await;
        assert!(refused(&body), "{op} went through for Mara: {body}");
        assert_absent(&body, &["Peanuts", "Health"]);
    }
    asked_by(lena).await;
    let list = ok(as_agent(
        &world,
        rook,
        "knowledge_list",
        json!({"about": lena, "context": context}),
    )
    .await);
    assert_eq!(topics(&list), ["Health"], "{list}");
    world.finish().await;
}

/// Whoever makes a button or a rule isn't whoever presses it or sets it off,
/// so neither may change a private note: not when it is saved, and not when
/// one that came in another way is pressed.
#[tokio::test]
async fn no_button_or_rule_changes_a_note() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "admin")
        .build("knowledge_buttons")
        .await
    else {
        return;
    };
    let mara = world.people["mara"].actor;
    ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Peanuts"}),
    )
    .await);
    let let_mara_in = json!({"operation": "knowledge_reader_set",
                             "arguments": {"readerId": mara, "access": "write"}});
    let collection = |name: &str, step: Value| {
        json!({"projectId": world.project("WORK"), "name": name, "titleName": "Order", "fields": [
            {"name": "Ship", "type": "button", "button": {"label": "Ship", "steps": [step]}},
        ]})
    };
    for step in [
        let_mara_in.clone(),
        json!({"operation": "knowledge_save", "arguments": {"topic": "Planted", "body": "x"}}),
        json!({"operation": "knowledge_forget", "arguments": {"everything": true}}),
    ] {
        let body = as_person(&world, "mara", "collection_create", collection("No", step)).await;
        assert!(refused(&body), "a button that changes notes: {body}");
        assert!(body.to_string().contains("private"), "{body}");
    }
    let made = ok(as_person(
        &world,
        "mara",
        "collection_create",
        collection(
            "Orders",
            json!({"operation": "decision_record",
                   "arguments": {"projectId": "{{space.id}}", "title": "Shipped"}}),
        ),
    )
    .await);
    let collection = made["collection"]["id"].as_str().expect("collection");
    ok(as_person(
        &world,
        "mara",
        "record_create_many",
        json!({"projectId": world.project("WORK"), "collection": collection,
               "records": [{"title": "Apples"}]}),
    )
    .await);
    let field = sqlx::query_scalar::<_, Uuid>(
        "UPDATE field_definitions \
         SET config = jsonb_set(config, '{button,steps}', jsonb_build_array($2::jsonb)) \
         WHERE collection_id = $1::uuid AND name = 'Ship' RETURNING id",
    )
    .bind(collection)
    .bind(&let_mara_in)
    .fetch_one(world.pool())
    .await
    .expect("a button from elsewhere");
    let pressed = as_person(
        &world,
        "lena",
        "button_press",
        json!({"collection": collection, "field": field, "record": "#1"}),
    )
    .await;
    assert!(refused(&pressed), "pressed: {pressed}");
    assert!(pressed.to_string().contains("private"), "{pressed}");
    let list = ok(as_person(&world, "lena", "knowledge_list", json!({})).await);
    assert_eq!(topics(&list), ["Health"]);
    assert_eq!(list["readers"], json!([]), "{list}");

    let rule = as_person(
        &world,
        "lena",
        "automation_create",
        json!({"projectId": world.project("WORK"), "name": "No",
               "trigger": {"kind": "task_created"},
               "actions": [{"kind": "run_operation", "operation": "knowledge_reader_set",
                            "input": {"readerId": mara, "access": "write"}}]}),
    )
    .await;
    assert!(refused(&rule), "a rule that changes notes: {rule}");
    assert!(rule.to_string().contains("actions.operation"), "{rule}");
    world.finish().await;
}

/// Who is told of changes to an account's notes, oldest first, since the
/// last time it was asked.
async fn told(world: &Workspace) -> Vec<Uuid> {
    let mut heard = sqlx::query_scalar::<_, Uuid>(
        "SELECT audience_account_id FROM ( \
             SELECT audience_account_id, type FROM events \
             UNION ALL SELECT audience_account_id, type FROM event_staging) logged \
         WHERE type = 'knowledge.changed'",
    )
    .fetch_all(world.pool())
    .await
    .expect("events");
    heard.sort();
    heard
}

/// Everyone the notes are open to hears of a change, whoever made it: a
/// writer who was let in can't see the other readers, and they hear too.
/// Of two corrections to one version, one goes in.
#[tokio::test]
async fn a_change_by_someone_let_in_reaches_everyone_and_none_is_lost() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("vera", "member")
        .agent("rook", "member")
        .build("knowledge_told")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor;
    let mara = world.people["mara"].actor;
    let rook = &world.agents["rook"];
    for (reader, held) in [(rook.actor, "write"), (mara, "read")] {
        ok(as_person(
            &world,
            "lena",
            "knowledge_reader_set",
            json!({"readerId": reader, "access": held}),
        )
        .await);
    }
    let before = told(&world).await;
    let note = ok(as_agent(
        &world,
        rook,
        "knowledge_save",
        json!({"about": lena, "topic": "Coffee", "body": "Oat milk", "clientRequestId": "told-1"}),
    )
    .await);
    let mut expected = before.clone();
    expected.extend([lena, mara, rook.actor]);
    expected.sort();
    assert_eq!(told(&world).await, expected, "a save by rook");

    let correct = async |body: &str| {
        as_person(
            &world,
            "lena",
            "knowledge_save",
            json!({"noteId": note["id"], "expectedVersion": 1, "topic": "Coffee", "body": body}),
        )
        .await
    };
    let (one, two) = tokio::join!(correct("Soy milk"), correct("Rice milk"));
    let conflicts = [&one, &two]
        .iter()
        .filter(|body| body["outcome"] == "conflict")
        .count();
    assert_eq!(conflicts, 1, "one correction was written over: {one} {two}");
    let list = ok(as_person(&world, "lena", "knowledge_list", json!({})).await);
    assert_eq!(list["notes"][0]["version"], 2, "{list}");

    let before = told(&world).await;
    ok(as_agent(
        &world,
        rook,
        "knowledge_forget",
        json!({"about": lena, "noteId": note["id"], "clientRequestId": "told-2"}),
    )
    .await);
    let mut expected = before;
    expected.extend([lena, mara, rook.actor]);
    expected.sort();
    assert_eq!(told(&world).await, expected, "rook forgot one");
    world.finish().await;
}

/// Switched off, notes are closed to every caller and every way of asking,
/// their own account included; switched on again, they are as they were.
#[tokio::test]
async fn switched_off_no_call_opens_or_changes_a_note() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("knowledge_switched_off")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor.to_string();
    let rook = &world.agents["rook"];
    let switch = async |on: bool| {
        ok(as_person(
            &world,
            "owner",
            "workspace_update",
            json!({"projectId": "workspace", "modules": {"knowledge": on}}),
        )
        .await)
    };
    switch(true).await;
    let note = ok(as_person(
        &world,
        "lena",
        "knowledge_save",
        json!({"topic": "Health", "body": "Peanuts"}),
    )
    .await);
    ok(as_person(
        &world,
        "lena",
        "knowledge_reader_set",
        json!({"readerId": rook.actor.to_string(), "access": "write"}),
    )
    .await);
    let kept = json!({"topic": "Coffee", "body": "Oat milk", "clientRequestId": "before-off"});
    ok(as_agent(&world, rook, "knowledge_save", kept.clone()).await);

    switch(false).await;
    for (op, input) in [
        ("knowledge_list", json!({})),
        ("knowledge_list", json!({"about": lena})),
        (
            "knowledge_save",
            json!({"about": lena, "topic": "Planted", "body": "x"}),
        ),
        (
            "knowledge_save",
            json!({"about": lena, "noteId": note["id"], "topic": "Changed", "body": "x"}),
        ),
        (
            "knowledge_forget",
            json!({"about": lena, "noteId": note["id"]}),
        ),
        (
            "knowledge_forget",
            json!({"about": lena, "everything": true}),
        ),
        (
            "knowledge_reader_set",
            json!({"readerId": world.owner.actor, "access": "read"}),
        ),
        // A call made before the switch, sent again.
        ("knowledge_save", kept),
    ] {
        let mut by_hand = input.clone();
        if let Some(fields) = by_hand.as_object_mut() {
            fields.remove("clientRequestId");
        }
        for body in [
            as_person(&world, "lena", op, by_hand.clone()).await,
            as_person(&world, "owner", op, by_hand).await,
            as_agent(&world, rook, op, input).await,
        ] {
            assert!(refused(&body), "{op} went through: {body}");
            assert!(body.to_string().contains("turned off"), "{op}: {body}");
            assert_absent(&body, &["Peanuts", "Health", "Oat milk"]);
        }
    }

    switch(true).await;
    let list = ok(as_person(&world, "lena", "knowledge_list", json!({})).await);
    assert_eq!(topics(&list), ["Health"], "{list}");
    assert_eq!(list["readers"].as_array().expect("readers").len(), 1);
    world.finish().await;
}

/// A module with no row of its own counts as on, so the upgrade that brings
/// private notes writes one for every workspace there is: off, until
/// someone who manages the workspace turns it on.
#[tokio::test]
async fn an_upgrade_leaves_private_notes_off_in_every_workspace_there_is() {
    const NOTES: i64 = 20261216032747;
    let Some(db) = db_before("knowledge_off", NOTES).await else {
        return;
    };
    for slug in ["acme", "globex"] {
        db.pool
            .execute(
                format!(
                    "INSERT INTO organizations (id, name, slug) \
                     VALUES (gen_random_uuid(), '{slug}', '{slug}')"
                )
                .as_str(),
            )
            .await
            .expect("a workspace from before");
    }
    MIGRATOR.run(&db.pool).await.expect("upgrade");
    let states = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT organization.slug, install.state FROM organizations organization \
         LEFT JOIN module_installs install ON install.workspace_id = organization.id \
          AND install.space_id IS NULL AND install.module_key = 'knowledge' \
         WHERE organization.id <> direct_scope_id() ORDER BY 1",
    )
    .fetch_all(&db.pool)
    .await
    .expect("states");
    let off = |slug: &str| (slug.to_owned(), Some("off".to_owned()));
    assert_eq!(states, [off("acme"), off("globex")]);
    db.finish().await;
}
