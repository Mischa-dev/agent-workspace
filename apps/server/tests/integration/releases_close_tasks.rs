//! AWD-353: a task closes by itself when its work goes live, and only then.
//!
//! What a mistake here would cost silently: work someone was asked to look
//! at closed before they looked, a reopened task closed again, a task about
//! newer work closed by an older release, or a task closed as an account
//! that may not change it. Nothing here reaches a code host: the commits
//! one would answer with are given by the test.

use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use agent_workspace_server::{
    code_host::releases::{self, Commit},
    github::{AutomationJob, apply_pull_request_automation},
};

use super::{
    ci_wakes::{Repository, connect_repository, link, pull_request, task},
    support::{
        app::tool,
        as_job, as_server_job,
        callers::Agent,
        run_due_jobs,
        world::{Workspace, WorldBuilder},
    },
};

const TRUSTED: &str = "AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS";

/// What a tool answered: its value, or the whole answer when it refused.
async fn call(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    if answer["outcome"] == "ok" {
        answer["value"].clone()
    } else {
        answer
    }
}

/// One operation as the workspace's owner, in the browser.
async fn owner(world: &Workspace, name: &str, input: Value) -> Value {
    let (status, body) = world
        .owner
        .browser
        .op_in(&world.app, world.organization, name, input)
        .await;
    assert_eq!(status, StatusCode::OK, "{name}: {body}");
    body
}

/// The kind of status a task is in, and its version.
async fn standing(world: &Workspace, task: Uuid) -> (String, i64) {
    sqlx::query_as::<_, (String, i64)>(
        "SELECT status.semantic_category, item.version FROM task_rows item \
         JOIN work_item_statuses status ON status.id = item.status_id WHERE item.id = $1",
    )
    .bind(task)
    .fetch_one(world.pool())
    .await
    .expect("task")
}

async fn category(world: &Workspace, task: Uuid) -> String {
    standing(world, task).await.0
}

/// Moves a task to a kind of status as `agent`.
async fn moved(world: &Workspace, agent: &Agent, task: Uuid, to: &str) {
    let (_, version) = standing(world, task).await;
    let answer = call(
        world,
        agent,
        "task_update",
        json!({ "taskId": task, "expectedVersion": version, "status": to }),
    )
    .await;
    assert_eq!(category(world, task).await, to, "{answer}");
}

async fn give(world: &Workspace, task: Uuid, to: Uuid) {
    let (_, version) = standing(world, task).await;
    owner(
        world,
        "task_update",
        json!({ "taskId": task, "expectedVersion": version, "assignee": to }),
    )
    .await;
}

/// Makes every held task due, and settles.
async fn settle(world: &Workspace) {
    sqlx::query("UPDATE code_release_tasks SET look_again_at = now() WHERE outcome = 'waiting'")
        .execute(world.pool())
        .await
        .expect("due");
    as_server_job(releases::settle_due(world.pool(), Uuid::now_v7()))
        .await
        .expect("settle");
}

/// What a task waits on, as the list says it.
async fn waiting_on(world: &Workspace, agent: &Agent, task: Uuid) -> Value {
    let listed = call(world, agent, "task_waiting_list", json!({ "task": task })).await;
    listed["tasks"][0].clone()
}

async fn key(world: &Workspace, task: Uuid) -> String {
    sqlx::query_scalar::<_, String>(
        "SELECT space.project_key || '-' || item.number FROM task_rows item \
         JOIN projects space ON space.id = item.project_id WHERE item.id = $1",
    )
    .bind(task)
    .fetch_one(world.pool())
    .await
    .expect("key")
}

