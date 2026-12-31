//! AWD-348. Measure retrieval through the same workspace operation the web app
//! calls. The built-in fake expands a few words (colours → palette, release →
//! ship), then cites the first eight snippets in order. The remaining hits
//! are in `related`, so here and only here we can reconstruct all twelve
//! inputs to the answer step from its public response.

use std::{collections::HashSet, time::Instant};

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{
    agent_join::second_workspace,
    support::world::{Workspace, WorldBuilder},
};

async fn write(world: &Workspace, name: &str, body: Value) -> Value {
    let (status, value) = world
        .owner
        .browser
        .op_in(&world.app, world.organization, name, body)
        .await;
    assert_eq!(status, StatusCode::OK, "{name}: {value}");
    value
}

async fn ask(world: &Workspace, question: &str) -> Value {
    let (status, value) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "search_answer",
            json!({"question": question}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{question}: {value}");
    assert!(value["read"].is_number(), "{value}");
    value
}

// Bulk-load only the distractors, as in read_plans. Each topic can fill
// the old twenty-result limit with pages alone. Only the task connects
// the two, and a third of the messages match one common word (more than
// the 5,000 newest that search weighs up).
async fn distractors(world: &Workspace, channel: &Value) {
    let mut tx = world.pool().begin().await.expect("test data");
    let pages = sqlx::query(
        r#"INSERT INTO project_pages (id, project_id, title, body, created_by_actor_id, updated_by_actor_id)
           SELECT gen_random_uuid(), $1::uuid, title || ' ' || n, body, $2, $2
           FROM generate_series(1, 21) n
           CROSS JOIN (VALUES ('Message digest', 'Message volume.'),
                              ('Reconnect log', 'Reconnect count.')) topic(title, body)"#,
    )
    .bind(world.project("ATLAS"))
    .bind(world.owner.actor)
    .execute(&mut *tx)
    .await
    .expect("background pages");
    assert_eq!(pages.rows_affected(), 42);
    // Avoid emitting thousands of unrelated events in this disposable
    // database. Re-enable the triggers before any actual fixture writes.
    sqlx::query("ALTER TABLE messages DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .expect("begin bulk load");
    let rows = sqlx::query(
        r#"INSERT INTO messages (id, project_id, conversation_id, author_actor_id,
                                 content, plain_text, workspace_id)
           SELECT gen_random_uuid(), $1::uuid, $2::uuid, $3,
                  '{"version":1,"nodes":[]}'::jsonb,
                  CASE WHEN n % 3 = 0 THEN 'Message received ' ELSE 'Upload received ' END || n,
                  $4
           FROM generate_series(1, 20000) n"#,
    )
    .bind(world.project("ATLAS"))
    .bind(channel.as_str().expect("channel"))
    .bind(world.owner.actor)
    .bind(world.organization)
    .execute(&mut *tx)
    .await
    .expect("history");
    assert_eq!(rows.rows_affected(), 20_000);
    sqlx::raw_sql("ALTER TABLE messages ENABLE TRIGGER USER; ANALYZE messages")
        .execute(&mut *tx)
        .await
        .expect("end bulk load");
    tx.commit().await.expect("fixture data");
}

async fn scope_controls(world: &Workspace, restricted: &Value, direct: &Value) {
    // The same reader can create and read the other workspace's page.
    let other = second_workspace(world).await;
    let browser = &world.people["lena"].browser;
    let (status, project) = browser
        .op_in(
            &world.app,
            other,
            "space_create",
            json!({"key": "ELSE", "name": "Elsewhere", "shape": {}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let (status, elsewhere) = browser
        .op_in(
            &world.app,
            other,
            "page_create",
            json!({
                "projectId": project["id"], "title": "Offsite backup schedule", "body": "zqelsewhere"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{elsewhere}");
    assert!(elsewhere["id"].is_string(), "{elsewhere}");

    // Positive controls. The private message is visible to its sender,
    // the reader can open the DM, and switching workspaces finds the page.
    for (who, workspace, marker, id) in [
        (
            &world.owner.browser,
            world.organization,
            "zqprivate",
            restricted,
        ),
        (browser, world.organization, "zqdirect", direct),
        (browser, other, "zqelsewhere", &elsewhere["id"]),
    ] {
        let (status, found) = who
            .op_in(&world.app, workspace, "quick_search", json!({"q": marker}))
            .await;
        assert_eq!(status, StatusCode::OK, "{found}");
        assert!(id.is_string());
        assert_eq!(&found["hits"][0]["id"], id, "{marker}: {found}");
    }
}

fn evidence<'a>(answer: &'a Value, space: &str) -> Vec<&'a Value> {
    assert_eq!(answer["provider"], "fake", "{answer}");
    let hits = answer["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .chain(answer["related"].as_array().expect("related"))
        .collect::<Vec<_>>();
    assert_eq!(answer["read"], hits.len());
    let text = answer["answer"].as_str().expect("answer");
    for n in 1..=hits.len().min(8) {
        assert!(text.contains(&format!("[{n}]")), "{answer}");
    }
    assert!(hits.len() <= 12);
    let mut ids = HashSet::new();
    for hit in &hits {
        assert!(ids.insert(hit["id"].as_str().expect("id")), "{answer}");
        assert_eq!(hit["projectId"], space, "{hit}");
        assert!(hit["url"].is_string(), "{hit}");
    }
    assert!(!answer.to_string().contains("zq"), "{answer}");
    hits
}

#[tokio::test]
async fn answer_evidence() {
    let setup = Instant::now();
    let Some(world) = WorldBuilder::default()
        .project("ATLAS")
        .person("lena", "member")
        .dm("lena", "owner")
        .build("awd348_evidence")
        .await
    else {
        return;
    };
    let space = world.project("ATLAS");
    write(
        &world,
        "setting_update",
        json!({"key": "ai.provider", "scope": "workspace", "value": "fake"}),
    )
    .await;
    let page = async |title: &str, body: &str| {
        write(
            &world,
            "page_create",
            json!({"projectId": space, "title": title, "body": body}),
        )
        .await["id"]
            .clone()
    };
    let task = write(
        &world,
        "task_create",
        json!({
            "projectId": space,
            "title": "Prevent duplicate messages on reconnect",
            "description": "After losing a connection, opening the channel again must display each post just once."
        }),
    )
    .await["workItemId"]
        .clone();
    let palette = page("Palette", "Sea green and ivory.").await;
    let ship = page("Ship date", "We ship on Thursday.").await;
    let old = page(
        "Offsite backup schedule",
        "Offsite backup schedule: once per week.",
    )
    .await;
    let exact = page("Harbor handbook", "The berth opens at noon.").await;
    sqlx::query(
        "UPDATE project_pages SET created_at = now() - interval '60 days', \
         updated_at = now() - interval '45 days' \
         WHERE id IN ($1::uuid, $2::uuid)",
    )
    .bind(old.as_str().expect("old page"))
    .bind(exact.as_str().expect("handbook"))
    .execute(world.pool())
    .await
    .expect("date the old documents");
    page("Harbor handbook discussion", "Review the handbook.").await;
    let channel = async |name: &str, private: bool| {
        write(
            &world,
            "channel_create",
            json!({"projectId": space, "name": name, "private": private}),
        )
        .await["id"]
            .clone()
    };
    let say = async |conversation: &Value, text: &str| {
        write(
            &world,
            "message_send",
            json!({"conversationId": conversation, "text": text}),
        )
        .await["messageId"]
            .clone()
    };
    let ops = channel("operations", false).await;
    distractors(&world, &ops).await;
    let current = say(&ops, "Offsite backups now run every six hours.").await;
    let private = channel("restricted", true).await;
    let restricted = say(&private, "Offsite backup schedule zqprivate").await;
    let direct = say(
        &json!(world.conversations["lena+owner"]),
        "Offsite backup schedule zqdirect",
    )
    .await;

    scope_controls(&world, &restricted, &direct).await;

    eprintln!(
        "fixture with 20,000 history rows ready in {:?}",
        setup.elapsed()
    );
    let cutoff = chrono::Utc::now() - chrono::Duration::days(14);
    let historical = format!("before:{} offsite backup schedule", cutoff.date_naive());
    let cases = [
        (
            "rephrased",
            "Why does a message appear twice after reconnect?",
            &task,
        ),
        ("rephrased", "Messages repeat when reconnecting", &task),
        // The rule-based provider has no synonym for "twice". Only one
        // word overlaps, and every background page about messages has it.
        ("broad", "Why does a message appear twice?", &task),
        ("meaning", "Which colours did we pick?", &palette),
        ("meaning", "When do we release?", &ship),
        ("exact", "ATLAS-1", &task),
        ("exact", "Prevent duplicate messages on reconnect", &task),
        ("exact", "Harbor handbook", &exact),
        (
            "current",
            "What is the current offsite backup schedule?",
            &current,
        ),
        (
            "current",
            "How often are offsite backups scheduled?",
            &current,
        ),
        // All significant words are in the old page, including "schedule".
        ("current", "When is the offsite backup scheduled?", &current),
        ("filtered", historical.as_str(), &old),
        ("filtered", "kind:message offsite backup", &current),
        ("filtered", "kind:task messages reconnect", &task),
    ];
    let mut first = 0;
    let mut found = 0;
    let mut reciprocal = 0.0;
    for (group, question, expected) in cases {
        let start = Instant::now();
        let answer = ask(&world, question).await;
        let elapsed = start.elapsed();
        assert!(expected.is_string(), "{group}: {question}");
        let hits = evidence(&answer, space);
        let rank = hits
            .iter()
            .position(|hit| hit["id"] == *expected)
            .map(|i| i + 1);
        if group == "broad" {
            assert!(
                rank.is_some_and(|position| position <= 3),
                "{question}: {answer}"
            );
        } else {
            assert_eq!(rank, Some(1), "{question}: {answer}");
        }
        if group == "current" {
            let source = &answer["sources"][0];
            assert_eq!(source["conversationId"], ops);
            assert!(
                source["snippet"]
                    .as_str()
                    .expect("quoted text")
                    .contains("six hours")
            );
            let anchor = format!("#message-{}", current.as_str().expect("current message"));
            assert!(
                source["url"].as_str().expect("link").ends_with(&anchor),
                "{source}"
            );
        }
        if let Some(position) = rank {
            first += usize::from(position == 1);
            found += 1;
            reciprocal += 1.0 / f64::from(u32::try_from(position).expect("small rank"));
        }
        eprintln!("{group} {question:?} rank={rank:?} time={elapsed:?}");
    }
    let count = cases.len();
    eprintln!(
        "top1={first}/{count} recall@12={found}/{count} MRR@12={:.3}",
        reciprocal / f64::from(u32::try_from(count).expect("small corpus"))
    );

    let empty = [
        "zqprivate",
        "zqdirect",
        "zqelsewhere",
        "zqabsent",
        "kind:task palette",
    ];
    for question in empty {
        let answer = ask(&world, question).await;
        assert_eq!(answer["read"], 0, "{question}: {answer}");
        assert_eq!(answer["sources"], json!([]));
        assert_eq!(answer["related"], json!([]));
        assert_eq!(answer["model"], "");
    }
    // No answer call when nothing matched, no retries or paid calls.
    let calls = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT count(*) FILTER (WHERE prompt_id = 'search_words'), \
                count(*) FILTER (WHERE prompt_id = 'search_answer'), \
                count(*) FILTER (WHERE provider <> 'fake' OR cost_micros <> 0) \
         FROM ai_usage WHERE organization_id = $1",
    )
    .bind(world.organization)
    .fetch_one(world.pool())
    .await
    .expect("model usage");
    assert_eq!(
        calls,
        (
            i64::try_from(count + empty.len()).expect("questions"),
            i64::try_from(count).expect("answers"),
            0,
        )
    );
    world.finish().await;
}
