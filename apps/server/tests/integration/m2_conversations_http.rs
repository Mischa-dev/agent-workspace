use std::{collections::BTreeMap, sync::Arc};

use crate::support::legacy::router;
use agent_workspace_server::{
    AppState,
    bootstrap::{BootstrapCommand, bootstrap_admin},
    config::AppConfig,
    rate_limit::RateLimiters,
    realtime::RealtimeHub,
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
async fn authenticated_conversation_http_flow_is_scoped_idempotent_and_paginated() {
    let Ok(database_url) = std::env::var("AGENT_WORKSPACE_DATABASE_URL") else {
        eprintln!("skipping PostgreSQL integration test: AGENT_WORKSPACE_DATABASE_URL is unset");
        return;
    };
    let administrative_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .expect("connect to PostgreSQL");
    let schema = format!("m2_http_{}", Uuid::now_v7().simple());
    administrative_pool
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create isolated M2 HTTP schema");
    let pool = schema_pool(&database_url, &schema).await;
    // The send path now depends on later migrations (DM visibility, reply
    // requests), so this flow runs against the full schema.
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("apply migrations");
    let bootstrapped = bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: "m2-owner".to_owned(),
            display_name: "M2 Owner".to_owned(),
            organization_name: Some("M2 Organization".to_owned()),
            organization_slug: Some(format!("m2-{}", Uuid::now_v7().simple())),
            adopt_actor_id: None,
            organization_id: None,
        },
        "correct horse battery staple".to_owned(),
    )
    .await
    .expect("bootstrap M2 owner");
    let app = test_app(pool.clone(), &database_url);
    let (cookie, csrf) = login(&app).await;
    let project_response = app
        .clone()
        .oneshot(request(
            "POST",
            &format!(
                "/api/v2/w/{}/ops/space_create",
                bootstrapped.organization_id
            ),
            &write_headers(&cookie, &csrf, Some("m2-project")),
            json!({
                "key": "m2",
                "name": "M2 Conversations",
                // Bare: this flow makes "General" itself.
                "shape": {}
            }),
        ))
        .await
        .expect("create Project");
    assert_eq!(project_response.status(), StatusCode::OK);
    let project_id = uuid_field(&response_json(project_response).await["value"], "id");
    // The page's view of the project, with where it last left you.
    let project = response_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/api/v1/projects/{project_id}"),
                &[("cookie", cookie.as_str())],
                Value::Null,
            ))
            .await
            .expect("read Project"),
    )
    .await;

    let worker_actor_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO actors (id, kind, owner_workspace_id) \
         SELECT $1, 'execution_worker', organization_id FROM projects WHERE id = $2",
    )
    .bind(worker_actor_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .expect("insert Worker Actor");
    sqlx::query(
        r#"
        INSERT INTO project_memberships (
            id, project_id, actor_id, role, display_name, handle
        )
        VALUES ($1, $2, $3, 'worker', 'Execution Worker', 'agent')
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(project_id)
    .bind(worker_actor_id)
    .execute(&pool)
    .await
    .expect("insert Worker membership");

    let missing_csrf = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/v1/projects/{project_id}/channels"),
            &[
                ("origin", "http://127.0.0.1:3100"),
                ("cookie", cookie.as_str()),
                ("idempotency-key", "missing-csrf"),
            ],
            json!({"name": "General"}),
        ))
        .await
        .expect("missing CSRF response");
    assert_eq!(missing_csrf.status(), StatusCode::FORBIDDEN);

    let create_channel_uri = format!("/api/v1/projects/{project_id}/channels");
    let create_channel = app
        .clone()
        .oneshot(request(
            "POST",
            &create_channel_uri,
            &write_headers(&cookie, &csrf, Some("create-general")),
            json!({"name": " General "}),
        ))
        .await
        .expect("create Channel");
    assert_eq!(create_channel.status(), StatusCode::CREATED);
    let channel = response_json(create_channel).await;
    let channel_id = uuid_field(&channel["conversation"], "id");
    assert_eq!(channel["conversation"]["kind"], "channel");
    assert_eq!(channel["conversation"]["name"], "General");

    let channel_replay = app
        .clone()
        .oneshot(request(
            "POST",
            &create_channel_uri,
            &write_headers(&cookie, &csrf, Some("create-general")),
            json!({"name": " General "}),
        ))
        .await
        .expect("replay Channel create");
    assert_eq!(channel_replay.status(), StatusCode::CREATED);
    assert_eq!(
        uuid_field(&response_json(channel_replay).await["conversation"], "id"),
        channel_id
    );
    let channel_mismatch = app
        .clone()
        .oneshot(request(
            "POST",
            &create_channel_uri,
            &write_headers(&cookie, &csrf, Some("create-general")),
            json!({"name": "Different"}),
        ))
        .await
        .expect("mismatched Channel retry");
    assert_eq!(channel_mismatch.status(), StatusCode::CONFLICT);

    let mention_first = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/projects/{project_id}/mentionable-actors?limit=1"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("first mention page");
    assert_eq!(mention_first.status(), StatusCode::OK);
    let mention_first = response_json(mention_first).await;
    assert_eq!(mention_first["actors"].as_array().expect("Actors").len(), 1);
    let mention_cursor = mention_first["nextCursor"]
        .as_str()
        .expect("mention cursor");
    let mention_second = app
        .clone()
        .oneshot(request(
            "GET",
            &format!(
                "/api/v1/projects/{project_id}/mentionable-actors?limit=1&cursor={mention_cursor}"
            ),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("second mention page");
    assert_eq!(mention_second.status(), StatusCode::OK);
    assert_eq!(
        response_json(mention_second).await["actors"]
            .as_array()
            .expect("Actors")
            .len(),
        1
    );

    let message_uri = format!("/api/v1/channels/{channel_id}/messages");
    let first_content = json!({
        "version": 1,
        "nodes": [
            {"type": "text", "text": "Hello "},
            {"type": "mention", "actorId": worker_actor_id}
        ]
    });
    let first_message = app
        .clone()
        .oneshot(request(
            "POST",
            &message_uri,
            &write_headers(&cookie, &csrf, Some("message-one")),
            json!({"content": first_content}),
        ))
        .await
        .expect("send first Message");
    assert_eq!(first_message.status(), StatusCode::CREATED);
    let first_message = response_json(first_message).await;
    let first_message_id = uuid_field(&first_message["message"], "id");
    assert_eq!(
        first_message["message"]["author"]["id"],
        bootstrapped.actor_id.to_string()
    );
    assert_eq!(first_message["message"]["plainText"], "Hello @agent");
    assert_eq!(first_message["entry"]["sequence"], 1);
    assert_eq!(
        first_message["message"]["mentionedActors"]
            .as_array()
            .expect("mentioned Actors")
            .len(),
        1
    );

    let message_replay = app
        .clone()
        .oneshot(request(
            "POST",
            &message_uri,
            &write_headers(&cookie, &csrf, Some("message-one")),
            json!({"content": {
                "version": 1,
                "nodes": [
                    {"type": "text", "text": "Hello "},
                    {"type": "mention", "actorId": worker_actor_id}
                ]
            }}),
        ))
        .await
        .expect("replay Message");
    assert_eq!(message_replay.status(), StatusCode::OK);
    assert_eq!(
        uuid_field(&response_json(message_replay).await["message"], "id"),
        first_message_id
    );
    let spoofed_author = app
        .clone()
        .oneshot(request(
            "POST",
            &message_uri,
            &write_headers(&cookie, &csrf, Some("spoofed-author")),
            json!({
                "authorActorId": worker_actor_id,
                "content": {"version":1,"nodes":[{"type":"text","text":"spoof"}]}
            }),
        ))
        .await
        .expect("spoofed author response");
    assert_eq!(spoofed_author.status(), StatusCode::BAD_REQUEST);

    for (key, text) in [("message-two", "Second"), ("message-three", "Third")] {
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &message_uri,
                &write_headers(&cookie, &csrf, Some(key)),
                json!({"content": {"version":1,"nodes":[{"type":"text","text":text}]}}),
            ))
            .await
            .expect("send paginated Message");
        assert_eq!(response.status(), StatusCode::CREATED);
    }

    let first_page = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/conversations/{channel_id}/timeline?limit=2"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("read first timeline page");
    assert_eq!(first_page.status(), StatusCode::OK);
    let first_page = response_json(first_page).await;
    assert_eq!(entry_sequences(&first_page), vec![2, 3]);
    assert_eq!(first_page["highestSequence"], 3);
    let timeline_cursor = first_page["nextCursor"].as_str().expect("timeline cursor");
    let second_page = app
        .clone()
        .oneshot(request(
            "GET",
            &format!(
                "/api/v1/conversations/{channel_id}/timeline?limit=2&cursor={timeline_cursor}"
            ),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("read older timeline page");
    assert_eq!(second_page.status(), StatusCode::OK);
    let second_page = response_json(second_page).await;
    assert_eq!(entry_sequences(&second_page), vec![1]);
    assert!(second_page["nextCursor"].is_null());

    let mark_read_uri = "/api/v2/ops/conversation_mark_read";
    let seen = app
        .clone()
        .oneshot(request(
            "POST",
            mark_read_uri,
            &write_headers(&cookie, &csrf, Some("seen-three")),
            json!({"conversationId": channel_id, "upToSequence": 3}),
        ))
        .await
        .expect("mark seen");
    assert_eq!(seen.status(), StatusCode::OK);
    let seen = response_json(seen).await;
    assert_eq!(seen["value"]["lastReadSequence"], 3, "{seen}");
    // A mark behind the current one leaves it where it stands.
    let stale_seen = app
        .clone()
        .oneshot(request(
            "POST",
            mark_read_uri,
            &write_headers(&cookie, &csrf, Some("seen-one")),
            json!({"conversationId": channel_id, "upToSequence": 1}),
        ))
        .await
        .expect("stale mark seen");
    assert_eq!(stale_seen.status(), StatusCode::OK);
    assert_eq!(
        response_json(stale_seen).await["value"]["lastReadSequence"],
        3
    );

    let create_thread_uri = format!("/api/v1/channels/{channel_id}/threads");
    let thread = app
        .clone()
        .oneshot(request(
            "POST",
            &create_thread_uri,
            &write_headers(&cookie, &csrf, Some("thread-one")),
            json!({"name": "Focused work", "originMessageId": first_message_id}),
        ))
        .await
        .expect("create Thread");
    assert_eq!(thread.status(), StatusCode::CREATED);
    let thread = response_json(thread).await;
    let thread_id = uuid_field(&thread["conversation"], "id");
    assert_eq!(
        thread["conversation"]["parentChannelId"],
        channel_id.to_string()
    );
    assert_eq!(
        thread["conversation"]["originMessageId"],
        first_message_id.to_string()
    );

    // A later-created empty Thread must not outrank an older Thread whose
    // newest durable Conversation entry is more recent. Message append does
    // not mutate conversations.updated_at, so this catches stale ordering.
    let later_empty_thread = app
        .clone()
        .oneshot(request(
            "POST",
            &create_thread_uri,
            &write_headers(&cookie, &csrf, Some("thread-two-empty")),
            json!({"name": "Later empty work"}),
        ))
        .await
        .expect("create later empty Thread");
    assert_eq!(later_empty_thread.status(), StatusCode::CREATED);
    let later_empty_thread_id = uuid_field(
        &response_json(later_empty_thread).await["conversation"],
        "id",
    );
    let thread_message = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/v1/threads/{thread_id}/messages"),
            &write_headers(&cookie, &csrf, Some("thread-activity-message")),
            json!({"content":{"version":1,"nodes":[{"type":"text","text":"Latest durable activity"}]}}),
        ))
        .await
        .expect("append durable Thread activity");
    assert_eq!(thread_message.status(), StatusCode::CREATED);
    let thread_seen = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/v2/ops/conversation_mark_read",
            &write_headers(&cookie, &csrf, Some("thread-seen")),
            json!({"conversationId": thread_id, "upToSequence": 1}),
        ))
        .await
        .expect("mark durable Thread activity seen");
    assert_eq!(thread_seen.status(), StatusCode::OK);

    let run_uri = format!("/api/v1/threads/{thread_id}/agent-runs");
    for (index, rejected_prompt) in ["unsafe\u{0000}prompt".to_owned(), "🙂".repeat(20_001)]
        .into_iter()
        .enumerate()
    {
        let idempotency_key = format!("invalid-run-prompt-{index}");
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &run_uri,
                &write_headers(&cookie, &csrf, Some(&idempotency_key)),
                json!({"prompt": rejected_prompt}),
            ))
            .await
            .expect("reject invalid hosted prompt");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let spoofed_run_author = app
        .clone()
        .oneshot(request(
            "POST",
            &run_uri,
            &write_headers(&cookie, &csrf, Some("spoofed-run-author")),
            json!({
                "prompt": "valid prompt",
                "authorActorId": worker_actor_id
            }),
        ))
        .await
        .expect("reject hosted prompt authorship");
    assert_eq!(spoofed_run_author.status(), StatusCode::BAD_REQUEST);
    let exact_scalar_boundary = app
        .clone()
        .oneshot(request(
            "POST",
            &run_uri,
            &write_headers(&cookie, &csrf, Some("exact-run-prompt-boundary")),
            json!({"prompt": "🙂".repeat(20_000)}),
        ))
        .await
        .expect("accept hosted prompt scalar boundary");
    assert_eq!(
        exact_scalar_boundary.status(),
        StatusCode::CONFLICT,
        "the exact Message boundary must pass validation and reach repository selection"
    );

    let sidebar = app
        .clone()
        .oneshot(request(
            "GET",
            &format!(
                "/api/v1/projects/{project_id}/conversation-sidebar?selectedChannelId={channel_id}"
            ),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("read Conversation sidebar");
    let sidebar_status = sidebar.status();
    let sidebar = response_json(sidebar).await;
    assert_eq!(
        sidebar_status,
        StatusCode::OK,
        "sidebar response: {sidebar}"
    );
    assert_eq!(sidebar["channels"][0]["id"], channel_id.to_string());
    assert_eq!(
        sidebar["channels"][0]["threads"][0]["id"],
        thread_id.to_string()
    );
    assert_eq!(
        sidebar["channels"][0]["threads"][1]["id"],
        later_empty_thread_id.to_string()
    );
    assert_eq!(
        sidebar["channels"][0]["threads"][0]["attention"]["label"],
        "Seen"
    );

    let archived = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/v2/ops/conversation_update",
            &write_headers(&cookie, &csrf, Some("archived-parent-run")),
            json!({"conversationId": thread_id, "archived": true, "expectedVersion": 1}),
        ))
        .await
        .expect("archive Thread");
    assert_eq!(archived.status(), StatusCode::OK);
    let archived = response_json(archived).await;
    assert_eq!(archived["value"]["version"], 2, "{archived}");
    assert_eq!(archived["value"]["archived"], true, "{archived}");

    let hidden_archive = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/conversations/{thread_id}/timeline"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("hidden archived Thread");
    assert_eq!(hidden_archive.status(), StatusCode::NOT_FOUND);
    let archived_history = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/conversations/{thread_id}/timeline?includeArchived=true"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("archived Thread history");
    if archived_history.status() != StatusCode::OK {
        panic!(
            "archived Thread history failed: {}",
            response_json(archived_history).await
        );
    }

    let scalar_boundary_message = app
        .clone()
        .oneshot(request(
            "POST",
            &message_uri,
            &write_headers(&cookie, &csrf, Some("message-unicode-scalar-boundary")),
            json!({
                "content": {
                    "version": 1,
                    "nodes": [{"type": "text", "text": "🙂".repeat(20_000)}]
                }
            }),
        ))
        .await
        .expect("send exact Unicode scalar boundary Message");
    assert_eq!(scalar_boundary_message.status(), StatusCode::CREATED);

    let preserved_child = app
        .clone()
        .oneshot(request(
            "POST",
            &create_thread_uri,
            &write_headers(&cookie, &csrf, Some("thread-preserved-with-parent")),
            json!({"name": "Preserved child history"}),
        ))
        .await
        .expect("create child Thread before parent archive");
    assert_eq!(preserved_child.status(), StatusCode::CREATED);
    let preserved_child_id =
        uuid_field(&response_json(preserved_child).await["conversation"], "id");
    let remember_child = app
        .clone()
        .oneshot(request(
            "PUT",
            &format!("/api/v1/projects/{project_id}/navigation"),
            &write_headers(&cookie, &csrf, None),
            json!({
                "location": {
                    "kind": "thread",
                    "conversationId": preserved_child_id
                },
                "expectedVersion": project["navigation"]["version"]
            }),
        ))
        .await
        .expect("remember child Thread navigation");
    assert_eq!(remember_child.status(), StatusCode::OK);
    let archive_channel = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/v2/ops/conversation_update",
            &write_headers(&cookie, &csrf, Some("archive-parent-channel")),
            json!({"conversationId": channel_id, "archived": true, "expectedVersion": 1}),
        ))
        .await
        .expect("archive parent Channel");
    assert_eq!(archive_channel.status(), StatusCode::OK);

    let projects_after_parent_archive = app
        .clone()
        .oneshot(request(
            "GET",
            "/api/v1/projects",
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("list Projects after parent Channel archive");
    assert_eq!(projects_after_parent_archive.status(), StatusCode::OK);
    let projects_after_parent_archive = response_json(projects_after_parent_archive).await;
    let listed_project = projects_after_parent_archive["projects"]
        .as_array()
        .expect("Projects")
        .iter()
        .find(|listed| listed["id"] == project_id.to_string())
        .expect("listed Project");
    assert_eq!(
        listed_project["navigation"]["location"]["kind"],
        "project_overview"
    );
    assert!(
        listed_project["navigation"]["location"]
            .get("conversationId")
            .is_none(),
        "an active child of an archived parent cannot remain the remembered route"
    );

    let archived_sidebar = app
        .clone()
        .oneshot(request(
            "GET",
            &format!(
                "/api/v1/projects/{project_id}/conversation-sidebar?includeArchived=true&expandedChannelId={channel_id}"
            ),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("read archived Conversation projection");
    assert_eq!(archived_sidebar.status(), StatusCode::OK);
    let archived_sidebar = response_json(archived_sidebar).await;
    let archived_channel = archived_sidebar["channels"]
        .as_array()
        .expect("archived Channels")
        .iter()
        .find(|channel| channel["id"] == channel_id.to_string())
        .expect("archived parent Channel");
    let preserved_child = archived_channel["threads"]
        .as_array()
        .expect("archived child Threads")
        .iter()
        .find(|thread| thread["id"] == preserved_child_id.to_string())
        .expect("active child retained under archived parent");
    assert!(preserved_child["archivedAt"].is_null());
    assert!(preserved_child["parentArchivedAt"].is_string());

    let child_hidden = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/conversations/{preserved_child_id}/timeline"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("hide child of archived parent from active timeline");
    assert_eq!(child_hidden.status(), StatusCode::NOT_FOUND);
    let child_history = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/api/v1/conversations/{preserved_child_id}/timeline?includeArchived=true"),
            &[("cookie", cookie.as_str())],
            Value::Null,
        ))
        .await
        .expect("read child history through archived parent");
    assert_eq!(child_history.status(), StatusCode::OK);

    let runs_before = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_runs")
        .fetch_one(&pool)
        .await
        .expect("count runs before archived-parent mutation");
    let rejected_run = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/v1/threads/{preserved_child_id}/agent-runs"),
            &write_headers(&cookie, &csrf, Some("archived-parent-run")),
            json!({"prompt": "must remain read-only"}),
        ))
        .await
        .expect("reject run under archived parent");
    assert_eq!(rejected_run.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM agent_runs")
            .fetch_one(&pool)
            .await
            .expect("count runs after archived-parent mutation"),
        runs_before,
        "archived parent rejection must have no durable run side effects"
    );

    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM messages WHERE conversation_id = $1")
            .bind(channel_id)
            .fetch_one(&pool)
            .await
            .expect("count idempotent Messages"),
        4
    );
    let notice_counts = sqlx::query_as::<_, (String, i64)>(&format!(
        r#"
        SELECT event_type, count(*)
        FROM {n} notice
        WHERE project_id = $1
        GROUP BY event_type
        "#,
        n = crate::support::NOTICES
    ))
    .bind(project_id)
    .fetch_all(&pool)
    .await
    .expect("count typed transactional events")
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    assert_eq!(notice_counts.get("conversation.created"), Some(&4));
    assert_eq!(notice_counts.get("message.created"), Some(&5));
    assert_eq!(notice_counts.get("conversation.archived"), Some(&2));
    assert!(
        notice_counts
            .get("conversation.read")
            .is_some_and(|count| *count >= 2),
        "each independently advanced read cursor emits a durable invalidation"
    );

    // Restore is offered on the archived channel, but not on its archived
    // thread until the channel is back.
    let capabilities = |conversation_id: Uuid| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let response = app
                .oneshot(request(
                    "GET",
                    &format!(
                        "/api/v1/conversations/{conversation_id}/timeline?includeArchived=true"
                    ),
                    &[("cookie", cookie.as_str())],
                    Value::Null,
                ))
                .await
                .expect("read archived Conversation");
            assert_eq!(response.status(), StatusCode::OK);
            response_json(response).await["capabilities"].clone()
        }
    };
    let channel_capabilities = capabilities(channel_id).await;
    assert_eq!(channel_capabilities["restore"], true);
    assert_eq!(channel_capabilities["archive"], false);
    assert_eq!(capabilities(thread_id).await["restore"], false);

    // Undo for archive: a thread can't come back while its channel is
    // archived, a stale version is refused, and the channel itself restores.
    let restore = |conversation: Uuid, version: i64| {
        let app = app.clone();
        let key = Uuid::now_v7().to_string();
        let (cookie, csrf) = (cookie.clone(), csrf.clone());
        async move {
            let headers = write_headers(&cookie, &csrf, Some(&key));
            app.oneshot(request(
                "POST",
                "/api/v2/ops/conversation_update",
                &headers,
                json!({"conversationId": conversation, "archived": false, "expectedVersion": version}),
            ))
            .await
            .expect("restore Conversation")
        }
    };
    assert_eq!(restore(thread_id, 2).await.status(), StatusCode::CONFLICT);
    assert_eq!(restore(channel_id, 1).await.status(), StatusCode::CONFLICT);
    let restored = restore(channel_id, 2).await;
    assert_eq!(restored.status(), StatusCode::OK);
    let restored = response_json(restored).await;
    assert_eq!(restored["value"]["archived"], false, "{restored}");
    assert_eq!(restored["value"]["version"], 3, "{restored}");
    let channel_capabilities = capabilities(channel_id).await;
    assert_eq!(channel_capabilities["restore"], false);
    assert_eq!(channel_capabilities["archive"], true);
    assert_eq!(capabilities(thread_id).await["restore"], true);

    agent_workspace_server::test_support::drop_schema(&administrative_pool, &schema)
        .await
        .expect("drop isolated M2 HTTP schema");
}

