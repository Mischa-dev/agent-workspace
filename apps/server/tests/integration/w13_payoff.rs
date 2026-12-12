//! W13: the batch a capacity alert suggests, usage history, Home and the
//! first-run path. The costly failures are silent: a batch that launches on
//! the wrong account or outside the project's environment, one that reaches
//! someone else's account or a project the owner can't open, and Home or
//! onboarding showing what the reader can't see.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use agent_workspace_server::{provider::adapter::UsageReport, usage};

use super::{
    agent_interface::{connect_app, initialize, tool},
    mcp_admin::{Setup, create_project},
    message_edits::{add_person, get},
    notifications::inbox,
    w9_capacity_and_push::{call, demo_account, fixture, weekly},
};

async fn add_repository(setup: &Setup, project: &str, github_id: i64) {
    sqlx::query(
        r#"
        INSERT INTO repositories (
            id, project_id, github_repository_id, owner, name, clone_url,
            default_branch, mirror_path, enabled, trusted, preparation_state
        )
        VALUES ($1, $2, $3, 'Fixture', $4, 'https://github.com/Fixture/batch.git',
                'main', '/nonexistent/batch-' || $3::text || '.git', true, true, 'pending')
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(project.parse::<Uuid>().expect("project"))
    .bind(github_id)
    .bind(format!("batch-{github_id}"))
    .execute(&setup.pool)
    .await
    .expect("repository");
}

/// A task an agent can start: a description that says enough and a criterion.
async fn ready_task(setup: &Setup, project: &str, title: &str, priority: &str) -> String {
    let (status, task) = call(
        setup,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{project}/work-items"),
        Some(&format!("task-{}", title.replace(' ', "-"))),
        json!({
            "title": title,
            "priority": priority,
            "description": "Do the whole thing end to end, with tests and a short note in the README.",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let id = task["id"].as_str().expect("task id").to_owned();
    let (status, criterion) = call(
        setup,
        &setup.browser,
        "POST",
        "/api/v2/ops/task_criteria_update",
        Some(&format!("criterion-{}", title.replace(' ', "-"))),
        json!({"taskId": id, "expectedVersion": task["version"], "operations": [{"op": "add", "text": "It works"}]}),
    )
    .await;
    assert!(status.is_success(), "{criterion}");
    id
}

async fn environment(setup: &Setup, project: &str, harness: &str) -> String {
    let (status, created) = call(
        setup,
        &setup.browser,
        "POST",
        "/api/v2/ops/environment_create",
        Some(&format!("environment-{project}")),
        json!({"projectId": project, "name": "Here", "harness": harness, "setupNotes": "Nothing to set up."}),
    )
    .await;
    assert!(status.is_success(), "{created}");
    created["value"]["environment"]["id"]
        .as_str()
        .expect("environment")
        .to_owned()
}

fn keys(tasks: &Value) -> Vec<String> {
    tasks
        .as_array()
        .expect("tasks")
        .iter()
        .map(|task| task["key"].as_str().expect("key").to_owned())
        .collect()
}

#[tokio::test]
async fn the_alert_launches_its_batch_on_the_account_in_each_projects_environment() {
    let Some(fixture) = fixture("w13_batch").await else {
        return;
    };
    let setup = &fixture.setup;
    let state = &fixture.state;
    let alpha = create_project(setup, "ALP", "Alpha").await;
    let beta = create_project(setup, "BET", "Beta").await;
    let (_mara, mara) = add_person(setup, &[&alpha], "mara").await;
    let account = demo_account(setup, &alpha).await;
    // The same account serves Beta, which has no default environment.
    let (status, body) = call(
        setup,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{beta}/provider-accounts/{account}/use"),
        Some("use-in-beta"),
        json!({}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    add_repository(setup, &alpha, 9_200_000_001).await;
    add_repository(setup, &beta, 9_200_000_002).await;
    let alpha_environment = environment(setup, &alpha, "demo").await;
    let urgent = ready_task(setup, &alpha, "Fix the outage", "urgent").await;
    ready_task(setup, &alpha, "Tidy the docs", "low").await;
    let beta_task = ready_task(setup, &beta, "Beta work", "high").await;

    // 62% used, resetting in a bit over two hours: the alert fires with the batch.
    let demo = state.supervisors.demo().expect("demo harness");
    demo.set_usage(
        account,
        UsageReport {
            windows: vec![weekly(62, chrono::Duration::minutes(125))],
            reset_credits: None,
            plan: None,
        },
    );
    crate::support::as_job(setup.organization_id, usage::poll_account(state, account))
        .await
        .expect("poll");
    let page = inbox(setup, &setup.browser, "").await;
    let alert = page["notifications"]
        .as_array()
        .expect("notifications")
        .iter()
        .find(|item| item["kind"] == "capacity_reset_soon")
        .cloned()
        .expect("alert");
    assert_eq!(alert["batch"]["accountId"], account.to_string(), "{alert}");
    assert_eq!(alert["batch"]["size"], 2, "{alert}");
    // The launch goes to the alert's own workspace, whichever one is open.
    assert_eq!(
        alert["batch"]["workspaceId"],
        setup.organization_id.to_string(),
        "{alert}"
    );
    assert!(
        alert["preview"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Launch 2 ready tasks"),
        "{alert}"
    );
    assert!(
        alert["launchHref"]
            .as_str()
            .unwrap_or_default()
            .contains("batch=1"),
        "{alert}"
    );

    // Ranked by priority; Beta is left out and says why.
    let batch_uri = format!("/api/v1/usage/accounts/{account}/batch");
    let (status, batch) = get(setup, &setup.browser, &batch_uri).await;
    assert_eq!(status, StatusCode::OK, "{batch}");
    assert_eq!(keys(&batch["tasks"]), ["ALP-1", "ALP-2"], "{batch}");
    let skipped = batch["skipped"].as_array().expect("skipped");
    assert_eq!(skipped.len(), 1, "{batch}");
    assert_eq!(skipped[0]["projectName"], "Beta");
    assert!(
        skipped[0]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("default environment"),
        "{batch}"
    );

    // Through the owner's app, the batch names tasks only where the app's
    // limit keeps "see tasks" (AWD-74): without it, Alpha is skipped.
    let owner_app = connect_app(&setup.app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(&setup.app, &owner_app)
        .await
        .expect("owner's app");
    let batch_tool = json!({"accountId": account.to_string()});
    let listed = tool(
        &setup.app,
        &owner_app,
        &session,
        "usage_batch_preview",
        batch_tool.clone(),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert!(listed.to_string().contains("Fix the outage"), "{listed}");
    let owner = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM organization_memberships WHERE organization_id = $1 AND role = 'owner' LIMIT 1",
    )
    .bind(setup.organization_id)
    .fetch_one(&setup.pool)
    .await
    .expect("owner");
    sqlx::query(
        "UPDATE organization_memberships SET agent_limit = ARRAY['runs.launch'] WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(setup.organization_id)
    .bind(owner)
    .execute(&setup.pool)
    .await
    .expect("the owner's apps no longer see tasks");
    let listed = tool(
        &setup.app,
        &owner_app,
        &session,
        "usage_batch_preview",
        batch_tool,
    )
    .await;
    assert!(!listed.to_string().contains("Fix the outage"), "{listed}");
    assert!(!listed.to_string().contains("Tidy the docs"), "{listed}");
    sqlx::query(
        "UPDATE organization_memberships SET agent_limit = NULL WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(setup.organization_id)
    .bind(owner)
    .execute(&setup.pool)
    .await
    .expect("lift the limit");
    // Someone else can neither see nor launch the owner's batch.
    let (status, body) = get(setup, &mara, &batch_uri).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let launch_uri = "/api/v2/ops/usage_batch_launch";
    let (status, body) = call(
        setup,
        &mara,
        "POST",
        launch_uri,
        Some("their-batch"),
        json!({"accountId": account}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Review: pick one task, plus one from Beta, which can't run here.
    let (status, picked) = call(
        setup,
        &setup.browser,
        "POST",
        launch_uri,
        Some("review-batch"),
        json!({"accountId": account, "taskIds": [urgent, beta_task]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{picked}");
    let picked = &picked["value"];
    assert_eq!(picked["launched"], 1, "{picked}");
    assert_eq!(
        picked["failed"].as_array().expect("failed").len(),
        1,
        "{picked}"
    );
    let (launched_account, launched_environment, launched_state, launched_source, through_app) =
        sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, String, String, bool)>(
            "SELECT provider_account_id, environment_id, state, source, made_through_app \
             FROM launches WHERE provider_account_id = $1",
        )
        .bind(account)
        .fetch_one(&setup.pool)
        .await
        .expect("launch row");
    assert_eq!(launched_account, Some(account), "on the alert's account");
    assert_eq!(
        launched_environment.map(|id| id.to_string()),
        Some(alpha_environment.clone()),
        "in the project's own environment"
    );
    assert_eq!(launched_state, "queued");
    // From the browser it's the person's own launch, so a limit they set on
    // their apps doesn't cancel it when the queue drains.
    assert_ne!(launched_source, "mcp", "a browser batch is no app's launch");
    assert!(!through_app, "a browser batch is no app's launch");

    // A queued task isn't suggested again; one tap launches what's left.
    let (_, batch) = get(setup, &setup.browser, &batch_uri).await;
    assert_eq!(keys(&batch["tasks"]), ["ALP-2"], "{batch}");
    let (status, tapped) = call(
        setup,
        &setup.browser,
        "POST",
        launch_uri,
        Some("one-tap"),
        json!({"accountId": account}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tapped}");
    assert_eq!(tapped["value"]["launched"], 1, "{tapped}");
    // The same tap again is the same launch, not a second one.
    let (status, again) = call(
        setup,
        &setup.browser,
        "POST",
        launch_uri,
        Some("one-tap"),
        json!({"accountId": account}),
    )
    .await;
    assert!(
        status.is_success() || status == StatusCode::CONFLICT,
        "{again}"
    );
    let queued = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM launches WHERE provider_account_id = $1",
    )
    .bind(account)
    .fetch_one(&setup.pool)
    .await
    .expect("count");
    assert_eq!(queued, 2);

    // The reading left history: a sample and the current cycle.
    let (status, history) = get(
        setup,
        &setup.browser,
        &format!("/api/v1/usage/accounts/{account}/history"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    let window = &history["windows"][0];
    assert_eq!(window["label"], "Weekly", "{history}");
    assert_eq!(window["points"][0]["usedPercent"], 62, "{history}");
    assert_eq!(window["cycles"][0]["current"], true, "{history}");
    assert_eq!(window["cycles"][0]["unusedPercent"], 38, "{history}");
    assert_eq!(history["costTracked"], false);
    let (status, body) = get(
        setup,
        &mara,
        &format!("/api/v1/usage/accounts/{account}/history"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn onboarding_reads_each_step_from_what_exists_for_the_reader() {
    let Some(fixture) = fixture("w13_onboarding").await else {
        return;
    };
    let setup = &fixture.setup;
    let organization = setup.organization_id;
    let uri = format!("/api/v1/organizations/{organization}/onboarding");
    let (status, fresh) = get(setup, &setup.browser, &uri).await;
    assert_eq!(status, StatusCode::OK, "{fresh}");
    assert_eq!(fresh["nextStep"], "template", "{fresh}");
    assert_eq!(fresh["complete"], false);

    // AWD-76: setup starts with a template, then the name, then who gets what.
    // A template is used as any package is: previewed, then installed.
    let (status, plan) = call(
        setup,
        &setup.browser,
        "POST",
        &format!("/api/v2/w/{organization}/ops/package_preview"),
        Some("preview-everything"),
        json!({"entry": "everything"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let (status, used) = call(
        setup,
        &setup.browser,
        "POST",
        &format!("/api/v2/w/{organization}/ops/package_install"),
        Some("use-everything"),
        json!({"entry": "everything", "planHash": plan["value"]["planHash"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{used}");
    // Everything brings a first project with it, so the path goes straight
    // on to connecting an agent. Naming the workspace again isn't a step.
    let (_, started) = get(setup, &setup.browser, &uri).await;
    assert_eq!(started["nextStep"], "agent", "{started}");
    let renaming = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("name-it"),
        json!({"confirm": "workspace"}),
    )
    .await;
    assert_eq!(renaming.0, StatusCode::BAD_REQUEST, "{}", renaming.1);

    let project = create_project(setup, "ONB", "Onboarding").await;
    let (status, after) = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("pick-project"),
        json!({"projectId": project}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["projectId"], project, "{after}");
    assert_eq!(after["nextStep"], "agent", "{after}");
    let shown = |onboarding: &Value, id: &str| {
        onboarding["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .any(|step| step["id"] == id)
    };
    // No code host is connected here and the project has no repository, so
    // the steps that set up runs on this server aren't asked for.
    assert_eq!(after["runsOnThisServer"], false, "{after}");
    for step in ["github", "repository", "account", "environment", "launch"] {
        assert!(!shown(&after, step), "{step}: {after}");
    }
    add_repository(setup, &project, 9_300_000_001).await;
    demo_account(setup, &project).await;
    environment(setup, &project, "demo").await;
    ready_task(setup, &project, "First task", "medium").await;
    let (_, after) = get(setup, &setup.browser, &uri).await;
    let done = |id: &str| {
        after["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .find(|step| step["id"] == id)
            .map(|step| step["done"].as_bool().unwrap_or(false))
            .expect("step")
    };
    // A project with a repository can run agents here, so those steps show;
    // installing the code host's app still isn't one without a code host.
    assert_eq!(after["runsOnThisServer"], true, "{after}");
    assert!(!shown(&after, "github"), "{after}");
    for step in ["repository", "account", "environment", "tasks"] {
        assert!(done(step), "{step}: {after}");
    }
    // Skipping the optional agent step, then saying who gets what; launch
    // is still to do and can't be skipped.
    let (status, skipped) = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("skip-agent"),
        json!({"skip": "agent"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{skipped}");
    assert_eq!(skipped["nextStep"], "roles", "{skipped}");
    let (status, decided) = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("roles-decided"),
        json!({"confirm": "roles"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["nextStep"], "launch", "{decided}");
    let refused = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("skip-launch"),
        json!({"skip": "launch"}),
    )
    .await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST, "{}", refused.1);

    // Another workspace's onboarding, or a project outside this one, is out of reach.
    let (status, body) = get(
        setup,
        &setup.browser,
        &format!("/api/v1/organizations/{}/onboarding", Uuid::now_v7()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(
        setup,
        &setup.browser,
        "PUT",
        &uri,
        Some("foreign-project"),
        json!({"projectId": Uuid::now_v7()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, home) = get(setup, &setup.browser, "/api/v1/home").await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert_eq!(home["workingTotal"], 0, "{home}");
}
