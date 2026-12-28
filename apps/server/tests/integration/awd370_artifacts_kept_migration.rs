//! AWD-370 on data: artifacts of every kind as they were when temporary was
//! the default, then the rest of the migrations. The silent, costly
//! failure: one that somebody archived comes back or is never deleted, or
//! one that only the timer archived is still deleted.

use std::borrow::Cow;

use sqlx::{Executor, migrate::Migrator, postgres::PgPoolOptions};
use uuid::Uuid;

use super::support::db::schema_pool;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// The change of default: everything before it is the old shape.
const FIRST_NEW: i64 = 20261228022743;

const WORKSPACE: &str = "00000000-0000-7000-8000-0000000000a1";
const ANN: &str = "00000000-0000-7000-8000-0000000000b1";
const PROJECT: &str = "00000000-0000-7000-8000-0000000000c1";

/// (title, retention, days since it was made, days it was to last, why it
/// was archived, days until it is purged)
type Old = (
    &'static str,
    &'static str,
    i32,
    Option<i32>,
    Option<&'static str>,
    Option<i32>,
);

const OLD: &[Old] = &[
    ("live default", "scratch", 2, Some(7), None, None),
    ("live custom", "scratch", 1, Some(90), None, None),
    (
        "expired default",
        "scratch",
        8,
        Some(7),
        Some("expired"),
        Some(29),
    ),
    (
        "expired custom",
        "scratch",
        3,
        Some(2),
        Some("expired"),
        Some(29),
    ),
    (
        "expired, purge due",
        "scratch",
        60,
        Some(7),
        Some("expired"),
        Some(-1),
    ),
    (
        "archived default",
        "scratch",
        3,
        Some(7),
        Some("archived"),
        Some(29),
    ),
    (
        "archived custom",
        "scratch",
        3,
        Some(90),
        Some("archived"),
        Some(29),
    ),
    (
        "archived, purge due",
        "scratch",
        60,
        Some(7),
        Some("archived"),
        Some(-1),
    ),
    ("kept", "kept", 3, None, None, None),
    (
        "kept, archived",
        "kept",
        3,
        None,
        Some("archived"),
        Some(29),
    ),
];

#[tokio::test]
async fn old_temporary_artifacts_are_kept_and_archived_ones_stay_archived() {
    let Ok(database_url) = std::env::var("AGENT_WORKSPACE_DATABASE_URL") else {
        eprintln!("skipping PostgreSQL integration test: AGENT_WORKSPACE_DATABASE_URL is unset");
        return;
    };
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await
        .expect("admin");
    let schema = format!("awd370_{}", Uuid::now_v7().simple());
    admin
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("schema");
    let pool = schema_pool(&database_url, &schema).await;

    let before = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version < FIRST_NEW)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    before.run(&pool).await.expect("the old shape");
    for statement in [
        format!(
            "INSERT INTO organizations (id, name, slug) VALUES ('{WORKSPACE}', 'Acme', 'acme')"
        ),
        format!("INSERT INTO actors (id, kind) VALUES ('{ANN}', 'human')"),
        format!(
            "INSERT INTO organization_memberships (organization_id, actor_id, role) \
             VALUES ('{WORKSPACE}', '{ANN}', 'owner')"
        ),
        format!(
            "INSERT INTO projects (id, organization_id, project_key, name) \
             VALUES ('{PROJECT}', '{WORKSPACE}', 'ACME', 'Acme')"
        ),
    ] {
        pool.execute(statement.as_str())
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    for (title, retention, age, lasts, reason, purge) in OLD {
        sqlx::query(&format!(
            "INSERT INTO artifacts (id, workspace_id, space_id, title, created_by_actor_id, \
                 owner_actor_id, retention, created_at, expires_at, archived_at, \
                 archived_reason, purge_after) \
             VALUES (gen_random_uuid(), '{WORKSPACE}', '{PROJECT}', $1, '{ANN}', '{ANN}', $2, \
                 now() - make_interval(days => $3), now() + make_interval(days => $4 - $3), \
                 CASE WHEN $5::text IS NOT NULL THEN now() - interval '1 day' END, $5, \
                 now() + make_interval(days => $6))"
        ))
        .bind(title)
        .bind(retention)
        .bind(age)
        .bind(lasts)
        .bind(reason)
        .bind(purge)
        .execute(&pool)
        .await
        .unwrap_or_else(|error| panic!("{title}: {error}"));
    }
    let dates = "SELECT title, purge_after::text FROM artifacts ORDER BY title";
    let purge_before = sqlx::query_as::<_, (String, Option<String>)>(dates)
        .fetch_all(&pool)
        .await
        .expect("before");

    MIGRATOR.run(&pool).await.expect("the new shape");

    let purge_after = sqlx::query_as::<_, (String, Option<String>)>(dates)
        .fetch_all(&pool)
        .await
        .expect("after");
    for ((title, before), (_, after)) in purge_before.iter().zip(&purge_after) {
        let (retention, expires, reason, archived) =
            sqlx::query_as::<_, (String, bool, Option<String>, bool)>(
                "SELECT retention, expires_at IS NOT NULL, archived_reason, \
                        archived_at IS NOT NULL \
                 FROM artifacts WHERE title = $1",
            )
            .bind(title)
            .fetch_one(&pool)
            .await
            .expect("row");
        assert_eq!(retention, "kept", "{title}");
        assert!(!expires, "{title}");
        if title.contains("archived") {
            // Somebody's choice: still archived, and purged when it was due.
            assert!(archived, "{title}");
            assert_eq!(reason.as_deref(), Some("archived"), "{title}");
            assert!(before.is_some(), "{title}");
            assert_eq!(before, after, "{title}");
        } else {
            assert!(!archived, "{title}");
            assert_eq!(reason, None, "{title}");
            assert_eq!(after, &None, "{title}");
        }
    }
    assert_eq!(purge_after.len(), OLD.len());
}
