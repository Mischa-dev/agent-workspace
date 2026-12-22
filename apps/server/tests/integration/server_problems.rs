//! AWD-301: problems with the server, told in the app. The silent failures:
//! a problem nobody is told about, one told every minute, one told to
//! someone who doesn't run the server, and an agent asked to look first
//! that never answers while the operators wait for it.

use agent_workspace_server::server_problems::round;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::support::{
    callers::{Call, Caller, drain_events},
    world::{Workspace, WorldBuilder},
};

/// A server whose files live in a folder that exists, as a real one's do:
/// the round looks at the room left there.
fn server(files: &tempfile::TempDir) -> WorldBuilder {
    WorldBuilder::default()
        .config(
            "AGENT_WORKSPACE_DATA_ROOT",
            files.path().to_string_lossy().into_owned(),
        )
        .config(
            "AGENT_WORKSPACE_PROVIDER_HOME_ROOT",
            files.path().join("profiles").to_string_lossy().into_owned(),
        )
        .config("AGENT_WORKSPACE_MINIMUM_FREE_BYTES", "1073741824")
}

/// A job of `kind` that failed for good a while ago, with nothing after it.
async fn dead_job(pool: &PgPool, kind: &str) {
    sqlx::query(
        "INSERT INTO background_jobs (id, kind, state, attempts, last_error, finished_at) \
         VALUES ($1, $2, 'dead', 8, 'it ran out of time', now() - interval '10 minutes')",
    )
    .bind(Uuid::now_v7())
    .bind(kind)
    .execute(pool)
    .await
    .expect("dead job");
}

async fn worked(pool: &PgPool, kind: &str) {
    sqlx::query(
        "INSERT INTO background_jobs (id, kind, state, attempts, finished_at) \
         VALUES ($1, $2, 'succeeded', 1, now())",
    )
    .bind(Uuid::now_v7())
    .bind(kind)
    .execute(pool)
    .await
    .expect("a run that worked");
}

/// Everyone still told of a server problem: who, and the row's detail.
async fn told(pool: &PgPool) -> Vec<(Uuid, Value)> {
    sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT recipient_actor_id, detail FROM notifications \
         WHERE kind = 'server_problem' AND archived_at IS NULL ORDER BY created_at",
    )
    .fetch_all(pool)
    .await
    .expect("told")
}

