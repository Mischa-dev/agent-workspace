//! H1.21, H1.22: row security as a second net under the isolation tests.
//! The silent failures: a tenant table with no policy (so the net has a
//! hole nobody sees), a scope that lets one workspace read or write
//! another's rows once strict, an unscoped query that still reads in strict
//! mode, and observe mode refusing something before strict mode is meant to
//! be on.

use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use agent_workspace_server::tenancy::tables::{DIRECT_SCOPE_TABLES, TENANT_TABLES};

use super::{a1_runs_record::seed, support::db::row_rules_role, tenancy_tables::migrated_schema};

/// What is wrong with `tables`' row rules, in words: each must have row
/// security on and forced, and one policy named `tenancy` that applies
/// `tenancy_allows` to its tenant column for reads and writes. A table that
/// may hold direct-scope rows must also carry `direct_participants`, a
/// restrictive policy for every command that asks who is in the row's
/// conversation.
async fn policy_problems(pool: &PgPool, tables: &[(&str, &str)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (table, column) in tables {
        let found = sqlx::query_as::<_, (bool, bool, Option<String>, Option<String>)>(
            r#"
            SELECT class.relrowsecurity, class.relforcerowsecurity,
                   pg_get_expr(policy.polqual, policy.polrelid),
                   pg_get_expr(policy.polwithcheck, policy.polrelid)
            FROM pg_class class
            LEFT JOIN pg_policy policy ON policy.polrelid = class.oid AND policy.polname = 'tenancy'
            WHERE class.oid = $1::regclass
            "#,
        )
        .bind(table)
        .fetch_one(pool)
        .await
        .expect("read a table's row rules");
        let rule = format!("tenancy_allows({column})");
        let direct = DIRECT_SCOPE_TABLES.contains(table);
        match found {
            (true, true, Some(using), Some(check))
                if using.contains(&rule) && check.contains(&rule) => {}
            other => problems.push(format!(
                "{table}: {other:?}; protect it in its migration with \
                 SELECT tenancy_protect('{table}', '{column}'{})",
                if direct { ", '<its conversation>'" } else { "" }
            )),
        }
        let participants = sqlx::query_as::<_, (bool, String, String, String)>(
            r#"
            SELECT policy.polpermissive, policy.polcmd::text,
                   pg_get_expr(policy.polqual, policy.polrelid),
                   pg_get_expr(policy.polwithcheck, policy.polrelid)
            FROM pg_policy policy
            WHERE policy.polrelid = $1::regclass AND policy.polname = 'direct_participants'
            "#,
        )
        .bind(table)
        .fetch_optional(pool)
        .await
        .expect("read a table's participants rule");
        let asks = |expression: &str| {
            expression.contains("direct_scope_id()")
                && (expression.contains("conversation_members")
                    || expression.contains("tenancy_direct_member")
                    || expression.contains("tenancy_direct_message"))
        };
        match participants {
            None if !direct => {}
            Some((false, command, using, check))
                if direct && command == "*" && asks(&using) && asks(&check) => {}
            other => problems.push(format!(
                "{table}: participants rule {other:?}; a table with direct-scope rows is \
                 protected with its conversation (tenancy_protect's third argument) and \
                 listed in DIRECT_SCOPE_TABLES, and no other table is"
            )),
        }
    }
    problems
}

/// One transaction as the server's role would run it: bound by row rules,
/// in `scope` (None: no scope set), strict or observing.
async fn as_server<'p>(
    pool: &'p PgPool,
    role: Option<&str>,
    scope: Option<&str>,
    strict: bool,
) -> Transaction<'p, Postgres> {
    let mut transaction = pool.begin().await.expect("begin");
    if let Some(role) = role {
        sqlx::query(&format!("SET LOCAL ROLE {role}"))
            .execute(&mut *transaction)
            .await
            .expect("take the server's role");
    }
    if strict {
        sqlx::query("SET LOCAL app.tenancy_strict = 'on'")
            .execute(&mut *transaction)
            .await
            .expect("strict");
    }
    if let Some(scope) = scope {
        sqlx::query("SELECT set_config('app.tenancy', $1, true)")
            .bind(scope)
            .execute(&mut *transaction)
            .await
            .expect("scope");
    }
    transaction
}

