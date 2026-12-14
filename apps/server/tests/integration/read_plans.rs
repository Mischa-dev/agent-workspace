//! What PostgreSQL does with the reads every screen makes, where a wrong
//! plan gives the right answer slowly: nothing fails, and nobody sees it
//! until a workspace has months of history.

use serde_json::Value;
use uuid::Uuid;

use crate::support::{as_job, world::WorldBuilder};

/// PostgreSQL compiles a query it estimates as dear, again on every run.
/// The row rules on every table push a query that reads one page of rows
/// over that line, so the inbox spent 340 ms compiling for 24 ms of work.
/// Every scoped transaction turns compiling off, with or without a scope.
#[tokio::test]
async fn a_scoped_transaction_never_compiles_its_queries() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .build("read_plans_jit")
        .await
    else {
        return;
    };
    let jit = async || {
        let mut transaction = agent_workspace_server::db::scoped_tx(world.pool())
            .await
            .expect("transaction");
        sqlx::query_scalar::<_, String>("SELECT current_setting('jit')")
            .fetch_one(&mut *transaction)
            .await
            .expect("setting")
    };
    assert_eq!(as_job(world.organization, jit()).await, "off");
    assert_eq!(
        agent_workspace_server::tenancy::scoped(
            agent_workspace_server::tenancy::Tenancy::Anonymous,
            jit()
        )
        .await,
        "off"
    );
    // Only for the transaction: the connection goes back as it came.
    let after = sqlx::query_scalar::<_, String>("SELECT current_setting('jit')")
        .fetch_one(world.pool())
        .await
        .expect("setting");
    let default =
        sqlx::query_scalar::<_, String>("SELECT reset_val FROM pg_settings WHERE name = 'jit'")
            .fetch_one(world.pool())
            .await
            .expect("default");
    assert_eq!(after, default);
    world.finish().await;
}

/// Every index condition in `plan` on an index of `table`.
fn index_conditions(plan: &Value, table: &str, found: &mut Vec<String>) {
    let on_table = plan["Relation Name"] == table
        || plan["Index Name"]
            .as_str()
            .is_some_and(|index| index.starts_with(table));
    if let Some(condition) = plan["Index Cond"].as_str().filter(|_| on_table) {
        found.push(condition.to_owned());
    }
    for child in plan["Plans"].as_array().into_iter().flatten() {
        index_conditions(child, table, found);
    }
}

/// The unread count of a conversation reads the entries after the viewer's
/// read mark, by the index, however long the conversation is. Written as
/// `sequence > COALESCE(mark, 0)` the mark stayed out of the index scan
/// (under row rules PostgreSQL doesn't trust `COALESCE` there), so the
/// count read every entry the conversation ever had, for each conversation
/// in a sidebar: 40 ms each at 100,000 messages.
#[tokio::test]
async fn unread_counts_start_at_the_read_mark() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("read_plans_unread")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let dm = world.conversations["lena+rook"]
        .parse::<Uuid>()
        .expect("conversation");
    // A long history, all of it read. The rows are written directly, with
    // the triggers off: only their number matters here.
    sqlx::raw_sql(
        "ALTER TABLE messages DISABLE TRIGGER USER; \
         ALTER TABLE conversation_entries DISABLE TRIGGER USER",
    )
    .execute(pool)
    .await
    .expect("triggers off");
    sqlx::query(
        "WITH written AS (
             INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text,
                                   workspace_id)
             SELECT gen_random_uuid(), conversation.id, $2,
                    '{\"version\": 1, \"nodes\": []}'::jsonb, 'earlier',
                    conversation.workspace_id
             FROM conversations conversation, generate_series(1, 20000)
             WHERE conversation.id = $1
             RETURNING id, conversation_id, workspace_id
         )
         INSERT INTO conversation_entries (id, conversation_id, sequence, kind, message_id,
                                           workspace_id)
         SELECT gen_random_uuid(), conversation_id, 1000 + row_number() OVER (), 'message', id,
                workspace_id
         FROM written",
    )
    .bind(dm)
    .bind(world.agents["rook"].actor)
    .execute(pool)
    .await
    .expect("history");
    sqlx::raw_sql(
        "ALTER TABLE messages ENABLE TRIGGER USER; \
         ALTER TABLE conversation_entries ENABLE TRIGGER USER",
    )
    .execute(pool)
    .await
    .expect("triggers on");
    sqlx::query(
        "UPDATE conversations SET last_message_sequence = 21000, next_entry_sequence = 21001 \
         WHERE id = $1",
    )
    .bind(dm)
    .execute(pool)
    .await
    .expect("last message");
    sqlx::query(
        "INSERT INTO conversation_read_states
             (conversation_id, actor_id, highest_seen_sequence, workspace_id)
         SELECT id, $2, 21000, workspace_id FROM conversations WHERE id = $1
         ON CONFLICT (conversation_id, actor_id)
         DO UPDATE SET highest_seen_sequence = EXCLUDED.highest_seen_sequence,
                       version = conversation_read_states.version + 1",
    )
    .bind(dm)
    .bind(world.people["lena"].actor)
    .execute(pool)
    .await
    .expect("read mark");
    sqlx::raw_sql("ANALYZE conversation_entries; ANALYZE messages; ANALYZE conversations")
        .execute(pool)
        .await
        .expect("analyze");

    let plan = as_job(world.organization, async {
        let mut transaction = agent_workspace_server::db::scoped_tx(pool)
            .await
            .expect("transaction");
        agent_workspace_server::read_state::explain_unread(
            &mut transaction,
            world.people["lena"].actor,
            vec![dm],
        )
        .await
        .expect("explain")
    })
    .await;
    let mut conditions = Vec::new();
    index_conditions(&plan[0]["Plan"], "conversation_entries", &mut conditions);
    assert!(
        conditions
            .iter()
            .any(|condition| condition.contains("sequence >")),
        "the entries are not read from the read mark on: {conditions:?}\n{plan:#}"
    );
    world.finish().await;
}

