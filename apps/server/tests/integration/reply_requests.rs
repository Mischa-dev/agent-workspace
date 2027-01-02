use std::{collections::BTreeMap, sync::Arc};

use crate::support::legacy::router;
use agent_workspace_server::{
    AppState,
    bootstrap::{BootstrapCommand, bootstrap_admin},
    config::AppConfig,
    mcp::MCP_PATH,
    provider::SupervisorRegistry,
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

const PASSWORD: &str = "correct horse battery staple";

#[tokio::test]
async fn expired_claims_cannot_post_or_renew_and_reply_modes_cannot_replay_each_other() {
    let Some(Fixture {
        pool,
        app,
        owner,
        space,
        ..
    }) = fixture("reply_lease_hash").await
    else {
        return;
    };
    let agent = owner.add_agent(&app, &space, "Mara", "mara").await;
    let session = agent.connect(&app).await;
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({"actorId": agent.actor_id}),
        )
        .await;
    let conversation = dm["conversation"]["id"].as_str().expect("DM");
    owner.say(&app, conversation, "ask", "Please answer").await;
    let request = only_request(&session, &app).await;
    let claim = session
        .tool(
            &app,
            "reply_claim",
            json!({"requestId": request["requestId"]}),
        )
        .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let generation = claim["value"]["request"]["generation"].clone();
    sqlx::query("UPDATE reply_requests SET lease_expires_at = now() - interval '1 minute' WHERE id = $1::uuid")
        .bind(request["requestId"].as_str().expect("request"))
        .execute(&pool).await.expect("expire without sweeping status");
    let progress = session.tool(&app, "reply_progress_report", json!({
        "requestId": request["requestId"], "generation": generation, "status": "Still working"
    })).await;
    assert_eq!(
        progress["outcome"], "conflict",
        "expired progress cannot restore a lease: {progress}"
    );
    for final_reply in [false, true] {
        let late = session.tool(&app, "reply_send", json!({
            "requestId": request["requestId"], "generation": generation,
            "text": "Too late", "final": final_reply, "clientRequestId": format!("late-{final_reply}")
        })).await;
        assert_eq!(late["outcome"], "conflict", "{late}");
    }
    assert_eq!(
        agent_messages(&pool, conversation).await,
        0,
        "a refused reply rolls back its message"
    );
    sqlx::query("UPDATE reply_requests SET lease_expires_at = now() + interval '10 minutes' WHERE id = $1::uuid")
        .bind(request["requestId"].as_str().expect("request"))
        .execute(&pool).await.expect("restore a current lease");
    let interim_args = json!({
        "requestId": request["requestId"], "generation": generation,
        "text": "Working", "final": false, "clientRequestId": "mode-key"
    });
    let interim = session.tool(&app, "reply_send", interim_args.clone()).await;
    assert_eq!(interim["outcome"], "ok", "{interim}");
    let mut final_args = interim_args.clone();
    final_args["final"] = json!(true);
    let changed = session.tool(&app, "reply_send", final_args).await;
    assert_eq!(
        changed["outcome"], "conflict",
        "changing final is not the same request: {changed}"
    );
    let replayed = session.tool(&app, "reply_send", interim_args).await;
    assert_eq!(replayed["outcome"], "ok", "{replayed}");
    assert_eq!(agent_messages(&pool, conversation).await, 1);
}

