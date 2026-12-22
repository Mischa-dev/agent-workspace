//! AWD-281 and AWD-282: an account that watches a repository is woken,
//! without anyone mentioning it, when the checks of a linked pull request
//! change and when a workflow it names finishes.
//!
//! What a mistake here would cost silently: a wake for an account that may
//! no longer see the code, a wake that reaches another account or another
//! space, the same result told twice (each wake can start work that
//! costs), an older attempt told after a newer one, and a finished run
//! told on a webhook's word alone. Each is pinned below against a real
//! receiver. Nothing here reaches a code host: what one would report is
//! written to the fixture's own database.

use std::sync::{Arc, Mutex};

use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use uuid::Uuid;

use agent_workspace_server::code_host::watches::{self, FinishedRun, Recorded};

use super::support::{
    app::{mcp, next_request_id, send, tool},
    as_job,
    callers::Agent,
    world::{Workspace, WorldBuilder},
};

const TRUSTED: &str = "AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS";
const WORKFLOW: &str = ".github/workflows/release.yml";
const WEBHOOK_SECRET: &str = "ci-wakes-webhook-secret-with-at-least-32-bytes";
const APP_ID: i64 = 4_442_593;

/// A callback that keeps what it is posted and echoes a challenge.
#[derive(Clone)]
struct Receiver {
    origin: String,
    posts: Arc<Mutex<Vec<(String, HeaderMap, String)>>>,
}

impl Receiver {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let receiver = Self {
            origin: format!("http://{}", listener.local_addr().expect("address")),
            posts: Arc::default(),
        };
        let route = |path: &'static str, kept: Receiver| {
            axum::routing::post(move |headers: HeaderMap, body: String| {
                let kept = kept.clone();
                async move {
                    kept.posts
                        .lock()
                        .expect("lock")
                        .push((path.to_owned(), headers, body.clone()));
                    let posted = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
                    if posted["type"] == "verification" {
                        return (
                            StatusCode::OK,
                            axum::Json(json!({ "challenge": posted["challenge"] })),
                        );
                    }
                    (StatusCode::NO_CONTENT, axum::Json(json!({})))
                }
            })
        };
        let app = axum::Router::new()
            .route("/rook", route("/rook", receiver.clone()))
            .route("/pawn", route("/pawn", receiver.clone()))
            .route("/start", route("/start", receiver.clone()));
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        receiver
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.origin)
    }

    /// The events posted to `path` so far (not the challenge).
    fn events(&self, path: &str) -> Vec<(HeaderMap, Value, String)> {
        self.posts
            .lock()
            .expect("lock")
            .iter()
            .filter(|(to, _, _)| to == path)
            .map(|(_, headers, body)| {
                (
                    headers.clone(),
                    serde_json::from_str::<Value>(body).expect("a JSON post"),
                    body.clone(),
                )
            })
            .filter(|(_, body, _)| body.get("type").is_none())
            .collect()
    }
}

fn header_of(headers: &HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// Whether a post is signed with `secret`, the Standard Webhooks way.
fn signed_with(headers: &HeaderMap, body: &str, secret: &str) -> bool {
    let expected = agent_workspace_server::delivery::sign::standard(
        secret,
        &header_of(headers, "webhook-id"),
        &header_of(headers, "webhook-timestamp"),
        body,
    )
    .expect("sign");
    header_of(headers, "webhook-signature")
        .split(' ')
        .any(|signature| signature == expected)
}

fn secret(byte: u8) -> String {
    format!("whsec_{}", STANDARD.encode([byte; 32]))
}

async fn rpc(world: &Workspace, agent: &Agent, method: &str, params: Value) -> Value {
    let response = mcp(
        &world.app,
        &agent.token,
        Some(&agent.session),
        json!({ "jsonrpc": "2.0", "id": next_request_id(), "method": method, "params": params }),
    )
    .await;
    let bytes = to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    serde_json::from_str(json).unwrap_or_else(|_| panic!("not JSON-RPC: {text}"))
}

/// Subscribes `agent` to `event` over the events extension, as a connected
/// app does; the connection behind the subscription.
async fn subscribe(
    world: &Workspace,
    agent: &Agent,
    event: &str,
    arguments: Value,
    url: &str,
    secret: &str,
) -> Uuid {
    let subscribed = rpc(
        world,
        agent,
        "events/subscribe",
        json!({
            "name": event,
            "arguments": arguments,
            "delivery": { "mode": "webhook", "url": url, "secret": secret },
            "cursor": null,
        }),
    )
    .await;
    let id = subscribed["result"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{subscribed}"));
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM agent_connections WHERE subscription_key = $1 AND state <> 'removed'",
    )
    .bind(id)
    .fetch_one(world.pool())
    .await
    .expect("subscription")
}

/// Sequences the log and pushes what a connection is due, as the pusher's
/// job does.
async fn push(world: &Workspace, connection: Uuid) {
    push_with(&world.state, world, connection).await;
}

async fn push_with(state: &agent_workspace_server::AppState, world: &Workspace, connection: Uuid) {
    agent_workspace_server::events::catch_up(world.pool())
        .await
        .expect("sequence events");
    agent_workspace_server::tenancy::system(
        "events.log",
        agent_workspace_server::delivery::push::push(state, connection),
    )
    .await
    .expect("push");
}

/// A repository connected in a space, as a code host connection leaves it.
pub(super) struct Repository {
    pub(super) id: Uuid,
    pub(super) installation: Uuid,
    installation_number: i64,
    host_id: i64,
    full_name: String,
}

fn number() -> i64 {
    i64::from((Uuid::now_v7().as_u128() as u32 % 900_000_000) + 1_000)
}

pub(super) async fn connect_repository(
    world: &Workspace,
    project: &str,
    full_name: &str,
    reports_workflow_runs: bool,
) -> Repository {
    connect_repository_as(world, project, full_name, reports_workflow_runs, None).await
}

/// The same, and with `same_as` the space connects the code host
/// repository another space already connected, through the same
/// installation: its own rows for one repository on the code host.
async fn connect_repository_as(
    world: &Workspace,
    project: &str,
    full_name: &str,
    reports_workflow_runs: bool,
    same_as: Option<&Repository>,
) -> Repository {
    let pool = world.pool();
    let space = world.project(project);
    let integration = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO actors (id, kind, status, owner_workspace_id) \
         SELECT $1, 'integration', 'active', organization_id FROM projects WHERE id = $2::uuid",
    )
    .bind(integration)
    .bind(space)
    .execute(pool)
    .await
    .expect("integration account");
    sqlx::query(
        "INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle) \
         VALUES ($1, $2::uuid, $3, 'member', 'Code host', 'code_host_integration')",
    )
    .bind(Uuid::now_v7())
    .bind(space)
    .bind(integration)
    .execute(pool)
    .await
    .expect("integration membership");
    let mut events = vec![
        "push",
        "pull_request",
        "pull_request_review",
        "check_suite",
        "check_run",
    ];
    if reports_workflow_runs {
        events.push("workflow_run");
    }
    let repository = Repository {
        id: Uuid::now_v7(),
        installation: Uuid::now_v7(),
        installation_number: same_as.map_or_else(number, |first| first.installation_number),
        host_id: same_as.map_or_else(number, |first| first.host_id),
        full_name: full_name.to_owned(),
    };
    sqlx::query(
        r#"
        INSERT INTO github_installations (
            id, project_id, integration_actor_id, app_id, installation_id,
            account_id, account_login, target_type, repository_selection,
            metadata_permission, contents_permission, pull_requests_permission,
            checks_permission, actions_permission, subscribed_events, state, enabled,
            last_success_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, 777, 'octo-org', 'Organization', 'selected',
            'read', 'write', 'write', 'read', $6, $7, 'available', true, now()
        )
        "#,
    )
    .bind(repository.installation)
    .bind(space)
    .bind(integration)
    .bind(APP_ID)
    .bind(repository.installation_number)
    .bind(reports_workflow_runs.then_some("read"))
    .bind(&events)
    .execute(pool)
    .await
    .expect("installation");
    let (owner, name) = full_name.split_once('/').expect("owner/name");
    sqlx::query(
        r#"
        INSERT INTO repositories (
            id, project_id, github_repository_id, github_app_installation_id, owner, name,
            clone_url, default_branch, mirror_path, trusted, enabled, preparation_state,
            prepared_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, $6,
            'https://github.com/' || $5 || '/' || $6 || '.git', 'main',
            '/tmp/agent-workspace-test-' || $1::text || '.git', true, true, 'ready', now()
        )
        "#,
    )
    .bind(repository.id)
    .bind(space)
    .bind(repository.host_id)
    .bind(repository.installation_number)
    .bind(owner)
    .bind(name)
    .execute(pool)
    .await
    .expect("repository");
    sqlx::query(
        "INSERT INTO github_installation_repositories (project_id, github_installation_id, \
             repository_id, github_repository_id, access_state, last_verified_at) \
         VALUES ($1::uuid, $2, $3, $4, 'selected', now())",
    )
    .bind(space)
    .bind(repository.installation)
    .bind(repository.id)
    .bind(repository.host_id)
    .execute(pool)
    .await
    .expect("repository access");
    repository
}