/// The tables `plan` reads row by row, from start to end.
fn seq_scans(plan: &Value, found: &mut Vec<String>) {
    if plan["Node Type"] == "Seq Scan" {
        found.push(plan["Relation Name"].as_str().unwrap_or("?").to_owned());
    }
    for child in plan["Plans"].as_array().into_iter().flatten() {
        seq_scans(child, found);
    }
}

/// A notification about a comment names what the comment is on, looked up
/// by id. Written `id = COALESCE(a, b)` that lookup couldn't use the index
/// (under row rules PostgreSQL doesn't trust `COALESCE` in an index scan),
/// so each comment notification on a page read every task, page, sheet and
/// whiteboard in the workspace. With reading whole tables priced out, the
/// plan must not read those from start to end.
#[tokio::test]
async fn a_page_of_notifications_finds_its_subjects_by_index() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("read_plans_inbox")
        .await
    else {
        return;
    };
    let plan = as_job(world.organization, async {
        let mut transaction = agent_workspace_server::db::scoped_tx(world.pool())
            .await
            .expect("transaction");
        sqlx::query("SET LOCAL enable_seqscan = off")
            .execute(&mut *transaction)
            .await
            .expect("price out scans");
        agent_workspace_server::notifications::explain_list(
            &mut transaction,
            world.people["lena"].actor,
            &[Uuid::now_v7()],
        )
        .await
        .expect("explain")
    })
    .await;
    let mut scans = Vec::new();
    seq_scans(&plan[0]["Plan"], &mut scans);
    let whole: Vec<_> = scans
        .iter()
        .filter(|table| {
            [
                "collection_records",
                "work_items",
                "project_pages",
                "whiteboards",
                "sheets",
            ]
            .contains(&table.as_str())
        })
        .collect();
    assert!(whole.is_empty(), "reads every row of {whole:?}\n{plan:#}");
    world.finish().await;
}

