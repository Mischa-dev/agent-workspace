//! Knowledge: the notes an account keeps about itself are as private as a
//! DM. A person's notes are read by that person and the accounts they let
//! in, never by an owner or admin of the workspace; an agent's notes by the
//! agent, the person who owns it (if a person does), and whoever it lets in. The person sees,
//! corrects and forgets every note, and a forgotten note leaves no row.
//! The row rules hold the same line under any query run for an account.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    callers::{Agent, Call, Caller, assert_absent},
    db::row_rules_role,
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
    assert_eq!(corrected["body"], "Black");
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