#[tokio::test]
async fn a_reported_release_closes_what_nothing_holds() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .custom_role(
            "Deployer",
            &["projects.view", "tasks.view", "code.view", "code.publish"],
        )
        .build("releases_report")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let space = world.project("WORK").to_owned();

    let finished = task(&world, "WORK", "Finished").await;
    let asked = task(&world, "WORK", "Someone was asked").await;
    let unchecked = task(&world, "WORK", "Not checked yet").await;
    let going = task(&world, "WORK", "Still going").await;
    let later = task(&world, "WORK", "Finished later").await;
    give(&world, finished, rook.actor).await;
    let (_, version) = standing(&world, unchecked).await;
    owner(
        &world,
        "task_criteria_update",
        json!({ "taskId": unchecked, "expectedVersion": version, "operations": [
            { "op": "add", "text": "It works" },
            { "op": "add", "text": "Someone looked" },
        ] }),
    )
    .await;
    for done in [finished, asked, unchecked] {
        moved(&world, rook, done, "review").await;
    }
    give(&world, asked, world.owner.actor).await;
    for started in [going, later] {
        moved(&world, rook, started, "started").await;
    }

    assert_eq!(
        waiting_on(&world, rook, finished).await["waitingOn"],
        "nobody"
    );
    let held = waiting_on(&world, rook, asked).await;
    assert_eq!(held["waitingOn"], "person", "{held}");
    assert_eq!(
        held["person"]["id"],
        world.owner.actor.to_string(),
        "{held}"
    );
    assert!(held["person"]["name"].is_string(), "{held}");
    assert_eq!(
        waiting_on(&world, rook, going).await["waitingOn"],
        Value::Null
    );

    let mut notes = Vec::new();
    for named in [finished, asked, unchecked, going, later] {
        notes.push(format!("Do it ({}) (#1)", key(&world, named).await));
    }
    let reported = call(
        &world,
        rook,
        "release_report",
        json!({ "space": space, "name": "1.4.0", "notes": notes.join("\n") }),
    )
    .await;
    assert_eq!(reported["created"], true, "{reported}");
    assert_eq!(
        reported["release"]["tasks"].as_array().map(Vec::len),
        Some(5),
        "{reported}"
    );
    // This one gets to review after the version went live: it is about
    // something newer.
    moved(&world, rook, later, "review").await;
    settle(&world).await;

    assert_eq!(category(&world, finished).await, "completed");
    assert_eq!(category(&world, asked).await, "review");
    assert_eq!(category(&world, unchecked).await, "verification");
    assert_eq!(category(&world, going).await, "started");
    assert_eq!(category(&world, later).await, "review");
    let listed = call(&world, rook, "release_list", json!({ "space": space })).await;
    let outcome = |task: Uuid| {
        listed["releases"][0]["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .find(|held| held["id"] == task.to_string())
            .map(|held| (held["became"].clone(), held["heldBy"].clone()))
            .unwrap_or_else(|| panic!("{listed}"))
    };
    assert_eq!(outcome(finished), (json!("closed"), Value::Null));
    assert_eq!(outcome(asked), (json!("waiting"), json!("person")));
    assert_eq!(outcome(unchecked), (json!("waiting"), json!("criteria")));
    assert_eq!(outcome(later), (json!("left"), Value::Null));
    // A space is named by its key as well as its id.
    let space_key: String =
        sqlx::query_scalar("SELECT project_key FROM projects WHERE id = $1::uuid")
            .bind(&space)
            .fetch_one(world.pool())
            .await
            .expect("key");
    let by_key = call(&world, rook, "release_list", json!({ "space": space_key })).await;
    assert_eq!(by_key["releases"], listed["releases"]);

    // The person looks and hands it back: it closes without another release.
    give(&world, asked, rook.actor).await;
    settle(&world).await;
    assert_eq!(category(&world, asked).await, "completed");

    // Reopening holds: the same release never closes a task twice.
    moved(&world, rook, finished, "started").await;
    moved(&world, rook, finished, "review").await;
    settle(&world).await;
    assert_eq!(category(&world, finished).await, "review");

    // Reporting a release gives no right to change tasks: an account that
    // can't edit them closes nothing.
    sqlx::query(
        "UPDATE project_memberships SET role_id = $3::uuid \
         WHERE project_id = $1::uuid AND actor_id = $2",
    )
    .bind(&space)
    .bind(rook.actor)
    .bind(&world.roles["Deployer"])
    .execute(world.pool())
    .await
    .expect("a role that can't edit tasks");
    let reported = call(
        &world,
        rook,
        "release_report",
        json!({ "space": space, "tasks": [key(&world, finished).await] }),
    )
    .await;
    assert_eq!(reported["created"], true, "{reported}");
    settle(&world).await;
    assert_eq!(category(&world, finished).await, "review");

    // With closing switched off, a release closes nothing for anyone.
    owner(
        &world,
        "release_settings_set",
        json!({ "space": space, "finishOn": "off" }),
    )
    .await;
    owner(
        &world,
        "release_report",
        json!({ "space": space, "tasks": [finished] }),
    )
    .await;
    settle(&world).await;
    assert_eq!(category(&world, finished).await, "review");
    world.finish().await;
}

