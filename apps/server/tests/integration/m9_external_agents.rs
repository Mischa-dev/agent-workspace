use std::{collections::BTreeMap, sync::Arc};

use crate::support::legacy::router;
use agent_workspace_server::{
    AppState,
    bootstrap::{BootstrapCommand, bootstrap_admin},
    config::AppConfig,
    domain::RunState,
    hosts::builtin::transition as transition_run,
    mcp::MCP_PATH,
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
use sha2::{Digest, Sha256};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const LOGIN: &str = "m9-owner";
const PASSWORD: &str = "correct horse battery staple";

#[tokio::test]
async fn external_agent_onboarding_rotation_disable_and_removal_fail_closed() {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("agent_workspace_server=debug")
        .try_init();
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("m9_external_agents_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create isolated M9 schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run M9 migrations");

    let temporary = tempfile::tempdir().expect("temporary M9 root");
    let config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config).await.expect("seed M9 fixture");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap M9 owner");
    let application = test_app(pool.clone(), config);
    let cookie = login(&application).await;
    let csrf = csrf_from_cookie(&cookie);
    let base = format!("/api/v1/projects/{}/external-agents", seed.project_id);

    let created = application
        .clone()
        .oneshot(write_request(
            "POST",
            &base,
            &cookie,
            &csrf,
            json!({
                "connectionName":"Hermes M9",
                "displayName":"Hermes teammate",
                "handle":"Hermes Teammate",
                "role":"member",
                "scopes":["read","write","events","worker_request"]
            }),
        ))
        .await
        .expect("create connection response");
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    let connection_id = created["connection"]["id"]
        .as_str()
        .expect("connection id")
        .parse::<Uuid>()
        .expect("connection UUID");
    let actor_id = created["connection"]["actorId"]
        .as_str()
        .expect("actor id")
        .parse::<Uuid>()
        .expect("Actor UUID");
    let credential_id = created["oneTimeCredential"]["id"]
        .as_str()
        .expect("credential id")
        .parse::<Uuid>()
        .expect("credential UUID");
    let first_token = created["oneTimeCredential"]["token"]
        .as_str()
        .expect("one-time token")
        .to_owned();
    assert!(first_token.starts_with("aw_ext_"));
    assert_eq!(created["connection"]["handle"], "hermes_teammate");
    assert_eq!(created["connection"]["runtimeKind"], "mcp");
    assert_eq!(created["connection"]["version"], 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT version FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
        )
        .bind(seed.project_id)
        .bind(actor_id)
        .fetch_one(&pool)
        .await
        .expect("initial external membership version"),
        1
    );

    let stored = sqlx::query_as::<_, (Vec<u8>, String, Option<Uuid>)>(
        "SELECT token_digest, token_prefix, external_agent_connection_id FROM account_credentials WHERE id = $1",
    )
    .bind(credential_id)
    .fetch_one(&pool)
    .await
    .expect("stored external credential");
    assert_eq!(stored.0, Sha256::digest(first_token.as_bytes()).as_slice());
    assert!(!String::from_utf8_lossy(&stored.0).contains(&first_token));
    assert_eq!(stored.2, Some(connection_id));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT kind FROM actors WHERE id = $1")
            .bind(actor_id)
            .fetch_one(&pool)
            .await
            .expect("external Actor kind"),
        "external_agent"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users WHERE actor_id = $1")
            .bind(actor_id)
            .fetch_one(&pool)
            .await
            .expect("external User absence"),
        0
    );
    sqlx::query(
        "UPDATE execution_profiles SET status = 'available', account_state = 'authenticated' WHERE id = $1",
    )
    .bind(seed.execution_profile_id)
    .execute(&pool)
    .await
    .expect("prepare sponsor Execution Profile");
    sqlx::query(
        "UPDATE repositories SET preparation_state = 'ready', prepared_at = now() WHERE id = $1",
    )
    .bind(seed.repository_id)
    .execute(&pool)
    .await
    .expect("prepare sponsored repository");

    let list = application
        .clone()
        .oneshot(read_request(&base, &cookie))
        .await
        .expect("list response");
    assert_eq!(list.status(), StatusCode::OK);
    let safe_list = response_json(list).await;
    let safe_serialized = serde_json::to_string(&safe_list).expect("safe list JSON");
    assert!(!safe_serialized.contains(&first_token));
    assert_eq!(safe_list["connections"].as_array().map(Vec::len), Some(1));

    assert_mcp_auth(&application, &first_token, StatusCode::OK).await;
    let session_id = initialize_mcp(&application, &first_token).await;
    let tools = protocol_json(
        mcp_request(
            &application,
            &first_token,
            Some(&session_id),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await,
    )
    .await;
    let message_tool = tools["result"]["tools"]
        .as_array()
        .expect("MCP tools")
        .iter()
        .find(|tool| tool["name"] == "message_send")
        .expect("message_send tool");
    assert!(message_tool["inputSchema"]["properties"]["text"].is_object());
    assert!(message_tool["inputSchema"]["properties"]["content"].is_object());
    assert_eq!(
        message_tool["inputSchema"]["$defs"]["MessageContent"]["type"],
        "object"
    );
    assert_eq!(
        message_tool["inputSchema"]["$defs"]["MessageContent"]["properties"]["nodes"]["type"],
        "array"
    );
    let conversations = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "conversation_list",
        json!({"projectId":seed.project_id.to_string(),"limit":1}),
    )
    .await;
    assert_eq!(conversations["outcome"], "ok");
    assert_eq!(
        conversations["value"]["conversations"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert!(conversations["value"]["nextCursor"].is_string());
    let mentionable = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "people_search",
        json!({"query":"Hermes","limit":10}),
    )
    .await;
    assert_eq!(mentionable["outcome"], "ok");
    assert_eq!(
        mentionable["value"]["people"][0]["id"],
        actor_id.to_string()
    );

    let sent = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "message_send",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "clientRequestId":"m9-external-message-1",
            "content":{"version":1,"nodes":[
                {"type":"text","text":"<script>alert('inert')</script> hello "},
                {"type":"mention","actorId":seed.human_actor_id}
            ]}
        }),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    assert_eq!(sent["value"]["idempotentReplay"], false);
    let external_message_id = sent["value"]["messageId"]
        .as_str()
        .expect("external Message id")
        .to_owned();
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>("SELECT author_actor_id FROM messages WHERE id = $1")
            .bind(external_message_id.parse::<Uuid>().expect("message UUID"))
            .fetch_one(&pool)
            .await
            .expect("external message author"),
        actor_id
    );
    let replayed_message = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "message_send",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "clientRequestId":"m9-external-message-1",
            "content":{"version":1,"nodes":[
                {"type":"text","text":"<script>alert('inert')</script> hello "},
                {"type":"mention","actorId":seed.human_actor_id}
            ]}
        }),
    )
    .await;
    assert_eq!(replayed_message["outcome"], "ok");
    assert_eq!(replayed_message["value"]["idempotentReplay"], true);
    assert_eq!(replayed_message["value"]["messageId"], external_message_id);
    let conflicting_message = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "message_send",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "clientRequestId":"m9-external-message-1",
            "content":{"version":1,"nodes":[{"type":"text","text":"different"}]}
        }),
    )
    .await;
    assert_eq!(conflicting_message["outcome"], "conflict");

    let timeline = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "conversation_get",
        json!({"conversationId":seed.thread_id.to_string(),"limit":10}),
    )
    .await;
    assert_eq!(timeline["outcome"], "ok");
    assert_eq!(timeline["value"]["messages"][0]["id"], external_message_id);
    let browser_timeline = application
        .clone()
        .oneshot(read_request(
            &format!("/api/v1/conversations/{}/timeline", seed.thread_id),
            &cookie,
        ))
        .await
        .expect("browser timeline response");
    assert_eq!(browser_timeline.status(), StatusCode::OK);
    let browser_timeline = response_json(browser_timeline).await;
    assert_eq!(
        browser_timeline["entries"][0]["message"]["author"]["kind"],
        "external_agent"
    );
    assert_eq!(
        browser_timeline["entries"][0]["message"]["plainText"],
        "<script>alert('inert')</script> hello @owner"
    );

    let human_mention = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            &format!("/api/v1/threads/{}/messages", seed.thread_id),
            &cookie,
            &csrf,
            "m9-human-mention-1",
            json!({"content":{"version":1,"nodes":[
                {"type":"text","text":"Please inspect this, "},
                {"type":"mention","actorId":actor_id}
            ]}}),
        ))
        .await
        .expect("human mention response");
    assert_eq!(human_mention.status(), StatusCode::CREATED);
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let first_poll = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "event_list",
        json!({"limit":10,"waitSeconds":0}),
    )
    .await;
    assert_eq!(first_poll["outcome"], "ok", "{first_poll}");
    let first_event = &first_poll["value"]["events"][0];
    assert_eq!(first_event["type"], "message.mentioned", "{first_poll}");
    assert_eq!(first_event["data"]["thing"]["kind"], "message");
    assert!(first_event["data"].get("body").is_none());
    assert!(
        !first_poll.to_string().contains("Please inspect"),
        "ids only: {first_poll}"
    );
    let first_cursor = first_poll["value"]["nextCursor"]
        .as_str()
        .expect("external event cursor")
        .to_owned();
    let replayed = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "event_list",
        json!({"limit":10,"waitSeconds":0}),
    )
    .await;
    assert_eq!(replayed["value"]["events"][0]["id"], first_event["id"]);
    let empty = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "event_list",
        json!({"cursor":first_cursor,"limit":10,"waitSeconds":0}),
    )
    .await;
    assert_eq!(empty["value"]["events"], json!([]));

    let created_work_item = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_create",
        json!({
            "projectId":seed.project_id.to_string(),
            "title":"External teammate fixture",
            "description":"Created through the canonical M9 MCP command.",
            "priority":"medium",
            "assigneeActorId":actor_id.to_string(),
            "clientRequestId":"m9-work-item-create-1"
        }),
    )
    .await;
    assert_eq!(created_work_item["outcome"], "ok");
    let external_work_item_id = created_work_item["value"]["taskId"]
        .as_str()
        .expect("created Work Item id")
        .parse::<Uuid>()
        .expect("created Work Item UUID");
    let mismatched_create = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_create",
        json!({
            "projectId":seed.project_id.to_string(),
            "title":"External teammate fixture",
            "description":"A different description must not replay.",
            "priority":"medium",
            "assigneeActorId":actor_id.to_string(),
            "clientRequestId":"m9-work-item-create-1"
        }),
    )
    .await;
    assert_eq!(mismatched_create["outcome"], "conflict");
    assert_eq!(mismatched_create["code"], "request_id_reused");
    let created_subtask = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_create",
        json!({
            "parentId":external_work_item_id.to_string(),
            "title":"Idempotency subtask fixture",
            "description":"Original subtask description",
            "clientRequestId":"m9-subtask-create-1"
        }),
    )
    .await;
    assert_eq!(created_subtask["outcome"], "ok");
    let mismatched_subtask = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_create",
        json!({
            "parentId":external_work_item_id.to_string(),
            "title":"Idempotency subtask fixture",
            "description":"Different subtask description",
            "clientRequestId":"m9-subtask-create-1"
        }),
    )
    .await;
    assert_eq!(mismatched_subtask["outcome"], "conflict");
    assert_eq!(mismatched_subtask["code"], "request_id_reused");
    let updated_work_item = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_update",
        json!({
            "workItemId":external_work_item_id.to_string(),
            "expectedVersion":1,
            "priority":"high",
            "clientRequestId":"m9-work-item-update-1"
        }),
    )
    .await;
    assert_eq!(updated_work_item["outcome"], "ok");
    assert_eq!(updated_work_item["value"]["version"], 2);
    let read_work_item = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "task_get",
        json!({"taskId":external_work_item_id.to_string()}),
    )
    .await;
    assert_eq!(read_work_item["outcome"], "ok");
    assert_eq!(
        read_work_item["value"]["task"]["assignee"]["actorId"],
        actor_id.to_string()
    );

    let (browser_created_status, browser_created) = crate::support::tasks::send_built(
        &application,
        write_request_with_idempotency(
            "POST",
            &format!("/api/v1/projects/{}/work-items", seed.project_id),
            &cookie,
            &csrf,
            "m9-browser-work-item-create",
            json!({
                "title":"Browser external event fixture",
                "description":"Created by a human and assigned to an external teammate.",
                "typeId":null,
                "statusId":null,
                "priority":"medium",
                "assigneeActorId":actor_id
            }),
        ),
    )
    .await;
    assert_eq!(browser_created_status, StatusCode::CREATED);
    let browser_work_item_id = browser_created["id"]
        .as_str()
        .expect("browser Work Item id")
        .parse::<Uuid>()
        .expect("browser Work Item UUID");
    let (browser_updated, _) = crate::support::tasks::send_built(
        &application,
        write_request_with_idempotency(
            "PATCH",
            &format!(
                "/api/v1/projects/{}/work-items/{browser_work_item_id}",
                seed.project_id
            ),
            &cookie,
            &csrf,
            "m9-browser-work-item-update",
            json!({"expectedVersion":1,"priority":"high"}),
        ),
    )
    .await;
    assert_eq!(browser_updated, StatusCode::OK);
    let browser_comment = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/task_comment_create",
            &cookie,
            &csrf,
            "m9-browser-work-item-comment",
            json!({"taskId": browser_work_item_id, "content":{"version":1,"nodes":[
                {"type":"text","text":"Browser-authored update fixture"}
            ]}}),
        ))
        .await
        .expect("browser Work Item comment response");
    assert_eq!(browser_comment.status(), StatusCode::OK);
    // The assignee is told the task is theirs, on its own; the update and
    // the comment reach it as the task's own events (it follows the task).
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let addressed = sqlx::query_scalar::<_, String>(
        r#"
        SELECT string_agg(type, ',' ORDER BY position)
        FROM events
        WHERE audience_account_id = $1 AND thing_id = $2
        "#,
    )
    .bind(actor_id)
    .bind(browser_work_item_id)
    .fetch_one(&pool)
    .await
    .expect("addressed task events");
    assert_eq!(addressed, "task.assigned");

    let second_created = application
        .clone()
        .oneshot(write_request(
            "POST",
            &base,
            &cookie,
            &csrf,
            json!({
                "connectionName":"Hermes M9 second",
                "displayName":"Second external teammate",
                "handle":"second-external-teammate",
                "role":"member",
                "scopes":["read","write","events"]
            }),
        ))
        .await
        .expect("create second connection response");
    assert_eq!(second_created.status(), StatusCode::OK);
    let second_created = response_json(second_created).await;
    let second_actor_id = second_created["connection"]["actorId"]
        .as_str()
        .expect("second connection actor id")
        .parse::<Uuid>()
        .expect("second connection Actor UUID");
    let second_token = second_created["oneTimeCredential"]["token"]
        .as_str()
        .expect("second connection token")
        .to_owned();
    let second_session_id = initialize_mcp(&application, &second_token).await;
    // A run asks a question. Any member who may answer requests answers it,
    // another agent included, and the waiting run goes on.
    let question_run_id = Uuid::now_v7();
    crate::support::builtin_run_record(
        &pool,
        question_run_id,
        seed.thread_id,
        seed.execution_worker_id,
        "blocked",
    )
    .await;
    sqlx::query(
        r#"
        INSERT INTO agent_runs (
            id, project_id, conversation_id, execution_worker_id,
            requesting_actor_id, execution_profile_id, repository_id,
            state, prompt, authorization_snapshot
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, 'blocked', $8, '{}'::jsonb)
        "#,
    )
    .bind(question_run_id)
    .bind(seed.project_id)
    .bind(seed.thread_id)
    .bind(seed.execution_worker_id)
    .bind(seed.human_actor_id)
    .bind(seed.execution_profile_id)
    .bind(seed.repository_id)
    .bind("External question fixture")
    .execute(&pool)
    .await
    .expect("insert question run");
    let question = crate::support::requests::question(
        &pool,
        question_run_id,
        "m9-question",
        "Which branch should this go to?",
        &[("main", "main")],
    )
    .await;
    let teammate_answer = call_mcp_tool(
        &application,
        &second_token,
        &second_session_id,
        "request_respond",
        json!({
            "requestId":question.to_string(),
            "text":"Another teammate can answer.",
            "clientRequestId":"m9-question-teammate"
        }),
    )
    .await;
    assert_eq!(teammate_answer["outcome"], "ok", "{teammate_answer}");
    assert_eq!(
        sqlx::query_as::<_, (String, Option<Uuid>)>(
            "SELECT status, answered_by_account_id FROM requests WHERE id = $1",
        )
        .bind(question)
        .fetch_one(&pool)
        .await
        .expect("answered question"),
        ("answered".to_owned(), Some(second_actor_id))
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM runs WHERE id = $1")
            .bind(question_run_id)
            .fetch_one(&pool)
            .await
            .expect("question run"),
        "working",
        "an answered question lets its run go on"
    );
    let mut question_terminal = pool.begin().await.expect("begin question run end");
    // The built-in host goes on when its harness hears the answer.
    transition_run(
        &mut question_terminal,
        question_run_id,
        RunState::Working,
        None,
    )
    .await
    .expect("question run goes on");
    transition_run(
        &mut question_terminal,
        question_run_id,
        RunState::Completed,
        None,
    )
    .await
    .expect("complete question run");
    question_terminal
        .commit()
        .await
        .expect("commit question run end");

    let run_count_before = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_runs")
        .fetch_one(&pool)
        .await
        .expect("run count before sponsorship");
    let sponsored = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "run_request",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "repositoryId":seed.repository_id.to_string(),
            "sponsorActorId":seed.human_actor_id.to_string(),
            "prompt":"Make one bounded sponsored change.",
            "clientRequestId":"m9-sponsored-run-1"
        }),
    )
    .await;
    assert_eq!(sponsored["outcome"], "ok", "{sponsored}");
    assert_eq!(sponsored["value"]["status"], "pending");
    let sponsored_request_id = sponsored["value"]["requestId"]
        .as_str()
        .expect("sponsored request id")
        .parse::<Uuid>()
        .expect("sponsored request UUID");
    let sponsored_approval_id = sponsored["value"]["approvalId"]
        .as_str()
        .expect("sponsored approval id")
        .parse::<Uuid>()
        .expect("sponsored approval UUID");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_runs")
            .fetch_one(&pool)
            .await
            .expect("preapproval run count"),
        run_count_before,
        "requesting sponsorship must not create an Agent Run"
    );
    assert_eq!(
        sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT agent_run_id FROM external_execution_requests WHERE id = $1",
        )
        .bind(sponsored_request_id)
        .fetch_one(&pool)
        .await
        .expect("preapproval request state"),
        None
    );
    let sponsored_list = application
        .clone()
        .oneshot(read_request(
            &format!(
                "/api/v1/projects/{}/external-execution-requests",
                seed.project_id
            ),
            &cookie,
        ))
        .await
        .expect("sponsored request list response");
    assert_eq!(sponsored_list.status(), StatusCode::OK);
    let sponsored_list = response_json(sponsored_list).await;
    assert_eq!(
        sponsored_list["requests"][0]["id"],
        sponsored_request_id.to_string()
    );

    let approval_response = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/request_respond",
            &cookie,
            &csrf,
            "m9-sponsored-approval-1",
            json!({"requestId":sponsored_approval_id.to_string(),"optionId":"approve"}),
        ))
        .await
        .expect("sponsored approval response");
    assert_eq!(approval_response.status(), StatusCode::OK);
    let sponsored_run_id = sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT agent_run_id FROM external_execution_requests WHERE id = $1",
    )
    .bind(sponsored_request_id)
    .fetch_one(&pool)
    .await
    .expect("sponsored request")
    .expect("an approved sponsorship starts its run");
    let run_attribution = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<Uuid>)>(
        "SELECT requesting_actor_id, sponsoring_actor_id, external_execution_request_id FROM agent_runs WHERE id = $1",
    )
    .bind(sponsored_run_id)
    .fetch_one(&pool)
    .await
    .expect("sponsored run attribution");
    assert_eq!(run_attribution.0, actor_id);
    assert_eq!(run_attribution.1, Some(seed.human_actor_id));
    assert_eq!(run_attribution.2, Some(sponsored_request_id));
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT config <> '{}'::jsonb FROM agent_runs WHERE id = $1")
            .bind(sponsored_run_id)
            .fetch_one(&pool)
            .await
            .expect("sponsored run settings"),
        "a sponsored run's settings freeze when it is created"
    );
    let mut terminal_transaction = pool.begin().await.expect("begin terminal transition");
    let sponsored_state =
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_runs WHERE id = $1 FOR UPDATE")
            .bind(sponsored_run_id)
            .fetch_one(&mut *terminal_transaction)
            .await
            .expect("lock sponsored run state");
    if !matches!(
        sponsored_state.as_str(),
        "completed" | "failed" | "canceled" | "interrupted"
    ) {
        transition_run(
            &mut terminal_transaction,
            sponsored_run_id,
            RunState::Failed,
            Some("M9 terminal event fixture"),
        )
        .await
        .expect("finish sponsored run");
        // As the driver does after each move.
        agent_workspace_server::events::notice::agent_run_updated(
            &mut terminal_transaction,
            seed.project_id,
            seed.thread_id,
            sponsored_run_id,
        )
        .await
        .expect("announce the run's end");
    }
    terminal_transaction
        .commit()
        .await
        .expect("commit terminal run transition");
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let sponsored_events = call_mcp_tool(
        &application,
        &first_token,
        &session_id,
        "event_list",
        json!({"cursor":first_cursor,"limit":100,"waitSeconds":0}),
    )
    .await;
    let event_kinds = sponsored_events["value"]["events"]
        .as_array()
        .expect("M9 event list")
        .iter()
        .filter_map(|event| event["type"].as_str())
        .collect::<Vec<_>>();
    for expected in [
        "task.assigned",
        "task.updated",
        "request.answered",
        "run.finished",
    ] {
        assert!(
            event_kinds.contains(&expected),
            "missing event {expected}: {event_kinds:?}"
        );
    }
    terminate_mcp(&application, &first_token, &session_id).await;
    terminate_mcp(&application, &second_token, &second_session_id).await;
    let connection_uri = format!("{base}/{connection_id}");
    let rotated = application
        .clone()
        .oneshot(write_request(
            "POST",
            &format!("{connection_uri}/credentials/rotate"),
            &cookie,
            &csrf,
            json!({"expectedVersion":1}),
        ))
        .await
        .expect("rotate response");
    assert_eq!(rotated.status(), StatusCode::OK);
    let rotated = response_json(rotated).await;
    let second_token = rotated["oneTimeCredential"]["token"]
        .as_str()
        .expect("rotated token")
        .to_owned();
    assert_ne!(first_token, second_token);
    assert_eq!(rotated["connection"]["version"], 2);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT version FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
        )
        .bind(seed.project_id)
        .bind(actor_id)
        .fetch_one(&pool)
        .await
        .expect("membership version after bearer rotation"),
        1,
        "credential rotation must not create an unrelated membership conflict"
    );
    assert_mcp_auth(&application, &first_token, StatusCode::UNAUTHORIZED).await;
    assert_mcp_auth(&application, &second_token, StatusCode::OK).await;
    let second_session = initialize_mcp(&application, &second_token).await;
    let old_cursor_after_rotation = call_mcp_tool(
        &application,
        &second_token,
        &second_session,
        "event_list",
        json!({"cursor":first_poll["value"]["nextCursor"],"limit":10,"waitSeconds":0}),
    )
    .await;
    // The cursor is the connection's, not the credential's: a rotated
    // credential reads on from where the old one stopped.
    assert_eq!(
        old_cursor_after_rotation["outcome"], "ok",
        "{old_cursor_after_rotation}"
    );
    terminate_mcp(&application, &second_token, &second_session).await;

    let disabled = application
        .clone()
        .oneshot(write_request(
            "PATCH",
            &connection_uri,
            &cookie,
            &csrf,
            json!({"expectedVersion":2,"enabled":false}),
        ))
        .await
        .expect("disable response");
    assert_eq!(disabled.status(), StatusCode::OK);
    let disabled = response_json(disabled).await;
    assert_eq!(disabled["connection"]["status"], "disabled");
    assert!(disabled["oneTimeCredential"].is_null());
    assert_mcp_auth(&application, &second_token, StatusCode::UNAUTHORIZED).await;

    let enabled = application
        .clone()
        .oneshot(write_request(
            "PATCH",
            &connection_uri,
            &cookie,
            &csrf,
            json!({"expectedVersion":3,"enabled":true,"role":"viewer"}),
        ))
        .await
        .expect("re-enable response");
    assert_eq!(enabled.status(), StatusCode::OK);
    let enabled = response_json(enabled).await;
    let third_token = enabled["oneTimeCredential"]["token"]
        .as_str()
        .expect("re-enable token")
        .to_owned();
    assert_eq!(enabled["connection"]["version"], 4);
    assert_eq!(enabled["connection"]["role"], "viewer");
    assert_eq!(enabled["connection"]["scopes"], json!(["events", "read"]));
    assert_mcp_auth(&application, &third_token, StatusCode::OK).await;

    let removed = application
        .clone()
        .oneshot(write_request(
            "POST",
            &format!("{connection_uri}/remove"),
            &cookie,
            &csrf,
            json!({"expectedVersion":4}),
        ))
        .await
        .expect("remove response");
    assert_eq!(removed.status(), StatusCode::OK);
    let removed = response_json(removed).await;
    assert_eq!(removed["connection"]["status"], "removed");
    assert_eq!(removed["connection"]["version"], 5);
    assert_mcp_auth(&application, &third_token, StatusCode::UNAUTHORIZED).await;

    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM external_agent_connections WHERE id=$1",
        )
        .bind(connection_id)
        .fetch_one(&pool)
        .await
        .expect("retained connection count"),
        1
    );

    let audit_text = sqlx::query_scalar::<_, String>(
        "SELECT COALESCE(string_agg(metadata::text, ''), '') FROM audit_events WHERE external_agent_connection_id = $1",
    )
    .bind(connection_id)
    .fetch_one(&pool)
    .await
    .expect("external audit text");
    for token in [&first_token, &second_token, &third_token] {
        assert!(!audit_text.contains(token));
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM audit_events WHERE external_agent_connection_id = $1",
        )
        .bind(connection_id)
        .fetch_one(&pool)
        .await
        .expect("external audit count"),
        // K2.7: a sent message leaves an audit row (its replay doesn't).
        11
    );

    drop(application);
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("drop isolated M9 schema");
}