async fn login(app: &axum::Router) -> (String, String) {
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/v1/auth/login",
            &[("origin", "http://127.0.0.1:3100")],
            json!({
                "loginName": "m2-owner",
                "password": "correct horse battery staple"
            }),
        ))
        .await
        .expect("login response");
    assert_eq!(response.status(), StatusCode::OK);
    let cookies = response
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
        .collect::<Vec<_>>();
    let csrf = cookies
        .iter()
        .find_map(|cookie| cookie.strip_prefix("agent_workspace_csrf="))
        .expect("CSRF cookie")
        .to_owned();
    let cookie = cookies.join("; ");
    let _ = response_json(response).await;
    (cookie, csrf)
}

fn entry_sequences(response: &Value) -> Vec<i64> {
    response["entries"]
        .as_array()
        .expect("timeline entries")
        .iter()
        .map(|entry| entry["sequence"].as_i64().expect("entry sequence"))
        .collect()
}

fn uuid_field(value: &Value, field: &str) -> Uuid {
    Uuid::parse_str(value[field].as_str().expect("UUID field")).expect("valid UUID")
}

fn test_app(pool: PgPool, database_url: &str) -> axum::Router {
    let values = BTreeMap::from([(
        "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
        database_url.to_owned(),
    )]);
    let config = AppConfig::from_values(&values).expect("test configuration");
    let supervisors = agent_workspace_server::provider::SupervisorRegistry::new(&config)
        .expect("test supervisor registry");
    router(AppState {
        config: Arc::new(config),
        pool,
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(32),
        supervisors,
    })
}