/// A page that answers with the commit running now, as the test sets it.
async fn version_page() -> (String, Arc<Mutex<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let origin = format!("http://{}", listener.local_addr().expect("address"));
    let running = Arc::new(Mutex::new(String::new()));
    let answer = running.clone();
    let app = axum::Router::new().route(
        "/version",
        axum::routing::get(move || {
            let commit = answer.lock().expect("lock").clone();
            async move { axum::Json(json!({ "version": "1", "commit": commit })) }
        }),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });
    (origin, running)
}

/// Asks the address now, as the job would when its time comes.
async fn look(world: &Workspace) {
    sqlx::query("UPDATE code_live_sources SET next_check_at = now()")
        .execute(world.pool())
        .await
        .expect("due");
    as_server_job(releases::check_live(&world.state))
        .await
        .expect("check");
}

/// Merges a pull request as the code host's sync would store it.
async fn merged(world: &Workspace, pull_request: Uuid, sha: &str) {
    sqlx::query(
        "UPDATE github_pull_requests SET state = 'merged', merged_at = now(), \
             merge_commit_sha = $2 WHERE id = $1",
    )
    .bind(pull_request)
    .bind(sha)
    .execute(world.pool())
    .await
    .expect("merge");
    let (project_id, integration) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT pull_request.project_id, installation.integration_actor_id \
         FROM github_pull_requests pull_request \
         JOIN github_installations installation \
           ON installation.id = pull_request.github_installation_id \
         WHERE pull_request.id = $1",
    )
    .bind(pull_request)
    .fetch_one(world.pool())
    .await
    .expect("integration");
    as_job(
        world.organization,
        apply_pull_request_automation(
            world.pool(),
            AutomationJob {
                job_id: Uuid::now_v7(),
                project_id,
                pull_request_id: pull_request,
                integration_actor_id: integration,
            },
            1,
            "merged",
            false,
        ),
    )
    .await
    .expect("automation");
}

fn commit(sha: &str, subject: &str, landed_at: DateTime<Utc>) -> Commit {
    Commit {
        sha: sha.to_owned(),
        subject: subject.to_owned(),
        landed_at,
    }
}

async fn newest_release(world: &Workspace, repository: &Repository) -> Uuid {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM code_releases WHERE repository_id = $1 ORDER BY live_at DESC LIMIT 1",
    )
    .bind(repository.id)
    .fetch_one(world.pool())
    .await
    .expect("a release")
}

/// The newest release, once the code host has "answered" with `commits`.
async fn brought(world: &Workspace, repository: &Repository, commits: &[Commit]) -> Uuid {
    let release = newest_release(world, repository).await;
    as_job(world.organization, async {
        let mut transaction = world.pool().begin().await.expect("begin");
        releases::read_commits(&mut transaction, release, commits)
            .await
            .expect("commits");
        transaction.commit().await.expect("commit");
    })
    .await;
    release
}