/// Which party to a sponsored run loses "start runs" while it waits.
#[derive(Clone, Copy)]
enum SponsoredParty {
    Requester,
    Sponsor,
}

/// AWD-74: a sponsored run waiting for a slot starts only if both the
/// agent that asked for it and the person who approved it may still start
/// runs in the project, by their roles there (custom roles included).
async fn sponsored_run_cancelled_when_a_party_loses_start_runs(party: SponsoredParty) {
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("m9_sponsored_admission_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create sponsored admission schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run sponsored admission migrations");
    let temporary = tempfile::tempdir().expect("temporary sponsored admission root");
    let config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config)
        .await
        .expect("seed sponsored admission fixture");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap sponsored admission owner");
    let supervisors = SupervisorRegistry::new(&config).expect("sponsored admission supervisors");
    let state = AppState {
        config: Arc::new(config),
        pool: pool.clone(),
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(16),
        supervisors,
    };
    let application = router(state.clone());
    let cookie = login(&application).await;
    let csrf = csrf_from_cookie(&cookie);

    // The external agent, as a member who may ask for sponsored runs.
    let created = application
        .clone()
        .oneshot(write_request(
            "POST",
            &format!("/api/v1/projects/{}/external-agents", seed.project_id),
            &cookie,
            &csrf,
            json!({
                "connectionName":"Hermes admission",
                "displayName":"Hermes admission teammate",
                "handle":"hermes_admission",
                "role":"member",
                "scopes":["read","write","events","worker_request"]
            }),
        ))
        .await
        .expect("create connection response");
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    let agent_actor_id = created["connection"]["actorId"]
        .as_str()
        .expect("actor id")
        .parse::<Uuid>()
        .expect("Actor UUID");
    let token = created["oneTimeCredential"]["token"]
        .as_str()
        .expect("one-time token")
        .to_owned();
    sqlx::query(
        "UPDATE execution_profiles SET status = 'available', account_state = 'authenticated' WHERE id = $1",
    )
    .bind(seed.execution_profile_id)
    .execute(&pool)
    .await
    .expect("prepare sponsor Execution Profile");
    sqlx::query(
        "UPDATE repositories SET preparation_state = 'ready', prepared_at = now() WHERE id = $1",
    )
    .bind(seed.repository_id)
    .execute(&pool)
    .await
    .expect("prepare sponsored repository");

    // The account's only slot is taken by a blocked run in another thread.
    sqlx::query(
        r#"
        UPDATE provider_accounts SET max_concurrent_runs = 1
        WHERE id = (SELECT provider_account_id FROM execution_profiles WHERE id = $1)
        "#,
    )
    .bind(seed.execution_profile_id)
    .execute(&pool)
    .await
    .expect("one slot on the account");
    let busy_thread_id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO conversations (
            id, project_id, kind, parent_channel_id, repository_id, name
        )
        VALUES ($1, $2, 'thread', $3, $4, 'Holds the slot')
        "#,
    )
    .bind(busy_thread_id)
    .bind(seed.project_id)
    .bind(seed.channel_id)
    .bind(seed.repository_id)
    .execute(&pool)
    .await
    .expect("insert the busy Thread");
    let busy_run_id = Uuid::now_v7();
    crate::support::builtin_run_record(
        &pool,
        busy_run_id,
        busy_thread_id,
        seed.execution_worker_id,
        "blocked",
    )
    .await;
    sqlx::query(
        r#"
        INSERT INTO agent_runs (
            id, project_id, conversation_id, execution_worker_id,
            requesting_actor_id, execution_profile_id, repository_id,
            state, prompt, authorization_snapshot
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, 'blocked', $8, '{}'::jsonb)
        "#,
    )
    .bind(busy_run_id)
    .bind(seed.project_id)
    .bind(busy_thread_id)
    .bind(seed.execution_worker_id)
    .bind(seed.human_actor_id)
    .bind(seed.execution_profile_id)
    .bind(seed.repository_id)
    .bind("Holds the only slot")
    .execute(&pool)
    .await
    .expect("insert the run holding the slot");

    // The agent asks, the owner approves: the run waits for the slot.
    let session_id = initialize_mcp(&application, &token).await;
    let requested = call_mcp_tool(
        &application,
        &token,
        &session_id,
        "run_request",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "repositoryId":seed.repository_id.to_string(),
            "sponsorActorId":seed.human_actor_id.to_string(),
            "prompt":"Make one bounded sponsored change.",
            "clientRequestId":"admission-sponsored-run"
        }),
    )
    .await;
    assert_eq!(requested["outcome"], "ok", "{requested}");
    let approval_id = requested["value"]["approvalId"]
        .as_str()
        .expect("approval id")
        .parse::<Uuid>()
        .expect("approval UUID");
    // A sponsor who no longer holds `runs.approve` can't approve it, though
    // the request is addressed to them by name.
    let role = |role: String| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE project_memberships SET role = $3 WHERE project_id = $1 AND actor_id = $2",
            )
            .bind(seed.project_id)
            .bind(seed.human_actor_id)
            .bind(role)
            .execute(&pool)
            .await
            .expect("change the sponsor's role");
        }
    };
    let held_role = sqlx::query_scalar::<_, String>(
        "SELECT role FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(seed.project_id)
    .bind(seed.human_actor_id)
    .fetch_one(&pool)
    .await
    .expect("sponsor's role");
    role("viewer".to_owned()).await;
    let refused = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/request_respond",
            &cookie,
            &csrf,
            "admission-sponsored-approval-as-viewer",
            json!({"requestId":approval_id.to_string(),"optionId":"approve"}),
        ))
        .await
        .expect("approval response");
    assert_ne!(refused.status(), StatusCode::OK, "a viewer approved a run");
    role(held_role).await;
    let run_id = approve_sponsorship(
        &application,
        &pool,
        &cookie,
        &csrf,
        "admission-sponsored-approval",
        approval_id,
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM agent_runs WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .expect("waiting sponsored run"),
        "queued"
    );

    // One party's custom role, still based on member, loses "start runs".
    let (who, key) = match party {
        SponsoredParty::Requester => (agent_actor_id, "agent-no-runs"),
        SponsoredParty::Sponsor => (seed.human_actor_id, "sponsor-no-runs"),
    };
    let no_runs = sqlx::query_scalar::<_, Uuid>(
        r#"
        INSERT INTO workspace_roles (id, organization_id, key, base_role, name, permissions)
        VALUES (gen_random_uuid(), $1, $2, 'member', $2,
                ARRAY['projects.view', 'tasks.view', 'channels.post'])
        RETURNING id
        "#,
    )
    .bind(seed.organization_id)
    .bind(key)
    .fetch_one(&pool)
    .await
    .expect("role without start runs");
    sqlx::query(
        "UPDATE project_memberships SET role_id = $3 WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(seed.project_id)
    .bind(who)
    .bind(no_runs)
    .execute(&pool)
    .await
    .expect("narrow the party's role");

    // The slot frees; the queue cancels the run, naming who lost access.
    let mut finished = pool.begin().await.expect("begin freeing the slot");
    // Blocked may end as failed (domain::RunState::can_transition_to), as
    // the M9 sponsored test ends its run; the run holds no claim, so the
    // claim columns stay empty.
    transition_run(
        &mut finished,
        busy_run_id,
        RunState::Failed,
        Some("Freed for the admission test"),
    )
    .await
    .expect("finish the run holding the slot");
    finished.commit().await.expect("free the slot");
    agent_workspace_server::hosts::builtin::admission::drain_now(&state)
        .await
        .expect("drain the queue");
    let (run_state, reason) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT state, failure_reason FROM agent_runs WHERE id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .expect("the sponsored run");
    assert_eq!(run_state, "canceled", "{reason:?}");
    let named = match party {
        SponsoredParty::Requester => "the agent that asked for it",
        SponsoredParty::Sponsor => "the person who approved it",
    };
    assert!(
        reason
            .as_deref()
            .is_some_and(|reason| reason.contains(named)),
        "{reason:?}"
    );

    state.supervisors.shutdown_all().await;
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("drop sponsored admission schema");
}