/// An open pull request the code host's sync would have stored.
pub(super) async fn pull_request(
    world: &Workspace,
    project: &str,
    repository: &Repository,
    number: i64,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO github_pull_requests (
            id, project_id, repository_id, github_installation_id, github_repository_id,
            pull_request_number, node_id, html_url, head_ref, head_sha, base_ref, title,
            author_login, draft, state, external_created_at, external_updated_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, $6, $7, $8, 'feature', repeat('a', 40), 'main',
            'Offline mode', 'octo', false, 'open', now(), now()
        )
        "#,
    )
    .bind(id)
    .bind(world.project(project))
    .bind(repository.id)
    .bind(repository.installation)
    .bind(repository.host_id)
    .bind(number)
    .bind(format!("PR_{id}"))
    .bind(format!(
        "https://github.com/{}/pull/{number}",
        repository.full_name
    ))
    .execute(world.pool())
    .await
    .expect("pull request");
    id
}

pub(super) async fn task(world: &Workspace, project: &str, title: &str) -> Uuid {
    let (status, made) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "task_create",
            json!({ "projectId": world.project(project), "title": title }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["workItemId"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .parse()
        .expect("task id")
}

pub(super) async fn link(world: &Workspace, project: &str, pull_request: Uuid, task: Uuid) {
    sqlx::query(
        "INSERT INTO github_pull_request_work_item_links (project_id, github_pull_request_id, \
             work_item_id, source, confirmed, created_by_actor_id) \
         VALUES ($1::uuid, $2, $3, 'explicit', true, $4)",
    )
    .bind(world.project(project))
    .bind(pull_request)
    .bind(task)
    .bind(world.owner.actor)
    .execute(world.pool())
    .await
    .expect("link");
}

/// What a sync of the pull request does once it has read it from the code
/// host: stores what it read and says what changed, in one transaction.
async fn synced(
    world: &Workspace,
    project: &str,
    pull_request: Uuid,
    (state, checks, pending, head): (&str, &str, bool, &str),
) {
    let space: Uuid = world.project(project).parse().expect("space");
    as_job(world.organization, async {
        let mut transaction = world.pool().begin().await.expect("begin");
        let before = sqlx::query_as::<_, (String, String, String)>(
            "SELECT state, checks_state, head_sha FROM github_pull_requests WHERE id = $1 \
             FOR UPDATE",
        )
        .bind(pull_request)
        .fetch_one(&mut *transaction)
        .await
        .expect("pull request");
        sqlx::query(
            "UPDATE github_pull_requests SET state = $2, checks_state = $3, head_sha = $4, \
                 merged_at = CASE WHEN $2 = 'merged' THEN now() END, \
                 merge_commit_sha = CASE WHEN $2 = 'merged' THEN $4 END \
             WHERE id = $1",
        )
        .bind(pull_request)
        .bind(state)
        .bind(checks)
        .bind(head)
        .execute(&mut *transaction)
        .await
        .expect("store");
        agent_workspace_server::github::emit_pull_request_facts(
            &mut transaction,
            (&before.0, &before.1, &before.2),
            agent_workspace_server::github::PullRequestSynced {
                project_id: space,
                pull_request_id: pull_request,
                state,
                checks,
                checks_pending: pending,
                head_sha: head,
            },
        )
        .await
        .expect("facts");
        transaction.commit().await.expect("commit");
    })
    .await;
}

async fn watch(world: &Workspace, agent: &Agent, arguments: Value) -> Value {
    tool(
        &world.app,
        &agent.token,
        &agent.session,
        "code_watch_set",
        arguments,
    )
    .await
}

fn watch_id(set: &Value) -> String {
    assert_eq!(set["outcome"], "ok", "{set}");
    set["value"]["watch"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{set}"))
        .to_owned()
}

fn sha(letter: char) -> String {
    letter.to_string().repeat(40)
}

async fn count(world: &Workspace, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(world.pool())
        .await
        .expect("count")
}

/// AWD-281, the whole path: an agent that watches a repository is posted
/// a signed `pull_request.checks_changed` for a linked pull request with
/// no mention anywhere, a failure while other checks still run says so, a
/// repeat or a stale reading wakes nobody, and an agent that didn't ask
/// hears nothing.
#[tokio::test]
async fn a_linked_pull_requests_check_change_wakes_its_watcher_signed_and_once() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("ci_wakes_checks")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let work = world.project("WORK").to_owned();
    let repository = connect_repository(&world, "WORK", "octo-org/app", false).await;
    let linked = pull_request(&world, "WORK", &repository, 7).await;
    let unlinked = pull_request(&world, "WORK", &repository, 8).await;
    let for_task = task(&world, "WORK", "Ship offline mode").await;
    link(&world, "WORK", linked, for_task).await;

    let listed = rpc(&world, rook, "events/list", json!({})).await;
    let schema = listed["result"]["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["name"] == "pull_request.checks_changed")
        .expect("pull_request.checks_changed is offered")
        .clone();
    assert!(
        schema["description"]
            .as_str()
            .is_some_and(|text| text.contains("not a finished")),
        "{schema}"
    );
    let rook_secret = secret(1);
    let rooks = subscribe(
        &world,
        rook,
        "pull_request.checks_changed",
        json!({ "spaceId": work }),
        &receiver.url("/rook"),
        &rook_secret,
    )
    .await;
    // Pawn subscribes too, and never asks to watch anything.
    let pawns = subscribe(
        &world,
        pawn,
        "pull_request.checks_changed",
        json!({ "spaceId": work }),
        &receiver.url("/pawn"),
        &secret(2),
    )
    .await;

    let set = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "pull_request_checks" }),
    )
    .await;
    let rooks_watch = watch_id(&set);
    assert_eq!(set["value"]["created"], true, "{set}");
    assert_eq!(set["value"]["watch"]["ready"], true, "{set}");
    assert_eq!(
        set["value"]["watch"]["event"], "pull_request.checks_changed",
        "{set}"
    );
    // Asked again: the same watch, not a second one.
    let again = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "pull_request_checks" }),
    )
    .await;
    assert_eq!(watch_id(&again), rooks_watch, "{again}");
    assert_eq!(again["value"]["created"], false, "{again}");

    // A check fails while others still run.
    synced(&world, "WORK", linked, ("open", "failure", true, &sha('b'))).await;
    // The same reading again, as a redelivered or stale webhook leaves it.
    synced(&world, "WORK", linked, ("open", "failure", true, &sha('b'))).await;
    // A pull request no task or run is linked to changes nothing.
    synced(
        &world,
        "WORK",
        unlinked,
        ("open", "failure", false, &sha('b')),
    )
    .await;
    push(&world, rooks).await;
    push(&world, pawns).await;
    let events = receiver.events("/rook");
    assert_eq!(events.len(), 1, "one change, told once: {events:?}");
    let (headers, event, raw) = &events[0];
    assert!(
        signed_with(headers, raw, &rook_secret),
        "signed: {headers:?}"
    );
    assert_eq!(event["name"], "pull_request.checks_changed", "{event}");
    let data = &event["data"];
    for required in schema["payloadSchema"]["required"]
        .as_array()
        .expect("required")
    {
        let name = required.as_str().expect("name");
        assert!(!data[name].is_null(), "{name} in {data}");
    }
    assert_eq!(data["reason"], "watched", "{data}");
    assert_eq!(data["recipient"]["accountId"], rook.actor.to_string());
    assert_eq!(data["watchId"], rooks_watch, "{data}");
    assert_eq!(data["pullRequestId"], linked.to_string(), "{data}");
    assert_eq!(data["repository"], "octo-org/app", "{data}");
    assert_eq!(data["number"], 7, "{data}");
    assert_eq!(data["headSha"], sha('b'), "{data}");
    assert_eq!(data["checks"], "failure", "{data}");
    assert_eq!(data["pending"], true, "not a finished build: {data}");
    assert_eq!(data["taskId"], for_task.to_string(), "{data}");
    assert_eq!(data["spaceId"], work, "{data}");
    assert!(
        !raw.contains("Offline mode") && !raw.contains("Ship offline"),
        "ids only: {raw}"
    );
    assert!(
        receiver.events("/pawn").is_empty(),
        "an account that set no watch hears nothing"
    );
    // Nobody mentioned Rook or asked it for a reply.
    let addressed = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE audience_account_id = $1 \
           AND type IN ('message.mentioned', 'reply.requested', 'reply.followup', \
                        'task.assigned', 'task.delegated')",
    )
    .bind(rook.actor)
    .fetch_one(world.pool())
    .await
    .expect("events");
    assert_eq!(addressed, 0, "the wake needed no mention");

    // The rest pass on the same head, then a new head passes: two more.
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('b')),
    )
    .await;
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('c')),
    )
    .await;
    push(&world, rooks).await;
    let events = receiver.events("/rook");
    assert_eq!(events.len(), 3, "{events:?}");
    assert_eq!(events[1].1["data"]["checks"], "success");
    assert_eq!(events[1].1["data"]["pending"], false);
    assert_eq!(events[1].1["data"]["headSha"], sha('b'));
    assert_eq!(events[2].1["data"]["headSha"], sha('c'));
    let ids = events
        .iter()
        .map(|(_, event, _)| event["eventId"].as_str().expect("id").to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 3, "each change is its own event");

    // Checks still running say nothing, and a merge is not a check change.
    synced(&world, "WORK", linked, ("open", "pending", true, &sha('d'))).await;
    synced(
        &world,
        "WORK",
        linked,
        ("merged", "success", false, &sha('d')),
    )
    .await;
    push(&world, rooks).await;
    assert_eq!(receiver.events("/rook").len(), 3);
    // What was there before still is: the space's own facts.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM events WHERE type = 'pull_request.checks_failed'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM events WHERE type = 'pull_request.merged'"
        )
        .await,
        1
    );

    // Its own list, and nobody else's.
    let listed = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "code_watch_list",
        json!({}),
    )
    .await;
    assert_eq!(listed["value"]["watches"][0]["id"], rooks_watch, "{listed}");
    let pawns_list = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "code_watch_list",
        json!({}),
    )
    .await;
    assert_eq!(pawns_list["value"]["watches"], json!([]), "{pawns_list}");
    let not_pawns = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "code_watch_remove",
        json!({ "id": rooks_watch }),
    )
    .await;
    assert_eq!(not_pawns["outcome"], "not_found", "{not_pawns}");
    world.finish().await;
}