async fn problems(world: &Workspace) -> Value {
    let (status, body) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_problem_list",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// A round as the job runner runs it: server-wide.
async fn look(world: &Workspace) {
    agent_workspace_server::tenancy::system("jobs.server", round(&world.state))
        .await
        .expect("round");
}

#[tokio::test]
async fn an_operator_is_told_once_and_the_problem_clears_by_itself() {
    let files = tempfile::tempdir().expect("data folder");
    let Some(world) = server(&files)
        .project("WORK")
        .person("lena", "admin")
        .agent("rook", "member")
        .build("server_problems_told")
        .await
    else {
        return;
    };
    let pool = world.pool();
    look(&world).await;
    assert_eq!(told(pool).await, [], "a healthy server says nothing");

    dead_job(pool, "push.deliver").await;
    for _ in 0..3 {
        look(&world).await;
    }
    let heard = told(pool).await;
    assert_eq!(
        heard.len(),
        1,
        "told once, and only the operator: {heard:?}"
    );
    assert_eq!(heard[0].0, world.owner.actor);
    // Which problem it is, never what an error said (it goes to the phone's
    // push service as an id, and to the inbox as words made from this).
    assert!(!heard[0].1.to_string().contains("ran out of time"));
    let (status, inbox) = world
        .owner
        .call(
            &world.app,
            Call::Http {
                method: "GET",
                path: "/api/v1/inbox".to_owned(),
                body: Value::Null,
            },
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    let shown = &inbox["notifications"][0];
    assert_eq!(
        shown["title"], "Background work failed: phone alerts",
        "{inbox}"
    );
    assert_eq!(shown["attention"], "needs_you", "{inbox}");
    assert!(
        shown["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("/w/") && href.ends_with("/settings/server")),
        "{inbox}"
    );
    let listed = problems(&world).await;
    assert_eq!(listed["open"][0]["key"], "job_dead", "{listed}");
    assert!(
        listed["open"][0]["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("it ran out of time")),
        "{listed}"
    );

    // Whoever manages the workspace doesn't run the server, and nor does an
    // agent nobody set to look.
    let (status, refused) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_problem_list",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (_, refused) = world.agents["rook"]
        .call(
            &world.app,
            Call::Tool {
                name: "server_problem_list",
                arguments: json!({}),
            },
        )
        .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    for (operation, input) in [
        (
            "server_problem_hide",
            json!({"problemId": listed["open"][0]["id"]}),
        ),
        (
            "server_first_look_set",
            json!({"account": world.agents["rook"].actor}),
        ),
    ] {
        let (status, refused) = world.people["lena"]
            .browser
            .op_in(&world.app, world.organization, operation, input)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{operation}: {refused}");
    }

    // The next one works: it leaves the inbox, and the list says it is over.
    worked(pool, "push.deliver").await;
    look(&world).await;
    assert_eq!(told(pool).await, []);
    let listed = problems(&world).await;
    assert_eq!(listed["open"], json!([]), "{listed}");
    assert_eq!(listed["cleared"][0]["key"], "job_dead", "{listed}");

    // Failing again straight after is the same problem: open again, and
    // nobody is told a second time.
    sqlx::query("DELETE FROM background_jobs WHERE state = 'succeeded'")
        .execute(pool)
        .await
        .expect("as if it never worked");
    look(&world).await;
    assert_eq!(told(pool).await, []);
    let listed = problems(&world).await;
    assert_eq!(listed["open"].as_array().map(Vec::len), Some(1), "{listed}");
    // A day later it is a new one.
    worked(pool, "push.deliver").await;
    look(&world).await;
    sqlx::query("UPDATE server_problems SET cleared_at = now() - interval '1 day'")
        .execute(pool)
        .await
        .expect("a day later");
    sqlx::query("DELETE FROM background_jobs WHERE state = 'succeeded'")
        .execute(pool)
        .await
        .expect("fails again");
    look(&world).await;
    assert_eq!(told(pool).await.len(), 1);
}

/// AWD-276: a sweep that failed on one row every three seconds, for days.
#[tokio::test]
async fn a_sweep_that_keeps_leaving_a_row_out_is_one_problem_until_it_stops() {
    let files = tempfile::tempdir().expect("data folder");
    let Some(world) = server(&files).build("server_problems_sweep").await else {
        return;
    };
    let pool = world.pool();
    for _ in 0..5 {
        agent_workspace_server::jobs::row_failed(
            pool,
            "replies.sweep",
            Uuid::now_v7(),
            agent_workspace_server::error::AppError::Internal("a row it can't read"),
        )
        .await
        .expect("the sweep goes on");
    }
    look(&world).await;
    assert_eq!(told(pool).await.len(), 1);
    let listed = problems(&world).await;
    let id = listed["open"][0]["id"].clone();
    assert_eq!(
        listed["open"][0]["headline"],
        "Some background work is being skipped: agents' replies"
    );

    // Hidden, it is out of the inbox and stays quiet while it goes on.
    let (status, hidden) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_problem_hide",
            json!({"problemId": id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{hidden}");
    assert_eq!(hidden["hidden"], true, "{hidden}");
    look(&world).await;
    assert_eq!(told(pool).await, []);
    // An alert in a workspace other than the one it was hidden from, which
    // the hiding itself can't reach, goes with the next round.
    sqlx::query("UPDATE notifications SET archived_at = NULL WHERE kind = 'server_problem'")
        .execute(pool)
        .await
        .expect("another operator's");
    assert_eq!(told(pool).await.len(), 1);
    look(&world).await;
    assert_eq!(told(pool).await, []);

    // So does one that only ever went out as a push: read, it isn't sent
    // when quiet hours end.
    sqlx::query("UPDATE notifications SET read_at = NULL WHERE kind = 'server_problem'")
        .execute(pool)
        .await
        .expect("push only");
    look(&world).await;
    let unread = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM notifications WHERE kind = 'server_problem' AND read_at IS NULL",
    )
    .fetch_one(pool)
    .await
    .expect("unread");
    assert_eq!(unread, 0);

    // Quiet for longer than any sweep waits between rounds: it is over.
    sqlx::query(
        "UPDATE server_problems SET first_seen_at = now() - interval '5 hours', \
         last_seen_at = now() - interval '4 hours'",
    )
    .execute(pool)
    .await
    .expect("quiet");
    look(&world).await;
    assert_eq!(problems(&world).await["open"], json!([]));
}

#[tokio::test]
async fn an_agent_looks_first_and_the_operator_hears_either_way() {
    let files = tempfile::tempdir().expect("data folder");
    let Some(world) = server(&files)
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("server_problems_first_look")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let rook = &world.agents["rook"];
    let (status, set) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_first_look_set",
            json!({"account": rook.actor}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["firstLook"]["accountId"], json!(rook.actor), "{set}");
    // Someone whose answer the server couldn't recognize isn't taken, and
    // rook stays.
    let (status, refused) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_first_look_set",
            json!({"account": world.people["lena"].actor}),
        )
        .await;
    assert!(status.is_client_error(), "{refused}");
    assert!(refused.to_string().contains("reply requests"), "{refused}");
    assert_eq!(
        problems(&world).await["firstLook"]["accountId"],
        json!(rook.actor)
    );

    dead_job(pool, "push.deliver").await;
    look(&world).await;
    drain_events(&world.state).await;
    look(&world).await;
    assert_eq!(told(pool).await, [], "rook has half an hour first");
    // Asked once, in a message that wakes it.
    let asked_about = async |subject: &'static str| {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT request.id FROM reply_requests request \
             JOIN server_problems problem ON problem.asked_message_id = request.message_id \
             WHERE request.agent_actor_id = $1 AND problem.subject = $2",
        )
        .bind(rook.actor)
        .bind(subject)
        .fetch_one(pool)
        .await
        .expect("rook was asked")
    };
    let request = asked_about("push.deliver").await;
    // It can read what the operators read.
    let tool = async |name: &'static str, arguments: Value| {
        rook.call(&world.app, Call::Tool { name, arguments })
            .await
            .1
    };
    let listed = tool("server_problem_list", json!({})).await;
    assert_eq!(listed["value"]["open"][0]["key"], "job_dead", "{listed}");

    // It answers: the owner has that answer in the DM, so no second alert.
    let answer = async |request: Uuid| {
        let claimed = tool("reply_claim", json!({"requestId": request})).await;
        assert_eq!(claimed["outcome"], "ok", "{claimed}");
        let answered = tool(
            "reply_send",
            json!({
                "requestId": request,
                "generation": claimed["value"]["request"]["generation"],
                "text": "The push service was down for ten minutes.",
            }),
        )
        .await;
        assert_eq!(answered["outcome"], "ok", "{answered}");
    };
    answer(request).await;
    look(&world).await;
    assert_eq!(told(pool).await, []);
    let listed = problems(&world).await;
    assert_eq!(listed["open"][0]["answered"], true, "{listed}");

    // The next problem gets no answer: after half an hour the owner is told,
    // and told that nobody answered.
    dead_job(pool, "files.cleanup").await;
    look(&world).await;
    drain_events(&world.state).await;
    look(&world).await;
    assert_eq!(told(pool).await, []);
    sqlx::query(
        "UPDATE server_problems SET asked_at = now() - interval '31 minutes' \
         WHERE subject = 'files.cleanup'",
    )
    .execute(pool)
    .await
    .expect("half an hour later");
    look(&world).await;
    let heard = told(pool).await;
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].1["unanswered"], true, "{heard:?}");

    // Someone else who runs the server takes over who looks first before the
    // answer comes. It is in the DM of whoever asked, so the other is told.
    let lena = world.people["lena"].actor;
    sqlx::query("INSERT INTO server_roles (account_id, role) VALUES ($1, 'operator')")
        .bind(lena)
        .execute(pool)
        .await
        .expect("lena runs it too");
    dead_job(pool, "threads.summary").await;
    look(&world).await;
    drain_events(&world.state).await;
    let request = asked_about("threads.summary").await;
    sqlx::query("UPDATE server_first_look SET set_by_account_id = $1")
        .bind(lena)
        .execute(pool)
        .await
        .expect("lena takes over");
    answer(request).await;
    look(&world).await;
    let heard = told(pool)
        .await
        .into_iter()
        .filter(|(_, detail)| detail["subject"] == "threads.summary")
        .map(|(recipient, _)| recipient)
        .collect::<Vec<_>>();
    assert_eq!(heard, [lena]);

    // Set by someone who doesn't run the server any more: nobody is asked
    // by it, and what it let rook read is closed too.
    sqlx::query("UPDATE server_first_look SET set_by_account_id = $1")
        .bind(rook.actor)
        .execute(pool)
        .await
        .expect("set by someone else");
    let refused = tool("server_problem_list", json!({})).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    assert_eq!(problems(&world).await["firstLook"], Value::Null);
}