#[tokio::test]
async fn a_sponsored_run_is_cancelled_when_its_requester_loses_start_runs() {
    sponsored_run_cancelled_when_a_party_loses_start_runs(SponsoredParty::Requester).await;
}

#[tokio::test]
async fn a_sponsored_run_is_cancelled_when_its_sponsor_loses_start_runs() {
    sponsored_run_cancelled_when_a_party_loses_start_runs(SponsoredParty::Sponsor).await;
}

fn test_config(database_url: &str, root: &std::path::Path) -> AppConfig {
    AppConfig::from_values(&BTreeMap::from([
        (
            "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
            database_url.to_owned(),
        ),
        (
            "AGENT_WORKSPACE_DATA_ROOT".to_owned(),
            root.join("data").to_string_lossy().into_owned(),
        ),
        (
            "AGENT_WORKSPACE_PROVIDER_HOME_ROOT".to_owned(),
            root.join("data/codex/profiles")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "AGENT_WORKSPACE_CODEX_BINARY".to_owned(),
            "/usr/bin/false".to_owned(),
        ),
        (
            "AGENT_WORKSPACE_WEB_ROOT".to_owned(),
            root.join("web").to_string_lossy().into_owned(),
        ),
    ]))
    .expect("M9 test configuration")
}

fn test_app(pool: PgPool, config: AppConfig) -> axum::Router {
    let supervisors = SupervisorRegistry::new(&config).expect("M9 supervisor registry");
    router(AppState {
        config: Arc::new(config),
        pool,
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(16),
        supervisors,
    })
}