/// The rules for who answers: a DM asks for a required reply that can only be
/// answered once; group messages ask everyone optionally; agent back-and-forth
/// stops when the turn allowance runs out until a person says Continue.
#[tokio::test]
async fn agents_are_asked_claim_and_answer_exactly_once() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("replies").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;

    // DM: a required request, answered exactly once.
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "dm-1", "Mara, are you there?")
        .await;
    owner
        .say(&app, &dm_id, "dm-2", "Also: what's the plan today?")
        .await;
    let inbox = mara_mcp.tool(&app, "inbox_list", json!({})).await;
    let requests = inbox["value"]["requests"].as_array().expect("requests");
    // AWD-338: a newer message never cancels the first; it follows it, and
    // one answer closes both.
    assert_eq!(requests.len(), 2, "{inbox}");
    let first_asked = requests
        .iter()
        .find(|request| request["followsRequestId"].is_null())
        .expect("the first request");
    let follow_up = requests
        .iter()
        .find(|request| !request["followsRequestId"].is_null())
        .expect("the follow-up");
    assert_eq!(follow_up["followsRequestId"], first_asked["requestId"]);
    assert_eq!(first_asked["required"], true);
    let request_id = first_asked["requestId"].as_str().expect("id").to_owned();
    let follow_up_id = follow_up["requestId"].as_str().expect("id").to_owned();

    let passed = mara_mcp
        .tool(&app, "reply_pass", json!({ "requestId": request_id }))
        .await;
    assert_eq!(passed["outcome"], "conflict", "a DM can't be passed");

    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": request_id }))
        .await;
    assert_eq!(claim["outcome"], "ok");
    let generation = claim["value"]["request"]["generation"]
        .as_i64()
        .expect("generation");
    assert_eq!(
        claim["value"]["recentMessages"]
            .as_array()
            .expect("context")
            .len(),
        2
    );
    let renewed = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": request_id }))
        .await;
    assert_eq!(
        renewed["value"]["request"]["generation"].as_i64(),
        Some(generation)
    );

    let first = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "Here. Plan: ship DMs." }),
        )
        .await;
    assert_eq!(first["outcome"], "ok");
    let second = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "A different answer", "clientRequestId": "another-key" }),
        )
        .await;
    assert_eq!(second["outcome"], "conflict", "only one reply per request");
    assert_eq!(agent_messages(&pool, &dm_id).await, 1);
    assert_eq!(
        request_status(&pool, &follow_up_id).await,
        "replied",
        "her answer closed the follow-up too"
    );

    // Group: a person's message asks everyone; passes post nothing; an
    // agent's reply asks only who it names.
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("group-1"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    owner
        .say(&app, &group_id, "group-1-msg", "Thoughts, anyone?")
        .await;
    let rook_request = only_request(&rook_mcp, &app).await;
    assert_eq!(rook_request["required"], false);
    let passed = rook_mcp
        .tool(
            &app,
            "reply_pass",
            json!({ "requestId": rook_request["requestId"] }),
        )
        .await;
    assert_eq!(passed["outcome"], "ok");
    answer(
        &mara_mcp,
        &app,
        "@rook I think we should start with the inbox.",
    )
    .await;
    let rook_request = only_request(&rook_mcp, &app).await;
    assert_eq!(
        rook_request["messageAuthor"], "Mara",
        "Mara's reply asks Rook, whom it names"
    );

    // With one turn left, Rook's reply uses it up and Mara is not asked.
    sqlx::query("UPDATE conversations SET agent_turns_remaining = 1 WHERE id = $1::uuid")
        .bind(&group_id)
        .execute(&pool)
        .await
        .expect("shrink allowance");
    answer(&rook_mcp, &app, "@mara Agreed, inbox first.").await;
    assert_eq!(inbox_len(&mara_mcp, &app).await, 0, "allowance used up");
    let (status, timeline) = owner
        .call(
            &app,
            "GET",
            &format!("/api/v1/conversations/{group_id}/timeline"),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(timeline["agentTurnsRemaining"], 0);
    // Why Mara wasn't asked about Rook's reply: the allowance, read while
    // that reply is still the newest thing said.
    let rook_reply = timeline["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .rev()
        .find_map(|entry| entry["message"]["id"].as_str())
        .expect("rook's reply")
        .to_owned();
    let (status, why) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_reason_get",
            None,
            json!({"agent": mara.actor_id, "conversationId": group_id, "messageId": rook_reply}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    assert_eq!(why["value"]["skipped"], "chain_limit", "{why}");

    let (status, _) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/conversation_continue",
            Some(&Uuid::now_v7().to_string()),
            json!({"conversationId": group_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let mara_request = only_request(&mara_mcp, &app).await;
    assert_eq!(
        mara_request["messageAuthor"], "Rook",
        "Continue asks Mara about Rook's reply"
    );

    // A second Continue (a double click, or a retry) keeps that request:
    // asking about the same message never supersedes its own request.
    let (status, _) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/conversation_continue",
            Some(&Uuid::now_v7().to_string()),
            json!({"conversationId": group_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let still = only_request(&mara_mcp, &app).await;
    assert_eq!(still["requestId"], mara_request["requestId"], "{still}");
    assert_eq!(still["status"], "pending", "{still}");

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// A2.15: what an agent does because someone asked is recorded as asked by
/// them. Answering a reply request is made for the request's asker; any
/// other call says who asked by naming the request in `context`, and a
/// request that isn't the agent's names nobody.
#[tokio::test]
async fn what_an_agent_does_for_someone_is_recorded_as_asked_by_them() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("asked_by").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "asked-1", "Mara, please look")
        .await;
    let owner_id = sqlx::query_scalar::<_, Uuid>(
        "SELECT author_actor_id FROM messages WHERE conversation_id = $1::uuid LIMIT 1",
    )
    .bind(&dm_id)
    .fetch_one(&pool)
    .await
    .expect("owner");
    let mara_id = Uuid::parse_str(&mara.actor_id).expect("mara");
    let asked_by = async |pool: &PgPool| -> i64 {
        sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT count(*) FROM events \
                     WHERE actor_account_id = $1 AND requested_by_account_id = $2) \
                  + (SELECT count(*) FROM event_staging \
                     WHERE actor_account_id = $1 AND requested_by_account_id = $2)",
        )
        .bind(mara_id)
        .bind(owner_id)
        .fetch_one(pool)
        .await
        .expect("asked-by events")
    };

    let request = only_request(&mara_mcp, &app).await;
    let request_id = request["requestId"].as_str().expect("id").to_owned();
    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": request_id }))
        .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let generation = claim["value"]["request"]["generation"]
        .as_i64()
        .expect("generation");
    let before_reply = asked_by(&pool).await;
    let sent = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "On it." }),
        )
        .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let after_reply = asked_by(&pool).await;
    assert!(
        after_reply > before_reply,
        "the reply is made for its asker"
    );

    // Another call says who asked by naming the request.
    let unasked = mara_mcp
        .tool(
            &app,
            "message_send",
            json!({ "conversationId": dm_id, "text": "A note of my own", "clientRequestId": "own-1" }),
        )
        .await;
    assert_eq!(unasked["outcome"], "ok", "{unasked}");
    assert_eq!(asked_by(&pool).await, after_reply, "nobody asked for this");
    let asked = mara_mcp
        .tool(
            &app,
            "message_send",
            json!({
                "conversationId": dm_id,
                "text": "Done, as you asked",
                "clientRequestId": "asked-2",
                "context": { "replyRequestId": request_id },
            }),
        )
        .await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    assert!(asked_by(&pool).await > after_reply, "recorded as asked");

    // A request addressed to another agent, an unknown one, or two names
    // at once name nobody: the call is refused, not run unattributed.
    for context in [
        json!({ "replyRequestId": Uuid::now_v7() }),
        json!({ "replyRequestId": request_id, "runId": Uuid::now_v7() }),
        json!({ "somethingElse": true }),
    ] {
        let refused = rook_mcp
            .tool(
                &app,
                "message_send",
                json!({ "conversationId": dm_id, "text": "x", "context": context }),
            )
            .await;
        assert_eq!(
            refused["outcome"], "invalid_request",
            "{context}: {refused}"
        );
    }
    let borrowed = rook_mcp
        .tool(
            &app,
            "follow_list",
            json!({ "context": { "replyRequestId": request_id } }),
        )
        .await;
    assert_eq!(
        borrowed["outcome"], "invalid_request",
        "another agent's request names nobody: {borrowed}"
    );

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// An agent taken out of a group can't see it any more, so every open
/// request it had there (pending, claimed, expired or released, in the group
/// and its threads) is withdrawn and none can be answered or retried. A
/// request left open for an agent who can't see the conversation (as an older
/// server left them) can't be retried either: it would sit pending forever.
#[tokio::test]
async fn requests_of_agents_removed_from_a_group_are_withdrawn() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("withdrawn").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("withdraw-group"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();

    // Rook releases his first request, a person retries it (Rook can still
    // see the group, so that works), and Rook releases it again.
    owner
        .say(&app, &group_id, "withdraw-1", "First question")
        .await;
    let rook_first = only_request(&rook_mcp, &app).await["requestId"].clone();
    let released = rook_mcp
        .tool(
            &app,
            "reply_release",
            json!({ "requestId": rook_first, "reason": "Busy" }),
        )
        .await;
    assert_eq!(released["outcome"], "ok", "{released}");
    let rook_first = rook_first.as_str().expect("request").to_owned();
    let (status, retried) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": rook_first}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    let released = rook_mcp
        .tool(
            &app,
            "reply_release",
            json!({ "requestId": rook_first, "reason": "Still busy" }),
        )
        .await;
    assert_eq!(released["outcome"], "ok", "{released}");

    // Mara claims hers.
    let mara_first = only_request(&mara_mcp, &app).await["requestId"].clone();
    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": mara_first }))
        .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let generation = claim["value"]["request"]["generation"].clone();
    let mara_first = mara_first.as_str().expect("request").to_owned();

    // A second message asks both again; Rook's lease lapses on that one.
    owner
        .say(&app, &group_id, "withdraw-2", "Second question")
        .await;
    let rook_second = request_id(&pool, &group_id, &rook.actor_id, "pending").await;
    sqlx::query(
        "UPDATE reply_requests SET status = 'expired', reason = 'Lapsed.' WHERE id = $1::uuid",
    )
    .bind(&rook_second)
    .execute(&pool)
    .await
    .expect("lapse a claim");
    let mara_second = request_id(&pool, &group_id, &mara.actor_id, "pending").await;

    // And a thread under the group asks both too.
    let (status, thread) = owner
        .call(
            &app,
            "POST",
            &format!("/api/v1/conversations/{group_id}/threads"),
            Some("withdraw-thread"),
            json!({ "name": "Side topic" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{thread}");
    let thread_id = thread["conversation"]["id"]
        .as_str()
        .expect("thread")
        .to_owned();
    owner
        .say(&app, &thread_id, "withdraw-3", "A side question")
        .await;
    let mara_thread = request_id(&pool, &thread_id, &mara.actor_id, "pending").await;
    let rook_thread = request_id(&pool, &thread_id, &rook.actor_id, "pending").await;
    assert_eq!(
        statuses(&pool, &[&mara_first, &mara_second, &mara_thread]).await,
        ["claimed", "pending", "pending"]
    );
    assert_eq!(
        statuses(&pool, &[&rook_first, &rook_second, &rook_thread]).await,
        ["released", "expired", "pending"]
    );

    // Taking Mara out withdraws hers, in the group and the thread, and
    // nobody else's.
    let (status, members) = owner
        .call(
            &app,
            "POST",
            &format!(
                "/api/v1/conversations/{group_id}/members/{}/remove",
                mara.actor_id
            ),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{members}");
    assert_eq!(
        statuses(&pool, &[&mara_first, &mara_second, &mara_thread]).await,
        ["superseded", "superseded", "superseded"]
    );
    assert_eq!(
        reasons(&pool, &[&mara_first, &mara_second, &mara_thread]).await,
        ["Removed from the group."; 3]
    );
    assert_eq!(
        statuses(&pool, &[&rook_first, &rook_second, &rook_thread]).await,
        ["released", "expired", "pending"]
    );
    let sent = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": mara_first, "generation": generation, "text": "Late answer" }),
        )
        .await;
    assert_ne!(sent["outcome"], "ok", "{sent}");
    assert_eq!(agent_messages(&pool, &group_id).await, 0);
    assert_eq!(inbox_len(&mara_mcp, &app).await, 0);
    let (status, timeline) = owner
        .call(
            &app,
            "GET",
            &format!("/api/v1/conversations/{group_id}/timeline"),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{timeline}");
    let listed = timeline["replyRequests"]
        .as_array()
        .expect("reply requests")
        .iter()
        .map(|request| {
            request["agent"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        [rook.actor_id.clone(), rook.actor_id.clone()],
        "{timeline}"
    );

    // A request an older server left open for Mara can't be put back in an
    // inbox she can no longer see.
    sqlx::query(
        "UPDATE reply_requests SET status = 'released', reason = 'Busy' WHERE id = $1::uuid",
    )
    .bind(&mara_second)
    .execute(&pool)
    .await
    .expect("simulate a request left open");
    let (status, refused) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": mara_second}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(statuses(&pool, &[&mara_second]).await, ["released"]);

    // Taking Rook out withdraws his released, expired and pending ones, and
    // a withdrawn request can't be retried.
    let (status, members) = owner
        .call(
            &app,
            "POST",
            &format!(
                "/api/v1/conversations/{group_id}/members/{}/remove",
                rook.actor_id
            ),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{members}");
    assert_eq!(
        statuses(&pool, &[&rook_first, &rook_second, &rook_thread]).await,
        ["superseded", "superseded", "superseded"]
    );
    let (status, refused) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": rook_second}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// Long work on one request: the agent reports what it's doing and posts
/// interim messages without closing the request, and only its own live claim
/// can do either. The final reply still answers exactly once.
#[tokio::test]
async fn an_agent_s_settings_and_why_it_was_asked_read_in_words() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("agent_settings_why").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner.say(&app, &dm_id, "why-1", "Mara, a quick one?").await;
    let request = only_request(&mara_mcp, &app).await;
    let message_id = request["messageId"].as_str().expect("message").to_owned();

    // Its own settings, with what it was asked and why.
    let own = mara_mcp
        .tool(
            &app,
            "agent_settings_get",
            json!({ "agent": mara.actor_id }),
        )
        .await;
    assert_eq!(own["outcome"], "ok", "{own}");
    assert_eq!(own["value"]["speaksUp"], "joins_in", "{own}");
    assert_eq!(own["value"]["whoCanAsk"], "anyone", "{own}");
    assert_eq!(own["value"]["canEdit"], true, "{own}");
    assert_eq!(own["value"]["waiting"], 1, "{own}");
    assert_eq!(own["value"]["recent"][0]["askedBecause"], "direct", "{own}");
    let version = own["value"]["version"].clone();

    // Another agent can read them, not change them, and not see the instructions.
    let other = rook_mcp
        .tool(
            &app,
            "agent_settings_get",
            json!({ "agent": mara.actor_id }),
        )
        .await;
    assert_eq!(other["outcome"], "ok", "{other}");
    assert_eq!(other["value"]["canEdit"], false, "{other}");
    assert!(other["value"]["instructions"].is_null(), "{other}");
    let refused = rook_mcp
        .tool(
            &app,
            "agent_settings_set",
            json!({ "agent": mara.actor_id, "expectedVersion": version, "whoCanAsk": "people" }),
        )
        .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");

    let saved = mara_mcp
        .tool(
            &app,
            "agent_settings_set",
            json!({
                "agent": mara.actor_id,
                "expectedVersion": version,
                "whoCanAsk": "people",
                "instructions": "Keep it short."
            }),
        )
        .await;
    assert_eq!(saved["outcome"], "ok", "{saved}");
    assert_eq!(saved["value"]["whoCanAsk"], "people", "{saved}");
    assert_eq!(saved["value"]["instructions"], "Keep it short.", "{saved}");
    // Open copies of its page hear of the change: a profile notice in the
    // workspace's own space, naming the agent.
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let told = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE type = 'account.profile_changed' \
         AND space_id IS NOT NULL AND payload->>'accountId' = $1",
    )
    .bind(&mara.actor_id)
    .fetch_one(&pool)
    .await
    .expect("notice");
    assert!(told >= 1, "the settings change is told");
    let stale = mara_mcp
        .tool(
            &app,
            "agent_settings_set",
            json!({ "agent": mara.actor_id, "expectedVersion": version, "speaksUp": "joins_in" }),
        )
        .await;
    assert_eq!(stale["outcome"], "conflict", "{stale}");

    // Why it was asked, and why someone else wasn't.
    let why = mara_mcp
        .tool(
            &app,
            "reply_reason_get",
            json!({ "agent": mara.actor_id, "conversationId": dm_id, "messageId": message_id }),
        )
        .await;
    assert_eq!(why["outcome"], "ok", "{why}");
    assert_eq!(why["value"]["asked"], true, "{why}");
    assert_eq!(why["value"]["because"], "direct", "{why}");
    assert!(
        why["value"]["summary"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "{why}"
    );
    let not_asked = mara_mcp
        .tool(
            &app,
            "reply_reason_get",
            json!({ "agent": rook.actor_id, "conversationId": dm_id, "messageId": message_id }),
        )
        .await;
    assert_eq!(not_asked["outcome"], "ok", "{not_asked}");
    assert_eq!(not_asked["value"]["asked"], false, "{not_asked}");

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// "Only who manages it" counts everyone who manages the agent: for one
/// the workspace owns, whoever manages every agent there, not only its
/// owner and named managers.
#[tokio::test]
async fn only_who_manages_it_counts_whoever_manages_every_agent_in_its_workspace() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("manages_any").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let mara_mcp = mara.connect(&app).await;
    // The workspace owns Mara and nobody is named to manage it: the owner
    // manages it only by holding `agents.manage_any` there.
    sqlx::query(
        "UPDATE actors SET owner_workspace_id = COALESCE(owner_workspace_id, \
           (SELECT organization_id FROM organization_memberships WHERE actor_id = actors.id LIMIT 1)), \
           owner_account_id = NULL, who_can_ask = 'owner' WHERE id = $1::uuid",
    )
    .bind(&mara.actor_id)
    .execute(&pool)
    .await
    .expect("workspace owns mara");
    sqlx::query("DELETE FROM account_managers WHERE account_id = $1::uuid")
        .bind(&mara.actor_id)
        .execute(&pool)
        .await
        .expect("no named managers");
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "manages-1", "Mara, a quick one?")
        .await;
    let request = only_request(&mara_mcp, &app).await;
    assert_eq!(request["required"], true, "{request}");

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// An ask held back behind one nobody picked up is told once that one
/// lapses, as after a pass.
#[tokio::test]
async fn a_queued_ask_is_woken_when_the_one_before_lapses() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("queued_lapse").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let rook_mcp = rook.connect(&app).await;
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("lapse-group"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    owner
        .say(&app, &group_id, "lapse-1", "FYI: lunch moved.")
        .await;
    owner
        .say(&app, &group_id, "lapse-2", "Who can look at the build?")
        .await;
    let inbox = rook_mcp.tool(&app, "inbox_list", json!({})).await;
    let requests = inbox["value"]["requests"].as_array().expect("requests");
    assert_eq!(requests.len(), 2, "{inbox}");
    let id_of = |queued: bool| {
        requests
            .iter()
            .find(|request| request["followsRequestId"].is_null() != queued)
            .expect("request")["requestId"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let (first, queued) = (id_of(false), id_of(true));
    sqlx::query(
        "UPDATE reply_requests SET asked_at = now() - interval '2 hours' WHERE id = $1::uuid",
    )
    .bind(&first)
    .execute(&pool)
    .await
    .expect("first waited long");
    agent_workspace_server::replies::expire_leases(&pool)
        .await
        .expect("sweep");
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let (status, woken) = sqlx::query_as::<_, (String, i64)>(
        "SELECT (SELECT status FROM reply_requests WHERE id = $1::uuid), \
           (SELECT count(*) FROM events WHERE type = 'reply.requested' AND thing_id = $2::uuid)",
    )
    .bind(&first)
    .bind(&queued)
    .fetch_one(&pool)
    .await
    .expect("state");
    assert_eq!(status, "expired");
    assert_eq!(woken, 1, "the ask held back is told");

    // A lapse elsewhere in the queue doesn't tell an ask still held back
    // behind a live one: an optional ask, then a tag (told, it is
    // stronger), then a second tag (held behind the first).
    let mention = |key: &'static str| {
        let group_id = group_id.clone();
        let rook_id = rook.actor_id.clone();
        let (app, owner) = (&app, &owner);
        async move {
            owner
                .post(
                    app,
                    &format!("/api/v1/conversations/{group_id}/messages"),
                    key,
                    json!([
                        { "type": "mention", "actorId": rook_id },
                        { "type": "text", "text": " can you look?" }
                    ]),
                )
                .await;
        }
    };
    let wakes_of = async |message_text: &str| {
        agent_workspace_server::events::catch_up(&pool)
            .await
            .expect("sequence events");
        sqlx::query_as::<_, (String, i64)>(
            "SELECT request.id::text, (SELECT count(*) FROM events \
               WHERE type = 'reply.requested' AND thing_id = request.id) \
             FROM reply_requests request JOIN messages message ON message.id = request.message_id \
             WHERE request.agent_actor_id = $1::uuid AND message.plain_text LIKE $2 \
             ORDER BY request.created_at",
        )
        .bind(&rook.actor_id)
        .bind(message_text)
        .fetch_all(&pool)
        .await
        .expect("wakes")
    };
    // Rook answered what came before (it is no longer open here).
    sqlx::query(
        "UPDATE reply_requests SET status = 'passed' \
         WHERE agent_actor_id = $1::uuid AND status = 'pending'",
    )
    .bind(&rook.actor_id)
    .execute(&pool)
    .await
    .expect("answered");
    owner
        .say(&app, &group_id, "lapse-3", "Anyone free later?")
        .await;
    mention("lapse-4").await;
    mention("lapse-5").await;
    let tags = wakes_of("%can you look?").await;
    assert_eq!(tags.len(), 2, "{tags:?}");
    assert_eq!(
        (tags[0].1, tags[1].1),
        (1, 0),
        "the second tag is held back"
    );
    sqlx::query(
        "UPDATE reply_requests SET asked_at = now() - interval '2 hours' \
         WHERE id IN (SELECT request.id FROM reply_requests request \
           JOIN messages message ON message.id = request.message_id \
           WHERE message.plain_text = 'Anyone free later?')",
    )
    .execute(&pool)
    .await
    .expect("optional waited long");
    agent_workspace_server::replies::expire_leases(&pool)
        .await
        .expect("sweep");
    let tags = wakes_of("%can you look?").await;
    assert_eq!(tags[1].1, 0, "still behind the first tag");

    // Removing the first tag's message tells the one behind it.
    let first_tag = sqlx::query_scalar::<_, String>(
        "SELECT message_id::text FROM reply_requests WHERE id = $1::uuid",
    )
    .bind(&tags[0].0)
    .fetch_one(&pool)
    .await
    .expect("message");
    let (status, removed) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/message_delete",
            Some(&Uuid::now_v7().to_string()),
            json!({"messageId": first_tag}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    // (The removed message's text is gone: the one left is the second tag.)
    let left = wakes_of("%can you look?").await;
    assert_eq!(
        left,
        vec![(tags[1].0.clone(), 1)],
        "told once the one before is withdrawn"
    );

    // One left untold by two endings racing (each saw the other's as still
    // open) is told by the next sweep.
    sqlx::query(
        "UPDATE reply_requests SET woken_at = NULL, created_at = now() - interval '1 minute' \
         WHERE id = $1::uuid",
    )
    .bind(&tags[1].0)
    .execute(&pool)
    .await
    .expect("left untold");
    agent_workspace_server::replies::expire_leases(&pool)
        .await
        .expect("sweep");
    let left = wakes_of("%can you look?").await;
    assert_eq!(left, vec![(tags[1].0.clone(), 2)], "the sweep tells it");

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

#[tokio::test]
async fn a_queued_ask_is_woken_when_the_one_before_ends_and_a_retry_waits_anew() {
    let Some(Fixture {
        pool,
        app,
        owner,
        space,
        ..
    }) = fixture("queued").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let rook_mcp = rook.connect(&app).await;
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("queued-group"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    owner
        .say(&app, &group_id, "queued-1", "FYI: lunch moved.")
        .await;
    owner
        .say(&app, &group_id, "queued-2", "Who can look at the build?")
        .await;
    let inbox = rook_mcp.tool(&app, "inbox_list", json!({})).await;
    let requests = inbox["value"]["requests"].as_array().expect("requests");
    assert_eq!(requests.len(), 2, "{inbox}");
    let first = requests
        .iter()
        .find(|request| request["followsRequestId"].is_null())
        .expect("first")["requestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let queued = requests
        .iter()
        .find(|request| !request["followsRequestId"].is_null())
        .expect("queued")["requestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let wakes = async |request: &str| {
        agent_workspace_server::events::catch_up(&pool)
            .await
            .expect("sequence events");
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM events WHERE type = 'reply.requested' AND thing_id = $1::uuid",
        )
        .bind(request)
        .fetch_one(&pool)
        .await
        .expect("wakes")
    };
    assert_eq!(
        wakes(&queued).await,
        0,
        "queued behind the first, not woken"
    );

    // A quiet pass on the first wakes the one queued behind it.
    let passed = rook_mcp
        .tool(&app, "reply_pass", json!({ "requestId": first }))
        .await;
    assert_eq!(passed["outcome"], "ok", "{passed}");
    assert_eq!(wakes(&queued).await, 1, "the queued ask is woken");

    // Lapsed long ago, asked again: it waits a new hour, not none.
    sqlx::query(
        "UPDATE reply_requests SET status = 'expired', created_at = now() - interval '2 days', \
         asked_at = now() - interval '2 days' WHERE id = $1::uuid",
    )
    .bind(&queued)
    .execute(&pool)
    .await
    .expect("lapse");
    let (status, retried) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": queued}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    let fresh = sqlx::query_scalar::<_, bool>(
        "SELECT asked_at > now() - interval '1 minute' FROM reply_requests WHERE id = $1::uuid",
    )
    .bind(&queued)
    .fetch_one(&pool)
    .await
    .expect("asked at");
    assert!(fresh, "asking again starts a new wait");

    // Ask again is judged by who presses it: an agent asked only by its
    // owner can still be asked again by its owner.
    let released = rook_mcp
        .tool(
            &app,
            "reply_release",
            json!({ "requestId": queued, "reason": "Busy" }),
        )
        .await;
    assert_eq!(released["outcome"], "ok", "{released}");
    sqlx::query("UPDATE actors SET who_can_ask = 'owner' WHERE id = $1::uuid")
        .bind(&rook.actor_id)
        .execute(&pool)
        .await
        .expect("owner only");
    let (status, retried) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": queued}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "its owner may still ask: {retried}");
}

/// A chat's row in the list of chats, as its owner sees it.
async fn chat_row(owner: &Owner, app: &axum::Router, conversation_id: &str) -> Value {
    let (status, overview) = owner
        .call(app, "GET", "/api/v1/direct", None, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    overview["conversations"]
        .as_array()
        .expect("conversations")
        .iter()
        .find(|row| row["id"] == conversation_id)
        .unwrap_or_else(|| panic!("no {conversation_id} in {overview}"))
        .clone()
}

#[tokio::test]
async fn agents_report_progress_and_post_interim_messages_on_one_claim() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_progress_report").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "work-1", "Mara, can you fix the login bug?")
        .await;
    let request = only_request(&mara_mcp, &app).await;
    let request_id = request["requestId"].as_str().expect("id").to_owned();

    // Nothing to report on before claiming.
    let early = mara_mcp
        .tool(
            &app,
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": 1, "status": "Reading" }),
        )
        .await;
    assert_eq!(early["outcome"], "conflict", "{early}");

    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": request_id }))
        .await;
    let generation = claim["value"]["request"]["generation"]
        .as_i64()
        .expect("generation");

    // Someone else's request, a stale generation and an empty or overlong
    // status are all refused.
    let other = rook_mcp
        .tool(
            &app,
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation, "status": "Mine now" }),
        )
        .await;
    assert_eq!(other["outcome"], "not_found", "{other}");
    let stale = mara_mcp
        .tool(
            &app,
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation + 1, "status": "Reading" }),
        )
        .await;
    assert_eq!(stale["outcome"], "conflict", "{stale}");
    for status in ["  ", &"x".repeat(201)] {
        let invalid = mara_mcp
            .tool(
                &app,
                "reply_progress_report",
                json!({ "requestId": request_id, "generation": generation, "status": status }),
            )
            .await;
        assert_eq!(invalid["outcome"], "invalid_request", "{invalid}");
    }

    // Progress renews the lease and shows on the timeline.
    sqlx::query(
        "UPDATE reply_requests SET lease_expires_at = now() + interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(&request_id)
    .execute(&pool)
    .await
    .expect("shorten the lease");
    let progress = mara_mcp
        .tool(
            &app,
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation, "status": "Running the server tests" }),
        )
        .await;
    assert_eq!(progress["outcome"], "ok", "{progress}");
    let renewed = sqlx::query_scalar::<_, bool>(
        "SELECT lease_expires_at > now() + interval '10 minutes' FROM reply_requests WHERE id = $1::uuid",
    )
    .bind(&request_id)
    .fetch_one(&pool)
    .await
    .expect("lease");
    assert!(renewed, "progress renews the claim");
    let shown = latest_request(&owner, &app, &dm_id).await;
    assert_eq!(shown["status"], "claimed", "{shown}");
    assert_eq!(shown["progress"], "Running the server tests", "{shown}");

    // Reporting again at once doesn't put off when people are next told.
    let told = shown["progressAt"].clone();
    let again = mara_mcp
        .tool(
            &app,
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation, "status": "Reading what failed" }),
        )
        .await;
    assert_eq!(again["outcome"], "ok", "{again}");
    let shown = latest_request(&owner, &app, &dm_id).await;
    assert_eq!(shown["progress"], "Reading what failed", "{shown}");
    assert_eq!(shown["progressAt"], told, "{shown}");

    // Interim messages keep the claim; resending one is a retry, not a copy.
    for _ in 0..2 {
        let interim = mara_mcp
            .tool(
                &app,
                "reply_send",
                json!({ "requestId": request_id, "generation": generation, "text": "Found it: the session cookie expires early.", "final": false }),
            )
            .await;
        assert_eq!(interim["outcome"], "ok", "{interim}");
        assert_eq!(interim["value"]["status"], "claimed", "{interim}");
    }
    let interim = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "Opened a pull request.", "final": false }),
        )
        .await;
    assert_eq!(interim["outcome"], "ok", "{interim}");
    assert_eq!(agent_messages(&pool, &dm_id).await, 2);
    assert_eq!(statuses(&pool, &[&request_id]).await, ["claimed"]);
    // The chat's row in the list says what was last said, not what the agent
    // notes about its own work, and that it is writing.
    let row = chat_row(&owner, &app, &dm_id).await;
    assert_eq!(
        row["last"]["text"], "Mara, can you fix the login bug?",
        "{row}"
    );
    assert_eq!(row["working"], json!([mara.actor_id]), "{row}");

    // The final reply closes the request, and the status goes with it.
    let done = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "**Fixed** and merged:\n\n- the cookie\n- a test" }),
        )
        .await;
    assert_eq!(done["value"]["status"], "replied", "{done}");
    assert_eq!(agent_messages(&pool, &dm_id).await, 3);
    let row = chat_row(&owner, &app, &dm_id).await;
    // On one line, without the marks a list is written with.
    assert_eq!(
        row["last"]["text"], "**Fixed** and merged: the cookie a test",
        "{row}"
    );
    assert_eq!(row["last"]["authorId"], json!(mara.actor_id), "{row}");
    assert_eq!(row["working"], json!([]), "{row}");
    // The interim messages show folded as its work; the answer doesn't.
    let interim = sqlx::query_scalar::<_, bool>(
        "SELECT interim FROM messages WHERE conversation_id = $1::uuid \
         AND author_actor_id <> (SELECT author_actor_id FROM messages \
             WHERE conversation_id = $1::uuid ORDER BY created_at LIMIT 1) \
         ORDER BY created_at",
    )
    .bind(&dm_id)
    .fetch_all(&pool)
    .await
    .expect("interim flags");
    assert_eq!(interim, [true, true, false]);
    let shown = latest_request(&owner, &app, &dm_id).await;
    assert_eq!(shown["status"], "replied", "{shown}");
    assert!(shown["progress"].is_null(), "{shown}");
    for (tool, arguments) in [
        (
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation, "status": "More" }),
        ),
        (
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "One more thing", "final": false }),
        ),
    ] {
        let late = mara_mcp.tool(&app, tool, arguments).await;
        assert_eq!(late["outcome"], "conflict", "{tool}: {late}");
    }
    assert_eq!(agent_messages(&pool, &dm_id).await, 3);

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// A person writes again while the agent works: the follow-up queues behind
/// the claim, and the agent, steering the work it's doing, answers both with
/// one final reply. Only open requests of its own in that conversation close.
#[tokio::test]
async fn one_final_reply_answers_the_follow_ups_it_took_in() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_also_answers").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let mara_mcp = mara.connect(&app).await;
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "steer-1", "Mara, rename the export button.")
        .await;
    let first = only_request(&mara_mcp, &app).await["requestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": first }))
        .await;
    let generation = claim["value"]["request"]["generation"].clone();
    owner
        .say(&app, &dm_id, "steer-2", "Actually call it Download.")
        .await;
    let second = request_id(&pool, &dm_id, &mara.actor_id, "pending").await;
    mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": second }))
        .await;
    owner.say(&app, &dm_id, "steer-3", "and make it blue").await;
    let third = request_id(&pool, &dm_id, &mara.actor_id, "pending").await;

    // Only with a final reply, and only ids.
    for arguments in [
        json!({ "requestId": first, "generation": generation, "text": "On it.", "final": false, "alsoAnswers": [second] }),
        json!({ "requestId": first, "generation": generation, "text": "Done.", "alsoAnswers": ["not-an-id"] }),
    ] {
        let refused = mara_mcp.tool(&app, "reply_send", arguments).await;
        assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    }
    assert_eq!(agent_messages(&pool, &dm_id).await, 0);

    // Someone else's request isn't touched, nor one in another conversation.
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let (_, other_dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": rook.actor_id }),
        )
        .await;
    let other_dm = other_dm["conversation"]["id"]
        .as_str()
        .expect("dm")
        .to_owned();
    owner.say(&app, &other_dm, "other-1", "Rook, hi").await;
    let elsewhere = request_id(&pool, &other_dm, &rook.actor_id, "pending").await;

    let done = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({
                "requestId": first,
                "generation": generation,
                "text": "Renamed it to a blue Download button.",
                "alsoAnswers": [second, third, first, elsewhere],
            }),
        )
        .await;
    assert_eq!(done["outcome"], "ok", "{done}");
    assert_eq!(done["value"]["status"], "replied", "{done}");
    let mut closed: Vec<String> = done["value"]["alsoAnswered"]
        .as_array()
        .expect("alsoAnswered")
        .iter()
        .map(|id| id.as_str().expect("id").to_owned())
        .collect();
    closed.sort();
    let mut expected = vec![second.clone(), third.clone()];
    expected.sort();
    assert_eq!(closed, expected, "{done}");
    assert_eq!(
        statuses(&pool, &[&first, &second, &third, &elsewhere]).await,
        ["replied", "replied", "replied", "pending"]
    );
    // One message answers all three.
    assert_eq!(agent_messages(&pool, &dm_id).await, 1);
    let answered_by = sqlx::query_scalar::<_, i64>(
        "SELECT count(DISTINCT reply_message_id) FROM reply_requests WHERE id = ANY($1::uuid[])",
    )
    .bind(vec![first.clone(), second.clone(), third.clone()])
    .fetch_one(&pool)
    .await
    .expect("reply messages");
    assert_eq!(answered_by, 1);
    assert_eq!(inbox_len(&mara_mcp, &app).await, 0);

    // A retry of that send, even naming a request asked since, closes nothing
    // new: it says what the first one closed.
    owner.say(&app, &dm_id, "steer-4", "one more thing").await;
    let fourth = request_id(&pool, &dm_id, &mara.actor_id, "pending").await;
    let retried = mara_mcp
        .tool(
            &app,
            "reply_send",
            json!({
                "requestId": first,
                "generation": generation,
                "text": "Renamed it to a blue Download button.",
                "alsoAnswers": [second, third, fourth],
            }),
        )
        .await;
    assert_eq!(retried["outcome"], "ok", "{retried}");
    let mut closed_again: Vec<String> = retried["value"]["alsoAnswered"]
        .as_array()
        .expect("alsoAnswered")
        .iter()
        .map(|id| id.as_str().expect("id").to_owned())
        .collect();
    closed_again.sort();
    assert_eq!(closed_again, expected, "{retried}");
    assert_eq!(statuses(&pool, &[&fourth]).await, ["pending"]);
    assert_eq!(agent_messages(&pool, &dm_id).await, 1);

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// Tag an agent in a project channel and it answers in a thread started from
/// the message; people's next messages there reach it without a new mention,
/// queued behind the claim it holds, and never reach an agent who isn't part
/// of the thread any more.
#[tokio::test]
async fn channel_tags_open_a_thread_and_follow_ups_stick_to_it() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_threads").await
    else {
        return;
    };
    let project = owner.project(&app, &pool, &space, "TAG").await;
    let codex = owner.add_agent(&app, &project, "Codex", "codex").await;
    let rook = owner.add_agent(&app, &project, "Rook", "rook").await;
    let codex_mcp = codex.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (status, channel) = owner
        .call(
            &app,
            "POST",
            &format!("/api/v1/projects/{project}/channels"),
            Some("channel-1"),
            json!({ "name": "general" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let channel_id = channel["conversation"]["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    owner
        .post(
            &app,
            &format!("/api/v1/channels/{channel_id}/messages"),
            "tag-1",
            json!([
                { "type": "mention", "actorId": codex.actor_id },
                { "type": "text", "text": " fix the flaky login test" }
            ]),
        )
        .await;
    assert_eq!(inbox_len(&rook_mcp, &app).await, 0, "only the tagged agent");
    let request = only_request(&codex_mcp, &app).await;
    assert_eq!(request["conversationKind"], "channel", "{request}");
    assert_eq!(request["replyConversationId"], channel_id.as_str());
    assert!(request["threadId"].is_null(), "{request}");
    let first_id = request["requestId"].as_str().expect("id").to_owned();

    // Claiming starts a thread from the message and moves the answer there.
    let claim = codex_mcp
        .tool(&app, "reply_claim", json!({ "requestId": first_id }))
        .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let thread_id = claim["value"]["request"]["threadId"]
        .as_str()
        .expect("thread")
        .to_owned();
    assert_eq!(
        claim["value"]["request"]["replyConversationId"],
        thread_id.as_str()
    );
    let context = claim["value"]["recentMessages"]
        .as_array()
        .expect("context");
    assert_eq!(context.len(), 1, "the tagged message, from the channel");
    // The bundled agents (Hermes, OpenClaw, both runners, the AgentOS
    // bridge) find the asked message by matching a recent message's `id`
    // against the request's `messageId`: keep both names as they are.
    assert_eq!(context[0]["id"], request["messageId"]);
    assert!(context[0].get("messageId").is_none());
    assert!(context[0]["authorId"].is_string(), "{context:?}");
    let origin = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT parent_channel_id::text, origin_message_id::text FROM conversations WHERE id = $1::uuid",
    )
    .bind(&thread_id)
    .fetch_one(&pool)
    .await
    .expect("thread row");
    assert_eq!(origin.0, channel_id);
    assert_eq!(origin.1.as_deref(), request["messageId"].as_str());
    let generation = claim["value"]["request"]["generation"].clone();
    let interim = codex_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": first_id, "generation": generation, "text": "On it: the test races the session refresh.", "final": false }),
        )
        .await;
    assert_eq!(interim["outcome"], "ok", "{interim}");
    assert_eq!(agent_messages(&pool, &channel_id).await, 0);
    assert_eq!(agent_messages(&pool, &thread_id).await, 1);
    // Both the channel and the thread show the agent at work.
    assert_eq!(
        latest_request(&owner, &app, &channel_id).await["threadId"],
        thread_id.as_str()
    );
    assert_eq!(
        latest_request(&owner, &app, &thread_id).await["status"],
        "claimed"
    );

    // Rook once wrote in the thread, then left the project.
    let rook_note = rook_mcp
        .tool(
            &app,
            "message_send",
            json!({ "conversationId": thread_id, "text": "I looked at this last week." }),
        )
        .await;
    assert_eq!(rook_note["outcome"], "ok", "{rook_note}");
    sqlx::query(
        "UPDATE project_memberships SET enabled = false WHERE actor_id = $1::uuid AND project_id = $2::uuid",
    )
    .bind(&rook.actor_id)
    .bind(&project)
    .execute(&pool)
    .await
    .expect("disable Rook");

    // A follow-up without a mention reaches Codex, queued behind its claim.
    owner
        .post(
            &app,
            &format!("/api/v1/threads/{thread_id}/messages"),
            "follow-1",
            json!([{ "type": "text", "text": "Also fix the test for logout." }]),
        )
        .await;
    assert_eq!(
        statuses(&pool, &[&first_id]).await,
        ["claimed"],
        "never replaced"
    );
    let follow_up = request_id(&pool, &thread_id, &codex.actor_id, "pending").await;
    let inbox = codex_mcp.tool(&app, "inbox_list", json!({})).await;
    let queued = inbox["value"]["requests"]
        .as_array()
        .expect("requests")
        .iter()
        .find(|item| item["requestId"] == follow_up.as_str())
        .cloned()
        .expect("follow-up in the inbox");
    assert_eq!(queued["followsRequestId"], first_id.as_str(), "{queued}");
    assert_eq!(queued["required"], false, "a follow-up may be passed");
    assert_eq!(queued["replyConversationId"], thread_id.as_str());
    let rook_asked = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM reply_requests WHERE agent_actor_id = $1::uuid",
    )
    .bind(&rook.actor_id)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(rook_asked, 0, "an agent who can't answer there isn't asked");
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let kinds = sqlx::query_scalar::<_, String>(
        "SELECT type FROM events WHERE thing_id = $1::uuid ORDER BY position",
    )
    .bind(&follow_up)
    .fetch_all(&pool)
    .await
    .expect("events");
    assert_eq!(kinds, ["reply.followup"]);

    // Codex finishes the first request; its answer there covers the
    // follow-up it hadn't picked up (AWD-338: any post closes them).
    let done = codex_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": first_id, "generation": generation, "text": "Fixed both." }),
        )
        .await;
    assert_eq!(done["value"]["status"], "replied", "{done}");
    assert_eq!(statuses(&pool, &[&follow_up]).await, ["replied"]);
    let claim = codex_mcp
        .tool(&app, "reply_claim", json!({ "requestId": follow_up }))
        .await;
    assert_eq!(claim["outcome"], "conflict", "{claim}");
    // Codex's interim and final replies, and Rook's note.
    assert_eq!(agent_messages(&pool, &thread_id).await, 3);
    assert_eq!(agent_messages(&pool, &channel_id).await, 0);

    // A later message in the thread follows up again: Codex replied there.
    owner
        .post(
            &app,
            &format!("/api/v1/threads/{thread_id}/messages"),
            "follow-2",
            json!([{ "type": "text", "text": "One more: the signup test." }]),
        )
        .await;
    let again = only_request(&codex_mcp, &app).await;
    assert!(
        again["followsRequestId"].is_null(),
        "nothing claimed now: {again}"
    );

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// Stop ends an agent's work: the request and its queued follow-ups are
/// cancelled, the agent's next call is refused with the reason, its
/// connections hear about it at once, and only roles holding replies.steer
/// can press it.
#[tokio::test]
async fn stop_cancels_the_claim_and_refuses_the_next_call() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_stop").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let mara_mcp = mara.connect(&app).await;
    let (status, webhook) = owner
        .call(
            &app,
            "POST",
            &format!(
                "/api/v1/projects/{space}/external-agents/{}/webhook",
                mara.connection_id
            ),
            None,
            json!({ "url": "https://runner.example/wake" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{webhook}");
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "stop-1", "Refactor the auth module")
        .await;
    let request_id = only_request(&mara_mcp, &app).await["requestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let claim = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": request_id }))
        .await;
    let generation = claim["value"]["request"]["generation"].clone();

    // Who may stop it follows the role (`replies.steer`), not the kind of
    // account; here the owner stops it.
    let (status, stopped) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_stop",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": request_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["value"]["status"], "cancelled", "{stopped}");
    let shown = latest_request(&owner, &app, &dm_id).await;
    assert_eq!(shown["status"], "cancelled", "{shown}");
    assert_eq!(shown["reason"], "Stopped by Owner.", "{shown}");

    for (tool, arguments) in [
        (
            "reply_progress_report",
            json!({ "requestId": request_id, "generation": generation, "status": "Still going" }),
        ),
        (
            "reply_send",
            json!({ "requestId": request_id, "generation": generation, "text": "Done anyway" }),
        ),
        ("reply_claim", json!({ "requestId": request_id })),
    ] {
        let late = mara_mcp.tool(&app, tool, arguments).await;
        assert_eq!(late["outcome"], "conflict", "{tool}: {late}");
        assert!(
            late["message"]
                .as_str()
                .is_some_and(|message| message.contains("stopped")),
            "{tool}: {late}"
        );
    }
    assert_eq!(agent_messages(&pool, &dm_id).await, 0);
    agent_workspace_server::events::catch_up(&pool)
        .await
        .expect("sequence events");
    let events = sqlx::query_scalar::<_, String>(
        "SELECT type FROM events WHERE thing_id = $1::uuid ORDER BY position",
    )
    .bind(&request_id)
    .fetch_all(&pool)
    .await
    .expect("events");
    assert_eq!(events, ["reply.requested", "reply.cancelled"]);

    // Stopping twice is refused; asking again puts it back.
    let (status, _) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_stop",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": request_id}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_retry",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": request_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(statuses(&pool, &[&request_id]).await, ["pending"]);

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// C2.35: Stop all cancels every agent's waiting and working request in a
/// conversation, pressed by a person or by an agent holding replies.steer.
#[tokio::test]
async fn stop_all_stops_every_agent_in_the_conversation() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_stop_all").await
    else {
        return;
    };
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &space, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("stop-all-group"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    let ask_both = |key: &'static str| {
        let owner = &owner;
        let app = &app;
        let group_id = group_id.clone();
        async move {
            owner
                .say(app, &group_id, key, "@mara and @rook, both of you please.")
                .await;
        }
    };
    ask_both("stop-all-1").await;
    let mara_request = only_request(&mara_mcp, &app).await["requestId"]
        .as_str()
        .expect("mara's")
        .to_owned();
    let rook_request = only_request(&rook_mcp, &app).await["requestId"]
        .as_str()
        .expect("rook's")
        .to_owned();
    // One is working on it, one is still waiting: both stop.
    let claimed = mara_mcp
        .tool(&app, "reply_claim", json!({ "requestId": mara_request }))
        .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    let (status, stopped) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_stop_all",
            Some(&Uuid::now_v7().to_string()),
            json!({"conversationId": group_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(
        stopped["value"]["stoppedRequestIds"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{stopped}"
    );
    assert_eq!(
        statuses(&pool, &[&mara_request, &rook_request]).await,
        ["cancelled", "cancelled"]
    );
    // Nothing left: pressing it again stops nothing and isn't an error.
    let (status, again) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_stop_all",
            Some(&Uuid::now_v7().to_string()),
            json!({"conversationId": group_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["value"]["stoppedRequestIds"], json!([]), "{again}");

    // An agent holding replies.steer stops the others the same way.
    ask_both("stop-all-2").await;
    let rook_again = only_request(&rook_mcp, &app).await["requestId"]
        .as_str()
        .expect("rook's")
        .to_owned();
    let by_agent = mara_mcp
        .tool(
            &app,
            "reply_stop_all",
            json!({ "conversationId": group_id }),
        )
        .await;
    assert_eq!(by_agent["outcome"], "ok", "{by_agent}");
    assert_eq!(statuses(&pool, &[&rook_again]).await, ["cancelled"]);

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// Stop all in a channel reaches what was asked inside its threads: a
/// follow-up there names the thread, not the channel above it.
#[tokio::test]
async fn stop_all_in_a_channel_reaches_its_threads() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_stop_all_threads").await
    else {
        return;
    };
    let project = owner.project(&app, &pool, &space, "STOP").await;
    let codex = owner.add_agent(&app, &project, "Codex", "codex").await;
    let codex_mcp = codex.connect(&app).await;
    let (status, channel) = owner
        .call(
            &app,
            "POST",
            &format!("/api/v1/projects/{project}/channels"),
            Some("stop-channel"),
            json!({ "name": "general" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let channel_id = channel["conversation"]["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    owner
        .post(
            &app,
            &format!("/api/v1/channels/{channel_id}/messages"),
            "stop-tag",
            json!([
                { "type": "mention", "actorId": codex.actor_id },
                { "type": "text", "text": " fix the flaky login test" }
            ]),
        )
        .await;
    let first = only_request(&codex_mcp, &app).await["requestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let claim = codex_mcp
        .tool(&app, "reply_claim", json!({ "requestId": first }))
        .await;
    let thread_id = claim["value"]["request"]["threadId"]
        .as_str()
        .expect("thread")
        .to_owned();
    // Codex answers in the thread; what is asked there next stands by
    // itself, naming the thread.
    let done = codex_mcp
        .tool(
            &app,
            "reply_send",
            json!({ "requestId": first, "generation": claim["value"]["request"]["generation"], "text": "Fixed." }),
        )
        .await;
    assert_eq!(done["value"]["status"], "replied", "{done}");
    owner
        .post(
            &app,
            &format!("/api/v1/threads/{thread_id}/messages"),
            "stop-follow",
            json!([{ "type": "text", "text": "Also fix the test for logout." }]),
        )
        .await;
    let in_thread = request_id(&pool, &thread_id, &codex.actor_id, "pending").await;
    owner
        .post(
            &app,
            &format!("/api/v1/channels/{channel_id}/messages"),
            "stop-tag-2",
            json!([
                { "type": "mention", "actorId": codex.actor_id },
                { "type": "text", "text": " and the signup test" }
            ]),
        )
        .await;
    let in_channel = request_id(&pool, &channel_id, &codex.actor_id, "pending").await;
    let stop_all = || async {
        let (status, stopped) = owner
            .call(
                &app,
                "POST",
                "/api/v2/ops/reply_stop_all",
                Some(&Uuid::now_v7().to_string()),
                json!({"conversationId": channel_id}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{stopped}");
    };

    // While the thread is archived, what was asked in it can't be stopped,
    // and that doesn't keep Stop all from the channel's own requests.
    let archive = |archived: bool| {
        sqlx::query(
            "UPDATE conversations SET archived_at = CASE WHEN $2 THEN now() END, \
                    archived_by_actor_id = CASE WHEN $2 THEN $3::uuid END \
             WHERE id = $1::uuid",
        )
        .bind(&thread_id)
        .bind(archived)
        .bind(&codex.actor_id)
        .execute(&pool)
    };
    archive(true).await.expect("archive the thread");
    stop_all().await;
    assert_eq!(
        statuses(&pool, &[&in_channel, &in_thread]).await,
        ["cancelled", "pending"]
    );
    archive(false).await.expect("restore the thread");
    stop_all().await;
    assert_eq!(statuses(&pool, &[&in_thread]).await, ["cancelled"]);

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// A2.8: anyone's mention asks, and loops end by how deep the chain of asks
/// is and by the conversation's turns, never by who wrote the message.
#[tokio::test]
async fn loops_end_by_chain_depth_not_by_who_wrote() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_chains").await
    else {
        return;
    };
    let project = owner.project(&app, &pool, &space, "LOOP").await;
    let mara = owner.add_agent(&app, &project, "Mara", "mara").await;
    let rook = owner.add_agent(&app, &project, "Rook", "rook").await;
    let mara_mcp = mara.connect(&app).await;
    let rook_mcp = rook.connect(&app).await;

    // An agent's mention in a channel asks the agent it mentions.
    let (status, channel) = owner
        .call(
            &app,
            "POST",
            &format!("/api/v1/projects/{project}/channels"),
            Some("loop-channel"),
            json!({ "name": "general" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{channel}");
    let channel_id = channel["conversation"]["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    let asked = mara_mcp
        .tool(
            &app,
            "message_send",
            json!({ "conversationId": channel_id, "text": "@rook can you check the build?" }),
        )
        .await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    let request = only_request(&rook_mcp, &app).await;
    assert_eq!(request["messageAuthor"], "Mara", "{request}");
    // A mention asks for a reply: let it go with a reason.
    let claimed = rook_mcp
        .tool(
            &app,
            "reply_claim",
            json!({ "requestId": request["requestId"] }),
        )
        .await;
    let released = rook_mcp
        .tool(
            &app,
            "reply_release",
            json!({
                "requestId": request["requestId"],
                "generation": claimed["value"]["request"]["generation"],
                "reason": "Not now."
            }),
        )
        .await;
    assert_eq!(released["outcome"], "ok", "{released}");

    // Two agents in a group answer each other until the chain is as deep
    // as the space allows (twenty by default); then nobody is asked.
    let (_, group) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/groups",
            Some("loop-group"),
            json!({ "memberIds": [mara.actor_id, rook.actor_id] }),
        )
        .await;
    let group_id = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    owner
        .say(&app, &group_id, "loop-1", "Go ahead, both of you.")
        .await;
    let depths = || async {
        sqlx::query_scalar::<_, i16>(
            "SELECT chain_depth FROM reply_requests WHERE conversation_id = $1::uuid \
             AND status <> 'superseded' ORDER BY created_at, id",
        )
        .bind(&group_id)
        .fetch_all(&pool)
        .await
        .expect("depths")
    };
    // Rook leaves the person's ask to Mara. In a group an agent's answer
    // asks only who it names (AWD-338), so the two keep naming each other.
    let first = only_request(&rook_mcp, &app).await;
    let passed = rook_mcp
        .tool(
            &app,
            "reply_pass",
            json!({ "requestId": first["requestId"] }),
        )
        .await;
    assert_eq!(passed["outcome"], "ok", "{passed}");
    for turn in 1..=10 {
        answer(&mara_mcp, &app, &format!("@rook Question {turn}.")).await;
        if turn < 10 {
            answer(&rook_mcp, &app, &format!("@mara Answer {turn}.")).await;
        }
    }
    answer(&rook_mcp, &app, "@mara The last one.").await;
    assert_eq!(
        inbox_len(&rook_mcp, &app).await,
        0,
        "the chain is deep enough"
    );
    assert_eq!(inbox_len(&mara_mcp, &app).await, 0);
    assert_eq!(
        depths().await,
        std::iter::once(0).chain(0..20).collect::<Vec<_>>(),
        "the person asked both; then one ask for each answer in the chain"
    );

    // A fresh message starts again from depth 0 with the turns back.
    owner
        .say(&app, &group_id, "loop-2", "Thanks. Once more?")
        .await;
    assert_eq!(inbox_len(&rook_mcp, &app).await, 1);
    assert_eq!(inbox_len(&mara_mcp, &app).await, 1);
    let remaining = sqlx::query_scalar::<_, i32>(
        "SELECT agent_turns_remaining FROM conversations WHERE id = $1::uuid",
    )
    .bind(&group_id)
    .fetch_one(&pool)
    .await
    .expect("turns");
    assert_eq!(remaining, 40);

    // Both settle the fresh ask: an answer that names nobody asks nobody.
    answer(&mara_mcp, &app, "Done.").await;
    assert_eq!(inbox_len(&rook_mcp, &app).await, 1);
    let left = only_request(&rook_mcp, &app).await;
    let passed = rook_mcp
        .tool(
            &app,
            "reply_pass",
            json!({ "requestId": left["requestId"] }),
        )
        .await;
    assert_eq!(passed["outcome"], "ok", "{passed}");

    // A space can allow less: at depth 1 an answer asks nobody. (A DM or
    // group that no workspace keeps follows the defaults.)
    let workspace =
        sqlx::query_scalar::<_, Uuid>("SELECT organization_id FROM projects WHERE id = $1::uuid")
            .bind(&project)
            .fetch_one(&pool)
            .await
            .expect("workspace");
    sqlx::query(
        "INSERT INTO settings (id, organization_id, scope, key, value, updated_by_actor_id) \
         VALUES ($1, $2, 'workspace', 'replies.max_chain_depth', '1', NULL)",
    )
    .bind(Uuid::now_v7())
    .bind(workspace)
    .execute(&pool)
    .await
    .expect("a shallower limit");
    let asked = mara_mcp
        .tool(
            &app,
            "message_send",
            json!({ "conversationId": channel_id, "text": "@rook once more?" }),
        )
        .await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    answer(&rook_mcp, &app, "@mara Once more.").await;
    assert_eq!(
        inbox_len(&mara_mcp, &app).await,
        0,
        "past the space's depth an answer asks nobody"
    );

    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

#[tokio::test]
async fn webhooks_say_what_happened_without_message_text() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_wakeups").await
    else {
        return;
    };
    let received = Arc::new(tokio::sync::Mutex::new(
        Vec::<(String, String, String)>::new(),
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let sink = Arc::clone(&received);
    tokio::spawn(async move {
        let runner = axum::Router::new().route(
            "/wake",
            axum::routing::post(move |headers: axum::http::HeaderMap, body: String| {
                let sink = Arc::clone(&sink);
                async move {
                    let header = |name: &str| {
                        headers
                            .get(name)
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or_default()
                            .to_owned()
                    };
                    sink.lock().await.push((
                        format!("{}.{}", header("webhook-id"), header("webhook-timestamp")),
                        header("webhook-signature"),
                        body,
                    ));
                    StatusCode::NO_CONTENT
                }
            }),
        );
        axum::serve(listener, runner).await.expect("serve");
    });
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    let (_, webhook) = owner
        .call(
            &app,
            "POST",
            &format!(
                "/api/v1/projects/{space}/external-agents/{}/webhook",
                mara.connection_id
            ),
            None,
            json!({ "url": "https://runner.example/wake" }),
        )
        .await;
    let secret = webhook["webhookSecret"]
        .as_str()
        .expect("secret")
        .to_owned();
    // Point it at the local receiver, which only a trusted origin may reach.
    let origin = format!("http://{address}");
    sqlx::query(
        "UPDATE agent_connections SET webhook_url = $2 WHERE source_connection_id = $1::uuid",
    )
    .bind(&mara.connection_id)
    .bind(format!("{origin}/wake"))
    .execute(&pool)
    .await
    .expect("local webhook");
    let (shutdown, worker) = spawn_pusher(
        test_state_trusting(pool.clone(), &origin),
        mara.connection_id.clone(),
    );
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner
        .say(&app, &dm_id, "wake-1", "zeppelin budget please")
        .await;
    let (signed, signature, body) = next_push_of(&received, "reply.requested").await;
    let wakeup: Value = serde_json::from_str(&body).expect("JSON body");
    assert_eq!(wakeup["data"]["conversationId"], dm_id.as_str(), "{wakeup}");
    assert_eq!(
        wakeup["recipient"]["accountId"],
        mara.actor_id.as_str(),
        "{wakeup}"
    );
    assert!(!body.contains("zeppelin"), "no message text: {body}");
    // Standard Webhooks: v1,<base64 HMAC of "id.timestamp.body">, keyed by
    // the secret's bytes after whsec_.
    let (id, timestamp) = signed.split_once('.').expect("id and timestamp");
    assert_eq!(
        signature,
        agent_workspace_server::delivery::sign::standard(&secret, id, timestamp, &body)
            .expect("sign")
    );

    let request_id = wakeup["data"]["replyRequestId"]
        .as_str()
        .expect("id")
        .to_owned();
    let (status, _) = owner
        .call(
            &app,
            "POST",
            "/api/v2/ops/reply_stop",
            Some(&Uuid::now_v7().to_string()),
            json!({"requestId": request_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, body) = next_push_of(&received, "reply.cancelled").await;
    let wakeup: Value = serde_json::from_str(&body).expect("JSON body");
    assert_eq!(
        wakeup["data"]["replyRequestId"],
        request_id.as_str(),
        "{wakeup}"
    );

    shutdown.send(true).expect("stop worker");
    worker.await.expect("worker");
    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// P0.10: a wakeup is posted outside any transaction, so a runner that
/// takes its time holds neither the delivery row nor a database connection.
#[tokio::test]
async fn a_slow_runner_doesnt_hold_a_database_connection() {
    let Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    }) = fixture("reply_slow_runner").await
    else {
        return;
    };
    let (started, mut posting) = tokio::sync::mpsc::unbounded_channel::<()>();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move {
        let runner = axum::Router::new().route(
            "/wake",
            axum::routing::post(move || {
                let started = started.clone();
                async move {
                    let _ = started.send(());
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    StatusCode::NO_CONTENT
                }
            }),
        );
        axum::serve(listener, runner).await.expect("serve");
    });
    let mara = owner.add_agent(&app, &space, "Mara", "mara").await;
    owner
        .call(
            &app,
            "POST",
            &format!(
                "/api/v1/projects/{space}/external-agents/{}/webhook",
                mara.connection_id
            ),
            None,
            json!({ "url": "https://runner.example/wake" }),
        )
        .await;
    let origin = format!("http://{address}");
    sqlx::query(
        "UPDATE agent_connections SET webhook_url = $2 WHERE source_connection_id = $1::uuid",
    )
    .bind(&mara.connection_id)
    .bind(format!("{origin}/wake"))
    .execute(&pool)
    .await
    .expect("local webhook");
    let (_, dm) = owner
        .call(
            &app,
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": mara.actor_id }),
        )
        .await;
    let dm_id = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    owner.say(&app, &dm_id, "slow-1", "take your time").await;
    let (shutdown, worker) = spawn_pusher(
        test_state_trusting(pool.clone(), &origin),
        mara.connection_id.clone(),
    );
    tokio::time::timeout(std::time::Duration::from_secs(20), posting.recv())
        .await
        .expect("the wakeup is posted")
        .expect("runner");

    // While the runner sleeps (five seconds): no connection is out of the
    // pool, and the delivery row is free to lock. A dropped connection goes
    // back to the pool in the background, so give it a moment to settle; a
    // delivery that held one through the post would hold it all along.
    let mut in_use = usize::MAX;
    for _ in 0..40 {
        in_use = pool.size() as usize - pool.num_idle();
        if in_use == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(in_use, 0, "connections in use while a wakeup is posted");
    let mut transaction = pool.begin().await.expect("begin");
    let locked = sqlx::query_scalar::<_, i64>(
        "SELECT event_position FROM deliveries WHERE state = 'pending' FOR UPDATE NOWAIT",
    )
    .fetch_all(&mut *transaction)
    .await
    .expect("the delivery row isn't held while posting");
    assert_eq!(locked.len(), 1);
    transaction.rollback().await.expect("rollback");

    // Once the runner answers, the delivery is recorded.
    let mut delivered = false;
    for _ in 0..100 {
        delivered = sqlx::query_scalar::<_, bool>(
            "SELECT COALESCE(bool_and(state = 'delivered' AND attempts = 1), false) FROM deliveries",
        )
        .fetch_one(&pool)
        .await
        .expect("delivery");
        if delivered {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(delivered, "the delivery is recorded after the post");

    shutdown.send(true).expect("stop worker");
    worker.await.expect("worker");
    agent_workspace_server::test_support::drop_schema(&admin, &schema)
        .await
        .expect("drop schema");
}

/// Pushes the agent's deliveries every 100 ms, as the pusher's jobs would,
/// until told to stop.
fn spawn_pusher(
    state: AppState,
    source_connection: String,
) -> (
    tokio::sync::watch::Sender<bool>,
    tokio::task::JoinHandle<()>,
) {
    let (shutdown, mut stopped) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(async move {
        loop {
            agent_workspace_server::events::catch_up(&state.pool)
                .await
                .expect("sequence events");
            let connection = sqlx::query_scalar::<_, uuid::Uuid>(
                "SELECT id FROM agent_connections WHERE source_connection_id = $1::uuid",
            )
            .bind(&source_connection)
            .fetch_optional(&state.pool)
            .await
            .expect("delivery side");
            if let Some(connection) = connection {
                agent_workspace_server::tenancy::system(
                    "events.log",
                    agent_workspace_server::delivery::push::push(&state, connection),
                )
                .await
                .expect("push");
            }
            tokio::select! {
                () = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
                _ = stopped.changed() => return,
            }
        }
    });
    (shutdown, worker)
}

/// Wait for the `count`th wakeup the test runner received.
/// The first push of one event type (a connection hears more than reply
/// events).
async fn next_push_of(
    received: &tokio::sync::Mutex<Vec<(String, String, String)>>,
    event_type: &str,
) -> (String, String, String) {
    for _ in 0..100 {
        if let Some(push) = received.lock().await.iter().find(|(_, _, body)| {
            serde_json::from_str::<Value>(body).is_ok_and(|body| body["type"] == event_type)
        }) {
            return push.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("no {event_type} push arrived");
}

/// The newest reply request on a conversation's timeline, as a browser sees it.
async fn latest_request(owner: &Owner, app: &axum::Router, conversation_id: &str) -> Value {
    let (status, timeline) = owner
        .call(
            app,
            "GET",
            &format!("/api/v1/conversations/{conversation_id}/timeline"),
            None,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{timeline}");
    timeline["replyRequests"][0].clone()
}

async fn request_id(pool: &PgPool, conversation_id: &str, agent: &str, status: &str) -> String {
    sqlx::query_scalar::<_, String>(
        r#"
        SELECT id::text FROM reply_requests
        WHERE conversation_id = $1::uuid AND agent_actor_id = $2::uuid AND status = $3
        "#,
    )
    .bind(conversation_id)
    .bind(agent)
    .bind(status)
    .fetch_one(pool)
    .await
    .expect("exactly one request")
}

async fn statuses(pool: &PgPool, requests: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for request in requests {
        found.push(
            sqlx::query_scalar::<_, String>(
                "SELECT status FROM reply_requests WHERE id = $1::uuid",
            )
            .bind(request)
            .fetch_one(pool)
            .await
            .expect("request status"),
        );
    }
    found
}

async fn reasons(pool: &PgPool, requests: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for request in requests {
        found.push(
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT reason FROM reply_requests WHERE id = $1::uuid",
            )
            .bind(request)
            .fetch_one(pool)
            .await
            .expect("request reason")
            .unwrap_or_default(),
        );
    }
    found
}

async fn answer(agent: &AgentSession, app: &axum::Router, text: &str) {
    let request = only_request(agent, app).await;
    let claim = agent
        .tool(
            app,
            "reply_claim",
            json!({ "requestId": request["requestId"] }),
        )
        .await;
    let generation = claim["value"]["request"]["generation"].clone();
    let sent = agent
        .tool(
            app,
            "reply_send",
            json!({ "requestId": request["requestId"], "generation": generation, "text": text }),
        )
        .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
}

async fn only_request(agent: &AgentSession, app: &axum::Router) -> Value {
    let inbox = agent.tool(app, "inbox_list", json!({})).await;
    let requests = inbox["value"]["requests"].as_array().expect("requests");
    assert_eq!(requests.len(), 1, "{inbox}");
    requests[0].clone()
}

async fn inbox_len(agent: &AgentSession, app: &axum::Router) -> usize {
    agent.tool(app, "inbox_list", json!({})).await["value"]["requests"]
        .as_array()
        .expect("requests")
        .len()
}

async fn agent_messages(pool: &PgPool, conversation_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        r#"
        SELECT count(*) FROM messages message
        JOIN actors actor ON actor.id = message.author_actor_id
        WHERE message.conversation_id = $1::uuid AND actor.kind = 'external_agent'
        "#,
    )
    .bind(conversation_id)
    .fetch_one(pool)
    .await
    .expect("count agent messages")
}

struct Fixture {
    admin: PgPool,
    schema: String,
    pool: PgPool,
    app: axum::Router,
    owner: Owner,
    /// The organization's direct-messages space, where groups live.
    space: String,
}

/// A fresh schema with the owner logged in, or None without PostgreSQL.
async fn fixture(prefix: &str) -> Option<Fixture> {
    let Ok(database_url) = std::env::var("AGENT_WORKSPACE_DATABASE_URL") else {
        eprintln!("skipping PostgreSQL integration test: AGENT_WORKSPACE_DATABASE_URL is unset");
        return None;
    };
    let admin = PgPoolOptions::new()
        .max_connections(2)
        .connect(&database_url)
        .await
        .expect("connect to PostgreSQL");
    let schema = format!("{prefix}_{}", Uuid::now_v7().simple());
    admin
        .execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .expect("create schema");
    let pool = schema_pool(&database_url, &schema).await;
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("apply migrations");
    bootstrap_admin(
        &pool,
        BootstrapCommand {
            login_name: "owner".to_owned(),
            display_name: "Owner".to_owned(),
            organization_name: Some("Reply Organization".to_owned()),
            organization_slug: Some(format!("replies-{}", Uuid::now_v7().simple())),
            adopt_actor_id: None,
            organization_id: None,
        },
        PASSWORD.to_owned(),
    )
    .await
    .expect("bootstrap owner");
    let app = test_app(pool.clone(), &database_url);
    let owner = Owner::login(&app).await;
    let (_, overview) = owner
        .call(&app, "GET", "/api/v1/direct", None, Value::Null)
        .await;
    let space = overview["workspaceSpaceId"]
        .as_str()
        .expect("space")
        .to_owned();
    Some(Fixture {
        admin,
        schema,
        pool,
        app,
        owner,
        space,
    })
}

struct Owner {
    cookie: String,
    csrf: String,
}

struct Agent {
    actor_id: String,
    connection_id: String,
    token: String,
}

struct AgentSession {
    token: String,
    session_id: String,
}

impl Owner {
    async fn login(app: &axum::Router) -> Self {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header("origin", "http://127.0.0.1:3100")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&json!({ "loginName": "owner", "password": PASSWORD }))
                            .expect("login body"),
                    ))
                    .expect("login request"),
            )
            .await
            .expect("login response");
        assert_eq!(response.status(), StatusCode::OK);
        let cookies = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok()?.split(';').next().map(str::to_owned))
            .collect::<Vec<_>>();
        let csrf = cookies
            .iter()
            .find_map(|cookie| cookie.strip_prefix("agent_workspace_csrf="))
            .expect("CSRF cookie")
            .to_owned();
        Self {
            cookie: cookies.join("; "),
            csrf,
        }
    }

    async fn call(
        &self,
        app: &axum::Router,
        method: &str,
        uri: &str,
        idempotency_key: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("origin", "http://127.0.0.1:3100")
            .header("cookie", &self.cookie)
            .header("x-csrf-token", &self.csrf);
        if let Some(key) = idempotency_key {
            builder = builder.header("idempotency-key", key);
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&body).expect("body"))
        };
        let response = app
            .clone()
            .oneshot(builder.body(body).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000)
            .await
            .expect("body");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn say(&self, app: &axum::Router, conversation_id: &str, key: &str, text: &str) {
        let (status, body) = self
            .call(
                app,
                "POST",
                &format!("/api/v1/conversations/{conversation_id}/messages"),
                Some(key),
                json!({ "content": { "version": 1, "nodes": [{ "type": "text", "text": text }] } }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    async fn post(&self, app: &axum::Router, uri: &str, key: &str, nodes: Value) {
        let (status, body) = self
            .call(
                app,
                "POST",
                uri,
                Some(key),
                json!({ "content": { "version": 1, "nodes": nodes } }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    /// A new project in the owner's organization.
    async fn project(&self, app: &axum::Router, pool: &PgPool, space: &str, key: &str) -> String {
        let organization_id = sqlx::query_scalar::<_, String>(
            // The direct scope is no space: then the owner's workspace.
            "SELECT COALESCE( \
                 (SELECT organization_id FROM projects WHERE id = $1::uuid), \
                 (SELECT id FROM organizations WHERE id <> direct_scope_id() \
                  ORDER BY created_at LIMIT 1))::text",
        )
        .bind(space)
        .fetch_one(pool)
        .await
        .expect("organization");
        let (status, project) = self
            .call(
                app,
                "POST",
                &format!("/api/v2/w/{}/ops/space_create", organization_id),
                Some(&format!("project-{key}")),
                json!({"key": key, "name": key, "shape": {}}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{project}");
        let project = project["value"].clone();
        project["id"].as_str().expect("project").to_owned()
    }

    async fn add_agent(&self, app: &axum::Router, space: &str, name: &str, handle: &str) -> Agent {
        let (status, created) = self
            .call(
                app,
                "POST",
                &format!("/api/v1/projects/{space}/external-agents"),
                None,
                json!({
                    "connectionName": name,
                    "displayName": name,
                    "handle": handle,
                    "role": "member",
                    "scopes": ["read", "write", "events"]
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        Agent {
            actor_id: created["connection"]["actorId"]
                .as_str()
                .expect("actor")
                .to_owned(),
            connection_id: created["connection"]["id"]
                .as_str()
                .expect("connection")
                .to_owned(),
            token: created["oneTimeCredential"]["token"]
                .as_str()
                .expect("token")
                .to_owned(),
        }
    }
}

impl Agent {
    async fn connect(&self, app: &axum::Router) -> AgentSession {
        let response = mcp(
            app,
            &self.token,
            None,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "test-agent", "version": "1" }
                }
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let session_id = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .expect("session")
            .to_owned();
        let initialized = mcp(
            app,
            &self.token,
            Some(&session_id),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert_eq!(initialized.status(), StatusCode::ACCEPTED);
        AgentSession {
            token: self.token.clone(),
            session_id,
        }
    }
}

impl AgentSession {
    async fn tool(&self, app: &axum::Router, name: &str, arguments: Value) -> Value {
        let response = mcp(
            app,
            &self.token,
            Some(&self.session_id),
            json!({
                "jsonrpc": "2.0", "id": crate::support::app::next_request_id(), "method": "tools/call",
                "params": { "name": name, "arguments": crate::support::app::agent_names(arguments) }
            }),
        )
        .await;
        let bytes = to_bytes(response.into_body(), 1_000_000)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
        let json = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|line| !line.trim().is_empty())
            .unwrap_or(&text);
        let value: Value = serde_json::from_str(json).expect("MCP JSON");
        value
            .pointer("/result/structuredContent")
            .cloned()
            .unwrap_or_else(|| panic!("no structured content: {value}"))
    }
}

async fn mcp(
    app: &axum::Router,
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
    app.clone()
        .oneshot(
            request
                .body(Body::from(serde_json::to_vec(&payload).expect("JSON")))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response")
}

/// The worker's state, allowed to deliver wakeups to `trusted_origin`.
fn test_state_trusting(pool: PgPool, trusted_origin: &str) -> AppState {
    let database_url =
        std::env::var("AGENT_WORKSPACE_DATABASE_URL").expect("database URL for the test state");
    let config = AppConfig::from_values(&BTreeMap::from([
        ("AGENT_WORKSPACE_DATABASE_URL".to_owned(), database_url),
        (
            "AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS".to_owned(),
            trusted_origin.to_owned(),
        ),
    ]))
    .expect("test configuration");
    let supervisors = SupervisorRegistry::new(&config).expect("supervisors");
    AppState {
        config: Arc::new(config),
        pool,
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(32),
        supervisors,
    }
}

fn test_app(pool: PgPool, database_url: &str) -> axum::Router {
    let config = AppConfig::from_values(&BTreeMap::from([(
        "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
        database_url.to_owned(),
    )]))
    .expect("test configuration");
    let supervisors = SupervisorRegistry::new(&config).expect("supervisors");
    router(AppState {
        config: Arc::new(config),
        pool,
        rate_limits: RateLimiters::default(),
        realtime: RealtimeHub::new(32),
        supervisors,
    })
}

async fn schema_pool(database_url: &str, schema: &str) -> PgPool {
    let schema = Arc::new(schema.to_owned());
    PgPoolOptions::new()
        .max_connections(4)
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
        .expect("connect schema pool")
}

async fn request_status(pool: &sqlx::PgPool, request_id: &str) -> String {
    sqlx::query_scalar::<_, String>("SELECT status FROM reply_requests WHERE id = $1::uuid")
        .bind(request_id)
        .fetch_one(pool)
        .await
        .expect("request status")
}