fn write_headers<'a>(
    cookie: &'a str,
    csrf: &'a str,
    idempotency_key: Option<&'a str>,
) -> Vec<(&'static str, &'a str)> {
    let mut headers = vec![
        ("origin", "http://127.0.0.1:3100"),
        ("cookie", cookie),
        ("x-csrf-token", csrf),
    ];
    if let Some(key) = idempotency_key {
        headers.push(("idempotency-key", key));
    }
    headers
}

fn request(method: &str, uri: &str, headers: &[(&str, &str)], body: Value) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body).expect("serialize request body"))
    };
    builder.body(body).expect("build request")
}

async fn response_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(
        &to_bytes(response.into_body(), 1_000_000)
            .await
            .expect("read response body"),
    )
    .expect("parse response JSON")
}

async fn schema_pool(database_url: &str, schema: &str) -> PgPool {
    let schema = Arc::new(schema.to_owned());
    PgPoolOptions::new()
        .max_connections(8)
        .after_connect(move |connection, _metadata| {
            let schema = Arc::clone(&schema);
            Box::pin(async move {
                sqlx::query("SELECT set_config('search_path', $1, false)")
                    .bind(schema.as_str())
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect(database_url)
        .await
        .expect("connect schema-scoped M2 HTTP pool")
}

/// K4.11: a private channel is seen by its members only, even by others in
/// its project: not in the list, the timeline, search or the mention list.
/// Adding someone gives them access, a thread under it follows it, and
/// removing an agent withdraws its reply requests there.
#[tokio::test]
async fn private_channel() {
    use super::support::{
        app::{send, tool},
        world::WorldBuilder,
    };

    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("ana", "member")
        .person("ben", "member")
        .agent("mara", "member")
        .build("private_channel")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let project = world.project("WORK").to_owned();
    let (ana, ben, mara) = (
        &world.people["ana"],
        &world.people["ben"],
        &world.agents["mara"],
    );
    let (status, created) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!("/api/v1/projects/{project}/channels"),
            Some("private-channel"),
            json!({"name": "hush", "private": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let channel = created["conversation"]["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    let word = format!("hushword{}", Uuid::now_v7().simple());
    let (status, sent) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!("/api/v1/conversations/{channel}/messages"),
            Some("private-channel-message"),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": word}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let message = sent["message"]["id"].as_str().expect("message").to_owned();
    let (status, thread) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/threads"),
            Some("private-channel-thread"),
            json!({"originMessageId": message}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{thread}");
    let thread = thread["conversation"]["id"]
        .as_str()
        .expect("thread")
        .to_owned();

    let channels = format!("/api/v1/projects/{project}/channels");
    let sidebar = format!("/api/v1/projects/{project}/conversation-sidebar");
    let search = format!("/api/v1/search?q={word}");
    let sees = |browser: &super::support::app::Browser| {
        let requests = [
            ("list", browser.request("GET", &channels, None, Value::Null)),
            (
                "sidebar",
                browser.request("GET", &sidebar, None, Value::Null),
            ),
            ("search", browser.request("GET", &search, None, Value::Null)),
        ];
        let timelines = [&channel, &thread].map(|id| {
            browser.request(
                "GET",
                &format!("/api/v1/conversations/{id}/timeline"),
                None,
                Value::Null,
            )
        });
        let app = world.app.clone();
        let (channel, word) = (channel.clone(), word.clone());
        async move {
            let mut seen = Vec::new();
            for (what, request) in requests {
                let (_, body) = send(&app, request).await;
                let body = body.to_string();
                if body.contains(&channel) || body.contains(&word) {
                    seen.push(what);
                }
            }
            for (what, request) in ["channel", "thread"].into_iter().zip(timelines) {
                if send(&app, request).await.0.is_success() {
                    seen.push(what);
                }
            }
            seen
        }
    };
    assert_eq!(
        sees(&ana.browser).await,
        ["list", "sidebar", "search", "channel", "thread"]
    );
    assert!(sees(&ben.browser).await.is_empty(), "ben isn't in it");
    let read = tool(
        &world.app,
        &mara.token,
        &mara.session,
        "conversation_get",
        json!({"conversationId": channel}),
    )
    .await;
    assert!(!read.to_string().contains(&word), "{read}");

    // Added, ben sees it all, the thread too.
    let (status, added) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!("/api/v1/conversations/{channel}/members"),
            None,
            json!({"actorId": ben.actor}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(
        sees(&ben.browser).await,
        ["list", "sidebar", "search", "channel", "thread"]
    );
    let events = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT count(*) FROM {n} notice WHERE event_type = 'conversation.member.added' AND conversation_id = $1",
        n = crate::support::NOTICES
    ))
    .bind(channel.parse::<Uuid>().expect("channel id"))
    .fetch_one(pool)
    .await
    .expect("member events");
    assert_eq!(events, 1);

    // An agent added reads it; mara then leaves through the tools and reads
    // nothing more; removing ben takes it all away from him again.
    let (status, added) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!("/api/v1/conversations/{channel}/members"),
            None,
            json!({"actorId": mara.actor}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let read = tool(
        &world.app,
        &mara.token,
        &mara.session,
        "conversation_get",
        json!({"conversationId": thread}),
    )
    .await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let left = tool(
        &world.app,
        &mara.token,
        &mara.session,
        "conversation_members_update",
        json!({"conversationId": channel, "remove": [mara.actor.to_string()]}),
    )
    .await;
    assert_eq!(left["outcome"], "ok", "{left}");
    // It answers with the channel's own address, not a direct message's.
    let address = left["value"]["url"].as_str().unwrap_or_default();
    assert!(address.ends_with(&format!("/chat/{channel}")), "{left}");
    let read = tool(
        &world.app,
        &mara.token,
        &mara.session,
        "conversation_get",
        json!({"conversationId": channel}),
    )
    .await;
    assert!(!read.to_string().contains(&word), "{read}");
    let (status, removed) = send(
        &world.app,
        ana.browser.request(
            "POST",
            &format!(
                "/api/v1/conversations/{channel}/members/{}/remove",
                ben.actor
            ),
            None,
            Value::Null,
        ),
    )
    .await;
    assert!(status.is_success(), "{status} {removed}");
    assert!(sees(&ben.browser).await.is_empty(), "ben was removed");
    world.finish().await;
}