async fn login(application: &axum::Router) -> String {
    let response = application
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header(header::ORIGIN, "http://127.0.0.1:3100")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({"loginName":LOGIN,"password":PASSWORD}))
                        .expect("login JSON"),
                ))
                .expect("login request"),
        )
        .await
        .expect("login response");
    assert_eq!(response.status(), StatusCode::OK);
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| {
            value
                .to_str()
                .expect("cookie")
                .split(';')
                .next()
                .expect("cookie pair")
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn csrf_from_cookie(cookie: &str) -> String {
    cookie
        .split("; ")
        .find_map(|part| part.strip_prefix("agent_workspace_csrf="))
        .expect("CSRF cookie")
        .to_owned()
}

fn write_request(method: &str, uri: &str, cookie: &str, csrf: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "127.0.0.1")
        .header(header::ORIGIN, "http://127.0.0.1:3100")
        .header(header::COOKIE, cookie)
        .header("x-csrf-token", csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&body).expect("serialize write request"),
        ))
        .expect("write request")
}

/// The sponsor approves an agent's run request (the request it raised for
/// them) as the web app does; the run it starts.
async fn approve_sponsorship(
    application: &axum::Router,
    pool: &PgPool,
    cookie: &str,
    csrf: &str,
    key: &str,
    approval_id: Uuid,
) -> Uuid {
    let approved = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/request_respond",
            cookie,
            csrf,
            key,
            json!({"requestId":approval_id.to_string(),"optionId":"approve"}),
        ))
        .await
        .expect("approval response");
    assert_eq!(approved.status(), StatusCode::OK);
    sqlx::query_scalar::<_, Option<Uuid>>(
        r#"
        SELECT sponsored.agent_run_id
        FROM requests request
        JOIN external_execution_requests sponsored ON sponsored.id = request.subject_id
        WHERE request.id = $1
        "#,
    )
    .bind(approval_id)
    .fetch_one(pool)
    .await
    .expect("sponsored request")
    .expect("an approved sponsorship starts its run")
}

