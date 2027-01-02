//! A1.3: run operations for any agent. The silent failures: a retried batch
//! storing steps twice, another agent writing into someone's run, a secret
//! in a tool call's output landing in the database, a run that stopped
//! reporting still showing as fine, and a stop that never reaches the agent.

use agent_workspace_server::runs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    agent_interface::{connect_app, create_agent, initialize, send, tool},
    mcp_admin::{create_project, setup},
    mcp_task_board::{insert_repository, seed_pull_request},
    mcp_tasks::add_member,
};

#[tokio::test]
async fn an_agent_reports_its_own_run_and_nobody_else_can() {
    let Some(setup) = setup("a1_run_reporting").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (_fixer, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let (_other, other_token) = create_agent(app, &setup.browser, &work, "Other", "other").await;
    let other = initialize(app, &other_token).await.expect("Other MCP");
    let call = |name: &'static str, arguments: Value| {
        let token = fixer_token.clone();
        let session = fixer.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };

    // A secret in a title is removed before it is stored, on open and on
    // update, as it is in status lines and activities.
    let titled = call(
        "run_create",
        json!({"spaceId": "WORK", "title": "Deploy API_KEY=abcdef1234567890",
               "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(titled["outcome"], "ok", "{titled}");
    let titled_id = titled["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    let retitled = call(
        "run_update",
        json!({"runId": titled_id, "title": "Rotate token=zyxw9876vuts5432"}),
    )
    .await;
    assert_eq!(retitled["outcome"], "ok", "{retitled}");
    let stored = sqlx::query_scalar::<_, String>("SELECT title FROM runs WHERE id = $1::uuid")
        .bind(&titled_id)
        .fetch_one(&setup.pool)
        .await
        .expect("title");
    for (secret, shown) in [
        ("abcdef1234567890", titled.to_string()),
        ("zyxw9876vuts5432", retitled.to_string()),
        ("zyxw9876vuts5432", stored.clone()),
    ] {
        assert!(!shown.contains(secret), "{secret} leaked: {shown}");
    }
    assert!(stored.starts_with("Rotate"), "{stored}");
    let ended = call("run_update", json!({"runId": titled_id, "state": "done"})).await;
    assert_eq!(ended["outcome"], "ok", "{ended}");

    // Open, then open again with the same clientRunId: one run.
    let open = json!({
        "spaceId": "WORK",
        "clientRunId": "triage-2026-11-14",
        "title": "Triage new feedback",
        "cause": {"kind": "schedule", "ref": "weekday 09:00"},
        "reportIntervalSeconds": 600
    });
    let opened = call("run_create", open.clone()).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    assert_eq!(opened["value"]["created"], true);
    assert_eq!(opened["value"]["run"]["state"], "working");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    let again = call("run_create", open).await;
    assert_eq!(again["value"]["created"], false, "{again}");
    assert_eq!(again["value"]["run"]["runId"], run_id.as_str());

    // A batch, then the same batch again: duplicates, no new rows.
    let batch = json!({"runId": run_id, "activities": [
        {"id": "a1", "kind": "plan", "payload": {"items": [
            {"title": "Read feedback", "status": "done"},
            {"title": "File tasks", "status": "in_progress"}]}},
        {"id": "a2", "kind": "tool_call", "stepRef": "s2", "summary": "shell env",
         "payload": {"toolCallRef": "t7", "tool": "shell", "status": "completed",
                     "output": "export API_KEY=abcdef1234567890abcdef done"}},
        {"id": "a3", "kind": "text_message", "payload": {"text": "Grouped by theme."}}
    ]});
    let reported = call("run_activity_report", batch.clone()).await;
    assert_eq!(reported["outcome"], "ok", "{reported}");
    assert_eq!(reported["value"]["accepted"], 3);
    assert_eq!(reported["value"]["duplicates"], 0);
    let repeated = call("run_activity_report", batch).await;
    assert_eq!(repeated["value"]["accepted"], 0, "{repeated}");
    assert_eq!(repeated["value"]["duplicates"], 3);
    let run = run_id.parse::<Uuid>().expect("run UUID");
    let stored =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM run_activities WHERE run_id = $1")
            .bind(run)
            .fetch_one(&setup.pool)
            .await
            .expect("count");
    assert_eq!(stored, 4, "run_started and the three reported");
    let payloads =
        sqlx::query_scalar::<_, Value>("SELECT payload FROM run_activities WHERE run_id = $1")
            .bind(run)
            .fetch_all(&setup.pool)
            .await
            .expect("payloads");
    assert!(
        !Value::Array(payloads)
            .to_string()
            .contains("abcdef1234567890abcdef"),
        "secrets are removed before storing"
    );

    // Another agent in the same project can't report on it, change it or
    // see it exists.
    for (name, arguments) in [
        (
            "run_activity_report",
            json!({"runId": run_id, "activities": [
                {"id": "x", "kind": "text_message", "payload": {"text": "mine now"}}]}),
        ),
        ("run_update", json!({"runId": run_id, "state": "done"})),
        (
            "run_result_report",
            json!({"runId": run_id, "results": [{"kind": "link", "url": "https://example.com/x"}]}),
        ),
        (
            "run_usage_report",
            json!({"runId": run_id, "reportKey": "x", "model": "m", "inputTokens": 1}),
        ),
        (
            "run_changes_report",
            json!({"runId": run_id, "files": [{"path": "x.rs", "status": "added"}]}),
        ),
    ] {
        let refused = tool(app, &other_token, &other, name, arguments).await;
        assert_eq!(refused["outcome"], "not_found", "{name}: {refused}");
    }

    // An interrupt makes it wait; its answer puts it back to work.
    let asked = call(
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "q1", "kind": "interrupt",
            "payload": {"request": {"kind": "question", "title": "One task or three?"}}}]}),
    )
    .await;
    assert_eq!(asked["value"]["state"], "waiting", "{asked}");
    let request = asked["value"]["requests"][0]["requestId"]
        .as_str()
        .expect("the interrupt opened a request")
        .parse::<Uuid>()
        .expect("request UUID");
    let request_state = |pool: sqlx::PgPool| async move {
        sqlx::query_as::<_, (String, Option<Uuid>, String)>(
            "SELECT status, run_id, title FROM requests WHERE id = $1",
        )
        .bind(request)
        .fetch_one(&pool)
        .await
        .expect("request")
    };
    assert_eq!(
        request_state(setup.pool.clone()).await,
        (
            "open".to_owned(),
            Some(run),
            "One task or three?".to_owned()
        )
    );

    // Silent for three intervals: not responding; the next report: ok.
    sqlx::query("UPDATE runs SET last_report_at = now() - interval '31 minutes' WHERE id = $1")
        .bind(run)
        .execute(&setup.pool)
        .await
        .expect("age the run");
    agent_workspace_server::runs::liveness::sweep(&setup.pool)
        .await
        .expect("sweep");
    let liveness = |pool: sqlx::PgPool| async move {
        sqlx::query_scalar::<_, String>("SELECT liveness FROM runs WHERE id = $1")
            .bind(run)
            .fetch_one(&pool)
            .await
            .expect("liveness")
    };
    assert_eq!(liveness(setup.pool.clone()).await, "not_responding");
    let answered = call(
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "q1-answer",
            "kind": "interrupt_resolved", "payload": {"requestId": "q1"}}]}),
    )
    .await;
    assert_eq!(answered["value"]["state"], "working", "{answered}");
    assert_eq!(request_state(setup.pool.clone()).await.0, "superseded");
    assert_eq!(liveness(setup.pool.clone()).await, "ok");

    // Usage and results are kept once each.
    let usage = json!({"runId": run_id, "reportKey": "u1", "model": "model-a",
        "inputTokens": 1200, "outputTokens": 80, "cost": 0.5});
    let recorded = call("run_usage_report", usage.clone()).await;
    assert_eq!(recorded["value"]["duplicate"], false, "{recorded}");
    let recorded = call("run_usage_report", usage).await;
    assert_eq!(recorded["value"]["duplicate"], true, "{recorded}");
    let tokens = sqlx::query_scalar::<_, i64>(
        "SELECT input_tokens FROM run_usage WHERE run_id = $1 AND attribution = 'reported'",
    )
    .bind(run)
    .fetch_one(&setup.pool)
    .await
    .expect("usage");
    assert_eq!(tokens, 1200);
    let result = json!({"runId": run_id, "results": [
        {"kind": "pull_request", "url": "https://code.example/acme/app/pull/12", "number": 12}]});
    let added = call("run_result_report", result.clone()).await;
    assert_eq!(added["value"]["added"], 1, "{added}");
    let added = call("run_result_report", result).await;
    assert_eq!(added["value"]["added"], 0, "{added}");

    // A1.17: the run's changes are what it last reported; the server reads
    // no disk for them. Each report replaces the last, a patch too big to
    // keep is dropped and the report says so, and a bad path is refused.
    let changes = |pool: sqlx::PgPool| async move {
        sqlx::query_as::<_, (Value, String, bool)>(
            "SELECT files, patch, truncated FROM run_changes WHERE run_id = $1",
        )
        .bind(run)
        .fetch_one(&pool)
        .await
        .expect("changes")
    };
    let reported = call(
        "run_changes_report",
        json!({"runId": run_id, "files": [
            {"path": "src/lib.rs", "status": "modified", "added": 3, "removed": 1},
            {"path": "logo.png", "status": "added"}],
            "patch": "diff --git a/src/lib.rs b/src/lib.rs\n"}),
    )
    .await;
    assert_eq!(reported["outcome"], "ok", "{reported}");
    assert_eq!(reported["value"]["files"], 2, "{reported}");
    let (files, patch, truncated) = changes(setup.pool.clone()).await;
    assert_eq!(
        files[1]["added"],
        Value::Null,
        "a binary file has no line counts"
    );
    assert!(patch.starts_with("diff --git"));
    assert!(!truncated);
    let reported = call(
        "run_changes_report",
        json!({"runId": run_id, "files": [{"path": "src/main.rs", "status": "deleted", "added": 0, "removed": 9}],
               "patch": "x".repeat(runs::changes::MAX_PATCH_BYTES + 1)}),
    )
    .await;
    assert_eq!(reported["value"]["truncated"], true, "{reported}");
    let (files, patch, truncated) = changes(setup.pool.clone()).await;
    assert_eq!(
        files.as_array().map(Vec::len),
        Some(1),
        "the latest report replaces the last"
    );
    assert!(
        patch.is_empty() && truncated,
        "an oversized patch is dropped, said so"
    );
    // Whoever runs it, its page shows them: the files in the run's view, the
    // rest from its diff.
    let workspace = setup.organization_id;
    let (status, viewed) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{workspace}/ops/run_detail_get"),
            None,
            json!({"runId": run_id}),
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{viewed}");
    assert_eq!(
        viewed["value"]["files"][0]["path"], "src/main.rs",
        "{viewed}"
    );
    let (status, diff) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{workspace}/ops/run_diff_get"),
            None,
            json!({"runId": run_id}),
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{diff}");
    assert_eq!(diff["value"]["state"], "ready", "{diff}");
    assert_eq!(diff["value"]["truncated"], true, "{diff}");
    let refused = call(
        "run_changes_report",
        json!({"runId": run_id, "files": [{"path": "a\nb", "status": "added"}]}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");

    // run_finished finishes it, and a finished run stays finished.
    let finished = call(
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "end", "kind": "run_finished",
            "payload": {"outcome": "done"}}]}),
    )
    .await;
    assert_eq!(finished["value"]["state"], "done", "{finished}");
    let reopened = call("run_update", json!({"runId": run_id, "state": "working"})).await;
    assert_eq!(reopened["outcome"], "invalid_request", "{reopened}");
    // An interrupt after the end is kept as a step, but opens no request
    // that would stay open on a finished run.
    let late = call(
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "late-q", "kind": "interrupt",
            "payload": {"request": {"kind": "question", "title": "Anything else?"}}}]}),
    )
    .await;
    assert_eq!(late["outcome"], "ok", "{late}");
    assert_eq!(late["value"]["state"], "done", "{late}");
    let (kept, open) = sqlx::query_as::<_, (i64, i64)>(
        r#"
        SELECT (SELECT count(*) FROM run_activities WHERE run_id = $1 AND client_id = 'late-q'),
               (SELECT count(*) FROM requests WHERE run_id = $1 AND status = 'open')
        "#,
    )
    .bind(run)
    .fetch_one(&setup.pool)
    .await
    .expect("late interrupt");
    assert_eq!((kept, open), (1, 0), "kept, and nothing left open");

    // The largest valid ask (8 options, 40-character ids, 200-character
    // labels of three-byte characters) is stored, not rolled back.
    // Settings carry a password under its name: it is not stored.
    let asking = call(
        "run_create",
        json!({"spaceId": "WORK", "title": "Big ask", "cause": {"kind": "manual"},
               "settings": {"password": "correct-horse-battery-staple",
                            "endpoints": [{"apiKey": "plain-words-key"}]}}),
    )
    .await;
    assert_eq!(asking["outcome"], "ok", "{asking}");
    let asking_run = asking["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .parse::<Uuid>()
        .expect("run UUID");
    let options = (0..8)
        .map(|index| json!({"id": format!("{index}{}", "i".repeat(39)), "label": "漢".repeat(200)}))
        .collect::<Vec<_>>();
    let asked = call(
        "run_activity_report",
        json!({"runId": asking["value"]["run"]["runId"],
               "activities": [{"id": "ask", "kind": "interrupt",
                   "payload": {"request": {"kind": "approval", "title": "Which way?",
                                            "options": options}}}]}),
    )
    .await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    assert_eq!(asked["value"]["state"], "waiting", "{asked}");

    // So does a step's payload, at any depth.
    let step = call(
        "run_activity_report",
        json!({"runId": asking_run.to_string(), "activities": [{"id": "login", "kind": "tool_call",
            "payload": {"toolCallRef": "t9", "input": {"user": "dana",
                        "password": "correct-horse-battery-staple",
                        "headers": [{"Authorization": "Basic plain-words-key"}]}}}]}),
    )
    .await;
    assert_eq!(step["outcome"], "ok", "{step}");
    let stored = sqlx::query_scalar::<_, String>(
        r#"
        SELECT run.settings::text || (SELECT string_agg(activity.payload::text, ' ')
                                      FROM run_activities activity WHERE activity.run_id = run.id)
        FROM runs run WHERE run.id = $1
        "#,
    )
    .bind(asking_run)
    .fetch_one(&setup.pool)
    .await
    .expect("stored");
    assert!(
        !stored.contains("correct-horse-battery-staple") && !stored.contains("plain-words-key"),
        "{stored}"
    );
    assert!(stored.contains("dana"), "the rest is kept: {stored}");
    let events = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT count(*) FROM {n} notice WHERE event_type LIKE 'run.%' AND payload ? 'runId' AND resource_id = $1",
        n = crate::support::NOTICES
    ))
    .bind(run)
    .fetch_one(&setup.pool)
    .await
    .expect("events");
    assert!(events >= 5, "every change is an event: {events}");
}

