//! The server's background rounds (the sweeps that run every few seconds
//! for every workspace at once) against rows of every kind of place. A
//! round reads rows nobody is looking at, so one it can't read fails
//! silently and, because the round takes the oldest rows first, fails
//! again on every pass: the row is never dealt with and neither is
//! anything queued behind it.

use serde_json::json;
use uuid::Uuid;

use crate::support::{app::send, callers::drain_events, run_due_jobs, world::WorldBuilder};

/// AWD-276: a DM is in no space, so its reply request has no `project_id`.
/// The sweep that marks unanswered requests read that column as always
/// there, failed on the first DM request an agent left unclaimed, and
/// failed again every three seconds from then on, for every workspace.
#[tokio::test]
async fn the_reply_sweep_handles_a_request_in_a_dm() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .private_group("planning", &["rook"])
        .build("rounds_reply_sweep_dm")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let rook = &world.agents["rook"];
    let dm = &world.conversations["lena+rook"];

    // Lena writes to the agent in their DM, and in a channel: two asks.
    let (status, sent) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({"conversationId": dm, "text": "are you there?"}),
        )
        .await;
    assert!(status.is_success(), "{sent}");
    drain_events(&world.state).await;
    let asked = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM reply_requests \
         WHERE agent_actor_id = $1 AND status = 'pending' AND project_id IS NULL",
    )
    .bind(rook.actor)
    .fetch_one(pool)
    .await
    .expect("requests");
    assert_eq!(asked, 1, "the DM message asks the agent for a reply");

    // Nobody picks it up within the claim window.
    sqlx::query(
        "UPDATE reply_requests SET claim_due_at = now() - interval '1 second' \
         WHERE agent_actor_id = $1",
    )
    .bind(rook.actor)
    .execute(pool)
    .await
    .expect("past due");
    agent_workspace_server::replies::mark_unresponsive(pool)
        .await
        .expect("the sweep reads a request that is in no space");
    let marked = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM reply_requests \
         WHERE agent_actor_id = $1 AND unresponsive_at IS NOT NULL",
    )
    .bind(rook.actor)
    .fetch_one(pool)
    .await
    .expect("marked");
    assert_eq!(marked, 1, "the request is marked as unanswered");

    // The agent's owner writes to it in a DM of their own. They take part,
    // so they are the one told that it never answered.
    let (status, opened) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({"actorId": rook.actor}),
        ),
    )
    .await;
    assert!(status.is_success(), "{opened}");
    let own_dm = opened["conversation"]["id"].as_str().expect("DM");
    let (status, sent) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({"conversationId": own_dm, "text": "and now?"}),
        )
        .await;
    assert!(status.is_success(), "{sent}");
    drain_events(&world.state).await;
    sqlx::query(
        "UPDATE reply_requests SET claim_due_at = now() - interval '1 second' \
         WHERE agent_actor_id = $1 AND unresponsive_at IS NULL",
    )
    .bind(rook.actor)
    .execute(pool)
    .await
    .expect("past due");
    agent_workspace_server::replies::mark_unresponsive(pool)
        .await
        .expect("sweep");
    let told = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM notifications \
         WHERE recipient_actor_id = $1 AND kind = 'agent_unresponsive'",
    )
    .bind(world.owner.actor)
    .fetch_one(pool)
    .await
    .expect("notifications");
    assert_eq!(told, 1, "the owner hears once, for their own DM only");
    // And hears why, in words, rather than "agent unresponsive".
    let (status, inbox) = send(
        &world.app,
        world
            .owner
            .browser
            .request("GET", "/api/v1/inbox", None, json!(null)),
    )
    .await;
    assert!(status.is_success(), "{inbox}");
    let inbox = inbox.to_string();
    assert!(inbox.contains("hasn't answered you"), "{inbox}");
    assert!(!inbox.contains("agent unresponsive"), "{inbox}");

    // A later hour, another place: the owner asks the agent in a group
    // and it stays silent there too. That alert is its own, and opens the
    // group; the first one still opens the DM.
    sqlx::query("DELETE FROM notification_occurrences WHERE recipient_actor_id = $1")
        .bind(world.owner.actor)
        .execute(pool)
        .await
        .expect("an hour later");
    let group = &world.conversations["planning"];
    let (status, sent) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({"conversationId": group, "content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": rook.actor},
                {"type": "text", "text": " and here?"}
            ]}}),
        )
        .await;
    assert!(status.is_success(), "{sent}");
    drain_events(&world.state).await;
    sqlx::query(
        "UPDATE reply_requests SET claim_due_at = now() - interval '1 second' \
         WHERE agent_actor_id = $1 AND unresponsive_at IS NULL",
    )
    .bind(rook.actor)
    .execute(pool)
    .await
    .expect("past due");
    agent_workspace_server::replies::mark_unresponsive(pool)
        .await
        .expect("sweep");
    let mut opens = sqlx::query_scalar::<_, String>(
        "SELECT conversation_id::text FROM notifications \
         WHERE recipient_actor_id = $1 AND kind = 'agent_unresponsive'",
    )
    .bind(world.owner.actor)
    .fetch_all(pool)
    .await
    .expect("notifications");
    opens.sort();
    let mut places = vec![own_dm.to_owned(), group.clone()];
    places.sort();
    assert_eq!(opens, places, "each alert opens the place it is about");
    world.finish().await;
}