fn write_request_with_idempotency(
    method: &str,
    uri: &str,
    cookie: &str,
    csrf: &str,
    idempotency_key: &str,
    body: Value,
) -> Request<Body> {
    let mut request = write_request(method, uri, cookie, csrf, body);
    request.headers_mut().insert(
        "idempotency-key",
        idempotency_key.parse().expect("Idempotency-Key header"),
    );
    request
}

fn read_request(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::HOST, "127.0.0.1")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .expect("read request")
}

async fn response_json(response: axum::response::Response) -> Value {
    let status = response.status();
    let body = to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("read response body");
    serde_json::from_slice(&body).unwrap_or_else(|error| {
        panic!(
            "JSON response {status}: {error}; {}",
            String::from_utf8_lossy(&body)
        )
    })
}

async fn assert_mcp_auth(application: &axum::Router, token: &str, status: StatusCode) {
    let response = application
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(MCP_PATH)
                .header(header::HOST, "127.0.0.1")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "jsonrpc":"2.0",
                        "id":1,
                        "method":"initialize",
                        "params":{
                            "protocolVersion":"2025-06-18",
                            "capabilities":{},
                            "clientInfo":{"name":"hermes","version":"0.20.0"}
                        }
                    }))
                    .expect("initialize JSON"),
                ))
                .expect("initialize request"),
        )
        .await
        .expect("initialize response");
    assert_eq!(response.status(), status);
}