#[tokio::test]
async fn an_address_says_what_is_live_and_its_commits_name_the_tasks() {
    let (origin, running) = version_page().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .config(TRUSTED, origin.clone())
        .build("releases_address")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let space = world.project("WORK").to_owned();
    let repository = connect_repository(&world, "WORK", "octo-org/app", false).await;
    let (first, second) = ("1".repeat(40), "2".repeat(40));

    // Setting the address is for who manages code, not every member.
    let address = json!({
        "repository": repository.id,
        "address": format!("{origin}/version"),
    });
    let refused = call(&world, rook, "release_address_set", address.clone()).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let (status, refused) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "release_address_set",
            json!({ "repository": repository.id, "address": "http://169.254.169.254/" }),
        )
        .await;
    assert!(status.is_client_error(), "{refused}");
    owner(&world, "release_address_set", address).await;

    // An answer without a commit is a failure someone can read, no release.
    look(&world).await;
    let listed = call(&world, rook, "release_list", json!({ "space": space })).await;
    assert_eq!(listed["sources"][0]["failure"], "no_commit", "{listed}");
    assert_eq!(listed["releases"], json!([]), "{listed}");

    let old = task(&world, "WORK", "Landed before it was in review").await;
    let recent = task(&world, "WORK", "Landed while it was in review").await;
    let merging = task(&world, "WORK", "Merged by its pull request").await;
    let open = task(&world, "WORK", "One pull request still open").await;
    let undone = task(&world, "WORK", "Taken back again").await;
    let newer = task(&world, "WORK", "More of it merged since").await;
    let looked = task(&world, "WORK", "Rolled back while someone looked").await;
    for done in [old, recent, merging, open, undone, newer, looked] {
        moved(&world, rook, done, "review").await;
    }
    give(&world, looked, world.owner.actor).await;
    let now = Utc::now();

    // The first version seen: it may hold years of work, so only a commit
    // that landed while its task was in review counts.
    running.lock().expect("lock").clone_from(&first);
    look(&world).await;
    look(&world).await;
    let recorded = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM code_releases")
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(recorded, 1, "the same commit twice is one release");
    // With no code host to ask, the release says so.
    run_due_jobs(&world.state).await;
    let listed = call(&world, rook, "release_list", json!({ "space": space })).await;
    assert_eq!(
        listed["releases"][0]["unreadBecause"], "not_connected",
        "{listed}"
    );
    brought(
        &world,
        &repository,
        &[
            commit(
                &"a".repeat(40),
                &format!("Old ({})", key(&world, old).await),
                now - Duration::days(3),
            ),
            commit(
                &"b".repeat(40),
                &format!("{}: recent", key(&world, recent).await),
                now,
            ),
            commit(
                &"e".repeat(40),
                &format!("Speed it up ({})", key(&world, undone).await),
                now,
            ),
            commit(
                &"f".repeat(40),
                &format!("Revert \"Speed it up ({})\"", key(&world, undone).await),
                now + Duration::minutes(5),
            ),
        ],
    )
    .await;
    settle(&world).await;
    assert_eq!(category(&world, old).await, "review");
    assert_eq!(category(&world, recent).await, "completed");
    assert_eq!(category(&world, undone).await, "review", "taken back");

    // The next one holds a merge: its task is found by the pull request,
    // and went to verification on the merge.
    let merge = pull_request(&world, "WORK", &repository, 7).await;
    let still_open = pull_request(&world, "WORK", &repository, 8).await;
    link(&world, "WORK", merge, merging).await;
    link(&world, "WORK", merge, open).await;
    link(&world, "WORK", still_open, open).await;
    let more = pull_request(&world, "WORK", &repository, 9).await;
    link(&world, "WORK", merge, newer).await;
    link(&world, "WORK", more, newer).await;
    merged(&world, merge, &"c".repeat(40)).await;
    assert_eq!(category(&world, merging).await, "verification");
    assert_eq!(
        waiting_on(&world, rook, merging).await["waitingOn"],
        "release"
    );
    let looking = commit(
        &"8".repeat(40),
        &format!("Look at this ({})", key(&world, looked).await),
        Utc::now(),
    );
    running.lock().expect("lock").clone_from(&second);
    look(&world).await;
    brought(
        &world,
        &repository,
        &[
            commit(&"d".repeat(40), "Merge offline mode (#7)", Utc::now()),
            looking.clone(),
        ],
    )
    .await;
    settle(&world).await;
    assert_eq!(category(&world, merging).await, "completed");
    assert_eq!(category(&world, open).await, "verification");
    let held = waiting_on(&world, rook, open).await;
    assert_eq!(held["waitingOn"], "pull_request", "{held}");
    assert_eq!(held["pullRequest"]["number"], 8, "{held}");
    assert_eq!(held["live"]["commit"], json!(second), "{held}");

    // The rest of a task's work merges, but the running version doesn't hold
    // it yet: the old release must not close it.
    assert_eq!(category(&world, newer).await, "verification");
    sqlx::query("UPDATE code_release_tasks SET landed_at = landed_at - interval '1 hour'")
        .execute(world.pool())
        .await
        .expect("an hour later");
    merged(&world, more, &"9".repeat(40)).await;
    settle(&world).await;
    assert_eq!(category(&world, newer).await, "verification", "not live");

    // The version before is put back while someone still looks. Until that
    // is known nothing settles, and then their answer closes nothing.
    running.lock().expect("lock").clone_from(&first);
    look(&world).await;
    give(&world, looked, rook.actor).await;
    settle(&world).await;
    assert_eq!(category(&world, looked).await, "review", "being read");
    let back = newest_release(&world, &repository).await;
    as_job(world.organization, async {
        let mut transaction = world.pool().begin().await.expect("begin");
        releases::went_back(&mut transaction, back)
            .await
            .expect("went back");
        transaction.commit().await.expect("commit");
    })
    .await;
    settle(&world).await;
    assert_eq!(category(&world, looked).await, "review", "rolled back");
    assert_eq!(
        waiting_on(&world, rook, looked).await["live"],
        Value::Null,
        "no longer live"
    );
    // Brought again, the same commit closes it.
    running.lock().expect("lock").clone_from(&second);
    look(&world).await;
    brought(&world, &repository, std::slice::from_ref(&looking)).await;
    // A newer version that takes the work back stops it too, while someone
    // looks, whether the revert names the task or only its pull request.
    let again = task(&world, "WORK", "Reverted by its pull request").await;
    moved(&world, rook, again, "review").await;
    let twelfth = pull_request(&world, "WORK", &repository, 12).await;
    link(&world, "WORK", twelfth, again).await;
    merged(&world, twelfth, &"7".repeat(40)).await;
    give(&world, again, world.owner.actor).await;
    give(&world, looked, world.owner.actor).await;
    let version = |digit: &str| digit.repeat(40);
    running.lock().expect("lock").clone_from(&version("3"));
    look(&world).await;
    brought(
        &world,
        &repository,
        &[commit(&"7".repeat(40), "Search offline (#12)", Utc::now())],
    )
    .await;
    settle(&world).await;
    running.lock().expect("lock").clone_from(&version("4"));
    look(&world).await;
    let taken_back = Utc::now() + Duration::minutes(5);
    brought(
        &world,
        &repository,
        &[
            commit(
                &"5".repeat(40),
                &format!("Revert \"{}\"", looking.subject),
                taken_back,
            ),
            commit(
                &"6".repeat(40),
                "Revert \"Search offline (#12)\" (#13)",
                taken_back,
            ),
        ],
    )
    .await;
    for held in [looked, again] {
        give(&world, held, rook.actor).await;
    }
    settle(&world).await;
    assert_eq!(category(&world, looked).await, "review", "reverted");
    assert_ne!(category(&world, again).await, "completed", "reverted");
    // Brought in once more, by a new commit, it closes.
    running.lock().expect("lock").clone_from(&version("5"));
    look(&world).await;
    let looking = Commit {
        landed_at: taken_back + Duration::minutes(1),
        ..looking
    };
    brought(&world, &repository, &[looking]).await;
    settle(&world).await;
    assert_eq!(category(&world, looked).await, "completed");

    // Where tasks close at the merge, the last merge closes it.
    owner(
        &world,
        "release_settings_set",
        json!({ "space": space, "finishOn": "merge" }),
    )
    .await;
    moved(&world, rook, open, "started").await;
    moved(&world, rook, open, "review").await;
    merged(&world, still_open, &"e".repeat(40)).await;
    assert_eq!(category(&world, open).await, "completed");
    world.finish().await;
}