/// A sweep marks a batch of rows in one transaction, the longest due
/// first. When one row's work failed, the batch was undone and that row
/// was first again next round: the sweep failed for every workspace until
/// someone read the log. Each row's work is now undone alone. Here the
/// alert for one agent's unanswered request can't be written; the other
/// agent's is, and both requests are marked.
#[tokio::test]
async fn one_request_the_reply_sweep_cant_finish_doesnt_hold_back_the_rest() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("rounds_reply_sweep_apart")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let mut dms = Vec::new();
    for handle in ["rook", "wren"] {
        let agent = &world.agents[handle];
        let (status, opened) = send(
            &world.app,
            world.owner.browser.request(
                "POST",
                "/api/v1/direct/dms",
                None,
                json!({"actorId": agent.actor}),
            ),
        )
        .await;
        assert!(status.is_success(), "{opened}");
        let dm = opened["conversation"]["id"]
            .as_str()
            .expect("DM")
            .parse::<Uuid>()
            .expect("UUID");
        let (status, sent) = world
            .owner
            .browser
            .op_in(
                &world.app,
                world.organization,
                "message_send",
                json!({"conversationId": dm, "text": "are you there?"}),
            )
            .await;
        assert!(status.is_success(), "{sent}");
        dms.push(dm);
    }
    drain_events(&world.state).await;
    // Both lapse, the first agent's request first.
    for (handle, seconds) in [("rook", 2), ("wren", 1)] {
        let aged = sqlx::query(
            "UPDATE reply_requests SET claim_due_at = now() - make_interval(secs => $2) \
             WHERE agent_actor_id = $1 AND status = 'pending'",
        )
        .bind(world.agents[handle].actor)
        .bind(f64::from(seconds))
        .execute(pool)
        .await
        .expect("past due");
        assert_eq!(aged.rows_affected(), 1, "{handle} was asked once");
    }
    // The alert about the first agent's DM can't be written.
    sqlx::raw_sql(&format!(
        "CREATE FUNCTION refuse_for_the_test() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'refused for the test'; END $$; \
         CREATE TRIGGER refuse_for_the_test BEFORE INSERT ON notifications FOR EACH ROW \
         WHEN (NEW.conversation_id = '{}') EXECUTE FUNCTION refuse_for_the_test()",
        dms[0]
    ))
    .execute(pool)
    .await
    .expect("trigger");

    agent_workspace_server::replies::mark_unresponsive(pool)
        .await
        .expect("the sweep goes on past the row it can't finish");
    let marked = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM reply_requests WHERE unresponsive_at IS NOT NULL",
    )
    .fetch_one(pool)
    .await
    .expect("marked");
    assert_eq!(marked, 2, "both requests are marked as unanswered");
    let told = sqlx::query_scalar::<_, Uuid>(
        "SELECT conversation_id FROM notifications \
         WHERE recipient_actor_id = $1 AND kind = 'agent_unresponsive'",
    )
    .bind(world.owner.actor)
    .fetch_all(pool)
    .await
    .expect("notifications");
    assert_eq!(told, vec![dms[1]], "the owner hears about the other agent");
    world.finish().await;
}

/// A link in a DM. Once its preview is fetched, the job tells the open
/// timelines that show it; it read the message's space as required, so
/// for a DM the job failed after the fetch and was retried until it gave
/// up, and nobody with the DM open was told.
#[tokio::test]
async fn a_link_in_a_dm_gets_its_preview_without_a_failed_job() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .dm("lena", "mara")
        .build("rounds_dm_link_preview")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let (status, sent) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({
                "conversationId": world.conversations["lena+mara"],
                "text": "see https://example.com/post",
            }),
        )
        .await;
    assert!(status.is_success(), "{sent}");
    drain_events(&world.state).await;
    run_due_jobs(&world.state).await;
    let previews = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM link_previews")
        .fetch_one(pool)
        .await
        .expect("previews");
    assert_eq!(previews, 1, "the link has a preview row");
    let failed = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT kind, state, last_error FROM background_jobs WHERE last_error IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    .expect("jobs");
    assert!(failed.is_empty(), "jobs failed: {failed:?}");
    world.finish().await;
}