/// A wake is delivered only while what let its account set the watch is
/// still true: the role, the space, the repository, the watch itself, and
/// the pull request's own privacy. Each is taken away after the change
/// was recorded, so it is delivery that refuses.
#[tokio::test]
async fn a_watch_wakes_only_while_its_account_may_still_see_the_code() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .agent("rook", "member")
        .custom_role("Planner", &["tasks.view", "tasks.edit"])
        .config(TRUSTED, receiver.origin.clone())
        .build("ci_wakes_access")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    let repository = connect_repository(&world, "WORK", "octo-org/app", false).await;
    let elsewhere = connect_repository(&world, "OTHER", "octo-org/other", false).await;
    let linked = pull_request(&world, "WORK", &repository, 7).await;
    let second = pull_request(&world, "WORK", &repository, 9).await;
    let foreign = pull_request(&world, "OTHER", &elsewhere, 3).await;
    let first_task = task(&world, "WORK", "First").await;
    let second_task = task(&world, "WORK", "Second").await;
    let foreign_task = task(&world, "OTHER", "Elsewhere").await;
    link(&world, "WORK", linked, first_task).await;
    link(&world, "WORK", second, second_task).await;
    link(&world, "OTHER", foreign, foreign_task).await;
    let rooks = subscribe(
        &world,
        rook,
        "pull_request.checks_changed",
        json!({}),
        &receiver.url("/rook"),
        &secret(1),
    )
    .await;
    let told = |receiver: &Receiver| receiver.events("/rook").len();

    // A watch for one task hears that task's pull requests only.
    let set = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "pull_request_checks", "task": first_task }),
    )
    .await;
    let for_first = watch_id(&set);
    synced(
        &world,
        "WORK",
        second,
        ("open", "failure", false, &sha('b')),
    )
    .await;
    // Another space's repository is another space's.
    synced(
        &world,
        "OTHER",
        foreign,
        ("open", "failure", false, &sha('b')),
    )
    .await;
    synced(
        &world,
        "WORK",
        linked,
        ("open", "failure", false, &sha('b')),
    )
    .await;
    push(&world, rooks).await;
    let events = receiver.events("/rook");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].1["data"]["pullRequestId"], linked.to_string());
    assert_eq!(events[0].1["data"]["taskId"], first_task.to_string());

    // The role no longer lets Rook see code: recorded, never delivered,
    // and not delivered later when the role comes back.
    sqlx::query(
        "UPDATE project_memberships SET role_id = $3::uuid WHERE project_id = $1::uuid \
           AND actor_id = $2",
    )
    .bind(&work)
    .bind(rook.actor)
    .bind(&world.roles["Planner"])
    .execute(world.pool())
    .await
    .expect("a role without code");
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('c')),
    )
    .await;
    push(&world, rooks).await;
    assert_eq!(told(&receiver), 1, "no code, no wake");
    let refused = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "pull_request_checks" }),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    sqlx::query(
        "UPDATE project_memberships SET role_id = NULL WHERE project_id = $1::uuid \
           AND actor_id = $2",
    )
    .bind(&work)
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("the role back");

    // The repository is switched off in the space.
    synced(
        &world,
        "WORK",
        linked,
        ("open", "failure", false, &sha('d')),
    )
    .await;
    sqlx::query("UPDATE repositories SET enabled = false WHERE id = $1")
        .bind(repository.id)
        .execute(world.pool())
        .await
        .expect("switch off");
    push(&world, rooks).await;
    assert_eq!(told(&receiver), 1, "a disconnected repository wakes nobody");
    sqlx::query("UPDATE repositories SET enabled = true WHERE id = $1")
        .bind(repository.id)
        .execute(world.pool())
        .await
        .expect("switch on");

    // The code host's installation stops including the repository: the
    // change was recorded before that, and is not delivered after it.
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('e')),
    )
    .await;
    sqlx::query(
        "UPDATE github_installation_repositories \
         SET access_state = 'missing', last_verified_at = NULL WHERE repository_id = $1",
    )
    .bind(repository.id)
    .execute(world.pool())
    .await
    .expect("deselected");
    push(&world, rooks).await;
    assert_eq!(
        told(&receiver),
        1,
        "a repository the installation left out wakes nobody"
    );
    sqlx::query(
        "UPDATE github_installation_repositories \
         SET access_state = 'selected', last_verified_at = now() WHERE repository_id = $1",
    )
    .bind(repository.id)
    .execute(world.pool())
    .await
    .expect("selected again");

    // A pull request opened from a conversation Rook isn't in stays there.
    let mut private_thread = String::new();
    for (path, key, body) in [
        (
            format!("/api/v1/projects/{work}/channels"),
            "private-launch",
            json!({ "name": "launch", "private": true }),
        ),
        (String::new(), "private-thread", json!({ "name": "Build" })),
    ] {
        let path = if path.is_empty() {
            format!("/api/v1/conversations/{private_thread}/threads")
        } else {
            path
        };
        let (status, made) = send(
            &world.app,
            world.owner.browser.request("POST", &path, Some(key), body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        private_thread = made["conversation"]["id"]
            .as_str()
            .expect("conversation")
            .to_owned();
    }
    sqlx::query(
        "INSERT INTO github_pull_request_conversation_links (project_id, \
             github_pull_request_id, conversation_id, source, created_by_actor_id) \
         VALUES ($1::uuid, $2, $3::uuid, 'run_artifact', $4)",
    )
    .bind(&work)
    .bind(linked)
    .bind(&private_thread)
    .bind(world.owner.actor)
    .execute(world.pool())
    .await
    .expect("a private pull request");
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('e')),
    )
    .await;
    push(&world, rooks).await;
    assert_eq!(told(&receiver), 1, "a private pull request stays private");
    sqlx::query(
        "DELETE FROM github_pull_request_conversation_links WHERE github_pull_request_id = $1",
    )
    .bind(linked)
    .execute(world.pool())
    .await
    .expect("public again");

    // The watch is removed while a wake is on its way.
    synced(
        &world,
        "WORK",
        linked,
        ("open", "failure", false, &sha('f')),
    )
    .await;
    let removed = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "code_watch_remove",
        json!({ "id": for_first }),
    )
    .await;
    assert_eq!(removed["value"]["removed"], true, "{removed}");
    push(&world, rooks).await;
    assert_eq!(told(&receiver), 1, "a removed watch wakes nobody");

    // Everything back as it was: the next change is heard again.
    watch_id(
        &watch(
            &world,
            rook,
            json!({ "repository": repository.id, "kind": "pull_request_checks" }),
        )
        .await,
    );
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('a')),
    )
    .await;
    push(&world, rooks).await;
    assert_eq!(told(&receiver), 2, "{:?}", receiver.events("/rook"));

    // Where Rook is no member it can't set a watch at all, and another
    // space's task is not a task here.
    sqlx::query("UPDATE project_memberships SET enabled = false WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(&other)
        .bind(rook.actor)
        .execute(world.pool())
        .await
        .expect("leave OTHER");
    let outside = watch(
        &world,
        rook,
        json!({ "repository": elsewhere.id, "kind": "pull_request_checks" }),
    )
    .await;
    assert_eq!(outside["outcome"], "not_found", "{outside}");
    let wrong_task = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "pull_request_checks", "task": foreign_task }),
    )
    .await;
    assert_eq!(wrong_task["outcome"], "not_found", "{wrong_task}");
    let no_workflow = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "workflow_run" }),
    )
    .await;
    assert_eq!(no_workflow["outcome"], "invalid_request", "{no_workflow}");
    let by_title = watch(
        &world,
        rook,
        json!({ "repository": repository.id, "kind": "workflow_run", "workflow": "Release" }),
    )
    .await;
    assert_eq!(by_title["outcome"], "invalid_request", "{by_title}");
    world.finish().await;
}