/// The event feed's scan runs on the plan PostgreSQL made for it the first
/// time. The plan is the same whatever the position (the log in order,
/// each fact a sub-query), and making it takes 5 ms where running it takes
/// 0.3, but left alone PostgreSQL makes it again on every read. Every
/// connection waiting on the feed reads each time the log moves, so a
/// hundred waiting agents, hearing nothing, made ordinary requests ten
/// times slower. Nothing else in the transaction is planned that way.
#[tokio::test]
async fn the_event_feeds_scan_keeps_its_plan() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("read_plans_feed")
        .await
    else {
        return;
    };
    let scope = agent_workspace_server::delivery::read::Scope {
        recipient: world.agents["rook"].actor,
        workspaces: vec![world.organization],
        space: None,
        limits: None,
        start_call: None,
    };
    let (plans, mode) = as_job(world.organization, async {
        let mut transaction = agent_workspace_server::db::scoped_tx(world.pool())
            .await
            .expect("transaction");
        for _ in 0..8 {
            agent_workspace_server::delivery::read::read_batch(
                &mut transaction,
                &[],
                &scope,
                0,
                50,
            )
            .await
            .expect("read");
        }
        let plans = sqlx::query_as::<_, (i64, i64)>(
            "SELECT generic_plans, custom_plans FROM pg_prepared_statements
             WHERE statement LIKE '%FROM events e%' AND statement LIKE '%ORDER BY e.position%'
               AND statement NOT LIKE '%pg_prepared_statements%'",
        )
        .fetch_all(&mut *transaction)
        .await
        .expect("plans");
        let mode = sqlx::query_scalar::<_, String>("SELECT current_setting('plan_cache_mode')")
            .fetch_one(&mut *transaction)
            .await
            .expect("setting");
        (plans, mode)
    })
    .await;
    assert_eq!(
        plans,
        vec![(8, 0)],
        "(runs on the kept plan, runs on a plan made for the values)"
    );
    assert_eq!(mode, "auto", "the rest of the transaction plans as usual");
}

/// Search looks a message's words up in the index, however many messages
/// there are. Under row rules PostgreSQL does that only for a function
/// marked leakproof, and the text match isn't by default, so each search
/// read every message its caller could see: 0.7 s at 400,000 messages,
/// whatever the words. `app-role.sql` (and, as a superuser, the migrations)
/// mark it; a test database made by `tools/cloud/setup.sh` has it from
/// `template1`.
#[tokio::test]
async fn search_finds_words_through_the_index() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("read_plans_search")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let marked = sqlx::query_scalar::<_, bool>(
        "SELECT proleakproof FROM pg_proc \
         WHERE oid = 'pg_catalog.ts_match_vq(tsvector, tsquery)'::regprocedure",
    )
    .fetch_one(pool)
    .await
    .expect("text match");
    assert!(
        marked,
        "the test database's text match isn't marked leakproof: run the migrations as a \
         superuser, or as one run `ALTER FUNCTION pg_catalog.ts_match_vq(tsvector, tsquery) \
         LEAKPROOF` in template1 (tools/cloud/setup.sh does)"
    );
    let dm = world.conversations["lena+rook"]
        .parse::<Uuid>()
        .expect("conversation");
    // A long history in other words. The rows are written directly, with
    // the triggers off: only their number matters here.
    sqlx::raw_sql("ALTER TABLE messages DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .expect("triggers off");
    sqlx::query(
        "INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text,
                               workspace_id)
         SELECT gen_random_uuid(), conversation.id, $2,
                '{\"version\": 1, \"nodes\": []}'::jsonb, 'earlier talk ' || n::text,
                conversation.workspace_id
         FROM conversations conversation, generate_series(1, 20000) n
         WHERE conversation.id = $1",
    )
    .bind(dm)
    .bind(world.agents["rook"].actor)
    .execute(pool)
    .await
    .expect("history");
    sqlx::raw_sql("ALTER TABLE messages ENABLE TRIGGER USER; ANALYZE messages")
        .execute(pool)
        .await
        .expect("triggers on");

    let plan = as_job(world.organization, async {
        agent_workspace_server::search::explain(
            pool,
            world.people["lena"].actor,
            &[agent_workspace_server::spaces::DIRECT],
            "needle",
            &[agent_workspace_server::search::SearchKind::Messages],
        )
        .await
        .expect("explain")
    })
    .await;
    let mut conditions = Vec::new();
    index_conditions(&plan[0]["Plan"], "messages", &mut conditions);
    assert!(
        conditions
            .iter()
            .any(|condition| condition.contains("search_vector @@")),
        "the words are not looked up in the index: {conditions:?}\n{plan:#}"
    );
    world.finish().await;
}