/// Every counted message and every call an agent makes adds a row to the
/// usage ledger. Nothing reads a row more than an hour old (the totals are
/// kept beside it), and nothing removed one, so the table only ever grew.
#[tokio::test]
async fn the_usage_ledger_is_trimmed_and_its_totals_stay() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("omar", "member")
        .agent("scout", "member")
        .dm("lena", "omar")
        .build("rounds_usage_ledger")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let dm = &world.conversations["lena+omar"];
    for text in ["first", "second"] {
        let (status, sent) = world.people["lena"]
            .browser
            .op_in(
                &world.app,
                world.organization,
                "message_send",
                json!({"conversationId": dm, "text": text}),
            )
            .await;
        assert!(status.is_success(), "{sent}");
    }
    let counted = || async {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT count(*) FROM usage_events WHERE meter = 'messages'), \
                    (SELECT COALESCE(sum(quantity), 0)::bigint FROM usage_counters \
                     WHERE meter = 'messages' AND period = 'month' AND scope_kind = 'workspace')",
        )
        .fetch_one(pool)
        .await
        .expect("usage")
    };
    assert_eq!(counted().await, (2, 2), "each message is in the ledger");

    // One of them is from last month and more.
    sqlx::query(
        "UPDATE usage_events SET created_at = now() - interval '36 days' \
         WHERE id = (SELECT id FROM usage_events WHERE meter = 'messages' ORDER BY id LIMIT 1)",
    )
    .execute(pool)
    .await
    .expect("aged");
    // Two webhook deliveries counted that long ago too: one was posted,
    // one is still pending (its webhook lost its address, say) and is
    // posted when it can be. The ledger row is how that post is known to
    // be counted already, so it stays while the delivery is pending.
    agent_workspace_server::events::catch_up(pool)
        .await
        .expect("sequence events");
    let connection = sqlx::query_scalar::<_, Uuid>("SELECT id FROM agent_connections LIMIT 1")
        .fetch_one(pool)
        .await
        .expect("a connection");
    let events = sqlx::query_as::<_, (i64, Uuid, String)>(
        "SELECT position, id, type FROM events WHERE workspace_id = $1 ORDER BY position LIMIT 2",
    )
    .bind(world.organization)
    .fetch_all(pool)
    .await
    .expect("two events");
    assert_eq!(events.len(), 2);
    for ((position, event, event_type), state) in events.iter().zip(["pending", "delivered"]) {
        sqlx::query(
            "INSERT INTO deliveries (connection_id, event_position, event_id, workspace_id, \
                 event_type, reason, state) VALUES ($1, $2, $3, $4, $5, 'visible', $6)",
        )
        .bind(connection)
        .bind(position)
        .bind(event)
        .bind(world.organization)
        .bind(event_type)
        .bind(state)
        .execute(pool)
        .await
        .expect("delivery");
        sqlx::query(
            "INSERT INTO usage_events (id, workspace_id, meter, quantity, source_kind, \
                 dedupe_key, created_at) \
             VALUES ($1, $2, 'deliveries', 1, 'delivery', $3, now() - interval '40 days')",
        )
        .bind(Uuid::now_v7())
        .bind(world.organization)
        .bind(format!("delivery:{connection}:{position}"))
        .execute(pool)
        .await
        .expect("its ledger row");
    }
    let delivery_rows = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM usage_events WHERE meter = 'deliveries'")
            .fetch_one(pool)
            .await
            .expect("delivery rows")
    };

    let removed = agent_workspace_server::retention::trim_usage_ledger(pool)
        .await
        .expect("the ledger is trimmed");
    assert_eq!(
        removed, 2,
        "the old message row and the posted delivery's row go"
    );
    assert_eq!(
        counted().await,
        (1, 2),
        "the recent row and the month's total stay"
    );
    assert_eq!(
        delivery_rows().await,
        1,
        "the pending delivery is still known to be counted"
    );
    // Once it is posted, its row goes with the next trim.
    sqlx::query("UPDATE deliveries SET state = 'delivered' WHERE state = 'pending'")
        .execute(pool)
        .await
        .expect("posted");
    let removed = agent_workspace_server::retention::trim_usage_ledger(pool)
        .await
        .expect("the ledger is trimmed");
    assert_eq!(removed, 1);
    assert_eq!(delivery_rows().await, 0);
}