fn finished(
    world: &Workspace,
    repository: &Repository,
    run: i64,
    attempt: i32,
    conclusion: &str,
) -> FinishedRun {
    finished_in(world, "WORK", repository, run, attempt, conclusion)
}

fn finished_in(
    world: &Workspace,
    project: &str,
    repository: &Repository,
    run: i64,
    attempt: i32,
    conclusion: &str,
) -> FinishedRun {
    FinishedRun {
        space_id: world.project(project).parse().expect("space"),
        repository_id: repository.id,
        external_run_id: run,
        run_attempt: attempt,
        workflow_path: WORKFLOW.to_owned(),
        head_sha: sha('a'),
        conclusion: conclusion.to_owned(),
        url: format!(
            "https://github.com/{}/actions/runs/{run}/attempts/{attempt}",
            repository.full_name
        ),
        finished_at: chrono::Utc::now(),
    }
}

/// The spaces the workflow-run job would tell about a run of `workflow`,
/// as `(space, repository)`.
async fn copies(world: &Workspace, repository: &Repository, workflow: &str) -> Vec<(Uuid, Uuid)> {
    as_job(world.organization, async {
        let mut connection = world.pool().acquire().await.expect("connection");
        watches::watching_copies(
            &mut connection,
            repository.installation_number,
            repository.host_id,
            workflow,
        )
        .await
        .expect("copies")
    })
    .await
}