#[tokio::test]
async fn a_person_stops_an_agents_run_and_the_agent_hears_it() {
    let Some(setup) = setup("a1_run_cancel").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (_fixer, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let person = connect_app(app, &setup.browser, "Desk", "full").await;
    let desk = initialize(app, &person).await.expect("Desk MCP");

    let opened = tool(
        app,
        &fixer_token,
        &fixer,
        "run_create",
        json!({"spaceId": "WORK", "title": "Long job", "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();

    // A person who may stop runs there asks; a retry with the same
    // clientRequestId asks once.
    // The longest reason (200 characters) still fits the status line.
    let reason = format!("Wrong branch. {}", "x".repeat(186));
    let cancel = json!({"runId": run_id, "reason": reason, "clientRequestId": "stop-1"});
    let asked = tool(app, &person, &desk, "run_cancel", cancel.clone()).await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    assert_eq!(asked["value"]["run"]["state"], "cancel_requested");
    let status_line =
        sqlx::query_scalar::<_, Option<String>>("SELECT status_line FROM runs WHERE id = $1")
            .bind(run_id.parse::<Uuid>().expect("run UUID"))
            .fetch_one(&setup.pool)
            .await
            .expect("status line")
            .expect("a status line");
    assert!(
        status_line.starts_with("Stop asked: Wrong branch.") && status_line.chars().count() == 200,
        "{status_line}"
    );
    let again = tool(app, &person, &desk, "run_cancel", cancel).await;
    assert_eq!(again["value"]["idempotentReplay"], true, "{again}");
    agent_workspace_server::events::catch_up(&setup.pool)
        .await
        .expect("sequence events");
    let heard = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE type = 'run.cancel' AND thing_id = $1 \
         AND audience_account_id IS NOT NULL",
    )
    .bind(run_id.parse::<Uuid>().expect("run UUID"))
    .fetch_one(&setup.pool)
    .await
    .expect("events");
    assert_eq!(heard, 1, "the agent hears run.cancel once");

    // The agent confirms.
    let confirmed = tool(
        app,
        &fixer_token,
        &fixer,
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "stopped", "kind": "run_finished",
            "payload": {"outcome": "cancelled"}}]}),
    )
    .await;
    assert_eq!(confirmed["value"]["state"], "cancelled", "{confirmed}");

    // Only a run whose start is uncertain can be marked as not started.
    let refused = tool(
        app,
        &person,
        &desk,
        "run_mark_not_started",
        json!({"runId": run_id}),
    )
    .await;
    assert_eq!(refused["outcome"], "conflict", "{refused}");
}

