//! Tasks at project scale over HTTP: planning fields, dependencies across
//! projects, keyset lists and boards, bulk changes, editable workflows and
//! field-level history.

use std::{collections::BTreeMap, sync::Arc, time::Instant};

use crate::support::legacy::router;
use agent_workspace_server::{
    AppState,
    bootstrap::{BootstrapCommand, bootstrap_admin, bootstrap_development_member},
    config::AppConfig,
    provider::SupervisorRegistry,
    rate_limit::RateLimiters,
    realtime::RealtimeHub,
    seed::dev_seed,
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const OWNER: &str = "w3-task-owner";
const MEMBER: &str = "w3-task-member";
const PASSWORD: &str = "correct horse battery staple";

struct Client {
    application: axum::Router,
    cookie: String,
    csrf: String,
}

impl Client {
    async fn login(application: &axum::Router, login_name: &str) -> Self {
        let response = application
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("origin", "http://127.0.0.1:3100")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(
                            &json!({ "loginName": login_name, "password": PASSWORD }),
                        )
                        .expect("login body"),
                    ))
                    .expect("login request"),
            )
            .await
            .expect("login response");
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| {
                value
                    .to_str()
                    .expect("cookie header")
                    .split(';')
                    .next()
                    .expect("cookie pair")
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("; ");
        let csrf = cookie
            .split("; ")
            .find_map(|pair| pair.strip_prefix("agent_workspace_csrf="))
            .expect("CSRF cookie")
            .to_owned();
        Self {
            application: application.clone(),
            cookie,
            csrf,
        }
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        self.send("GET", uri, None).await
    }

    async fn post(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send("POST", uri, Some(body)).await
    }

    async fn patch(&self, uri: &str, body: Value) -> (StatusCode, Value) {
        self.send("PATCH", uri, Some(body)).await
    }

    /// Runs an operation through the v2 route: its value when it succeeds,
    /// the whole answer otherwise.
    async fn op(&self, name: &str, input: Value) -> (StatusCode, Value) {
        let (status, mut body) = self.post(&format!("/api/v2/ops/{name}"), input).await;
        if body["outcome"] == "ok" {
            return (status, body["value"].take());
        }
        (status, body)
    }

    /// Replaces a space's workflow (`uri` is its workflow read) through
    /// workflow_update, the page's document turned into the operation's
    /// input; when it works, the workflow as the page then reads it.
    async fn replace_workflow(&self, uri: &str, mut document: Value) -> (StatusCode, Value) {
        let project = uri
            .trim_start_matches("/api/v1/projects/")
            .split('/')
            .next()
            .expect("the space in the workflow's address")
            .to_owned();
        for status in document["statuses"].as_array_mut().into_iter().flatten() {
            if let Some(category) = status
                .as_object_mut()
                .and_then(|status| status.remove("semanticCategory"))
            {
                status["category"] = category;
            }
        }
        if document["transitions"] == "all" {
            document
                .as_object_mut()
                .expect("a workflow document")
                .remove("transitions");
            document["allTransitions"] = json!(true);
        }
        document["projectId"] = json!(project);
        let (status, answer) = self.op("workflow_update", document).await;
        if !status.is_success() {
            return (status, answer);
        }
        self.get(uri).await
    }

    async fn send(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        // The task writes moved to operations (K2.22).
        if let Some(body) = body
            .as_ref()
            .filter(|body| crate::support::tasks::op_for(method, uri, body).is_some())
        {
            let browser = crate::support::tasks::browser(&self.cookie, &self.csrf);
            return crate::support::tasks::send(
                &self.application,
                &browser,
                method,
                uri,
                None,
                body.clone(),
            )
            .await;
        }
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, &self.cookie);
        if body.is_some() {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .header("origin", "http://127.0.0.1:3100")
                .header("x-csrf-token", &self.csrf)
                .header("idempotency-key", Uuid::now_v7().to_string());
        }
        let response = self
            .application
            .clone()
            .oneshot(
                request
                    .body(body.map_or_else(Body::empty, |body| {
                        Body::from(serde_json::to_vec(&body).expect("request body"))
                    }))
                    .expect("request"),
            )
            .await
            .expect("response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 10_000_000)
            .await
            .expect("response body");
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                panic!(
                    "JSON response to {method} {uri}: {}",
                    String::from_utf8_lossy(&bytes)
                )
            })
        };
        (status, value)
    }
}

struct Fixture {
    pool: PgPool,
    owner: Client,
    member: Client,
    project_id: Uuid,
    organization_id: Uuid,
    owner_actor_id: Uuid,
    member_actor_id: Uuid,
    _temporary: tempfile::TempDir,
}