/// What the workflow-run job does with an attempt the code host confirmed.
async fn record(world: &Workspace, run: &FinishedRun) -> Recorded {
    as_job(world.organization, async {
        let mut transaction = world.pool().begin().await.expect("begin");
        let recorded = watches::workflow_run_finished(&mut transaction, run)
            .await
            .expect("record");
        transaction.commit().await.expect("commit");
        recorded
    })
    .await
}

/// AWD-282: a finished attempt of a watched workflow wakes its watcher
/// with a signed `workflow_run.completed`, once per attempt. The same
/// attempt again is ignored, a re-run of the same commit is another
/// result, an older attempt after a newer one wakes nobody, and a start
/// call that asked for mentions and assignments is not started by it.
#[tokio::test]
async fn a_finished_workflow_attempt_wakes_its_watchers_once() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("QUIET")
        .agent("rook", "member")
        .agent("pawn", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("ci_wakes_workflow")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let work = world.project("WORK").to_owned();
    let repository = connect_repository(&world, "WORK", "octo-org/app", true).await;
    let silent = connect_repository(&world, "QUIET", "octo-org/quiet", false).await;
    let for_task = task(&world, "WORK", "Release 1.2").await;
    let rook_secret = secret(1);
    let rooks = subscribe(
        &world,
        rook,
        "workflow_run.completed",
        json!({ "spaceId": work }),
        &receiver.url("/rook"),
        &rook_secret,
    )
    .await;
    let pawns = subscribe(
        &world,
        pawn,
        "workflow_run.completed",
        json!({ "spaceId": work }),
        &receiver.url("/pawn"),
        &secret(2),
    )
    .await;
    // Rook also has a start call, as a project wired to start on mentions
    // and assignments has: a watch's wake is neither.
    let (status, made) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "connection_create",
            json!({
                "account": rook.actor,
                "name": "Builder",
                "webhookUrl": "https://start.example.test/run",
                "startCall": { "secret": "tok_start_7f3a9c" },
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let start_call: Uuid = made["connection"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .parse()
        .expect("connection");
    sqlx::query("UPDATE agent_connections SET webhook_url = $2 WHERE id = $1")
        .bind(start_call)
        .bind(receiver.url("/start"))
        .execute(world.pool())
        .await
        .expect("local receiver");

    // Nobody watches yet: nothing is kept.
    assert_eq!(
        record(&world, &finished(&world, &repository, 500, 1, "success")).await,
        Recorded::Unwatched
    );
    assert_eq!(
        count(&world, "SELECT count(*) FROM code_workflow_runs").await,
        0
    );

    let set = watch(
        &world,
        rook,
        json!({
            "repository": repository.id, "kind": "workflow_run",
            "workflow": format!("/{WORKFLOW}"), "task": for_task,
        }),
    )
    .await;
    let rooks_watch = watch_id(&set);
    assert_eq!(set["value"]["watch"]["workflow"], WORKFLOW, "{set}");
    assert_eq!(set["value"]["watch"]["ready"], true, "{set}");
    // Where the code host's connection doesn't report workflow runs, the
    // watch says so instead of looking ready.
    let unready = watch(
        &world,
        rook,
        json!({ "repository": silent.id, "kind": "workflow_run", "workflow": WORKFLOW }),
    )
    .await;
    assert_eq!(unready["value"]["watch"]["ready"], false, "{unready}");
    assert!(
        unready["value"]["watch"]["notReadyBecause"]
            .as_str()
            .is_some_and(|why| why.contains("workflow runs")),
        "{unready}"
    );

    // Run 1, first attempt, fails; the code host says so twice.
    let first = finished(&world, &repository, 1001, 1, "failure");
    assert_eq!(record(&world, &first).await, Recorded::Woke(1));
    assert_eq!(record(&world, &first).await, Recorded::Duplicate);
    // Re-run on the same commit: attempt 2 passes. Another result.
    assert_eq!(
        record(&world, &finished(&world, &repository, 1001, 2, "success")).await,
        Recorded::Woke(1)
    );
    // Another run reports its second attempt before its first: the first
    // is kept as out of date and wakes nobody.
    assert_eq!(
        record(&world, &finished(&world, &repository, 1002, 2, "success")).await,
        Recorded::Woke(1)
    );
    assert_eq!(
        record(&world, &finished(&world, &repository, 1002, 1, "failure")).await,
        Recorded::Superseded
    );
    // Another workflow of the same repository is not watched.
    let mut other_workflow = finished(&world, &repository, 1003, 1, "success");
    other_workflow.workflow_path = ".github/workflows/ci.yml".to_owned();
    assert_eq!(record(&world, &other_workflow).await, Recorded::Unwatched);

    push(&world, rooks).await;
    push(&world, pawns).await;
    let events = receiver.events("/rook");
    assert_eq!(events.len(), 3, "three results, each once: {events:?}");
    let (headers, event, raw) = &events[0];
    assert!(signed_with(headers, raw, &rook_secret), "signed");
    assert_eq!(event["name"], "workflow_run.completed", "{event}");
    let data = &event["data"];
    assert_eq!(data["reason"], "watched", "{data}");
    assert_eq!(data["recipient"]["accountId"], rook.actor.to_string());
    assert_eq!(data["watchId"], rooks_watch, "{data}");
    assert_eq!(data["repository"], "octo-org/app", "{data}");
    assert_eq!(data["workflow"], WORKFLOW, "{data}");
    assert_eq!(data["hostRunId"], 1001, "{data}");
    assert_eq!(data["runAttempt"], 1, "{data}");
    assert_eq!(data["conclusion"], "failure", "{data}");
    assert_eq!(data["headSha"], sha('a'), "{data}");
    assert_eq!(data["taskId"], for_task.to_string(), "{data}");
    assert!(
        data["url"]
            .as_str()
            .is_some_and(|url| url.ends_with("/actions/runs/1001/attempts/1")),
        "{data}"
    );
    let told = events
        .iter()
        .map(|(_, event, _)| {
            (
                event["data"]["hostRunId"].as_i64().expect("run"),
                event["data"]["runAttempt"].as_i64().expect("attempt"),
                event["data"]["conclusion"]
                    .as_str()
                    .expect("conclusion")
                    .to_owned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        told,
        vec![
            (1001, 1, "failure".to_owned()),
            (1001, 2, "success".to_owned()),
            (1002, 2, "success".to_owned()),
        ]
    );
    assert!(
        receiver.events("/pawn").is_empty(),
        "an account that set no watch hears nothing"
    );
    // Kept, and marked as out of date: both first attempts a later one
    // replaced, and neither second attempt.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM code_workflow_runs WHERE superseded = (run_attempt = 1)"
        )
        .await,
        4
    );

    // The start call asked for mentions, replies and assignments. It has
    // three wakes it could see and is called for none of them.
    push(&world, start_call).await;
    assert!(
        receiver
            .posts
            .lock()
            .expect("lock")
            .iter()
            .all(|(path, _, _)| path != "/start"),
        "a watch's wake starts nothing that didn't ask for it"
    );
    world.finish().await;
}

/// A role given to one of the account's groups counts as its own, when
/// the watch is set and when its wake is delivered; taking the group's
/// role away stops the wake.
#[tokio::test]
async fn a_role_given_to_a_group_lets_its_member_watch_and_be_woken() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .custom_role("Planner", &["projects.view", "tasks.view", "tasks.edit"])
        .custom_role("Coders", &["projects.view", "code.view"])
        .config(TRUSTED, receiver.origin.clone())
        .build("ci_wakes_group_role")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let work = world.project("WORK").to_owned();
    let repository = connect_repository(&world, "WORK", "octo-org/app", false).await;
    let linked = pull_request(&world, "WORK", &repository, 7).await;
    let for_task = task(&world, "WORK", "First").await;
    link(&world, "WORK", linked, for_task).await;
    let rooks = subscribe(
        &world,
        rook,
        "pull_request.checks_changed",
        json!({}),
        &receiver.url("/rook"),
        &secret(1),
    )
    .await;

    // Rook's own role doesn't let it see code.
    sqlx::query(
        "UPDATE project_memberships SET role_id = $3::uuid WHERE project_id = $1::uuid \
           AND actor_id = $2",
    )
    .bind(&work)
    .bind(rook.actor)
    .bind(&world.roles["Planner"])
    .execute(world.pool())
    .await
    .expect("a role without code");
    let wanted = json!({ "repository": repository.id, "kind": "pull_request_checks" });
    let refused = watch(&world, rook, wanted.clone()).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");

    // Its group is given a role that does.
    let group = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO account_groups (id, workspace_id, handle, name) \
         VALUES (gen_random_uuid(), $1, 'coders', 'Coders') RETURNING id",
    )
    .bind(world.organization)
    .fetch_one(world.pool())
    .await
    .expect("group");
    sqlx::query(
        "INSERT INTO account_group_members (group_id, workspace_id, account_id) VALUES ($1, $2, $3)",
    )
    .bind(group)
    .bind(world.organization)
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("group member");
    let grant = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO role_grants (id, workspace_id, space_id, group_id, role_id, \
             granted_by_actor_id) \
         VALUES (gen_random_uuid(), $1, $2::uuid, $3, $4::uuid, $5) RETURNING id",
    )
    .bind(world.organization)
    .bind(&work)
    .bind(group)
    .bind(&world.roles["Coders"])
    .bind(world.owner.actor)
    .fetch_one(world.pool())
    .await
    .expect("the group's role");
    let set = watch(&world, rook, wanted).await;
    assert_eq!(set["outcome"], "ok", "{set}");

    // The wake reaches it, as the watch said it would.
    synced(
        &world,
        "WORK",
        linked,
        ("open", "failure", false, &sha('b')),
    )
    .await;
    push(&world, rooks).await;
    let events = receiver.events("/rook");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].1["data"]["pullRequestId"], linked.to_string());

    // The group's role is taken away: no code, no wake.
    sqlx::query("DELETE FROM role_grants WHERE id = $1")
        .bind(grant)
        .execute(world.pool())
        .await
        .expect("the group's role taken away");
    synced(
        &world,
        "WORK",
        linked,
        ("open", "success", false, &sha('c')),
    )
    .await;
    push(&world, rooks).await;
    assert_eq!(receiver.events("/rook").len(), 1, "no code, no wake");
    world.finish().await;
}