async fn initialize_mcp(application: &axum::Router, token: &str) -> String {
    let response = mcp_request(
        application,
        token,
        None,
        json!({
            "jsonrpc":"2.0",
            "id":1,
            "method":"initialize",
            "params":{
                "protocolVersion":"2025-06-18",
                "capabilities":{},
                "clientInfo":{"name":"hermes","version":"0.20.0"}
            }
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session_id = response
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .expect("MCP session id")
        .to_owned();
    let initialized = mcp_request(
        application,
        token,
        Some(&session_id),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    assert_eq!(initialized.status(), StatusCode::ACCEPTED);
    session_id
}

async fn call_mcp_tool(
    application: &axum::Router,
    token: &str,
    session_id: &str,
    name: &str,
    arguments: Value,
) -> Value {
    let response = mcp_request(
        application,
        token,
        Some(session_id),
        json!({
            "jsonrpc":"2.0",
            "id":2,
            "method":"tools/call",
            "params":{"name":name,"arguments":crate::support::app::agent_names(arguments)}
        }),
    )
    .await;
    let response = protocol_json(response).await;
    response
        .pointer("/result/structuredContent")
        .cloned()
        .unwrap_or_else(|| panic!("missing MCP structured content: {response}"))
}

async fn terminate_mcp(application: &axum::Router, token: &str, session_id: &str) {
    let response = application
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(MCP_PATH)
                .header(header::HOST, "127.0.0.1")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("mcp-session-id", session_id)
                .header("mcp-protocol-version", "2025-06-18")
                .body(Body::empty())
                .expect("MCP termination request"),
        )
        .await
        .expect("MCP termination response");
    assert!(
        [StatusCode::OK, StatusCode::ACCEPTED, StatusCode::NO_CONTENT].contains(&response.status()),
        "unexpected MCP termination status {}",
        response.status()
    );
}

async fn mcp_request(
    application: &axum::Router,
    token: &str,
    session_id: Option<&str>,
    payload: Value,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method("POST")
        .uri(MCP_PATH)
        .header(header::HOST, "127.0.0.1")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(session_id) = session_id {
        request = request
            .header("mcp-session-id", session_id)
            .header("mcp-protocol-version", "2025-06-18");
    }
    application
        .clone()
        .oneshot(
            request
                .body(Body::from(serde_json::to_vec(&payload).expect("MCP JSON")))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response")
}

async fn protocol_json(response: axum::response::Response) -> Value {
    // An owner's whole tools/list is about a megabyte of schemas now.
    let body = to_bytes(response.into_body(), 4_000_000)
        .await
        .expect("read MCP response");
    let text = String::from_utf8(body.to_vec()).expect("MCP UTF-8");
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .unwrap_or(&text);
    serde_json::from_str(json).expect("MCP response JSON")
}

async fn integration_pool() -> Option<(String, PgPool)> {
    let Ok(database_url) = std::env::var("AGENT_WORKSPACE_DATABASE_URL") else {
        eprintln!("skipping PostgreSQL integration test: AGENT_WORKSPACE_DATABASE_URL is unset");
        return None;
    };
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
        .expect("connect to PostgreSQL");
    Some((database_url, pool))
}

async fn schema_pool(database_url: &str, schema: &str) -> PgPool {
    let schema = schema.to_owned();
    PgPoolOptions::new()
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
        .connect(database_url)
        .await
        .expect("connect schema-scoped M9 pool")
}

#[tokio::test]
async fn existing_agent_joins_another_project_without_another_identity_or_token() {
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("member_accounts_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create isolated M9 schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run M9 migrations");

    let temporary = tempfile::tempdir().expect("temporary M9 root");
    let config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config).await.expect("seed M9 fixture");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap M9 owner");
    let application = test_app(pool.clone(), config);
    let cookie = login(&application).await;
    let csrf = csrf_from_cookie(&cookie);
    let base = format!("/api/v1/projects/{}/external-agents", seed.project_id);

    let created = application.clone().oneshot(write_request("POST", &base, &cookie, &csrf,
        json!({"connectionName":"Shared agent","displayName":"Shared agent","handle":"shared_agent","role":"member","scopes":["read","write","events"]}))).await.expect("account fixture operation");
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    let actor = created["connection"]["actorId"]
        .as_str()
        .expect("account fixture operation");
    let token = created["oneTimeCredential"]["token"]
        .as_str()
        .expect("account fixture operation");
    let second = Uuid::now_v7();
    let other_org = Uuid::now_v7();
    let other_project = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations(id,name,slug) VALUES ($1,'Other organization',$2)")
        .bind(other_org)
        .bind(format!("other-{}", other_org.simple()))
        .execute(&pool)
        .await
        .expect("other organization");
    sqlx::query("INSERT INTO organization_memberships(organization_id,actor_id,role) VALUES ($1,$2,'owner')").bind(other_org).bind(seed.human_actor_id).execute(&pool).await.expect("other owner");
    sqlx::query("INSERT INTO projects(id,organization_id,project_key,name) VALUES ($1,$2,'OTHER','Other project')").bind(other_project).bind(other_org).execute(&pool).await.expect("other project");
    sqlx::query("INSERT INTO project_memberships(id,project_id,actor_id,role,display_name,handle) SELECT $1,$2,actor_id,role,display_name,handle FROM project_memberships WHERE project_id=$3 AND actor_id=$4").bind(Uuid::now_v7()).bind(other_project).bind(seed.project_id).bind(seed.human_actor_id).execute(&pool).await.expect("other project owner");
    let cross_org = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_add",
            &cookie,
            &csrf,
            "cross-org-add",
            json!({"spaceId":other_project,"account":actor,"role":"member"}),
        ))
        .await
        .expect("cross organization request");
    assert_eq!(
        cross_org.status(),
        StatusCode::NOT_FOUND,
        "a project owner cannot import another organization's agent"
    );
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT agent_connection_can_access($1,$2)")
            .bind(
                created["connection"]["id"]
                    .as_str()
                    .expect("connection")
                    .parse::<Uuid>()
                    .expect("connection UUID")
            )
            .bind(other_project)
            .fetch_one(&pool)
            .await
            .expect("cross organization authorization")
    );

    sqlx::query("INSERT INTO projects(id,organization_id,project_key,name) VALUES ($1,$2,'SECOND','Second project')").bind(second).bind(seed.organization_id).execute(&pool).await.expect("account fixture operation");
    sqlx::query("INSERT INTO project_memberships(id,project_id,actor_id,role,display_name,handle) SELECT $1,$2,actor_id,role,display_name,handle FROM project_memberships WHERE project_id=$3 AND actor_id=$4")
        .bind(Uuid::now_v7()).bind(second).bind(seed.project_id).bind(seed.human_actor_id).execute(&pool).await.expect("account fixture operation");
    let session = initialize_mcp(&application, token).await;
    // A space its connection doesn't reach is no space to it.
    let denied = call_mcp_tool(
        &application,
        token,
        &session,
        "conversation_list",
        json!({"spaceId": second}),
    )
    .await;
    assert_eq!(denied["outcome"], "not_found", "{denied}");
    let candidates = response_json(
        application
            .clone()
            .oneshot(read_request(
                &format!("/api/v1/projects/{second}/member-candidates"),
                &cookie,
            ))
            .await
            .expect("account fixture operation"),
    )
    .await;
    assert!(
        candidates
            .as_array()
            .expect("account fixture operation")
            .iter()
            .any(|v| v["actorId"] == actor)
    );
    let add = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_add",
            &cookie,
            &csrf,
            "second-add",
            json!({"spaceId":second,"account":actor,"role":"member"}),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(add.status(), StatusCode::OK);
    let added = response_json(add).await;
    assert_eq!(added["value"]["accountId"], actor.to_string());
    assert_eq!(added["value"]["handle"], "shared_agent");
    let mentions = application
        .clone()
        .oneshot(read_request(
            &format!("/api/v1/projects/{second}/mentionable-actors?q=shared_agent"),
            &cookie,
        ))
        .await
        .expect("search project mention picker");
    assert_eq!(mentions.status(), StatusCode::OK);
    let mentions = response_json(mentions).await;
    assert_eq!(mentions["actors"][0]["id"], actor);
    assert_eq!(mentions["actors"][0]["kind"], "external_agent");
    // An agent that cannot answer is not offered: a viewer cannot send, and a
    // read-only connection cannot claim the reply.
    let connection_id = created["connection"]["id"]
        .as_str()
        .expect("connection")
        .parse::<Uuid>()
        .expect("connection UUID");
    let actor_id = actor.parse::<Uuid>().expect("actor UUID");
    let original_scopes = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT scopes FROM external_agent_connections WHERE id=$1",
    )
    .bind(connection_id)
    .fetch_one(&pool)
    .await
    .expect("connection scopes");
    for (role, scopes) in [
        ("viewer", vec!["read", "write", "events"]),
        ("member", vec!["read", "events"]),
    ] {
        sqlx::query("UPDATE project_memberships SET role=$3 WHERE project_id=$1 AND actor_id=$2")
            .bind(second)
            .bind(actor_id)
            .bind(role)
            .execute(&pool)
            .await
            .expect("set agent role");
        sqlx::query("UPDATE external_agent_connections SET scopes=$2 WHERE id=$1")
            .bind(connection_id)
            .bind(&scopes)
            .execute(&pool)
            .await
            .expect("set connection scopes");
        let hidden = response_json(
            application
                .clone()
                .oneshot(read_request(
                    &format!("/api/v1/projects/{second}/mentionable-actors?q=shared_agent"),
                    &cookie,
                ))
                .await
                .expect("search project mention picker"),
        )
        .await;
        assert_eq!(
            hidden["actors"].as_array().map(Vec::len),
            Some(0),
            "{role} agent with {scopes:?} must not be mentionable"
        );
    }
    sqlx::query("UPDATE project_memberships SET role='member' WHERE project_id=$1 AND actor_id=$2")
        .bind(second)
        .bind(actor_id)
        .execute(&pool)
        .await
        .expect("restore agent role");
    sqlx::query("UPDATE external_agent_connections SET scopes=$2 WHERE id=$1")
        .bind(connection_id)
        .bind(&original_scopes)
        .execute(&pool)
        .await
        .expect("restore connection scopes");
    let allowed = call_mcp_tool(
        &application,
        token,
        &session,
        "conversation_list",
        json!({"projectId":second}),
    )
    .await;
    assert_eq!(allowed["outcome"], "ok");
    let channel = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            &format!("/api/v1/projects/{second}/channels"),
            &cookie,
            &csrf,
            "second-channel",
            json!({"name":"shared"}),
        ))
        .await
        .expect("create channel");
    assert_eq!(channel.status(), StatusCode::CREATED);
    let channel = response_json(channel).await;
    let conversation = channel["conversation"]["id"].as_str().expect("channel ID");
    let sent = call_mcp_tool(&application,token,&session,"message_send",json!({"conversationId":conversation,"content":{"version":1,"nodes":[{"type":"text","text":"Same agent in a second project"}]},"clientRequestId":"second-project-message"})).await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT author_actor_id FROM messages WHERE conversation_id=$1"
        )
        .bind(conversation.parse::<Uuid>().expect("conversation UUID"))
        .fetch_one(&pool)
        .await
        .expect("authorship"),
        actor.parse::<Uuid>().expect("actor UUID")
    );
    let mention = application.clone().oneshot(write_request_with_idempotency("POST",&format!("/api/v1/channels/{conversation}/messages"),&cookie,&csrf,"ask-in-project",json!({"content":{"version":1,"nodes":[{"type":"mention","actorId":actor},{"type":"text","text":" please reply here"}]}}))).await.expect("mention shared agent");
    assert_eq!(mention.status(), StatusCode::CREATED);
    let inbox = call_mcp_tool(&application, token, &session, "inbox_list", json!({})).await;
    assert_eq!(inbox["outcome"], "ok");
    let request = &inbox["value"]["requests"][0];
    assert_eq!(request["spaceId"], second.to_string());
    assert_eq!(request["conversationId"], conversation);
    let request_id = request["requestId"]
        .as_str()
        .expect("cross-project reply request");
    let claim = call_mcp_tool(
        &application,
        token,
        &session,
        "reply_claim",
        json!({"requestId":request_id}),
    )
    .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let reply = call_mcp_tool(&application,token,&session,"reply_send",json!({"requestId":request_id,"generation":claim["value"]["request"]["generation"],"text":"Replying with my existing connection"})).await;
    assert_eq!(reply["outcome"], "ok", "{reply}");
    // One MCP session can alternate projects without leaking a selected project.
    let home = call_mcp_tool(
        &application,
        token,
        &session,
        "conversation_list",
        json!({"projectId":seed.project_id}),
    )
    .await;
    assert_eq!(home["outcome"], "ok");
    let elevated = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_update",
            &cookie,
            &csrf,
            "agent-admin",
            json!({"spaceId":second,"account":actor,"expectedVersion":1,"role":"admin"}),
        ))
        .await
        .expect("account fixture operation");
    // An agent holds any role a person can (K1.14a).
    assert_eq!(elevated.status(), StatusCode::OK);
    let removed = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_remove",
            &cookie,
            &csrf,
            "remove-agent",
            json!({"spaceId":second,"account":actor,"expectedVersion":2}),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(removed.status(), StatusCode::OK);
    // Removed from the space, it is no space to the agent again.
    let denied = call_mcp_tool(
        &application,
        token,
        &session,
        "conversation_list",
        json!({"spaceId": second}),
    )
    .await;
    assert_eq!(denied["outcome"], "not_found", "{denied}");
    let home = call_mcp_tool(
        &application,
        token,
        &session,
        "conversation_list",
        json!({"spaceId":seed.project_id}),
    )
    .await;
    assert_eq!(home["outcome"], "ok");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM actors WHERE kind='external_agent'")
            .fetch_one(&pool)
            .await
            .expect("account fixture operation"),
        1
    );
    terminate_mcp(&application, token, &session).await;

    // A run's question in an agent's additional project can be read and
    // answered with the home-project credential, and only while the agent
    // belongs there.
    let approver = response_json(
        application
            .clone()
            .oneshot(write_request(
                "POST",
                &format!("/api/v1/projects/{second}/external-agents"),
                &cookie,
                &csrf,
                json!({"connectionName":"Approver agent","displayName":"Approver agent","handle":"approver_agent","role":"member","scopes":["read","write"]}),
            ))
            .await
            .expect("create approver agent"),
    )
    .await;
    let approver_actor = approver["connection"]["actorId"]
        .as_str()
        .expect("approver actor")
        .to_owned();
    let approver_token = approver["oneTimeCredential"]["token"]
        .as_str()
        .expect("approver token")
        .to_owned();
    let joined = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_add",
            &cookie,
            &csrf,
            "approver-add",
            json!({"spaceId":seed.project_id,"account":approver_actor,"role":"member"}),
        ))
        .await
        .expect("add approver to seed project");
    assert_eq!(joined.status(), StatusCode::OK);
    let run_id = Uuid::now_v7();
    let mut fixture = pool.begin().await.expect("begin approval fixture");
    sqlx::query(
        "UPDATE execution_profiles SET status = 'available', account_state = 'authenticated' WHERE id = $1",
    )
    .bind(seed.execution_profile_id)
    .execute(&mut *fixture)
    .await
    .expect("prepare Execution Profile");
    sqlx::query(
        "UPDATE repositories SET preparation_state = 'ready', prepared_at = now() WHERE id = $1",
    )
    .bind(seed.repository_id)
    .execute(&mut *fixture)
    .await
    .expect("prepare repository");
    crate::support::builtin_run_record(
        &mut *fixture,
        run_id,
        seed.thread_id,
        seed.execution_worker_id,
        "blocked",
    )
    .await;
    sqlx::query(
        r#"
        INSERT INTO agent_runs (
            id, project_id, conversation_id, execution_worker_id,
            requesting_actor_id, execution_profile_id, repository_id,
            state, prompt, authorization_snapshot
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, 'blocked', 'Cross-project approval', '{}'::jsonb)
        "#,
    )
    .bind(run_id)
    .bind(seed.project_id)
    .bind(seed.thread_id)
    .bind(seed.execution_worker_id)
    .bind(seed.human_actor_id)
    .bind(seed.execution_profile_id)
    .bind(seed.repository_id)
    .execute(&mut *fixture)
    .await
    .expect("insert approval run");
    fixture.commit().await.expect("commit approval fixture");
    let approval_id =
        crate::support::requests::question(&pool, run_id, "cross-project", "Which branch?", &[])
            .await;
    let approver_session = initialize_mcp(&application, &approver_token).await;
    let fetched = call_mcp_tool(
        &application,
        &approver_token,
        &approver_session,
        "request_get",
        json!({"requestId":approval_id.to_string()}),
    )
    .await;
    assert_eq!(fetched["outcome"], "ok", "{fetched}");
    assert_eq!(fetched["value"]["mayAnswer"], true, "{fetched}");
    let member_version = response_json(
        application
            .clone()
            .oneshot(read_request(
                &format!("/api/v1/projects/{}/members", seed.project_id),
                &cookie,
            ))
            .await
            .expect("list seed members"),
    )
    .await["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["actorId"] == approver_actor.as_str())
        .expect("approver membership")["version"]
        .clone();
    let removed = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_remove",
            &cookie,
            &csrf,
            "remove-approver",
            json!({"spaceId":seed.project_id,"account":approver_actor,"expectedVersion":member_version}),
        ))
        .await
        .expect("remove approver from seed project");
    assert_eq!(removed.status(), StatusCode::OK);
    // K1.6: leaving a project no longer signs the agent out; the request in
    // that project is refused, as anything there is.
    let denied = mcp_request(&application,&approver_token,Some(&approver_session),json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"request_respond","arguments":{"requestId":approval_id.to_string(),"text":"main","clientRequestId":"cross-project-denied"}}})).await;
    drop(denied);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM requests WHERE id = $1")
            .bind(approval_id)
            .fetch_one(&pool)
            .await
            .expect("question"),
        "open",
        "an agent no longer in the space can't answer its requests"
    );
    let rejoined = application
        .clone()
        .oneshot(write_request_with_idempotency(
            "POST",
            "/api/v2/ops/space_member_add",
            &cookie,
            &csrf,
            "restore-approver",
            json!({"spaceId":seed.project_id,"account":approver_actor}),
        ))
        .await
        .expect("restore approver in seed project");
    assert_eq!(rejoined.status(), StatusCode::OK);
    let answered = call_mcp_tool(
        &application,
        &approver_token,
        &approver_session,
        "request_respond",
        json!({"requestId":approval_id.to_string(),"text":"main","clientRequestId":"cross-project-answer"}),
    )
    .await;
    assert_eq!(answered["outcome"], "ok", "{answered}");
    terminate_mcp(&application, &approver_token, &approver_session).await;
    drop(application);
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("account fixture operation");
}