async fn fixture(name: &str) -> Option<Fixture> {
    let database_url = std::env::var("AGENT_WORKSPACE_DATABASE_URL")
        .ok()
        .or_else(|| {
            eprintln!(
                "skipping PostgreSQL integration test: AGENT_WORKSPACE_DATABASE_URL is unset"
            );
            None
        })?;
    let administrative = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .expect("connect to PostgreSQL");
    let schema = format!("w3_{name}_{}", Uuid::now_v7().simple());
    administrative
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create schema");
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .after_connect(move |connection, _| {
            let schema = schema.clone();
            Box::pin(async move {
                sqlx::query("SELECT set_config('search_path', $1, false)")
                    .bind(schema)
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect(&database_url)
        .await
        .expect("connect schema pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    let temporary = tempfile::tempdir().expect("temporary root");
    let data_root = temporary.path().join("data");
    let config = AppConfig::from_values(&BTreeMap::from([
        ("AGENT_WORKSPACE_DATABASE_URL".to_owned(), database_url),
        (
            "AGENT_WORKSPACE_DATA_ROOT".to_owned(),
            data_root.to_string_lossy().into_owned(),
        ),
        (
            "AGENT_WORKSPACE_PROVIDER_HOME_ROOT".to_owned(),
            data_root
                .join("codex/profiles")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "AGENT_WORKSPACE_CODEX_BINARY".to_owned(),
            "/usr/bin/false".to_owned(),
        ),
        (
            "AGENT_WORKSPACE_WEB_ROOT".to_owned(),
            temporary.path().to_string_lossy().into_owned(),
        ),
    ]))
    .expect("configuration");
    let seed = dev_seed(&pool, &config).await.expect("seed");
    for (login_name, display_name, actor, admin) in [
        (OWNER, "Task Owner", seed.human_actor_id, true),
        (MEMBER, "Task Member", seed.collaborator_actor_id, false),
    ] {
        let command = BootstrapCommand {
            login_name: login_name.to_owned(),
            display_name: display_name.to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(actor),
            organization_id: Some(seed.organization_id),
        };
        if admin {
            bootstrap_admin(&pool, command, PASSWORD.to_owned()).await
        } else {
            bootstrap_development_member(&pool, command, PASSWORD.to_owned()).await
        }
        .expect("bootstrap login");
    }
    let supervisors = SupervisorRegistry::new(&config).expect("supervisors");
    let application = router(AppState {
        config: Arc::new(config),
        pool: pool.clone(),
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(16),
        supervisors,
    });
    Some(Fixture {
        owner: Client::login(&application, OWNER).await,
        member: Client::login(&application, MEMBER).await,
        pool,
        project_id: seed.project_id,
        organization_id: seed.organization_id,
        owner_actor_id: seed.human_actor_id,
        member_actor_id: seed.collaborator_actor_id,
        _temporary: temporary,
    })
}

fn statuses(workflow: &Value) -> Vec<Value> {
    workflow["statuses"].as_array().expect("statuses").clone()
}

fn status_named(workflow: &Value, name: &str) -> String {
    statuses(workflow)
        .iter()
        .find(|status| status["name"] == name)
        .and_then(|status| status["id"].as_str())
        .unwrap_or_else(|| panic!("status {name}"))
        .to_owned()
}

async fn create_task(client: &Client, project_id: Uuid, body: Value) -> Value {
    let (status, task) = client
        .post(&format!("/api/v1/projects/{project_id}/work-items"), body)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    task
}

#[tokio::test]
async fn planning_fields_dependencies_and_history_work_over_http() {
    let Some(fixture) = fixture("planning").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let base = format!("/api/v1/projects/{project}");

    let label = make_label(owner, project, "Backend").await;
    let (status, milestone) = owner
        .op(
            "milestone_create",
            json!({ "projectId": project, "name": "Beta", "targetDate": "2026-12-01" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{milestone}");

    let design = create_task(
        owner,
        project,
        json!({
            "title": "Design the schema",
            "labelIds": [label["id"]],
            "milestoneId": milestone["id"],
            "startDate": "2026-10-20",
            "dueDate": "2026-10-30",
            "estimate": 3,
            "acceptanceCriteria": ["Reviewed by someone"]
        }),
    )
    .await;
    assert_eq!(design["milestone"]["name"], "Beta");
    assert_eq!(design["dueDate"], "2026-10-30");
    assert_eq!(design["estimate"], 3.0);
    assert_eq!(design["labels"][0]["name"], "Backend");
    assert_eq!(
        design["acceptanceCriteria"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(design["watching"], true);
    assert_eq!(design["estimateUnit"], "points");
    assert_eq!(design["ready"], true);

    let build = create_task(
        owner,
        project,
        json!({ "title": "Build the API", "parentWorkItemId": design["id"] }),
    )
    .await;
    assert_eq!(build["parent"]["key"], design["key"]);

    // Dates must be in order.
    let (status, _) = owner
        .patch(
            &format!(
                "{base}/work-items/{}",
                design["id"].as_str().expect("test value")
            ),
            json!({ "expectedVersion": design["version"], "startDate": "2026-11-05" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Build waits on design; the reverse link would close a cycle.
    let build_id = build["id"].as_str().expect("test value");
    let design_id = design["id"].as_str().expect("test value");
    let (status, linked) = owner
        .op(
            "task_link",
            json!({ "taskId": build_id, "expectedVersion": build["version"], "blockedBy": [design["key"]] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["blockedBy"][0]["key"], design["key"]);
    let (_, build_now) = owner.get(&format!("{base}/work-items/{build_id}")).await;
    // A blocker carries its priority, so raising this task can offer to raise it (AWD-77).
    assert_eq!(build_now["blockedBy"][0]["priority"], design["priority"]);
    assert_eq!(build_now["ready"], false);
    let (_, design_now) = owner.get(&format!("{base}/work-items/{design_id}")).await;
    assert_eq!(design_now["blocks"][0]["key"], build["key"]);
    let (status, cycle) = owner
        .op(
            "task_link",
            json!({ "taskId": design_id, "expectedVersion": design_now["version"], "blockedBy": [build_id] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{cycle}");
    assert_eq!(cycle["outcome"], "conflict", "{cycle}");

    // A key search matches the project's own key, not just the number.
    let design_key = design["key"].as_str().expect("key");
    let number = design_key.rsplit_once('-').expect("key").1;
    let (_, found) = owner
        .get(&format!("{base}/work-items?q={design_key}"))
        .await;
    assert_eq!(found["items"][0]["key"], design["key"], "{found}");
    let (_, other) = owner
        .get(&format!("{base}/work-items?q=ZZZ-{number}"))
        .await;
    assert_eq!(other["total"], 0, "{other}");

    // Lists know which tasks are ready and which are blocked.
    let (status, ready) = owner.get(&format!("{base}/work-items?ready=true")).await;
    assert_eq!(status, StatusCode::OK, "{ready}");
    let ready_keys = ready["items"]
        .as_array()
        .expect("test value")
        .iter()
        .map(|item| item["key"].clone())
        .collect::<Vec<_>>();
    assert!(ready_keys.contains(&design["key"]));
    assert!(!ready_keys.contains(&build["key"]));
    let (_, blocked) = owner.get(&format!("{base}/work-items?blocked=true")).await;
    assert_eq!(blocked["total"], 1);
    assert_eq!(blocked["items"][0]["openBlockerCount"], 1);

    // A field change is recorded before and after, with names; a blocker
    // is its own change.
    let (status, changed) = owner
        .patch(
            &format!("{base}/work-items/{design_id}"),
            json!({
                "expectedVersion": design_now["version"],
                "priority": "urgent",
                "dueDate": null
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let (status, changed) = owner
        .patch(
            &format!("{base}/work-items/{design_id}"),
            json!({
                "expectedVersion": changed["version"],
                "blockedReason": "Waiting on a decision\nFollow up Friday"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    // A note may span lines.
    assert_eq!(
        changed["blocked"]["reason"],
        "Waiting on a decision\nFollow up Friday"
    );
    assert_eq!(changed["dueDate"], Value::Null);
    let (_, timeline) = owner
        .get(&format!("{base}/work-items/{design_id}/timeline"))
        .await;
    let changes = timeline["entries"]
        .as_array()
        .expect("test value")
        .iter()
        .filter_map(|entry| entry["activity"]["payload"].get("changes"))
        .find(|changes| changes.get("priority").is_some())
        .expect("an entry with the priority change")
        .clone();
    assert_eq!(changes["priority"]["from"], "no_priority");
    assert_eq!(changes["priority"]["to"], "urgent");
    assert_eq!(changes["dueDate"]["from"], "2026-10-30");
    assert_eq!(changes["dueDate"]["to"], Value::Null);

    // Watching and unwatching.
    let (status, watch) = fixture
        .member
        .op(
            "task_watch_set",
            json!({ "taskId": design_id, "watching": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{watch}");
    assert_eq!(watch["watching"], true);
    assert_eq!(watch["watchers"].as_array().map(Vec::len), Some(2));

    // Milestone progress counts its tasks.
    let (_, milestones) = owner.get(&format!("{base}/milestones")).await;
    assert_eq!(milestones["milestones"][0]["total"], 1);

    // A task with two labels shows in both label columns.
    let frontend = make_label(owner, project, "Frontend").await;
    let unused = make_label(owner, project, "Unassigned area").await;
    let both = create_task(
        owner,
        project,
        json!({ "title": "Full stack", "labelIds": [label["id"], frontend["id"]] }),
    )
    .await;
    let (status, board) = owner
        .get(&format!("{base}/work-items/board?columnsBy=label"))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let empty = board["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|column| column["key"] == unused["id"])
        .expect("unused label is still a drop target");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["droppable"], true);
    assert_eq!(empty["hasMore"], false);
    assert!(empty["nextCursor"].is_null());
    for name in ["Backend", "Frontend"] {
        let column = board["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .find(|column| column["label"] == name)
            .expect("label column");
        assert!(
            column["items"]
                .as_array()
                .expect("items")
                .iter()
                .any(|item| item["id"] == both["id"]),
            "{name} column lost the task"
        );
    }

    // Filtered to Backend, the Frontend column holds only tasks with both.
    let frontend_only = create_task(
        owner,
        project,
        json!({ "title": "Styles", "labelIds": [frontend["id"]] }),
    )
    .await;
    let backend_id = label["id"].as_str().expect("label id");
    // The first page and its cursor agree on the order and the column,
    // including a task that also appears in another label's first page.
    let (_, first) = owner
        .get(&format!("{base}/work-items/board?columnsBy=label&limit=1"))
        .await;
    let front = first["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|column| column["key"] == frontend["id"])
        .expect("frontend");
    assert_eq!(front["total"], 2);
    assert_eq!(front["items"].as_array().map(Vec::len), Some(1));
    let cursor = front["nextCursor"].as_str().expect("another card");
    let more = |group: &str| {
        format!(
            "{base}/work-items?sort=manual&groupBy=label&inGroup={group}&limit=1&cursor={cursor}"
        )
    };
    let (status, last) = owner.get(&more(front["key"].as_str().expect("key"))).await;
    assert_eq!(status, StatusCode::OK, "{last}");
    assert!(last["nextCursor"].is_null());
    let seen = [
        front["items"][0]["id"].clone(),
        last["items"][0]["id"].clone(),
    ];
    assert!(seen.contains(&both["id"]) && seen.contains(&frontend_only["id"]));
    assert_eq!(
        owner.get(&more(backend_id)).await.0,
        StatusCode::BAD_REQUEST
    );

    let (status, board) = owner
        .get(&format!(
            "{base}/work-items/board?columnsBy=label&labelIds={backend_id}"
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let frontend_column = board["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .find(|column| column["label"] == "Frontend")
        .expect("frontend column");
    let ids = frontend_column["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].clone())
        .collect::<Vec<_>>();
    assert!(ids.contains(&both["id"]), "{board}");
    assert!(!ids.contains(&frontend_only["id"]), "{board}");

    // Every priority is a column to drop on, even one no task has yet.
    let (status, board) = owner
        .get(&format!("{base}/work-items/board?columnsBy=priority"))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let keys = board["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|column| column["key"].as_str().expect("key").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        ["urgent", "high", "medium", "low", "no_priority"],
        "{board}"
    );

    // An archived milestone keeps its column for the tasks still in it, but
    // nothing can be dropped there.
    let milestone_id = milestone["id"].as_str().expect("milestone id");
    let (status, archived) = owner
        .op(
            "milestone_update",
            json!({ "projectId": project, "milestoneId": milestone_id, "expectedVersion": milestone["version"], "archived": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{archived}");
    let (status, board) = owner
        .get(&format!("{base}/work-items/board?columnsBy=milestone"))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let droppable = |key: &str| {
        board["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .find(|column| column["key"] == key)
            .map(|column| column["droppable"].clone())
    };
    assert_eq!(droppable(milestone_id), Some(json!(false)), "{board}");
    assert_eq!(droppable("none"), Some(json!(true)), "{board}");
}

#[tokio::test]
async fn links_to_other_projects_respect_membership() {
    let Some(fixture) = fixture("visibility").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let member = &fixture.member;
    // A second project in the workspace that only the owner belongs to.
    let (status, side) = owner
        .post(
            &format!("/api/v2/w/{}/ops/space_create", fixture.organization_id),
            json!({ "key": "SIDE", "name": "Side", "shape": {} }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{side}");
    let side = side["value"].clone();
    let side_id: Uuid = side["id"]
        .as_str()
        .expect("test value")
        .parse()
        .expect("test value");
    let secret = create_task(owner, side_id, json!({ "title": "Private groundwork" })).await;
    let main = create_task(owner, project, json!({ "title": "Ship it" })).await;
    let main_id = main["id"].as_str().expect("test value");
    let base = format!("/api/v1/projects/{project}");

    // The member can't link to a task they can't see, by key or by ID.
    for reference in [&secret["key"], &secret["id"]] {
        let (status, refused) = member
            .op(
                "task_link",
                json!({ "taskId": main_id, "expectedVersion": main["version"], "blockedBy": [reference] }),
            )
            .await;
        assert!(status.is_client_error(), "{status}: {refused}");
        assert!(
            !refused.to_string().contains("Private groundwork"),
            "{refused}"
        );
        // By ID, the refusal doesn't give the task's key away.
        if reference == &secret["id"] {
            assert!(!refused.to_string().contains("SIDE-"), "{refused}");
        }
    }

    // The owner can; the member then sees that something blocks the task,
    // but not what.
    let (status, linked) = owner
        .op(
            "task_link",
            json!({ "taskId": main_id, "expectedVersion": main["version"], "blockedBy": [secret["key"]] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["blockedBy"][0]["key"], "SIDE-1");
    let (_, seen) = member.get(&format!("{base}/work-items/{main_id}")).await;
    assert_eq!(seen["blockedBy"], json!([]));
    assert_eq!(seen["ready"], false);

    // Refusals don't name the hidden task either: not as the original of a
    // duplicate, nor along a dependency cycle.
    let other = create_task(owner, project, json!({ "title": "Ship it again" })).await;
    let other_id = other["id"].as_str().expect("test value");
    let (_, main_now) = owner.get(&format!("{base}/work-items/{main_id}")).await;
    let (status, duplicate) = owner
        .op(
            "task_link",
            json!({ "taskId": main_id, "expectedVersion": main_now["version"], "kind": "duplicates", "otherTaskId": secret["key"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{duplicate}");
    let (status, refused) = member
        .op(
            "task_link",
            json!({ "taskId": main_id, "expectedVersion": duplicate["version"], "kind": "duplicates", "otherTaskId": other["key"] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(!refused.to_string().contains("SIDE-"), "{refused}");
    let secret_id = secret["id"].as_str().expect("test value");
    let (_, secret_now) = owner
        .get(&format!(
            "/api/v1/projects/{side_id}/work-items/{secret_id}"
        ))
        .await;
    let (status, closed_loop) = owner
        .op(
            "task_link",
            json!({ "taskId": secret_id, "expectedVersion": secret_now["version"], "blockedBy": [other["key"]] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{closed_loop}");
    let (_, other_now) = member.get(&format!("{base}/work-items/{other_id}")).await;
    let (status, refused) = member
        .op(
            "task_link",
            json!({ "taskId": other_id, "expectedVersion": other_now["version"], "blockedBy": [main["key"]] }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(!refused.to_string().contains("SIDE-"), "{refused}");
    assert!(
        refused.to_string().contains("a task in another project"),
        "{refused}"
    );

    // Nor can the member read the side project's list or labels.
    let (status, _) = member
        .get(&format!("/api/v1/projects/{side_id}/work-items"))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = member
        .get(&format!("/api/v1/projects/{side_id}/labels"))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bulk_changes_are_all_or_nothing() {
    let Some(fixture) = fixture("bulk").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let base = format!("/api/v1/projects/{project}");
    let first = create_task(owner, project, json!({ "title": "First" })).await;
    let second = create_task(owner, project, json!({ "title": "Second" })).await;

    let (status, refused) = owner
        .post(
            &format!("{base}/work-items/bulk"),
            json!({
                "items": [
                    { "id": first["id"], "expectedVersion": first["version"] },
                    { "id": second["id"], "expectedVersion": 99 }
                ],
                "changes": { "priority": "high" }
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "rejected", "{refused}");
    assert_eq!(
        refused["details"]["current"]["problems"][0]["index"], 1,
        "{refused}"
    );
    let (_, unchanged) = owner
        .get(&format!(
            "{base}/work-items/{}",
            first["id"].as_str().expect("test value")
        ))
        .await;
    assert_eq!(unchanged["priority"], "no_priority");

    let (status, applied) = owner
        .post(
            &format!("{base}/work-items/bulk"),
            json!({
                "items": [
                    { "id": first["id"], "expectedVersion": first["version"] },
                    { "id": second["id"], "expectedVersion": second["version"] }
                ],
                "changes": { "priority": "high", "dueDate": "2026-11-01" }
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["tasks"][0]["id"], first["id"]);
    for task in [&first, &second] {
        let (_, item) = owner
            .get(&format!(
                "{base}/work-items/{}",
                task["id"].as_str().expect("test value")
            ))
            .await;
        assert_eq!(item["priority"], "high", "{item}");
        assert_eq!(item["dueDate"], "2026-11-01", "{item}");
    }

    // A viewer-level change can't be smuggled through bulk.
    let (status, _) = fixture
        .member
        .post(
            &format!("{base}/work-items/bulk"),
            json!({
                "items": [{ "id": first["id"], "expectedVersion": 2 }],
                "changes": { "archived": true, "priority": "low" }
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn owners_edit_the_workflow_and_retired_statuses_move_their_tasks() {
    let Some(fixture) = fixture("workflow").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let uri = format!("/api/v1/projects/{project}/work-item-workflow");
    let (_, workflow) = owner.get(&uri).await;
    assert_eq!(workflow["canEdit"], true);
    let (_, member_view) = fixture.member.get(&uri).await;
    assert_eq!(member_view["canEdit"], false);

    // Add a QA status between Review and Verification, open to every move.
    let mut drafts = statuses(&workflow)
        .iter()
        .map(|status| {
            json!({
                "id": status["id"], "name": status["name"],
                "semanticCategory": status["semanticCategory"], "isDefault": status["isDefault"]
            })
        })
        .collect::<Vec<_>>();
    let review = drafts
        .iter()
        .position(|status| status["name"] == "Review")
        .expect("test value");
    drafts.insert(
        review + 1,
        json!({ "key": "qa", "name": "QA", "semanticCategory": "review", "isDefault": false }),
    );
    let types = workflow["types"]
        .as_array()
        .expect("test value")
        .iter()
        .map(|kind| json!({ "id": kind["id"], "name": kind["name"], "isDefault": kind["isDefault"] }))
        .collect::<Vec<_>>();
    let document = json!({
        "expectedVersion": workflow["version"],
        "statuses": drafts,
        "types": types,
        "transitions": "all"
    });
    let (status, refused) = fixture
        .member
        .replace_workflow(&uri, document.clone())
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, updated) = owner.replace_workflow(&uri, document).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let qa = status_named(&updated, "QA");
    assert_eq!(
        updated["version"],
        workflow["version"].as_i64().expect("test value") + 1
    );

    // A task goes to QA, then QA is retired and its task moves to Review.
    let task = create_task(owner, project, json!({ "title": "Check the release" })).await;
    let task_id = task["id"].as_str().expect("test value");
    let (status, moved) = owner
        .patch(
            &format!("/api/v1/projects/{project}/work-items/{task_id}"),
            json!({ "expectedVersion": task["version"], "statusId": qa }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    // An archived task in QA moves too, so restoring it later works.
    let shelved = create_task(owner, project, json!({ "title": "Old check" })).await;
    let shelved_id = shelved["id"].as_str().expect("test value");
    let (_, shelved) = owner
        .patch(
            &format!("/api/v1/projects/{project}/work-items/{shelved_id}"),
            json!({ "expectedVersion": shelved["version"], "statusId": qa }),
        )
        .await;
    let (status, _) = owner
        .post(
            &format!("/api/v1/projects/{project}/work-items/{shelved_id}/archive"),
            json!({ "expectedVersion": shelved["version"] }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    // Both workflow totals include the active task and exclude the archived one.
    let (status, counted) = owner.get(&uri).await;
    assert_eq!(status, StatusCode::OK, "{counted}");
    for dimension in ["types", "statuses"] {
        let total = |workflow: &Value| {
            workflow[dimension]
                .as_array()
                .expect("definitions")
                .iter()
                .map(|definition| definition["taskCount"].as_u64().expect("task count"))
                .sum::<u64>()
        };
        assert_eq!(total(&counted), total(&updated) + 1, "{dimension}");
    }
    assert_eq!(
        statuses(&counted)
            .iter()
            .find(|row| row["name"] == "QA")
            .expect("QA")["taskCount"],
        1
    );
    // QA holds tasks, so its category can't change in place.
    let recategorized = statuses(&updated)
        .iter()
        .map(|status| {
            let category = if status["name"] == "QA" {
                json!("completed")
            } else {
                status["semanticCategory"].clone()
            };
            json!({
                "id": status["id"], "name": status["name"],
                "semanticCategory": category, "isDefault": status["isDefault"]
            })
        })
        .collect::<Vec<_>>();
    let (status, refused) = owner
        .replace_workflow(
            &uri,
            json!({
                "expectedVersion": updated["version"],
                "statuses": recategorized,
                "types": types,
                "transitions": "all"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let without_qa = statuses(&updated)
        .iter()
        .filter(|status| status["name"] != "QA")
        .map(|status| {
            json!({
                "id": status["id"], "name": status["name"],
                "semanticCategory": status["semanticCategory"], "isDefault": status["isDefault"]
            })
        })
        .collect::<Vec<_>>();
    let retire = |replacements: Value| {
        json!({
            "expectedVersion": updated["version"],
            "statuses": without_qa,
            "types": types,
            "transitions": "all",
            "replacements": replacements
        })
    };
    let (status, refused) = owner.replace_workflow(&uri, retire(json!({}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let review_id = status_named(&updated, "Review");
    let (status, retired) = owner
        .replace_workflow(&uri, retire(json!({ qa.clone(): review_id })))
        .await;
    assert_eq!(status, StatusCode::OK, "{retired}");
    let (_, task_now) = owner
        .get(&format!("/api/v1/projects/{project}/work-items/{task_id}"))
        .await;
    assert_eq!(task_now["status"]["name"], "Review");
    let (_, shelved_now) = owner
        .get(&format!(
            "/api/v1/projects/{project}/work-items/{shelved_id}"
        ))
        .await;
    assert_eq!(shelved_now["status"]["name"], "Review");

    // The estimate unit can't change under tasks that carry estimates.
    create_task(owner, project, json!({ "title": "Sized", "estimate": 8 })).await;
    let (_, current) = owner.get(&uri).await;
    let (status, refused) = owner
        .replace_workflow(
            &uri,
            json!({
                "expectedVersion": current["version"],
                "statuses": without_qa,
                "types": types,
                "transitions": "all",
                "estimateUnit": "hours"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["field"], "estimateUnit", "{refused}");
}

/// The titles a task list or board column shows, sorted.
fn titles(items: &Value) -> Vec<String> {
    let mut titles = items
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {items}"))
        .iter()
        .map(|item| item["title"].as_str().expect("title").to_owned())
        .collect::<Vec<_>>();
    titles.sort();
    titles
}

#[tokio::test]
async fn filters_take_several_values_and_leave_tasks_out() {
    let Some(fixture) = fixture("several").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let base = format!("/api/v1/projects/{project}");
    let (_, workflow) = owner.get(&format!("{base}/work-item-workflow")).await;
    let ready = status_named(&workflow, "Ready");
    let started = status_named(&workflow, "In Progress");
    let review = status_named(&workflow, "Review");
    let backend = make_label(owner, project, "Backend").await;
    let frontend = make_label(owner, project, "Frontend").await;
    let (status, beta) = owner
        .op(
            "milestone_create",
            json!({ "projectId": project, "name": "Beta" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{beta}");
    let (backend, frontend, beta) = (&backend["id"], &frontend["id"], &beta["id"]);
    let (me, member) = (fixture.owner_actor_id, fixture.member_actor_id);
    for body in [
        json!({ "title": "Mine", "statusId": ready, "assigneeActorId": me, "labelIds": [backend], "priority": "high" }),
        json!({ "title": "Theirs", "statusId": started, "assigneeActorId": member, "labelIds": [frontend], "priority": "urgent", "milestoneId": beta }),
        json!({ "title": "Nobody's", "statusId": started, "priority": "low" }),
        json!({ "title": "Both labels", "statusId": review, "assigneeActorId": me, "labelIds": [backend, frontend] }),
    ] {
        create_task(owner, project, body).await;
    }
    let base = &base;
    let list = |query: String| async move {
        let (status, page) = owner.get(&format!("{base}/work-items?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {page}");
        assert_eq!(
            page["total"].as_u64().map(|total| total as usize),
            page["items"].as_array().map(Vec::len),
            "{query}: {page}"
        );
        titles(&page["items"])
    };
    let (backend, frontend, beta) = (
        backend.as_str().expect("label"),
        frontend.as_str().expect("label"),
        beta.as_str().expect("milestone"),
    );

    // Any of several values, and none of them.
    assert_eq!(
        list(format!("statusId={ready},{started}")).await,
        ["Mine", "Nobody's", "Theirs"]
    );
    assert_eq!(
        list(format!("notStatusId={started}")).await,
        ["Both labels", "Mine"]
    );
    assert_eq!(
        list("priority=high,urgent".to_owned()).await,
        ["Mine", "Theirs"]
    );
    assert_eq!(
        list("notPriority=low,urgent".to_owned()).await,
        ["Both labels", "Mine"]
    );
    assert_eq!(list(format!("milestoneId={beta},none")).await.len(), 4);
    assert_eq!(
        list(format!("notMilestoneId={beta}")).await,
        ["Both labels", "Mine", "Nobody's"]
    );

    // "Is not" keeps tasks with no value, unless "none" is left out too.
    assert_eq!(
        list(format!("assigneeActorId=none,{member}")).await,
        ["Nobody's", "Theirs"]
    );
    assert_eq!(
        list(format!("notAssigneeActorId={me}")).await,
        ["Nobody's", "Theirs"]
    );
    assert_eq!(
        list(format!("notAssigneeActorId={me},none")).await,
        ["Theirs"]
    );
    // The old "unassigned" flag still means no one.
    assert_eq!(list("unassigned=true".to_owned()).await, ["Nobody's"]);

    // Labels: all of them, any of them, none of them.
    assert_eq!(
        list(format!("labelIds={backend},{frontend}")).await,
        ["Both labels"]
    );
    assert_eq!(
        list(format!("anyLabelIds={backend},{frontend}")).await,
        ["Both labels", "Mine", "Theirs"]
    );
    assert_eq!(
        list(format!("anyLabelIds=none,{frontend}")).await,
        ["Both labels", "Nobody's", "Theirs"]
    );
    assert_eq!(
        list(format!("notLabelIds={backend}")).await,
        ["Nobody's", "Theirs"]
    );
    assert_eq!(
        list(format!("notLabelIds={backend},none")).await,
        ["Theirs"]
    );
    assert_eq!(list("labelIds=none".to_owned()).await, ["Nobody's"]);

    // Every filter is one more condition.
    assert_eq!(
        list(format!(
            "statusId={ready},{started}&notAssigneeActorId={member}&anyLabelIds=none,{backend}"
        ))
        .await,
        ["Mine", "Nobody's"]
    );

    // What can't name anything is refused.
    for query in [
        "statusId=none".to_owned(),
        "priority=high,whenever".to_owned(),
        format!("labelIds=none,{backend}"),
        format!("notTypeId={}", Uuid::now_v7()),
        format!(
            "anyLabelIds={}",
            (0..21)
                .map(|_| Uuid::now_v7().to_string())
                .collect::<Vec<_>>()
                .join(",")
        ),
    ] {
        let (status, refused) = owner.get(&format!("{base}/work-items?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {refused}");
    }

    // The board shows only the columns the filters let in, and each
    // column's own filters load more of exactly its tasks.
    let board = |query: String| async move {
        let (status, board) = owner.get(&format!("{base}/work-items/board?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {board}");
        board["columns"].as_array().expect("columns").clone()
    };
    let columns = board(format!("statusId={ready},{started}")).await;
    let labels = columns
        .iter()
        .map(|column| column["label"].as_str().expect("label"))
        .collect::<Vec<_>>();
    assert_eq!(labels, ["Ready", "In Progress"]);
    for column in &columns {
        let filter = column["filter"].as_object().expect("column filter");
        let query = filter
            .iter()
            .map(|(key, value)| format!("{key}={}", value.as_str().expect("value")))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(list(query).await, titles(&column["items"]), "{column}");
    }
    let columns = board(format!("columnsBy=assignee&notAssigneeActorId={me}")).await;
    let keys = columns
        .iter()
        .map(|column| column["key"].as_str().expect("key").to_owned())
        .collect::<Vec<_>>();
    assert!(!keys.contains(&me.to_string()), "{keys:?}");
    assert!(
        keys.contains(&member.to_string()) && keys.contains(&"none".to_owned()),
        "{keys:?}"
    );
    let columns = board(format!("columnsBy=label&notLabelIds={backend},none")).await;
    let keys = columns
        .iter()
        .map(|column| column["key"].as_str().expect("key"))
        .collect::<Vec<_>>();
    assert_eq!(keys, [frontend], "{columns:?}");
    assert_eq!(titles(&columns[0]["items"]), ["Theirs"]);

    // A filter chip names whoever it picks, however far down a search they'd be.
    let stranger = Uuid::now_v7();
    let (status, named) = owner
        .get(&format!(
            "{base}/work-item-assignees?ids={member},{me},{stranger}"
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{named}");
    let mut named = named["actors"]
        .as_array()
        .expect("actors")
        .iter()
        .map(|actor| actor["id"].as_str().expect("id").to_owned())
        .collect::<Vec<_>>();
    named.sort();
    let mut expected = vec![me.to_string(), member.to_string()];
    expected.sort();
    assert_eq!(named, expected);
    for query in ["ids=nope", "ids=", &format!("ids={member}&q=a")] {
        let (status, body) = owner
            .get(&format!("{base}/work-item-assignees?{query}"))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
    }
}

#[tokio::test]
async fn lists_page_every_sort_and_grouping_quickly_at_ten_thousand_tasks() {
    let Some(fixture) = fixture("scale").await else {
        return;
    };
    let project = fixture.project_id;
    let owner = &fixture.owner;
    let base = format!("/api/v1/projects/{project}/work-items");
    let first = create_task(owner, project, json!({ "title": "Seed task" })).await;
    let label = make_label(owner, project, "Ops").await;

    // 10,000 more tasks straight into the table, like a long-lived project.
    // A task's record comes first (T1.3), in the same transaction.
    let seed_id = Uuid::parse_str(first["id"].as_str().expect("test value")).expect("test value");
    let mut transaction = fixture.pool.begin().await.expect("begin");
    sqlx::query(
        r#"
        INSERT INTO collection_records (id, project_id, collection_id, number, title,
                                        created_by_actor_id, updated_by_actor_id,
                                        created_at, updated_at)
        SELECT gen_random_uuid(), seed.project_id, seed_record.collection_id, seed.number + n,
               'Task ' || n || CASE WHEN n % 97 = 0 THEN ' login bug' ELSE '' END,
               seed.created_by_actor_id, seed.created_by_actor_id,
               now() - make_interval(secs => n), now() - make_interval(secs => n)
        FROM work_items seed
        JOIN collection_records seed_record ON seed_record.id = seed.id,
             generate_series(1, 10000) n
        WHERE seed.id = $1
        "#,
    )
    .bind(seed_id)
    .execute(&mut *transaction)
    .await
    .expect("insert 10,000 records");
    sqlx::query(
        r#"
        INSERT INTO work_items (id, project_id, number, description, type_id, status_id,
                                priority, assignee_actor_id, created_by_actor_id, board_rank,
                                due_date, created_at, updated_at)
        SELECT record.id, seed.project_id, record.number,
               '', seed.type_id,
               (SELECT id FROM work_item_statuses s WHERE s.project_id = seed.project_id
                 ORDER BY s.position OFFSET (n % 7) LIMIT 1),
               (ARRAY['no_priority', 'low', 'medium', 'high', 'urgent'])[1 + n % 5],
               CASE WHEN n % 3 = 0 THEN seed.created_by_actor_id END,
               seed.created_by_actor_id, 1000 + n,
               CASE WHEN n % 4 = 0 THEN DATE '2026-10-01' + (n % 90) END,
               record.created_at, record.updated_at
        FROM work_items seed
        JOIN collection_records seed_record ON seed_record.id = seed.id
        JOIN collection_records record
          ON record.collection_id = seed_record.collection_id AND record.number > seed.number
        CROSS JOIN LATERAL (SELECT (record.number - seed.number)::integer AS n) step
        WHERE seed.id = $1
        "#,
    )
    .bind(seed_id)
    .execute(&mut *transaction)
    .await
    .expect("insert 10,000 tasks");
    transaction.commit().await.expect("commit 10,000 tasks");
    sqlx::query(
        r#"
        INSERT INTO work_item_labels (project_id, work_item_id, label_id, added_by_actor_id)
        SELECT item.project_id, item.id, $2, item.created_by_actor_id
        FROM task_rows item WHERE item.project_id = $1 AND item.number % 5 = 0
        "#,
    )
    .bind(project)
    .bind(Uuid::parse_str(label["id"].as_str().expect("test value")).expect("test value"))
    .execute(&fixture.pool)
    .await
    .expect("label every fifth task");
    sqlx::query("ANALYZE work_items, collection_records")
        .execute(&fixture.pool)
        .await
        .expect("analyze");

    // Every sort and grouping pages through without repeats, in order.
    for query in [
        "sort=newest",
        "sort=due&groupBy=assignee",
        "sort=priority&groupBy=status",
        "sort=title&groupBy=label&includeDone=false",
        "sort=updated&groupBy=milestone",
    ] {
        let mut cursor: Option<String> = None;
        let mut seen = std::collections::HashSet::new();
        let mut rows = 0;
        for _ in 0..3 {
            let uri = match &cursor {
                Some(cursor) => format!("{base}?{query}&limit=200&cursor={cursor}"),
                None => format!("{base}?{query}&limit=200"),
            };
            let (status, page) = owner.get(&uri).await;
            assert_eq!(status, StatusCode::OK, "{query}: {page}");
            for item in page["items"].as_array().expect("test value") {
                let group = item["group"]["key"].as_str().unwrap_or("");
                assert!(
                    seen.insert(format!("{group}:{}", item["id"])),
                    "{query} repeated a row"
                );
                rows += 1;
            }
            cursor = page["nextCursor"].as_str().map(str::to_owned);
        }
        assert_eq!(rows, 600, "{query}");
    }

    // A cursor is refused under other filters.
    let (_, page) = owner.get(&format!("{base}?sort=due&limit=10")).await;
    let cursor = page["nextCursor"].as_str().expect("test value");
    let (status, _) = owner
        .get(&format!("{base}?sort=title&limit=10&cursor={cursor}"))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Search, groups and the board.
    let (_, found) = owner.get(&format!("{base}?q=login%20bug")).await;
    assert_eq!(found["total"], 103);
    let (status, groups) = owner.get(&format!("{base}/groups?groupBy=label")).await;
    assert_eq!(status, StatusCode::OK, "{groups}");
    assert_eq!(groups["groups"][0]["label"], "Ops");
    assert_eq!(groups["groups"][0]["count"], 2000);
    let (status, board) = owner
        .get(&format!("{base}/board?columnsBy=priority&limit=20"))
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let column = &board["columns"][0];
    assert_eq!(column["key"], "urgent");
    assert_eq!(column["total"], 2000);
    assert_eq!(column["items"].as_array().map(Vec::len), Some(20));
    let mut next = String::new();
    for (key, value) in column["filter"].as_object().expect("test value") {
        next.push_str(&format!("{key}={}&", value.as_str().expect("test value")));
    }
    let (status, more) = owner
        .get(&format!(
            "{base}?{next}limit=20&cursor={}",
            column["nextCursor"].as_str().expect("test value")
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{more}");
    assert_eq!(more["items"][0]["priority"], "urgent");

    // Timing: the slowest of a few list requests, with the server in-process.
    let mut slowest = 0;
    for query in [
        "sort=newest&limit=50",
        "sort=due&groupBy=assignee&limit=50",
        "q=login&limit=50",
        "blocked=false&includeDone=false&sort=priority&limit=50",
    ] {
        let started = Instant::now();
        let (status, _) = owner.get(&format!("{base}?{query}")).await;
        assert_eq!(status, StatusCode::OK);
        slowest = slowest.max(started.elapsed().as_millis());
    }
    eprintln!("slowest list request at 10,000 tasks: {slowest} ms");
    // The target is 200 ms on a release build; this only catches a list
    // that got many times slower. A busy shared runner took 1.6 s with
    // nothing wrong (2026-11-28), so a debug build gets wide headroom. (The
    // views engine's query plans are checked in t1_views_at_scale.)
    assert!(slowest < 3_000, "slowest list request took {slowest} ms");
}

/// P0.12: every way of changing a task's status or blocker writes the same
/// kind of record: an activity with `changedFields` and the before and
/// after, and a `task.updated` event that names what changed.
#[tokio::test]
async fn every_status_change_says_what_changed() {
    use super::{
        agent_interface::{connect_app, initialize, tool},
        mcp_admin::{create_project, setup},
    };
    let Some(setup) = setup("p12_changes").await else {
        return;
    };
    let app = &setup.app;
    let pool = &setup.pool;
    let work = create_project(&setup, "MOVE", "Move").await;
    let project = work.parse::<Uuid>().expect("project");
    let owner = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(app, &owner).await.expect("owner's app");
    let call = |name: &'static str, arguments: Value| {
        let owner = owner.clone();
        let session = session.clone();
        async move { tool(app, &owner, &session, name, arguments).await }
    };
    let mut tasks = Vec::new();
    for title in ["Dragged", "Marked ready", "Updated", "Blocked"] {
        let created = call("task_create", json!({"spaceId": work, "title": title})).await;
        tasks.push(
            created["value"]["taskId"]
                .as_str()
                .unwrap_or_else(|| panic!("task: {created}"))
                .parse::<Uuid>()
                .expect("task id"),
        );
    }
    // Start each where it can move into the one review status.
    let (from, review, review_name) = sqlx::query_as::<_, (Uuid, Uuid, String)>(
        r#"
        SELECT transition.from_status_id, target.id, target.name
        FROM work_item_status_transitions transition
        JOIN work_item_statuses target
          ON target.project_id = transition.project_id AND target.id = transition.to_status_id
        WHERE transition.project_id = $1 AND target.semantic_category = 'review'
          AND target.enabled
        ORDER BY transition.from_status_id
        LIMIT 1
        "#,
    )
    .bind(project)
    .fetch_one(pool)
    .await
    .expect("a transition into review");
    sqlx::query("UPDATE work_items SET status_id = $2 WHERE id = ANY($1)")
        .bind(&tasks)
        .bind(from)
        .execute(pool)
        .await
        .expect("start");
    let database_url = std::env::var("AGENT_WORKSPACE_DATABASE_URL").expect("database URL");
    let config = AppConfig::from_values(&BTreeMap::from([(
        "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
        database_url,
    )]))
    .expect("configuration");
    let state = AppState {
        supervisors: SupervisorRegistry::new(&config).expect("supervisors"),
        config: Arc::new(config),
        pool: pool.clone(),
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(64),
    };
    let pump = || async {
        let registry = agent_workspace_server::jobs::default_registry();
        let options = agent_workspace_server::jobs::WorkerOptions {
            concurrency: 1,
            poll_interval: std::time::Duration::from_millis(20),
            lease: std::time::Duration::from_secs(30),
            worker_id: "p12-test".to_owned(),
        };
        for _ in 0..10 {
            let published = agent_workspace_server::events::catch_up(pool)
                .await
                .expect("sequence events");
            let ran = agent_workspace_server::jobs::run_due(&state, &registry, &options)
                .await
                .expect("run jobs");
            if published == 0 && ran == 0 {
                return;
            }
        }
    };
    pump().await;
    let version = |task: Uuid| async move {
        sqlx::query_scalar::<_, i64>("SELECT version FROM task_rows WHERE id = $1")
            .bind(task)
            .fetch_one(pool)
            .await
            .expect("version")
    };

    // The board drag.
    let (status, moved) = crate::support::tasks::send(
        app,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{work}/work-items/{}/move", tasks[0]),
        Some("p12-drag"),
        json!({
            "expectedVersion": version(tasks[0]).await,
            "targetStatusId": review,
            "targetPosition": 1,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    // Marked ready for review, and the same through task_update.
    let ready = call(
        "task_update",
        json!({"taskId": tasks[1], "expectedVersion": version(tasks[1]).await, "clientRequestId": "p12-ready", "readyForReview": true }),
    )
    .await;
    assert_eq!(ready["outcome"], "ok", "{ready}");
    let updated = call(
        "task_update",
        json!({"taskId": tasks[2], "expectedVersion": version(tasks[2]).await, "status": review_name, "clientRequestId": "p12-update"}),
    )
    .await;
    assert_eq!(updated["outcome"], "ok", "{updated}");
    let blocked = call(
        "task_update",
        json!({"taskId": tasks[3], "expectedVersion": version(tasks[3]).await, "blockedReason": "Waiting on the design", "clientRequestId": "p12-blocked"}),
    )
    .await;
    assert_eq!(blocked["outcome"], "ok", "{blocked}");

    let latest = |task: Uuid| async move {
        sqlx::query_scalar::<_, Value>(
            "SELECT payload FROM work_item_activity WHERE work_item_id = $1 ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(task)
        .fetch_one(pool)
        .await
        .expect("activity")
    };
    for task in &tasks[..3] {
        let payload = latest(*task).await;
        let changed = payload["changedFields"].as_array().expect("changedFields");
        assert!(changed.contains(&json!("status")), "{payload}");
        assert_eq!(payload["previousStatusId"], json!(from), "{payload}");
        assert_eq!(payload["statusId"], json!(review), "{payload}");
    }
    let payload = latest(tasks[3]).await;
    assert_eq!(
        payload["changedFields"],
        json!(["blockedReason"]),
        "{payload}"
    );
    assert_eq!(
        payload["changes"]["blockedReason"]["to"], "Waiting on the design",
        "{payload}"
    );

    pump().await;
    // Each change is one event naming what changed, as webhooks are told.
    let changes = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT changes FROM events WHERE type = 'task.updated' AND thing_id = ANY($1) \
         ORDER BY position",
    )
    .bind(&tasks)
    .fetch_all(pool)
    .await
    .expect("events");
    assert!(changes.len() >= 4, "{changes:?}");
    for changed in &changes {
        assert!(!changed.is_empty(), "{changes:?}");
    }
}

/// A label made through its operation, as its line (with `id`).
async fn make_label(client: &Client, project: Uuid, name: &str) -> Value {
    let (status, made) = client
        .op(
            "label_create",
            json!({ "projectId": project, "name": name }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    made["label"].clone()
}