#[tokio::test]
async fn a_retried_open_never_answers_with_a_run_from_elsewhere() {
    use agent_workspace_server::runs::{
        ops::{self, Cause, Reporter, RunOpError, RunOpen},
        state::RunState,
    };

    let Some(setup) = setup("a1_run_replay").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let home = create_project(&setup, "HOME", "Home").await;
    let (fixer_id, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    add_member(&setup, &home, fixer_id, "member").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let open = |project: &'static str| {
        json!({"projectId": project, "clientRunId": "nightly",
               "title": "Quiet merger talks", "cause": {"kind": "manual"}})
    };
    let opened = tool(app, &fixer_token, &fixer, "run_create", open("WORK")).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();

    // The same clientRunId from the other project: refused, and nothing
    // about the first run comes back.
    let elsewhere = tool(app, &fixer_token, &fixer, "run_create", open("HOME")).await;
    assert_ne!(elsewhere["outcome"], "ok", "{elsewhere}");
    let said = elsewhere.to_string();
    assert!(
        !said.contains(&run_id) && !said.contains("Quiet merger"),
        "{said}"
    );

    // Gone from the first project, a replay there finds nothing either,
    // even below the tool's own check.
    sqlx::query(
        "UPDATE project_memberships SET enabled = false WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(fixer_id)
    .execute(&setup.pool)
    .await
    .expect("leave the project");
    let mut transaction = setup.pool.begin().await.expect("transaction");
    let replay = ops::open(
        &mut transaction,
        Reporter::Account {
            account_id: fixer_id,
        },
        RunOpen {
            space_id: work.parse().expect("project"),
            client_run_id: Some("nightly".to_owned()),
            title: "Anything".to_owned(),
            cause: Cause {
                kind: "manual".to_owned(),
                conversation_id: None,
                work_item_id: None,
                message_id: None,
                reference: None,
            },
            parent_run_id: None,
            report_interval_seconds: None,
            settings: None,
            initial: RunState::Working,
            requested_by: None,
            via_app_id: None,
            launch_id: None,
        },
    )
    .await;
    assert!(
        matches!(replay, Err(RunOpError::NotFound)),
        "a replay where the account no longer belongs finds nothing"
    );
}

#[tokio::test]
async fn a_replay_rechecks_the_conversation_its_run_is_in() {
    let Some(setup) = setup("a1_run_replay_place").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (_fixer, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let owner_app = connect_app(app, &setup.browser, "Laptop", "full").await;
    let owner = initialize(app, &owner_app).await.expect("app MCP");
    let channel = tool(
        app,
        &owner_app,
        &owner,
        "channel_create",
        json!({"spaceId": "WORK", "name": "deals"}),
    )
    .await;
    assert_eq!(channel["outcome"], "ok", "{channel}");
    let channel_id = channel["value"]["id"].as_str().expect("channel").to_owned();
    let call = |name: &'static str, arguments: Value| {
        let token = fixer_token.clone();
        let session = fixer.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };
    let opened = call(
        "run_create",
        json!({"spaceId": "WORK", "title": "Deal notes", "cause": {"kind": "thread", "conversationId": channel_id}}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    let update = json!({"runId": run_id, "statusLine": "Reading the merger terms",
                        "clientRequestId": "update-1"});
    let updated = call("run_update", update.clone()).await;
    assert_eq!(updated["outcome"], "ok", "{updated}");

    // The channel turns members-only without the agent: a replay of the
    // same update, and any other report, finds nothing.
    sqlx::query(
        // Only the members the test adds: whoever the public channel had leave it.
        "WITH emptied AS (DELETE FROM conversation_members WHERE conversation_id = $1) UPDATE conversations SET visibility = 'members' WHERE id = $1",
    )
        .bind(channel_id.parse::<Uuid>().expect("channel UUID"))
        .execute(&setup.pool)
        .await
        .expect("make the channel private");
    let replayed = call("run_update", update).await;
    assert_eq!(replayed["outcome"], "not_found", "{replayed}");
    assert!(!replayed.to_string().contains("merger"), "{replayed}");
    let step = call(
        "run_activity_report",
        json!({"runId": run_id, "activities": [{"id": "s1", "kind": "step_started",
            "payload": {"title": "More"}}]}),
    )
    .await;
    assert_eq!(step["outcome"], "not_found", "{step}");
}

#[tokio::test]
async fn usage_reported_for_a_window_is_split_across_the_runs_going_then() {
    let Some(setup) = setup("a1_window_usage").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (fixer, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer_session = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let (_, other_token) = create_agent(app, &setup.browser, &work, "Other", "other").await;
    let other_session = initialize(app, &other_token).await.expect("Other MCP");
    let open = |token: String, session: String, title: &'static str| async move {
        let opened = tool(
            app,
            &token,
            &session,
            "run_create",
            json!({"spaceId": "WORK", "title": title, "cause": {"kind": "manual"}}),
        )
        .await;
        assert_eq!(opened["outcome"], "ok", "{opened}");
        opened["value"]["run"]["runId"]
            .as_str()
            .expect("run")
            .parse::<Uuid>()
            .expect("uuid")
    };
    let first = open(fixer_token.clone(), fixer_session.clone(), "First").await;
    let second = open(fixer_token.clone(), fixer_session.clone(), "Second").await;
    let others = open(other_token.clone(), other_session.clone(), "Someone else's").await;
    // A 15-minute window, two hours ago: the first run covers its first 10
    // minutes, the second its last 5; another agent's run covers all of it.
    for (run, started, finished) in [
        (first, "150 minutes", "110 minutes"),
        (second, "110 minutes", "100 minutes"),
        (others, "200 minutes", "60 minutes"),
    ] {
        sqlx::query(&format!(
            "UPDATE runs SET started_at = now() - interval '{started}', finished_at = now() - interval '{finished}', state = 'done' WHERE id = $1"
        ))
        .bind(run)
        .execute(&setup.pool)
        .await
        .expect("timing");
    }
    let window = |start: i64, end: i64| {
        let now = chrono::Utc::now();
        (
            (now - chrono::Duration::minutes(start)).to_rfc3339(),
            (now - chrono::Duration::minutes(end)).to_rfc3339(),
        )
    };
    let (start, end) = window(120, 105);
    let reported = tool(
        app,
        &fixer_token,
        &fixer_session,
        "run_usage_report",
        json!({"reportKey": "w-1", "windowStart": start, "windowEnd": end, "spaceId": "WORK",
               "model": "m-1", "inputTokens": 1500, "outputTokens": 300, "cost": 0.9}),
    )
    .await;
    assert_eq!(reported["outcome"], "ok", "{reported}");
    // A window no run was going in.
    let (start, end) = window(600, 585);
    let lonely = tool(
        app,
        &fixer_token,
        &fixer_session,
        "run_usage_report",
        json!({"reportKey": "w-2", "windowStart": start, "windowEnd": end, "spaceId": "WORK",
               "model": "m-1", "inputTokens": 70}),
    )
    .await;
    assert_eq!(lonely["outcome"], "ok", "{lonely}");
    // More older windows no run was going in than one pass reads: they
    // don't keep the pass from the window that can be split.
    sqlx::query(
        "INSERT INTO usage_reports (id, workspace_id, reported_by_account_id, account_id, \
                                    report_key, model, window_start, window_end, created_at) \
         SELECT gen_random_uuid(), workspace_id, reported_by_account_id, account_id, \
                'older-' || n, model, window_start, window_end, created_at - interval '1 day' \
         FROM usage_reports, generate_series(1, 250) n WHERE report_key = 'w-2'",
    )
    .execute(&setup.pool)
    .await
    .expect("older lonely windows");

    let split = runs::usage::attribute_window_usage(&setup.pool)
        .await
        .expect("attribute");
    assert_eq!(split, 1);
    let shares = || async {
        sqlx::query_as::<_, (Uuid, i64, i64, Option<f64>, String)>(
            "SELECT run_id, input_tokens, output_tokens, reported_cost, confidence FROM run_usage WHERE attribution = 'window' ORDER BY input_tokens DESC",
        )
        .fetch_all(&setup.pool)
        .await
        .expect("shares")
    };
    let first_pass = shares().await;
    assert_eq!(first_pass.len(), 2, "{first_pass:?}");
    assert_eq!(
        (first_pass[0].0, first_pass[0].1, first_pass[0].2),
        (first, 1000, 200)
    );
    assert_eq!(
        (first_pass[1].0, first_pass[1].1, first_pass[1].2),
        (second, 500, 100)
    );
    // The test's clock and the database's differ by a few milliseconds.
    assert!(
        (first_pass[0].3.expect("cost") - 0.6).abs() < 1e-4,
        "{first_pass:?}"
    );
    let total_cost: f64 = first_pass.iter().filter_map(|share| share.3).sum();
    assert!(
        (total_cost - 0.9).abs() < 1e-9,
        "the shares add up to the report"
    );
    assert!(first_pass.iter().all(|share| share.4 == "estimated"));
    let unattributed = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM usage_reports WHERE report_key = 'w-2' AND attributed_at IS NULL",
    )
    .fetch_one(&setup.pool)
    .await
    .expect("unattributed");
    assert_eq!(
        unattributed, 1,
        "a window no run was going in stays unattributed"
    );

    // Running the job again changes nothing.
    assert_eq!(
        runs::usage::attribute_window_usage(&setup.pool)
            .await
            .expect("again"),
        0
    );
    assert_eq!(shares().await, first_pass);

    // Totals (what budgets and metering read) count it, marked estimated.
    let workspace = setup.organization_id;
    let totals = runs::usage::totals(
        &setup.pool,
        runs::usage::TotalsScope {
            workspace_id: workspace,
            space_id: None,
            account_id: Some(fixer),
            since: chrono::Utc::now().date_naive() - chrono::Duration::days(2),
        },
    )
    .await
    .expect("totals");
    assert_eq!(totals.input_tokens, 1500);
    assert!(totals.estimated);

    // The usage page lists it by agent, and the lonely window apart.
    let (status, listed) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{workspace}/ops/agent_usage_list"),
            None,
            json!({}),
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{listed}");
    let accounts = listed["value"]["accounts"].as_array().expect("accounts");
    let line = accounts
        .iter()
        .find(|line| line["accountId"] == fixer.to_string())
        .expect("Fixer's line");
    assert_eq!(line["inputTokens"], 1500);
    assert_eq!(line["runs"], 2);
    assert_eq!(line["confidence"], "estimated");
    assert_eq!(listed["value"]["notTiedToARun"][0]["inputTokens"], 70);
}

#[tokio::test]
async fn a_pull_request_a_run_reports_follows_its_task_and_shows_its_checks() {
    let Some(setup) = setup("a1_reported_pull_requests").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let space = work.parse::<Uuid>().expect("space");
    let (fixer, token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let session = initialize(app, &token).await.expect("Fixer MCP");
    let call = |name: &'static str, arguments: Value| {
        let token = token.clone();
        let session = session.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };
    let repository = insert_repository(&setup, &work, "acme/widgets", true, true, None).await;
    let (known, known_url) = seed_pull_request(&setup, &work, repository, 7).await;
    sqlx::query("UPDATE github_pull_requests SET checks_state = 'success' WHERE id = $1")
        .bind(known)
        .execute(&setup.pool)
        .await
        .expect("checks");
    let made = call(
        "task_create",
        json!({"spaceId": "WORK", "title": "Offline mode", "clientRequestId": "offline"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    let number = made["value"]["key"]
        .as_str()
        .and_then(|key| key.rsplit('-').next())
        .and_then(|number| number.parse::<i64>().ok())
        .expect("key");
    let task = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM work_items WHERE project_id = $1 AND number = $2",
    )
    .bind(space)
    .bind(number)
    .fetch_one(&setup.pool)
    .await
    .expect("task");
    let opened = call(
        "run_create",
        json!({"spaceId": "WORK", "title": "Offline mode",
               "cause": {"kind": "task", "taskId": task.to_string()}}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();

    // One the space already has is tied to the run's task at once, the way
    // a pull request the built-in host opened is (address case aside).
    let unknown_url = "https://github.com/acme/widgets/pull/8";
    let reported = call(
        "run_result_report",
        json!({"runId": run, "results": [
            {"kind": "pull_request", "url": known_url.replace("acme", "ACME"), "title": "Offline mode"},
            {"kind": "pull_request", "url": unknown_url}]}),
    )
    .await;
    assert_eq!(reported["outcome"], "ok", "{reported}");
    let links = || async {
        sqlx::query_as::<_, (Uuid, String, bool)>(
            "SELECT github_pull_request_id, source, confirmed FROM github_pull_request_work_item_links WHERE work_item_id = $1 ORDER BY created_at",
        )
        .bind(task)
        .fetch_all(&setup.pool)
        .await
        .expect("links")
    };
    assert_eq!(
        links().await,
        vec![(known, "run_artifact".to_owned(), true)]
    );

    // The run view shows it with its checks.
    let workspace = setup.organization_id;
    let browser = &setup.browser;
    let view = |run: String| async move {
        let (status, viewed) = send(
            app,
            browser.request(
                "POST",
                &format!("/api/v2/w/{workspace}/ops/run_detail_get"),
                None,
                json!({"runId": run}),
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{viewed}");
        viewed["value"]["pullRequests"]
            .as_array()
            .expect("pull requests")
            .clone()
    };
    let shown = view(run.clone()).await;
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0]["number"], 7);
    assert_eq!(shown[0]["checksState"], "success");
    assert_eq!(shown[0]["repository"], "acme/widgets");

    // The one the space hasn't seen yet is picked up even though its branch
    // names no task, and tied to the run when it is.
    let picked = |number: i64| {
        let pool = setup.pool.clone();
        async move {
            sqlx::query_scalar::<_, bool>("SELECT github_job_reported_by_run($1, $2, $3)")
                .bind(space)
                .bind(repository)
                .bind(json!({"number": number.to_string()}))
                .fetch_one(&pool)
                .await
                .expect("reported")
        }
    };
    assert!(picked(8).await);
    assert!(!picked(9).await, "nobody reported #9");
    let later = Uuid::now_v7();
    let later_url = unknown_url.to_owned();
    sqlx::query(
        r#"
        INSERT INTO github_pull_requests (
            id, project_id, repository_id, github_installation_id, github_repository_id,
            pull_request_number, node_id, html_url, head_ref, head_sha, base_ref, title,
            author_login, draft, state, external_created_at, external_updated_at
        )
        SELECT $1, project_id, repository_id, github_installation_id, github_repository_id,
               8, 'PR_' || $1::text, $2, 'offline', head_sha, base_ref, 'Offline, part 2',
               author_login, false, 'open', now(), now()
        FROM github_pull_requests WHERE id = $3
        "#,
    )
    .bind(later)
    .bind(&later_url)
    .bind(known)
    .execute(&setup.pool)
    .await
    .expect("picked up");
    let mut transaction = setup.pool.begin().await.expect("begin");
    let tied = agent_workspace_server::code_host::pull_requests::link_runs_reporting(
        &mut transaction,
        space,
        later,
        &later_url,
    )
    .await
    .expect("tie");
    transaction.commit().await.expect("commit");
    assert_eq!(tied, 1);
    let linked = links()
        .await
        .into_iter()
        .map(|link| link.0)
        .collect::<Vec<_>>();
    assert_eq!(linked, vec![known, later]);
    assert_eq!(view(run.clone()).await.len(), 2);

    // Pull requests are code: the run's agent reads them while its role
    // sees the space's code, and not after.
    let pull_requests = |viewed: &Value| viewed["value"]["pullRequests"].as_array().map(Vec::len);
    let seen = call("run_detail_get", json!({"runId": run})).await;
    assert_eq!(seen["outcome"], "ok", "{seen}");
    assert_eq!(pull_requests(&seen), Some(2), "{seen}");
    let (status, role) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_create",
            json!({"name": "No code", "baseRole": "member",
                   "permissions": ["projects.view", "conversations.see"]}),
        )
        .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{role}");
    sqlx::query(
        "UPDATE project_memberships SET role = 'member', role_id = $3::uuid \
         WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(space)
    .bind(fixer)
    .bind(role["id"].as_str().expect("role"))
    .execute(&setup.pool)
    .await
    .expect("a role that doesn't see code");
    let hidden = call("run_detail_get", json!({"runId": run})).await;
    assert_eq!(hidden["outcome"], "ok", "{hidden}");
    assert_eq!(pull_requests(&hidden), Some(0), "{hidden}");
    assert!(hidden["value"]["pullRequestUrl"].is_null(), "{hidden}");
    assert!(!hidden.to_string().contains("Offline, part 2"), "{hidden}");
}

/// AWD-185: `run_create` keeps its own idempotency, so the dispatcher
/// leaves the request id to it. A retry with the same `clientRequestId`
/// and no `clientRunId` is the same run, and `replaySafe` is true only
/// when the call was really deduplicated.
#[tokio::test]
async fn a_retried_create_with_only_a_request_id_is_one_run() {
    let Some(setup) = setup("a1_run_request_id").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (fixer_id, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let open = json!({"projectId": "WORK", "title": "Nightly sweep",
                      "cause": {"kind": "manual"}, "clientRequestId": "sweep-1"});
    let first = tool(app, &fixer_token, &fixer, "run_create", open.clone()).await;
    assert_eq!(first["outcome"], "ok", "{first}");
    assert_eq!(first["replaySafe"], true, "{first}");
    let run_id = first["value"]["run"]["runId"].clone();
    let retried = tool(app, &fixer_token, &fixer, "run_create", open).await;
    assert_eq!(retried["outcome"], "ok", "{retried}");
    assert_eq!(retried["value"]["run"]["runId"], run_id, "{retried}");
    assert_eq!(retried["replayed"], true, "{retried}");

    // The same id with other input is a conflict, not a second run.
    let other = tool(
        app,
        &fixer_token,
        &fixer,
        "run_create",
        json!({"spaceId": "WORK", "title": "Something else",
               "cause": {"kind": "manual"}, "clientRequestId": "sweep-1"}),
    )
    .await;
    assert_eq!(other["outcome"], "conflict", "{other}");

    // Without any key the run opens once and the answer says a retry
    // would open another.
    let unkeyed = json!({"spaceId": "WORK", "title": "Unkeyed",
                         "cause": {"kind": "manual"}});
    let once = tool(app, &fixer_token, &fixer, "run_create", unkeyed.clone()).await;
    assert_eq!(once["outcome"], "ok", "{once}");
    assert_eq!(once["replaySafe"], false, "{once}");
    let twice = tool(app, &fixer_token, &fixer, "run_create", unkeyed).await;
    assert_ne!(
        twice["value"]["run"]["runId"], once["value"]["run"]["runId"],
        "{twice}"
    );
    let runs = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM runs WHERE account_id = $1")
        .bind(fixer_id)
        .fetch_one(&setup.pool)
        .await
        .expect("runs");
    assert_eq!(runs, 3, "one keyed run and two unkeyed ones");
}

/// An agent reaches a space through the connection it calls with. The run
/// reads asked without one, which only a person passes, so an agent could
/// list runs and open none of them, its own included.
#[tokio::test]
async fn an_agent_opens_the_runs_of_a_space_it_is_in_and_no_others() {
    let Some(setup) = setup("a1_agent_reads_runs").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let elsewhere = create_project(&setup, "ELSE", "Elsewhere").await;
    let (fixer_id, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let (_, peer_token) = create_agent(app, &setup.browser, &work, "Peer", "peer").await;
    let peer = initialize(app, &peer_token).await.expect("Peer MCP");
    let (_, outsider_token) =
        create_agent(app, &setup.browser, &elsewhere, "Outsider", "outsider").await;
    let outsider = initialize(app, &outsider_token)
        .await
        .expect("Outsider MCP");

    let opened = tool(
        app,
        &fixer_token,
        &fixer,
        "run_create",
        json!({"spaceId": "WORK", "title": "Sort the backlog", "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    for (name, arguments) in [
        (
            "run_activity_report",
            json!({"runId": run_id, "activities": [
                {"id": "a1", "kind": "text_message", "payload": {"text": "Three groups."}}]}),
        ),
        (
            "run_changes_report",
            json!({"runId": run_id, "files": [{"path": "notes.md", "status": "added"}]}),
        ),
        (
            "run_usage_report",
            json!({"runId": run_id, "reportKey": "u1", "model": "m", "inputTokens": 1200}),
        ),
    ] {
        let reported = tool(app, &fixer_token, &fixer, name, arguments).await;
        assert_eq!(reported["outcome"], "ok", "{name}: {reported}");
    }
    let lists = |listed: &Value| {
        listed["value"]["runs"]
            .as_array()
            .expect("runs")
            .iter()
            .any(|run| run["id"] == run_id.as_str())
    };
    let counts = |listed: &Value| {
        listed["value"]["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .any(|line| line["accountId"] == fixer_id.to_string())
    };

    // Its own agent and another agent in the space read all of it.
    for (who, token, session) in [
        ("Fixer", &fixer_token, &fixer),
        ("Peer", &peer_token, &peer),
    ] {
        let viewed = tool(
            app,
            token,
            session,
            "run_detail_get",
            json!({"runId": run_id}),
        )
        .await;
        assert_eq!(viewed["outcome"], "ok", "{who}: {viewed}");
        assert_eq!(viewed["value"]["id"], run_id.as_str(), "{who}: {viewed}");
        assert_eq!(
            viewed["value"]["files"][0]["path"], "notes.md",
            "{who}: {viewed}"
        );
        let activities = tool(
            app,
            token,
            session,
            "run_activity_list",
            json!({"runId": run_id}),
        )
        .await;
        assert_eq!(activities["outcome"], "ok", "{who}: {activities}");
        assert!(
            activities["value"]["activities"]
                .as_array()
                .is_some_and(|activities| activities
                    .iter()
                    .any(|activity| activity["kind"] == "text_message")),
            "{who}: {activities}"
        );
        let diff = tool(
            app,
            token,
            session,
            "run_diff_get",
            json!({"runId": run_id}),
        )
        .await;
        assert_eq!(diff["outcome"], "ok", "{who}: {diff}");
        assert_eq!(diff["value"]["state"], "ready", "{who}: {diff}");
        let listed = tool(app, token, session, "run_line_list", json!({})).await;
        assert_eq!(listed["outcome"], "ok", "{who}: {listed}");
        assert!(lists(&listed), "{who}: {listed}");
        let by_agent = tool(app, token, session, "agent_usage_list", json!({})).await;
        assert_eq!(by_agent["outcome"], "ok", "{who}: {by_agent}");
        assert!(counts(&by_agent), "{who}: {by_agent}");
        let usage = tool(app, token, session, "run_usage_list", json!({})).await;
        assert_eq!(usage["outcome"], "ok", "{who}: {usage}");
        assert_eq!(usage["value"]["usage"]["runs"], 1, "{who}: {usage}");
        assert_eq!(
            usage["value"]["usage"]["totals"]["inputTokens"], 1200,
            "{who}: {usage}"
        );
    }

    // An agent of another space in the workspace learns nothing of it.
    for name in ["run_detail_get", "run_activity_list", "run_diff_get"] {
        let refused = tool(
            app,
            &outsider_token,
            &outsider,
            name,
            json!({"runId": run_id}),
        )
        .await;
        assert_eq!(refused["outcome"], "not_found", "{name}: {refused}");
    }
    let listed = tool(app, &outsider_token, &outsider, "run_line_list", json!({})).await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert!(!lists(&listed), "{listed}");
    let by_agent = tool(
        app,
        &outsider_token,
        &outsider,
        "agent_usage_list",
        json!({}),
    )
    .await;
    assert_eq!(by_agent["outcome"], "ok", "{by_agent}");
    assert!(!counts(&by_agent), "{by_agent}");
    let usage = tool(app, &outsider_token, &outsider, "run_usage_list", json!({})).await;
    assert_eq!(usage["outcome"], "ok", "{usage}");
    assert_eq!(usage["value"]["usage"]["runs"], 0, "{usage}");
}

/// A run in a members-only channel is seen by who reads the channel, whoever
/// asks: not by another agent of the space, not in the usage totals, and not
/// by an agent held to a requester who couldn't read it themselves (K1.25).
#[tokio::test]
async fn a_run_in_a_private_channel_stays_with_who_reads_the_channel() {
    let Some(setup) = setup("a1_private_run_reads").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let space = work.parse::<Uuid>().expect("space");
    let (fixer_id, fixer_token) = create_agent(app, &setup.browser, &work, "Fixer", "fixer").await;
    let fixer = initialize(app, &fixer_token).await.expect("Fixer MCP");
    let (rook_id, rook_token) = create_agent(app, &setup.browser, &work, "Rook", "rook").await;
    let rook = initialize(app, &rook_token).await.expect("Rook MCP");
    let (peer_id, peer_token) = create_agent(app, &setup.browser, &work, "Peer", "peer").await;
    let peer = initialize(app, &peer_token).await.expect("Peer MCP");
    let owner_app = connect_app(app, &setup.browser, "Laptop", "full").await;
    let owner = initialize(app, &owner_app).await.expect("app MCP");
    let channel = tool(
        app,
        &owner_app,
        &owner,
        "channel_create",
        json!({"spaceId": "WORK", "name": "deals"}),
    )
    .await;
    assert_eq!(channel["outcome"], "ok", "{channel}");
    let channel_id = channel["value"]["id"].as_str().expect("channel").to_owned();
    let opened = tool(
        app,
        &fixer_token,
        &fixer,
        "run_create",
        json!({"spaceId": "WORK", "title": "Deal notes",
               "cause": {"kind": "thread", "conversationId": channel_id}}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let run_id = opened["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    for (name, arguments) in [
        (
            "run_activity_report",
            json!({"runId": run_id, "activities": [
                {"id": "a1", "kind": "text_message", "payload": {"text": "The merger terms."}}]}),
        ),
        (
            "run_usage_report",
            json!({"runId": run_id, "reportKey": "u1", "model": "m", "inputTokens": 900}),
        ),
    ] {
        let reported = tool(app, &fixer_token, &fixer, name, arguments).await;
        assert_eq!(reported["outcome"], "ok", "{name}: {reported}");
    }
    // The channel turns members-only, with Fixer and Rook in it and Peer not.
    let channel_uuid = channel_id.parse::<Uuid>().expect("channel UUID");
    sqlx::query(
        "WITH emptied AS (DELETE FROM conversation_members WHERE conversation_id = $1) UPDATE conversations SET visibility = 'members' WHERE id = $1",
    )
    .bind(channel_uuid)
    .execute(&setup.pool)
    .await
    .expect("make the channel private");
    for member in [fixer_id, rook_id] {
        sqlx::query(
            "INSERT INTO conversation_members (project_id, conversation_id, actor_id, added_by_actor_id) \
             VALUES ($1, $2, $3, $3)",
        )
        .bind(space)
        .bind(channel_uuid)
        .bind(member)
        .execute(&setup.pool)
        .await
        .expect("channel member");
    }

    let lists = |listed: &Value| {
        listed["value"]["runs"]
            .as_array()
            .expect("runs")
            .iter()
            .any(|run| run["id"] == run_id.as_str())
    };
    let counts = |listed: &Value| {
        listed["value"]["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .any(|line| line["accountId"] == fixer_id.to_string())
    };
    // What a caller learns of the run, with `context` when it names one.
    let (lists, counts, run_id) = (&lists, &counts, run_id.as_str());
    let reads = |token: String, session: String, context: Option<Value>| async move {
        let with = |mut arguments: Value| {
            if let Some(context) = &context {
                arguments["context"] = context.clone();
            }
            arguments
        };
        let mut opened = Vec::new();
        for name in ["run_detail_get", "run_activity_list", "run_diff_get"] {
            let answer = tool(app, &token, &session, name, with(json!({"runId": run_id}))).await;
            let ok = answer["outcome"] == "ok";
            assert!(ok || answer["outcome"] == "not_found", "{name}: {answer}");
            let says = answer.to_string().contains("merger");
            assert!(ok || !says, "{name}: {answer}");
            assert!(!ok || says || name == "run_diff_get", "{name}: {answer}");
            opened.push(answer["outcome"] == "ok");
        }
        let listed = tool(app, &token, &session, "run_line_list", with(json!({}))).await;
        assert_eq!(listed["outcome"], "ok", "{listed}");
        let by_agent = tool(app, &token, &session, "agent_usage_list", with(json!({}))).await;
        assert_eq!(by_agent["outcome"], "ok", "{by_agent}");
        let usage = tool(app, &token, &session, "run_usage_list", with(json!({}))).await;
        assert_eq!(usage["outcome"], "ok", "{usage}");
        (
            opened,
            lists(&listed),
            counts(&by_agent),
            usage["value"]["usage"]["totals"]["inputTokens"].clone(),
        )
    };
    let all = (vec![true, true, true], true, true, json!(900));
    let nothing = (vec![false, false, false], false, false, json!(0));
    assert_eq!(reads(rook_token.clone(), rook.clone(), None).await, all);
    assert_eq!(reads(peer_token.clone(), peer.clone(), None).await, nothing);

    // Rook's role is held to its requester. Acting on a run Peer asked it
    // for, it reads no more of the channel's run than Peer could.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1 AND actor_id = $2)",
    )
    .bind(space)
    .bind(rook_id)
    .execute(&setup.pool)
    .await
    .expect("rook's role is held to its requester");
    let own = tool(
        app,
        &rook_token,
        &rook,
        "run_create",
        json!({"spaceId": "WORK", "title": "For Peer", "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(own["outcome"], "ok", "{own}");
    let own_id = own["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
        .bind(&own_id)
        .bind(peer_id)
        .execute(&setup.pool)
        .await
        .expect("Peer asked for it");
    let for_peer = json!({"runId": own_id});
    assert_eq!(
        reads(rook_token.clone(), rook.clone(), Some(for_peer.clone())).await,
        nothing
    );
    let listed = tool(
        app,
        &rook_token,
        &rook,
        "run_list",
        json!({"spaceId": "WORK", "state": "all", "context": for_peer}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert!(!listed.to_string().contains(run_id), "{listed}");
    // Its own run, which Peer sees, it still opens for them; and with
    // nobody asking it reads the channel's run as before.
    let mine = tool(
        app,
        &rook_token,
        &rook,
        "run_detail_get",
        json!({"runId": own_id, "context": for_peer}),
    )
    .await;
    assert_eq!(mine["outcome"], "ok", "{mine}");
    assert_eq!(reads(rook_token.clone(), rook.clone(), None).await, all);
}