#[tokio::test]
async fn workos_link_start_requires_csrf_and_callback_is_bound_to_the_browser() {
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("workos_browser_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create isolated M9 schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run M9 migrations");

    let temporary = tempfile::tempdir().expect("temporary M9 root");
    let mut config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config).await.expect("seed M9 fixture");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap M9 owner");
    config.workos = Some(agent_workspace_server::config::WorkOsConfig {
        client_id: "client_test".into(),
        api_key: agent_workspace_server::config::SecretString::new("sk_test"),
        authkit_domain: None,
        google_enabled: true,
        agent_registration_enabled: false,
        api_base: agent_workspace_server::config::WORKOS_API_BASE.into(),
    });
    let workos = config.workos.clone().expect("WorkOS");
    config.sign_in.add_workos(&workos, false);
    let application = test_app(pool.clone(), config);
    let cookie = login(&application).await;
    let csrf = csrf_from_cookie(&cookie);

    let no_csrf = application
        .clone()
        .oneshot(write_request(
            "POST",
            "/api/v1/account/sign-in/link",
            &cookie,
            "wrong",
            json!({"provider":"workos","method":"GoogleOAuth"}),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    let started = application
        .clone()
        .oneshot(write_request(
            "POST",
            "/api/v1/account/sign-in/link",
            &cookie,
            &csrf,
            json!({"provider":"workos","method":"GoogleOAuth"}),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(started.status(), StatusCode::OK);
    let login_cookie = started
        .headers()
        .get(header::SET_COOKIE)
        .expect("account fixture operation")
        .to_str()
        .expect("account fixture operation")
        .to_owned();
    assert!(login_cookie.contains("HttpOnly") && login_cookie.contains("SameSite=Lax"));
    let started = response_json(started).await;
    let url = url::Url::parse(started["url"].as_str().expect("account fixture operation"))
        .expect("account fixture operation");
    assert_eq!(url.host_str(), Some("api.workos.com"));
    let query: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["provider"], "GoogleOAuth");
    assert!(!query.contains_key("client_secret"));
    let callback = format!(
        "/auth/workos/callback?code=test-code&state={}",
        query["state"]
    );
    let wrong_browser = application
        .clone()
        .oneshot(read_request(&callback, &cookie))
        .await
        .expect("account fixture operation");
    assert_eq!(wrong_browser.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        wrong_browser.headers()[header::LOCATION],
        "/sign-in?workosError=1"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM workos_login_attempts WHERE link_session_id IS NOT NULL"
        )
        .fetch_one(&pool)
        .await
        .expect("account fixture operation"),
        1,
        "another browser must not consume this login"
    );
    sqlx::query("UPDATE workos_login_attempts SET expires_at=now()-interval '1 second'")
        .execute(&pool)
        .await
        .expect("account fixture operation");
    let expired = application
        .clone()
        .oneshot(read_request(
            &callback,
            login_cookie
                .split(';')
                .next()
                .expect("account fixture operation"),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(expired.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        expired.headers()[header::LOCATION],
        "/sign-in?workosError=1"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sign_in_identities")
            .fetch_one(&pool)
            .await
            .expect("account fixture operation"),
        0
    );
    // Cancelling at WorkOS brings an error and no code; a link still returns
    // to Account settings, where the browser is signed in.
    let cancelled = application
        .clone()
        .oneshot(write_request(
            "POST",
            "/api/v1/account/sign-in/link",
            &cookie,
            &csrf,
            json!({"provider":"workos"}),
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(cancelled.status(), StatusCode::OK);
    let cancelled_cookie = cancelled
        .headers()
        .get(header::SET_COOKIE)
        .expect("account fixture operation")
        .to_str()
        .expect("account fixture operation")
        .split(';')
        .next()
        .expect("account fixture operation")
        .to_owned();
    let cancelled = response_json(cancelled).await;
    let cancelled_url = url::Url::parse(
        cancelled["url"]
            .as_str()
            .expect("account fixture operation"),
    )
    .expect("account fixture operation");
    let cancelled_state = cancelled_url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .expect("account fixture operation")
        .1
        .into_owned();
    let denied = application
        .clone()
        .oneshot(read_request(
            &format!("/auth/workos/callback?error=access_denied&state={cancelled_state}"),
            &cancelled_cookie,
        ))
        .await
        .expect("account fixture operation");
    assert_eq!(denied.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        denied.headers()[header::LOCATION],
        "/settings/account/profile?workosError=1"
    );
    drop(application);
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("account fixture operation");
}

/// AWD-248: Devin and Gemini send OAuth states longer than 2 KiB, and a
/// connect screen that long no longer fits in a cookie. Someone signed out
/// who opens it and signs in with WorkOS (or Google through it) comes back to
/// that same screen, its state unchanged: the sign-in carries the screen.
#[tokio::test]
async fn a_long_connect_screen_survives_a_workos_sign_in() {
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("awd_248_workos_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create isolated schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    let temporary = tempfile::tempdir().expect("temporary root");
    let mut config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config).await.expect("seed");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap owner");
    let owner: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE login_name = $1")
        .bind(LOGIN)
        .fetch_one(&pool)
        .await
        .expect("owner");
    sqlx::query(
        "INSERT INTO sign_in_identities (issuer, subject, user_id, provider_id, email, linked_by) \
         VALUES ('workos:client_test', 'user_stub', $1, 'workos', 'owner@example.com', 'migrated')",
    )
    .bind(owner)
    .execute(&pool)
    .await
    .expect("owner's WorkOS identity");

    // WorkOS on loopback: any code is the owner, in a session it names.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("WorkOS stub");
    let workos = format!("http://{}", listener.local_addr().expect("address"));
    let authenticate = axum::Router::new().route(
        "/user_management/authenticate",
        axum::routing::post(|| async {
            let claims = base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                br#"{"sid":"session_stub"}"#,
            );
            axum::Json(json!({
                "user": {
                    "id": "user_stub",
                    "email": "owner@example.com",
                    "email_verified": true,
                    "first_name": null,
                    "last_name": null
                },
                "access_token": format!("e30.{claims}.unsigned"),
            }))
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, authenticate).await;
    });
    config.workos = Some(agent_workspace_server::config::WorkOsConfig {
        client_id: "client_test".into(),
        api_key: agent_workspace_server::config::SecretString::new("sk_test"),
        authkit_domain: None,
        google_enabled: true,
        agent_registration_enabled: false,
        api_base: workos,
    });
    let workos = config.workos.clone().expect("WorkOS");
    config.sign_in.add_workos(&workos, false);
    let application = test_app(pool.clone(), config);

    let registration = response_json(
        application
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/oauth/register")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "client_name": "Long state agent",
                            "redirect_uris": ["https://agent.example/callback"],
                            "token_endpoint_auth_method": "none",
                            "grant_types": ["authorization_code", "refresh_token"],
                            "response_types": ["code"],
                            "scope": "read write"
                        }))
                        .expect("registration JSON"),
                    ))
                    .expect("register"),
            )
            .await
            .expect("register"),
    )
    .await;
    let client_id = registration["client_id"]
        .as_str()
        .unwrap_or_else(|| panic!("client: {registration}"))
        .to_owned();
    // Slashes triple in the address, so this screen is too long for a cookie.
    let state = format!("{}{}", "eyJhbGciOi.+/=", "/".repeat(2048 - 14));
    let challenge = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        Sha256::digest("v".repeat(43).as_bytes()),
    );
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", "https://agent.example/callback")
        .append_pair("scope", "read write")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .finish();
    let connect = format!("/oauth/authorize?{query}");

    // Signed out: off to sign in. The screen is too long for the cookie, so
    // the cookie is forgotten rather than left pointing at an older screen.
    let signed_out = application
        .clone()
        .oneshot(read_request(&connect, ""))
        .await
        .expect("authorize");
    assert_eq!(signed_out.status(), StatusCode::SEE_OTHER);
    let remembered = signed_out
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.contains("sign_in_return="))
        .expect("sign-in return cookie")
        .to_owned();
    assert!(remembered.contains("Max-Age=0"), "{remembered}");

    // The sign-in page starts WorkOS with the screen it was sent back to.
    let started = application
        .clone()
        .oneshot(write_request(
            "POST",
            "/api/v1/auth/workos/start",
            "",
            "",
            json!({ "provider": "GoogleOAuth", "returnTo": connect }),
        ))
        .await
        .expect("start");
    assert_eq!(started.status(), StatusCode::OK);
    let browser = started
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .expect("browser cookie")
        .to_owned();
    let started = response_json(started).await;
    let to_workos = url::Url::parse(started["url"].as_str().expect("WorkOS URL")).expect("URL");
    let nonce = to_workos
        .query_pairs()
        .find(|(key, _)| key == "state")
        .expect("state")
        .1
        .into_owned();
    let finished = application
        .clone()
        .oneshot(read_request(
            &format!("/auth/workos/callback?code=stub-code&state={nonce}"),
            &browser,
        ))
        .await
        .expect("callback");
    assert_eq!(finished.status(), StatusCode::SEE_OTHER);
    let landed = url::Url::parse("http://127.0.0.1")
        .and_then(|base| {
            base.join(
                finished.headers()[header::LOCATION]
                    .to_str()
                    .expect("location"),
            )
        })
        .expect("landing");
    assert_eq!(landed.path(), "/sign-in");
    assert_eq!(
        landed
            .query_pairs()
            .find(|(key, _)| key == "returnTo")
            .map(|(_, value)| value.into_owned())
            .as_deref(),
        Some(connect.as_str())
    );
    let session = finished
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter(|value| !value.contains("Max-Age=0"))
        .filter_map(|value| value.split(';').next())
        .collect::<Vec<_>>()
        .join("; ");

    // Back on the connect screen, signed in, with the state as it was sent.
    let consent = application
        .clone()
        .oneshot(read_request(&connect, &session))
        .await
        .expect("consent");
    assert_eq!(consent.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(consent.into_body(), 200_000)
            .await
            .expect("consent body")
            .to_vec(),
    )
    .expect("consent UTF-8");
    assert!(html.contains("Connect Long state agent"), "{html}");
    assert!(
        html.contains(&format!(
            "<input type=hidden name=\"state\" value=\"{state}\">"
        )),
        "the state changed on the way"
    );

    // The attempt, connect screen and all, was used up.
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workos_login_attempts")
            .fetch_one(&pool)
            .await
            .expect("attempts"),
        0,
        "the callback took its attempt"
    );

    drop(application);
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("drop schema");
}