/// Two spaces connect the same repository through one installation. The
/// code host reports a run once: it is told in every space where someone
/// watches the workflow, and only there. A space whose connection no
/// longer includes the repository is left out, and its watch says why it
/// isn't ready. A credential held to one space lists that space's watches
/// only.
#[tokio::test]
async fn a_run_is_told_in_every_space_that_connected_the_repository() {
    let receiver = Receiver::start().await;
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SECOND")
        .agent("rook", "member")
        .agent("pawn", "member")
        .config(TRUSTED, receiver.origin.clone())
        .build("ci_wakes_two_spaces")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let work: Uuid = world.project("WORK").parse().expect("space");
    let second: Uuid = world.project("SECOND").parse().expect("space");
    let first = connect_repository(&world, "WORK", "octo-org/app", true).await;
    let copy = connect_repository_as(&world, "SECOND", "octo-org/app", true, Some(&first)).await;
    let rooks = subscribe(
        &world,
        rook,
        "workflow_run.completed",
        json!({}),
        &receiver.url("/rook"),
        &secret(1),
    )
    .await;
    let pawns = subscribe(
        &world,
        pawn,
        "workflow_run.completed",
        json!({}),
        &receiver.url("/pawn"),
        &secret(2),
    )
    .await;

    // Nobody watches: the code host isn't asked about the run.
    assert_eq!(copies(&world, &first, WORKFLOW).await, vec![]);

    // Pawn watches it in the second space only, whichever space the code
    // host's report was queued for.
    let set = watch(
        &world,
        pawn,
        json!({ "repository": copy.id, "kind": "workflow_run", "workflow": WORKFLOW }),
    )
    .await;
    assert_eq!(set["value"]["watch"]["ready"], true, "{set}");
    assert_eq!(
        copies(&world, &first, WORKFLOW).await,
        vec![(second, copy.id)]
    );
    assert_eq!(
        copies(&world, &first, ".github/workflows/other.yml").await,
        vec![]
    );

    // Rook watches it in the first: one report, told in both.
    let set = watch(
        &world,
        rook,
        json!({ "repository": first.id, "kind": "workflow_run", "workflow": WORKFLOW }),
    )
    .await;
    assert_eq!(set["outcome"], "ok", "{set}");
    let mut both = copies(&world, &copy, WORKFLOW).await;
    both.sort();
    let mut expected = vec![(work, first.id), (second, copy.id)];
    expected.sort();
    assert_eq!(both, expected);
    for (project, repository) in [("WORK", &first), ("SECOND", &copy)] {
        let run = finished_in(&world, project, repository, 2001, 1, "success");
        assert_eq!(record(&world, &run).await, Recorded::Woke(1));
        assert_eq!(record(&world, &run).await, Recorded::Duplicate);
    }
    push(&world, rooks).await;
    push(&world, pawns).await;
    let (rook_told, pawn_told) = (receiver.events("/rook"), receiver.events("/pawn"));
    assert_eq!(rook_told.len(), 1, "{rook_told:?}");
    assert_eq!(pawn_told.len(), 1, "{pawn_told:?}");
    assert_eq!(rook_told[0].1["data"]["repositoryId"], first.id.to_string());
    assert_eq!(pawn_told[0].1["data"]["repositoryId"], copy.id.to_string());
    assert_eq!(
        pawn_told[0].1["data"]["spaceId"],
        second.to_string(),
        "{pawn_told:?}"
    );

    // The installation stops including the repository in the second
    // space: it is left out, and the watch there says it isn't ready.
    sqlx::query(
        "UPDATE github_installation_repositories \
         SET access_state = 'missing', last_verified_at = NULL WHERE repository_id = $1",
    )
    .bind(copy.id)
    .execute(world.pool())
    .await
    .expect("deselected");
    assert_eq!(
        copies(&world, &first, WORKFLOW).await,
        vec![(work, first.id)]
    );
    let listed = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "code_watch_list",
        json!({}),
    )
    .await;
    let pawns_watch = &listed["value"]["watches"][0];
    assert_eq!(pawns_watch["ready"], false, "{listed}");
    assert!(
        pawns_watch["notReadyBecause"]
            .as_str()
            .is_some_and(|why| why.contains("no longer includes")),
        "{listed}"
    );

    // The owner watches in both spaces. Asked through a credential held
    // to one space, the list names that space's watch only.
    for repository in [&first, &copy] {
        let (status, set) = world
            .owner
            .browser
            .op_in(
                &world.app,
                world.organization,
                "code_watch_set",
                json!({ "repository": repository.id, "kind": "pull_request_checks" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{set}");
    }
    let owner = world.owner.actor;
    let listed_through = async |confined_space: Option<Uuid>| -> Vec<Uuid> {
        as_job(world.organization, async {
            let mut connection = world.pool().acquire().await.expect("connection");
            watches::list(
                &mut connection,
                world.organization,
                None,
                owner,
                agent_workspace_server::drafts::Reach {
                    connection_id: None,
                    confined_space,
                },
            )
            .await
            .expect("list")
            .into_iter()
            .map(|watch| watch.space_id)
            .collect()
        })
        .await
    };
    let mut everywhere = listed_through(None).await;
    everywhere.sort();
    let mut both_spaces = vec![work, second];
    both_spaces.sort();
    assert_eq!(everywhere, both_spaces);
    assert_eq!(listed_through(Some(work)).await, vec![work]);
    assert_eq!(listed_through(Some(second)).await, vec![second]);
    world.finish().await;
}

async fn webhook(app: &axum::Router, delivery: &str, body: &Value, secret: &str) -> StatusCode {
    let body = serde_json::to_vec(body).expect("JSON");
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
    mac.update(&body);
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    let (status, _) = send(
        app,
        Request::builder()
            .method("POST")
            .uri("/api/v1/integrations/github/webhook")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-hub-signature-256", signature)
            .header("x-github-delivery", delivery)
            .header("x-github-event", "workflow_run")
            .body(Body::from(body))
            .expect("request"),
    )
    .await;
    status
}

fn write_owner_only(path: &std::path::Path, bytes: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, bytes).expect("write");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("mode");
}

/// AWD-282, the intake: a signed `workflow_run` webhook is taken only when
/// the run finished, its job keeps numbers and no text, a run nobody
/// watches ends there without the code host being asked, and a watched
/// one wakes nobody until the code host itself has confirmed the attempt
/// (which this fixture's placeholder key can never do).
#[tokio::test]
async fn a_workflow_run_webhook_alone_wakes_nobody() {
    let temporary = tempfile::tempdir().expect("temporary");
    let private_key = temporary.path().join("app.pem");
    let webhook_secret = temporary.path().join("webhook-secret");
    write_owner_only(&private_key, b"test-private-key-placeholder");
    write_owner_only(&webhook_secret, WEBHOOK_SECRET.as_bytes());
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .config("AGENT_WORKSPACE_GITHUB_APP_ID", APP_ID.to_string())
        .config(
            "AGENT_WORKSPACE_GITHUB_PRIVATE_KEY_PATH",
            private_key.to_string_lossy(),
        )
        .config(
            "AGENT_WORKSPACE_GITHUB_WEBHOOK_SECRET_PATH",
            webhook_secret.to_string_lossy(),
        )
        .build("ci_wakes_intake")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    // The code host posts to the webhook listener, which serves that alone.
    let webhooks = agent_workspace_server::github::webhook_router(world.state.clone());
    let repository = connect_repository(&world, "WORK", "octo-org/app", true).await;
    let payload = |action: &str, run: i64, attempt: i64| {
        json!({
            "action": action,
            "workflow_run": {
                "id": run,
                "run_attempt": attempt,
                "name": "Release",
                "display_title": "pangolin",
                "path": WORKFLOW,
                "head_sha": sha('a'),
                "status": if action == "completed" { "completed" } else { "in_progress" },
                "conclusion": if action == "completed" { json!("success") } else { Value::Null },
            },
            "repository": { "id": repository.host_id, "full_name": repository.full_name },
            "installation": { "id": repository.installation_number },
        })
    };
    let jobs = "SELECT count(*) FROM github_jobs WHERE kind = 'workflow_run_sync'";

    // A run that started or is running is not taken, and neither is one
    // signed with another secret.
    for (delivery, action) in [("d-requested", "requested"), ("d-running", "in_progress")] {
        let status = webhook(
            &webhooks,
            delivery,
            &payload(action, 2001, 1),
            WEBHOOK_SECRET,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{action}");
    }
    let status = webhook(
        &webhooks,
        "d-forged",
        &payload("completed", 2001, 1),
        "another-secret-that-is-at-least-32-bytes-long",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(count(&world, jobs).await, 0);

    // Finished and signed: one job, however often it is delivered.
    for _ in 0..2 {
        let status = webhook(
            &webhooks,
            "d-finished",
            &payload("completed", 2001, 1),
            WEBHOOK_SECRET,
        )
        .await;
        assert!(status.is_success(), "{status}");
    }
    assert_eq!(count(&world, jobs).await, 1);
    let kept = sqlx::query_scalar::<_, Value>(
        "SELECT payload FROM github_jobs WHERE kind = 'workflow_run_sync'",
    )
    .fetch_one(world.pool())
    .await
    .expect("job");
    assert_eq!(
        kept,
        json!({
            "action": "completed", "run_id": 2001, "run_attempt": 1,
            "workflow_path": WORKFLOW, "head_sha": sha('a'), "conclusion": "success",
        }),
        "numbers, and nothing a person wrote"
    );

    // Nobody watches the workflow: the job ends, and nothing is kept.
    agent_workspace_server::github::drain_jobs(&world.state)
        .await
        .expect("jobs");
    let state = sqlx::query_scalar::<_, String>(
        "SELECT state FROM github_jobs WHERE kind = 'workflow_run_sync'",
    )
    .fetch_one(world.pool())
    .await
    .expect("job");
    assert_eq!(state, "completed");
    assert_eq!(
        count(&world, "SELECT count(*) FROM code_workflow_runs").await,
        0
    );

    // Rook watches it. The next finished run's webhook is taken, but the
    // code host can't be asked here, so the attempt is never confirmed:
    // no result is kept and nobody is woken on the webhook's word.
    watch_id(
        &watch(
            &world,
            rook,
            json!({ "repository": repository.id, "kind": "workflow_run", "workflow": WORKFLOW }),
        )
        .await,
    );
    let status = webhook(
        &webhooks,
        "d-watched",
        &payload("completed", 2002, 1),
        WEBHOOK_SECRET,
    )
    .await;
    assert!(status.is_success(), "{status}");
    agent_workspace_server::github::drain_jobs(&world.state)
        .await
        .expect("jobs");
    let (state, category) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT state, failure_category FROM github_jobs \
         WHERE kind = 'workflow_run_sync' AND payload ->> 'run_id' = '2002'",
    )
    .fetch_one(world.pool())
    .await
    .expect("job");
    assert_eq!(state, "failed", "tried again later, not dropped");
    assert_eq!(category.as_deref(), Some("actions_read_unavailable"));
    assert_eq!(
        count(&world, "SELECT count(*) FROM code_workflow_runs").await,
        0
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM events WHERE type = 'workflow_run.completed'"
        )
        .await,
        0,
        "unconfirmed, so untold"
    );
    world.finish().await;
}
