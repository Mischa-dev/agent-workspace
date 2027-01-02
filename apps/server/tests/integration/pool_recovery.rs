//! A caller that goes away while its transaction begins must cost nobody
//! else anything. The silent, costly failure: its connection goes back to
//! the pool inside that transaction, and every later request it is handed to
//! fails until the server restarts.

use std::{collections::BTreeMap, time::Duration};

use agent_workspace_server::{config::AppConfig, db};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::{ConnectOptions, Connection, PgPool};

use crate::support::{
    app::{create_agent, initialize, send, test_app, tool},
    long::{run_jobs, second_process},
    world::{create_project, setup},
};

/// The pool a server makes for itself ([`db::connect`]), on the test's
/// database.
async fn server_pool(pool: &PgPool, connections: u32) -> PgPool {
    let config = AppConfig::from_values(&BTreeMap::from([
        (
            "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
            pool.connect_options().to_url_lossy().to_string(),
        ),
        (
            "AGENT_WORKSPACE_DATABASE_MAX_CONNECTIONS".to_owned(),
            connections.to_string(),
        ),
    ]))
    .expect("test configuration");
    db::connect(&config).await.expect("the server's pool")
}

/// Leaves while PostgreSQL is still answering `BEGIN`. The connection is
/// taken first, so the time limit covers the `BEGIN` alone.
async fn leave_while_beginning(pool: &PgPool) {
    let mut connection = pool.acquire().await.expect("a connection");
    let begun = tokio::time::timeout(
        Duration::from_millis(100),
        connection.begin_with("BEGIN; SELECT pg_sleep(0.5)"),
    )
    .await;
    assert!(begun.is_err(), "the caller left before the answer");
}

/// The failure in two callers: one leaves during its `BEGIN`, then another
/// asks for a snapshot on the same connection. PostgreSQL refuses it
/// there, and the transaction neither caller's driver knows of has failed, so
/// nothing later can run on that connection. (After the first caller alone,
/// the next plain transaction commits what was left open and hides it.)
async fn poison(pool: &PgPool) {
    leave_while_beginning(pool).await;
    drop(db::scoped_snapshot(pool).await);
}

async fn backend(pool: &PgPool) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(pool)
        .await
        .expect("a healthy connection")
}

#[tokio::test]
async fn requests_and_workers_outlive_a_caller_that_left() {
    let Some(setup) = setup("pool_recovery").await else {
        return;
    };
    let space = create_project(&setup, "POOL", "Pool").await;
    let (_, token) = create_agent(&setup.app, &setup.browser, &space, "Rook", "rook").await;
    let url = std::env::var("AGENT_WORKSPACE_DATABASE_URL").expect("database URL");

    // One connection, so whatever it is left in is what the next one gets.
    let pool = server_pool(&setup.pool, 1).await;
    let app = test_app(pool.clone(), &url);
    let session = initialize(&app, &token).await;
    let session = session.as_deref().unwrap_or_default();
    let (_, worker) = second_process(&pool);

    for round in 0..4 {
        poison(&pool).await;
        let (status, body) = send(
            &app,
            setup
                .browser
                .request("GET", "/api/v1/projects", None, Value::Null),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "round {round}: {body}");

        poison(&pool).await;
        let answer = tool(&app, &token, session, "space_list", json!({})).await;
        assert_eq!(answer["outcome"], "ok", "round {round}: {answer}");

        poison(&pool).await;
        run_jobs(&worker).await;

        poison(&pool).await;
        let (status, body) = send(
            &app,
            setup
                .browser
                .request("GET", "/health/ready", None, Value::Null),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "round {round}: {body}");
    }
    pool.close().await;
}

#[tokio::test]
async fn only_a_connection_left_in_a_transaction_is_replaced() {
    let Some(setup) = setup("pool_replaces").await else {
        return;
    };
    let pool = server_pool(&setup.pool, 1).await;

    let first = backend(&pool).await;
    // Rolled back by the driver, which knew of the transaction.
    let mut failed = pool.begin().await.expect("begin");
    sqlx::query("SELECT 1/0")
        .execute(&mut *failed)
        .await
        .expect_err("division by zero");
    drop(failed);
    assert_eq!(backend(&pool).await, first, "a clean connection is kept");

    leave_while_beginning(&pool).await;
    let second = backend(&pool).await;
    assert_ne!(second, first, "left open");

    pool.begin_with("BEGIN; SELECT 1/0")
        .await
        .expect_err("the begin fails");
    assert_ne!(backend(&pool).await, second, "left failed");

    // Many callers at once, most of them leaving at some point.
    let busy = server_pool(&setup.pool, 4).await;
    let callers = (0..200_u64).map(|caller| {
        let busy = busy.clone();
        async move {
            let work = async {
                let mut snapshot = db::scoped_snapshot(&busy).await?;
                let mode = sqlx::query_scalar::<_, String>("SHOW transaction_isolation")
                    .fetch_one(&mut *snapshot)
                    .await?;
                snapshot.commit().await?;
                Ok::<_, sqlx::Error>(mode)
            };
            if caller % 4 == 0 {
                assert_eq!(work.await.expect("a caller that stays"), "repeatable read");
            } else {
                let _ = tokio::time::timeout(Duration::from_micros(caller * 53 % 5000), work).await;
            }
        }
    });
    futures_util::future::join_all(callers).await;
    pool.close().await;
    busy.close().await;
}