/// A1.10: a sponsored run is created by the same rule as every other start,
/// so the project's run settings reach it (it used to take only the
/// sponsor's account defaults).
#[tokio::test]
async fn a_sponsored_run_gets_the_projects_run_settings() {
    let Some((database_url, administrative_pool)) = integration_pool().await else {
        return;
    };
    let schema = format!("m9_sponsored_defaults_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create sponsored defaults schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run sponsored defaults migrations");
    let temporary = tempfile::tempdir().expect("temporary sponsored defaults root");
    let config = test_config(&database_url, temporary.path());
    let seed = dev_seed(&pool, &config)
        .await
        .expect("seed sponsored defaults fixture");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: LOGIN.to_owned(),
            display_name: "M9 Owner".to_owned(),
            organization_name: None,
            organization_slug: None,
            adopt_actor_id: Some(seed.human_actor_id),
            organization_id: Some(seed.organization_id),
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap sponsored defaults owner");
    let supervisors = SupervisorRegistry::new(&config).expect("sponsored defaults supervisors");
    let state = AppState {
        config: Arc::new(config),
        pool: pool.clone(),
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(16),
        supervisors,
    };
    let application = router(state.clone());
    let cookie = login(&application).await;
    let csrf = csrf_from_cookie(&cookie);

    let created = application
        .clone()
        .oneshot(write_request(
            "POST",
            &format!("/api/v1/projects/{}/external-agents", seed.project_id),
            &cookie,
            &csrf,
            json!({
                "connectionName":"Hermes defaults",
                "displayName":"Hermes defaults teammate",
                "handle":"hermes_defaults",
                "role":"member",
                "scopes":["read","write","events","worker_request"]
            }),
        ))
        .await
        .expect("create connection response");
    assert_eq!(created.status(), StatusCode::OK);
    let created = response_json(created).await;
    let token = created["oneTimeCredential"]["token"]
        .as_str()
        .expect("one-time token")
        .to_owned();
    sqlx::query(
        "UPDATE execution_profiles SET status = 'available', account_state = 'authenticated' WHERE id = $1",
    )
    .bind(seed.execution_profile_id)
    .execute(&pool)
    .await
    .expect("prepare sponsor Execution Profile");
    sqlx::query(
        "UPDATE repositories SET preparation_state = 'ready', prepared_at = now() WHERE id = $1",
    )
    .bind(seed.repository_id)
    .execute(&pool)
    .await
    .expect("prepare sponsored repository");
    // The harness offers one model that can think low or hard; the
    // project asks every run to think hard.
    sqlx::query(
        r#"
        INSERT INTO harness_models (id, organization_id, adapter_kind, model_id, provider_data)
        SELECT gen_random_uuid(), $1, account.adapter_kind, 'model-a',
               '{"id": "model-a", "displayName": "Model A", "isDefault": true,
                 "reasoningLevels": ["low", "high"], "defaultReasoning": "low"}'::jsonb
        FROM execution_profiles profile
        JOIN provider_accounts account ON account.id = profile.provider_account_id
        WHERE profile.id = $2
        "#,
    )
    .bind(seed.organization_id)
    .bind(seed.execution_profile_id)
    .execute(&pool)
    .await
    .expect("a model in the catalog");
    sqlx::query(
        r#"
        INSERT INTO settings (id, organization_id, scope, project_id, key, value)
        VALUES (gen_random_uuid(), $1, 'project', $2, 'run.reasoning', '"high"'::jsonb)
        "#,
    )
    .bind(seed.organization_id)
    .bind(seed.project_id)
    .execute(&pool)
    .await
    .expect("project run setting");

    let session_id = initialize_mcp(&application, &token).await;
    let requested = call_mcp_tool(
        &application,
        &token,
        &session_id,
        "run_request",
        json!({
            "conversationId":seed.thread_id.to_string(),
            "repositoryId":seed.repository_id.to_string(),
            "sponsorActorId":seed.human_actor_id.to_string(),
            "prompt":"Make one bounded sponsored change.",
            "clientRequestId":"defaults-sponsored-run"
        }),
    )
    .await;
    assert_eq!(requested["outcome"], "ok", "{requested}");
    let approval_id = requested["value"]["approvalId"]
        .as_str()
        .expect("approval id")
        .parse::<Uuid>()
        .expect("approval UUID");
    let run_id = approve_sponsorship(
        &application,
        &pool,
        &cookie,
        &csrf,
        "defaults-sponsored-approval",
        approval_id,
    )
    .await;
    let (reasoning, mirrored) = sqlx::query_as::<_, (Option<String>, bool)>(
        r#"
        SELECT run.config->>'reasoning',
               EXISTS (SELECT 1 FROM runs WHERE runs.id = run.id)
        FROM agent_runs run WHERE run.id = $1
        "#,
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .expect("the sponsored run's settings");
    assert_eq!(reasoning.as_deref(), Some("high"));
    assert!(mirrored, "the sponsored run has its run record");

    state.supervisors.shutdown_all().await;
    pool.close().await;
    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("drop sponsored defaults schema");
}