async fn count(
    pool: &PgPool,
    role: Option<&str>,
    scope: Option<&str>,
    strict: bool,
    query: &str,
    project: Uuid,
) -> i64 {
    let mut transaction = as_server(pool, role, scope, strict).await;
    let found = sqlx::query_scalar::<_, i64>(query)
        .bind(project)
        .fetch_one(&mut *transaction)
        .await
        .expect("count under a scope");
    transaction.rollback().await.expect("rollback");
    found
}

#[tokio::test]
async fn rows_follow_the_scope_once_strict_and_nothing_is_refused_before() {
    let Some((pool, schema)) = migrated_schema("tenancy_row_rules").await else {
        return;
    };
    let root = tempfile::tempdir().expect("data root");
    let seed = seed(&pool, &root).await;
    let role = row_rules_role(&pool, &schema).await;
    let other = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Other', $2)")
        .bind(other)
        .bind(format!("other-{}", other.simple()))
        .execute(&pool)
        .await
        .expect("another workspace");

    // A message in the seeded thread, so the counts below have rows.
    sqlx::query(
        r#"
        INSERT INTO messages (id, project_id, conversation_id, author_actor_id, content, plain_text)
        VALUES ($1, $2, $3, $4,
                jsonb_build_object('version', 1, 'nodes',
                    jsonb_build_array(jsonb_build_object('type', 'text', 'text', 'Hello'))),
                'Hello')
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(seed.project_id)
    .bind(seed.thread_id)
    .bind(seed.human_actor_id)
    .execute(&pool)
    .await
    .expect("a message in the thread");

    // The guard: every tenant table has its policy.
    let problems = policy_problems(&pool, TENANT_TABLES).await;
    assert!(problems.is_empty(), "{problems:#?}");

    let conversations = "SELECT count(*) FROM conversations WHERE project_id = $1";
    let messages = "SELECT count(*) FROM messages WHERE project_id = $1";
    let all = count(&pool, None, None, false, conversations, seed.project_id).await;
    assert!(all >= 2, "the seed has a channel and a thread");
    let all_messages = count(&pool, None, None, false, messages, seed.project_id).await;
    assert!(all_messages >= 1);
    let own = format!("w:|{}", seed.organization_id);
    let elsewhere = format!("w:|{other}");
    let member_of_both = format!(
        "m:{}|{},{}",
        seed.human_actor_id, seed.organization_id, other
    );
    let member_elsewhere = format!("m:{}|{other}", seed.human_actor_id);
    let cases: &[(Option<&str>, bool, i64)] = &[
        // Observe mode refuses nothing, scoped or not.
        (None, false, all),
        (Some(&own), false, all),
        (Some(&elsewhere), false, all),
        (Some("a"), false, all),
        // Strict: a scope reads its own workspace's rows only, and an
        // unscoped query reads nothing.
        (None, true, 0),
        (Some(&own), true, all),
        (Some(&elsewhere), true, 0),
        (Some(&member_of_both), true, all),
        (Some(&member_elsewhere), true, 0),
        (Some("a"), true, 0),
        (Some("s:jobs.claim"), true, all),
    ];
    for (scope, strict, expected) in cases {
        assert_eq!(
            count(&pool, role, *scope, *strict, conversations, seed.project_id).await,
            *expected,
            "conversations under {scope:?}, strict {strict}"
        );
        let expected_messages = if *expected == 0 { 0 } else { all_messages };
        assert_eq!(
            count(&pool, role, *scope, *strict, messages, seed.project_id).await,
            expected_messages,
            "messages under {scope:?}, strict {strict}"
        );
    }

    // Writes follow the same rule: once strict, another workspace's scope
    // changes nothing and can't move a row into it.
    let mut transaction = as_server(&pool, role, Some(&elsewhere), true).await;
    let changed =
        sqlx::query("UPDATE conversations SET updated_at = updated_at WHERE project_id = $1")
            .bind(seed.project_id)
            .execute(&mut *transaction)
            .await
            .expect("update under another scope")
            .rows_affected();
    assert_eq!(changed, 0);
    transaction.rollback().await.expect("rollback");
    let mut transaction = as_server(&pool, role, Some(&own), true).await;
    let moved = sqlx::query("UPDATE conversations SET workspace_id = $2 WHERE project_id = $1")
        .bind(seed.project_id)
        .bind(other)
        .execute(&mut *transaction)
        .await;
    assert!(moved.is_err(), "a row was written outside the scope");
    transaction.rollback().await.expect("rollback");

    // The direct scope (R20), under the rule production runs: a real DM,
    // with a thread under it, is there only for the accounts in it, from
    // whichever workspace their scope names. An account that isn't in it
    // reads and writes nothing of it, even with a scope naming every
    // workspace its participants belong to. Work on nobody's behalf (a job,
    // a system scope) still reaches it.
    let dm = Uuid::now_v7();
    let thread = Uuid::now_v7();
    let said = Uuid::now_v7();
    let outsider = Uuid::now_v7();
    let human = seed.human_actor_id;
    let collaborator = seed.collaborator_actor_id;
    let organization = seed.organization_id;
    let message = "INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text) \
         VALUES ($1, $2, $3, jsonb_build_object('version', 1, 'nodes', jsonb_build_array( \
             jsonb_build_object('type', 'text', 'text', 'Hello'))), 'Hello')";
    let seat = "INSERT INTO conversation_members (conversation_id, actor_id, added_by_actor_id) \
         VALUES ($1, $2, $3)";
    let mention = "INSERT INTO message_mentions (message_id, actor_id) VALUES ($1, $2)";
    {
        let mut setup = pool.begin().await.expect("begin");
        sqlx::query("INSERT INTO actors (id, kind, status) VALUES ($1, 'human', 'active')")
            .bind(outsider)
            .execute(&mut *setup)
            .await
            .expect("someone outside the DM");
        sqlx::query(
            "INSERT INTO conversations (id, workspace_id, kind, name, visibility, dm_key) \
             VALUES ($1, direct_scope_id(), 'dm', 'Direct message', 'members', $2)",
        )
        .bind(dm)
        .bind(format!("{human}:{collaborator}"))
        .execute(&mut *setup)
        .await
        .expect("a DM");
        for account in [human, collaborator] {
            sqlx::query(seat)
                .bind(dm)
                .bind(account)
                .bind(human)
                .execute(&mut *setup)
                .await
                .expect("a seat in the DM");
        }
        sqlx::query(
            "INSERT INTO conversations (id, workspace_id, kind, parent_channel_id, name, visibility) \
             VALUES ($1, direct_scope_id(), 'thread', $2, 'A thread', 'members')",
        )
        .bind(thread)
        .bind(dm)
        .execute(&mut *setup)
        .await
        .expect("a thread under the DM");
        // The DM's message mentions the other participant and the outsider.
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text) \
             VALUES ($1, $2, $3, jsonb_build_object('version', 1, 'nodes', jsonb_build_array( \
                 jsonb_build_object('type', 'mention', 'actorId', $4::text), \
                 jsonb_build_object('type', 'mention', 'actorId', $5::text))), '')",
        )
        .bind(said)
        .bind(dm)
        .bind(human)
        .bind(collaborator)
        .bind(outsider)
        .execute(&mut *setup)
        .await
        .expect("a message in the DM");
        sqlx::query(message)
            .bind(Uuid::now_v7())
            .bind(thread)
            .bind(human)
            .execute(&mut *setup)
            .await
            .expect("a message in the thread");
        // What hangs off a message follows it.
        sqlx::query(mention)
            .bind(said)
            .bind(collaborator)
            .execute(&mut *setup)
            .await
            .expect("a mention in the DM");
        setup.commit().await.expect("commit");
    }
    // (messages in the DM, in its thread, the two conversations, its seats,
    // the mention)
    let everything = (1, 1, 2, 2, 1);
    let nothing = (0, 0, 0, 0, 0);
    let dm_scopes = [
        (format!("m:{human}|{organization},{other}"), everything),
        (format!("w:{human}|{organization}"), everything),
        (format!("m:{collaborator}|{other}"), everything),
        (format!("w:{collaborator}|{other}"), everything),
        (format!("m:{outsider}|{organization},{other}"), nothing),
        (format!("w:{outsider}|{organization}"), nothing),
        ("a".to_owned(), nothing),
        (format!("w:|{organization}"), everything),
        ("s:jobs.claim".to_owned(), everything),
    ];
    for (scope, expected) in dm_scopes {
        let mut transaction = as_server(&pool, role, Some(&scope), true).await;
        let seen = sqlx::query_as::<_, (i64, i64, i64, i64, i64)>(
            "SELECT (SELECT count(*) FROM messages WHERE conversation_id = $1), \
                    (SELECT count(*) FROM messages WHERE conversation_id = $2), \
                    (SELECT count(*) FROM conversations WHERE id IN ($1, $2)), \
                    (SELECT count(*) FROM conversation_members WHERE conversation_id = $1), \
                    (SELECT count(*) FROM message_mentions WHERE message_id = $3)",
        )
        .bind(dm)
        .bind(thread)
        .bind(said)
        .fetch_one(&mut *transaction)
        .await
        .expect("read the DM");
        assert_eq!(seen, expected, "the DM under {scope}");
        transaction.rollback().await.expect("rollback");
    }

    // Writes: from outside, nothing lands and nobody seats themselves.
    let outside = format!("m:{outsider}|{organization},{other}");
    let mut transaction = as_server(&pool, role, Some(&outside), true).await;
    let renamed = sqlx::query("UPDATE conversations SET name = 'Mine now' WHERE id = $1")
        .bind(dm)
        .execute(&mut *transaction)
        .await
        .expect("an update that finds nothing")
        .rows_affected();
    assert_eq!(renamed, 0);
    transaction.rollback().await.expect("rollback");
    for conversation in [dm, thread] {
        let mut transaction = as_server(&pool, role, Some(&outside), true).await;
        let written = sqlx::query(message)
            .bind(Uuid::now_v7())
            .bind(conversation)
            .bind(outsider)
            .execute(&mut *transaction)
            .await;
        assert!(written.is_err(), "an outsider wrote into {conversation}");
        transaction.rollback().await.expect("rollback");
    }
    let mut transaction = as_server(&pool, role, Some(&outside), true).await;
    let mentioned = sqlx::query(mention)
        .bind(said)
        .bind(outsider)
        .execute(&mut *transaction)
        .await;
    assert!(
        mentioned.is_err(),
        "an outsider hung a mention on a message"
    );
    transaction.rollback().await.expect("rollback");
    let mut transaction = as_server(&pool, role, Some(&outside), true).await;
    let seated = sqlx::query(seat)
        .bind(dm)
        .bind(outsider)
        .bind(outsider)
        .execute(&mut *transaction)
        .await;
    assert!(seated.is_err(), "an outsider seated themselves");
    transaction.rollback().await.expect("rollback");

    // From inside: a participant writes, and seats someone, who then reads.
    let inside = format!("m:{collaborator}|{other}");
    let mut transaction = as_server(&pool, role, Some(&inside), true).await;
    sqlx::query(message)
        .bind(Uuid::now_v7())
        .bind(thread)
        .bind(collaborator)
        .execute(&mut *transaction)
        .await
        .expect("a participant writes in the thread");
    sqlx::query(mention)
        .bind(said)
        .bind(outsider)
        .execute(&mut *transaction)
        .await
        .expect("a participant hangs a mention on a message");
    sqlx::query(seat)
        .bind(dm)
        .bind(outsider)
        .bind(collaborator)
        .execute(&mut *transaction)
        .await
        .expect("a participant seats someone");
    sqlx::query("SELECT set_config('app.tenancy', $1, true)")
        .bind(&outside)
        .execute(&mut *transaction)
        .await
        .expect("scope");
    let now_seen = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE conversation_id IN ($1, $2)",
    )
    .bind(dm)
    .bind(thread)
    .fetch_one(&mut *transaction)
    .await
    .expect("read as the newly seated");
    assert_eq!(now_seen, 3);
    transaction.rollback().await.expect("rollback");

    agent_workspace_server::test_support::drop_schema(&pool, &schema)
        .await
        .expect("drop the test schema");
    pool.close().await;
}

/// A test that redefines one of the database's own functions proves nothing
/// about production: the DM rule above was once tested against a stand-in
/// helper while the real one answered `false`. A test may add a function
/// of its own (a trigger that fails on purpose); it never replaces, alters
/// or drops one the migrations made.
#[test]
fn no_test_redefines_a_database_function() {
    let needles = [
        ["CREATE OR", " REPLACE FUNCTION"].concat(),
        ["ALTER", " FUNCTION"].concat(),
        ["DROP", " FUNCTION"].concat(),
    ];
    let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("read the tests folder") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("read a test file");
            for needle in &needles {
                if source.to_uppercase().contains(needle.as_str()) {
                    found.push(format!("{}: {needle}", path.display()));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}
