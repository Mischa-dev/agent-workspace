//! Notifications and the inbox (roadmap N1, N2). The costly failures are
//! silent: a notification (or its preview) reaching someone who can't see
//! the conversation, a removed message's text surviving in the inbox, one
//! occurrence delivered twice, someone changing another person's
//! notifications, and a comment @mention that reaches nobody.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    message_edits::{add_person, create_channel, direct_space, get, owner_id, remove, say},
    support::{
        app::{Browser, connect_app, initialize, send, tool},
        world::{Setup, create_project, setup},
    },
};

/// Runs the log's consumers until they have caught up, including the
/// events notifications themselves stage.
pub(super) async fn drain(setup: &Setup) {
    agent_workspace_server::events::catch_up(&setup.pool)
        .await
        .expect("catch up with the log");
}

pub(super) async fn inbox(setup: &Setup, browser: &Browser, query: &str) -> Value {
    let (status, page) = get(setup, browser, &format!("/api/v1/inbox{query}")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

fn items(page: &Value) -> &Vec<Value> {
    page["notifications"].as_array().expect("notifications")
}

fn mention(actor: Uuid, text: &str) -> Value {
    json!({
        "version": 1,
        "nodes": [
            {"type": "text", "text": text},
            {"type": "mention", "actorId": actor}
        ]
    })
}

/// Changes notifications through `notification_update`: its value when it
/// works, its whole answer when it doesn't.
async fn update(setup: &Setup, browser: &Browser, body: Value) -> (StatusCode, Value) {
    let (status, answer) = send(
        &setup.app,
        browser.request(
            "POST",
            "/api/v2/ops/notification_update",
            Some(&Uuid::now_v7().to_string()),
            body,
        ),
    )
    .await;
    if answer["outcome"] == "ok" {
        (status, answer["value"].clone())
    } else {
        (status, answer)
    }
}

async fn attention(setup: &Setup, browser: &Browser, project: &str) -> i64 {
    let (status, projects) = get(setup, browser, "/api/v1/projects").await;
    assert_eq!(status, StatusCode::OK, "{projects}");
    projects["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|candidate| candidate["id"] == project)
        .map_or(0, |found| found["attentionCount"].as_i64().expect("count"))
}

#[tokio::test]
async fn mentions_reach_the_person_once_and_follow_the_message() {
    let Some(setup) = setup("notify_mentions").await else {
        return;
    };
    let project = create_project(&setup, "NTF", "Notify").await;
    let general = create_channel(&setup, &project, "general").await;
    let owner = owner_id(&setup.pool).await;
    let (mara, mara_browser) = add_person(&setup, &[&project], "mara").await;
    let (_ben, ben_browser) = add_person(&setup, &[&project], "ben").await;

    let first = say(
        &setup,
        &setup.browser,
        &general,
        "m1",
        mention(mara, "Look at this palette "),
    )
    .await;
    drain(&setup).await;

    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    let item = &items(&page)[0];
    assert_eq!(item["kind"], "mention");
    assert_eq!(item["title"], "Owner mentioned you in #general");
    // The actor carries its kind, so the inbox can draw an agent as an agent.
    assert_eq!(item["actor"]["kind"], "human", "{item}");
    assert!(
        item["preview"]
            .as_str()
            .expect("preview")
            .contains("palette")
    );
    assert_eq!(item["read"], false);
    assert_eq!(item["count"], 1);
    assert!(
        item["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("/w/")
                && href.ends_with(&format!("/s/{project}/chat/{general}#message-{first}"))),
        "{item}"
    );
    assert_eq!(page["unreadCount"], 1);
    assert_eq!(attention(&setup, &mara_browser, &project).await, 1);

    // Nobody else hears about it, least of all the author.
    assert!(items(&inbox(&setup, &ben_browser, "").await).is_empty());
    assert!(items(&inbox(&setup, &setup.browser, "").await).is_empty());
    assert_eq!(attention(&setup, &setup.browser, &project).await, 0);

    // A second mention in the same channel collapses into the first.
    let second = say(
        &setup,
        &setup.browser,
        &general,
        "m2",
        mention(mara, "And this one "),
    )
    .await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["count"], 2);
    assert!(
        items(&page)[0]["preview"]
            .as_str()
            .expect("preview")
            .contains("this one")
    );

    // Events read again are applied once.
    sqlx::query("UPDATE event_consumers SET position = 0 WHERE name = 'notifications'")
        .execute(&setup.pool)
        .await
        .expect("replay events");
    drain(&setup).await;
    assert_eq!(
        items(&inbox(&setup, &mara_browser, "").await)[0]["count"],
        2
    );
    let rows = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM notification_occurrences WHERE recipient_actor_id = $1",
    )
    .bind(mara)
    .fetch_one(&setup.pool)
    .await
    .expect("occurrences");
    assert_eq!(rows, 2);

    // A removed message drops out, and its text was never copied.
    let (status, removed) = remove(&setup, &setup.browser, &general, &second).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page)[0]["count"], 1, "{page}");
    assert!(
        items(&page)[0]["preview"]
            .as_str()
            .expect("preview")
            .contains("palette")
    );
    for table in [
        "notifications",
        "notification_occurrences",
        "events",
        "event_staging",
    ] {
        assert_eq!(
            super::message_edits::copies(&setup.pool, table, "this one").await,
            0,
            "{table} keeps a copy"
        );
    }
    let (status, _) = remove(&setup, &setup.browser, &general, &first).await;
    assert_eq!(status, StatusCode::OK);
    drain(&setup).await;
    assert!(items(&inbox(&setup, &mara_browser, "").await).is_empty());

    // Losing access hides what was delivered.
    say(
        &setup,
        &setup.browser,
        &general,
        "m3",
        mention(mara, "Still there? "),
    )
    .await;
    drain(&setup).await;
    assert_eq!(items(&inbox(&setup, &mara_browser, "").await).len(), 1);
    sqlx::query(
        "UPDATE project_memberships SET enabled = false WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(project.parse::<Uuid>().expect("project"))
    .bind(mara)
    .execute(&setup.pool)
    .await
    .expect("disable membership");
    let page = inbox(&setup, &mara_browser, "").await;
    assert!(items(&page).is_empty(), "{page}");
    assert_eq!(page["unreadCount"], 0);
    let _ = owner;
}

#[tokio::test]
async fn private_conversations_notify_only_people_inside() {
    let Some(setup) = setup("notify_private").await else {
        return;
    };
    let space = direct_space(&setup).await;
    let (mara, mara_browser) = add_person(&setup, &[&space], "mara").await;
    let (pat, pat_browser) = add_person(&setup, &[&space], "pat").await;
    let (status, group) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            "/api/v1/direct/groups",
            Some("group-one"),
            json!({ "memberIds": [mara, pat] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    let group = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    say(
        &setup,
        &setup.browser,
        &group,
        "g1",
        mention(mara, "Secret plan "),
    )
    .await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert!(
        items(&page)[0]["href"]
            .as_str()
            .expect("href")
            .starts_with(&format!("/w/-/dm/{group}#message-"))
    );
    assert_eq!(items(&page)[0]["projectName"], "Messages");
    let item = items(&page)[0].clone();
    // C2.5: Pat is in the group and not mentioned: told of the message as a
    // direct message, never of Mara's mention.
    let pats = inbox(&setup, &pat_browser, "").await;
    assert!(
        items(&pats)
            .iter()
            .all(|notification| notification["kind"] == "direct_message"),
        "{pats}"
    );

    // Once removed from the group, what was delivered there is hidden.
    let (status, body) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/conversations/{group}/members/{mara}/remove"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let page = inbox(&setup, &mara_browser, "").await;
    assert!(items(&page).is_empty(), "{page}");
    assert_eq!(page["unreadCount"], 0);

    // Someone else's notification can't be changed.
    let (status, result) = update(
        &setup,
        &pat_browser,
        json!({"action": "archive", "ids": [item["id"]]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["updated"], json!([]));
}

#[tokio::test]
async fn a_comment_mention_reaches_the_person_and_the_attention_count() {
    let Some(setup) = setup("notify_tasks").await else {
        return;
    };
    let project = create_project(&setup, "TSK", "Tasks").await;
    let (ben, ben_browser) = add_person(&setup, &[&project], "ben").await;
    let base = format!("/api/v1/projects/{project}/work-items");

    // Assigned on creation.
    let (status, created) = crate::support::tasks::send(
        &setup.app,
        &setup.browser,
        "POST",
        &base,
        Some("task-one"),
        json!({"title": "Pick theme colours", "assigneeActorId": ben}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let task = created["id"].as_str().expect("task").to_owned();
    drain(&setup).await;
    let page = inbox(&setup, &ben_browser, "?category=tasks").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["kind"], "assigned");
    assert_eq!(items(&page)[0]["title"], "Owner assigned you TSK-1");
    assert!(
        items(&page)[0]["href"]
            .as_str()
            .is_some_and(|href| href.starts_with("/w/")
                && href.ends_with(&format!("/s/{project}/tasks/{task}"))),
        "{page}"
    );

    // Read it, so the comment is what brings the count back.
    let (status, _) = update(&setup, &ben_browser, json!({"action": "read", "all": true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(attention(&setup, &ben_browser, &project).await, 0);

    let (status, comment) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            "/api/v2/ops/task_comment_create",
            Some("comment-one"),
            json!({"taskId": task, "content": mention(ben, "Can you check the palette, ")}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comment}");
    drain(&setup).await;
    let page = inbox(&setup, &ben_browser, "?category=mentions").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["kind"], "mention");
    assert_eq!(items(&page)[0]["title"], "Owner mentioned you on TSK-1");
    assert!(
        items(&page)[0]["preview"]
            .as_str()
            .expect("preview")
            .contains("palette")
    );
    assert_eq!(attention(&setup, &ben_browser, &project).await, 1);

    // Ben watches the task he was assigned; Cara is in the project but
    // doesn't watch it. A rename reaches Ben only.
    let (_cara, cara_browser) = add_person(&setup, &[&project], "cara").await;
    let (status, updated) = crate::support::tasks::send(
        &setup.app,
        &setup.browser,
        "PATCH",
        &format!("{base}/{task}"),
        Some("rename-one"),
        json!({"expectedVersion": created["version"], "title": "Pick the theme colours"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    drain(&setup).await;
    let page = inbox(&setup, &ben_browser, "?category=tasks&view=unread").await;
    let watched = items(&page)
        .iter()
        .find(|item| item["kind"] == "task_changed")
        .unwrap_or_else(|| panic!("{page}"));
    assert_eq!(watched["title"], "Owner updated TSK-1");
    assert_eq!(page["unreadCount"], 2);
    assert!(items(&inbox(&setup, &cara_browser, "").await).is_empty());

    // A plain comment reaches watchers as a comment on the task (C1.4).
    let (status, comment) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            "/api/v2/ops/task_comment_create",
            Some("comment-two"),
            json!({"taskId": task, "content": {"version": 1, "nodes": [{"type": "text", "text": "Went with teal"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comment}");
    drain(&setup).await;
    let page = inbox(&setup, &ben_browser, "").await;
    let watched = items(&page)
        .iter()
        .filter(|item| item["kind"] == "thing_comment")
        .collect::<Vec<_>>();
    assert_eq!(watched.len(), 1, "{page}");
    assert_eq!(watched[0]["title"], "Owner commented on TSK-1");
    assert_eq!(watched[0]["preview"], "Went with teal");

    // Once Ben stops watching, changes stop reaching him.
    sqlx::query(
        "DELETE FROM follows WHERE target_kind = 'task' AND target_id = $1::uuid AND account_id = $2",
    )
        .bind(&task)
        .bind(ben)
        .execute(&setup.pool)
        .await
        .expect("stop watching");
    let (status, _) = update(
        &setup,
        &ben_browser,
        json!({"action": "archive", "all": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, comment) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            "/api/v2/ops/task_comment_create",
            Some("comment-three"),
            json!({"taskId": task, "content": {"version": 1, "nodes": [{"type": "text", "text": "One more"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comment}");
    drain(&setup).await;
    assert!(items(&inbox(&setup, &ben_browser, "").await).is_empty());
}

#[tokio::test]
async fn people_read_archive_snooze_and_restore_their_own() {
    let Some(setup) = setup("notify_actions").await else {
        return;
    };
    let project = create_project(&setup, "ACT", "Actions").await;
    let general = create_channel(&setup, &project, "general").await;
    let random = create_channel(&setup, &project, "random").await;
    let (mara, mara_browser) = add_person(&setup, &[&project], "mara").await;
    say(
        &setup,
        &setup.browser,
        &general,
        "a1",
        mention(mara, "One "),
    )
    .await;
    say(&setup, &setup.browser, &random, "a2", mention(mara, "Two ")).await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 2);
    assert_eq!(page["unreadCount"], 2);
    let newest = items(&page)[0]["id"].clone();
    let oldest = items(&page)[1]["id"].clone();

    // Pages by cursor.
    let first = inbox(&setup, &mara_browser, "?limit=1").await;
    assert_eq!(items(&first).len(), 1);
    let cursor = first["nextCursor"].as_str().expect("cursor");
    let second = inbox(&setup, &mara_browser, &format!("?limit=1&cursor={cursor}")).await;
    assert_eq!(items(&second)[0]["id"], oldest);
    assert!(second["nextCursor"].is_null());

    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "read", "ids": [newest]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["unreadCount"], 1);

    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "archive", "ids": [newest]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(items(&inbox(&setup, &mara_browser, "").await).len(), 1);
    assert_eq!(
        items(&inbox(&setup, &mara_browser, "?view=archived").await).len(),
        1
    );

    let tomorrow = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "snooze", "ids": [oldest], "snoozeUntil": tomorrow}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["unreadCount"], 0);
    assert!(items(&inbox(&setup, &mara_browser, "").await).is_empty());
    assert_eq!(
        items(&inbox(&setup, &mara_browser, "?view=snoozed").await).len(),
        1
    );

    // A past snooze is refused.
    let (status, _) = update(
        &setup,
        &mara_browser,
        json!({"action": "snooze", "ids": [oldest], "snoozeUntil": "2020-01-01T00:00:00Z"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // When the snooze ends it comes back unread.
    sqlx::query("UPDATE notifications SET snoozed_until = now() - interval '1 minute' WHERE recipient_actor_id = $1")
        .bind(mara)
        .execute(&setup.pool)
        .await
        .expect("end snooze");
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1);
    assert_eq!(page["unreadCount"], 1);

    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "restore", "ids": [newest]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(items(&inbox(&setup, &mara_browser, "").await).len(), 2);

    // A new mention in an archived group starts a fresh row.
    let (status, _) = update(
        &setup,
        &mara_browser,
        json!({"action": "archive", "all": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    say(
        &setup,
        &setup.browser,
        &general,
        "a3",
        mention(mara, "Three "),
    )
    .await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["count"], 1);

    // The browser is told about each change.
    let announced = sqlx::query_scalar::<_, i64>(
        &format!(
"SELECT count(*) FROM {n} outbox WHERE event_type = 'notifications.updated' AND resource_id = $1",
 n = crate::support::NOTICES
),
    )
    .bind(mara)
    .fetch_one(&setup.pool)
    .await
    .expect("announcements");
    assert!(announced >= 3, "{announced}");
    // A change Mara makes names her and the call's request.
    let attributed = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE legacy_type = 'notifications.updated' \
         AND actor_account_id = $1 AND request_id IS NOT NULL",
    )
    .bind(mara)
    .fetch_one(&setup.pool)
    .await
    .expect("attribution");
    assert!(attributed >= 1, "{attributed}");
}

#[tokio::test]
async fn snoozed_until_activity_comes_back_with_the_next_occurrence() {
    let Some(setup) = setup("notify_wake").await else {
        return;
    };
    let project = create_project(&setup, "WAKE", "Wake").await;
    let general = create_channel(&setup, &project, "general").await;
    let random = create_channel(&setup, &project, "random").await;
    let (mara, mara_browser) = add_person(&setup, &[&project], "mara").await;
    say(
        &setup,
        &setup.browser,
        &general,
        "w1",
        mention(mara, "One "),
    )
    .await;
    say(&setup, &setup.browser, &random, "w2", mention(mara, "Two ")).await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    let row = |page: &Value, words: &str| {
        items(page)
            .iter()
            .find(|item| item["preview"].as_str().unwrap_or("").contains(words))
            .cloned()
    };
    let one = row(&page, "One").expect("one")["id"].clone();
    let two = row(&page, "Two").expect("two")["id"].clone();

    // One until something new; Two until tomorrow.
    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "snooze_until_activity", "ids": [one]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let tomorrow = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let (status, result) = update(
        &setup,
        &mara_browser,
        json!({"action": "snooze", "ids": [two], "snoozeUntil": tomorrow}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["unreadCount"], 0);
    let snoozed = inbox(&setup, &mara_browser, "?view=snoozed").await;
    let waiting = row(&snoozed, "One").expect("one is snoozed");
    assert_eq!(waiting["untilActivity"], true, "{snoozed}");
    assert!(waiting["snoozedUntil"].is_null(), "{snoozed}");
    // A time isn't allowed with it.
    let (status, _) = update(
        &setup,
        &mara_browser,
        json!({"action": "snooze_until_activity", "ids": [one], "snoozeUntil": tomorrow}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Something new on each: One comes back unread at once, Two waits.
    say(
        &setup,
        &setup.browser,
        &general,
        "w3",
        mention(mara, "Three "),
    )
    .await;
    say(
        &setup,
        &setup.browser,
        &random,
        "w4",
        mention(mara, "Four "),
    )
    .await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["id"], one, "{page}");
    assert_eq!(items(&page)[0]["read"], false, "{page}");
    assert_eq!(items(&page)[0]["untilActivity"], false, "{page}");
    assert_eq!(page["unreadCount"], 1);
    let snoozed = inbox(&setup, &mara_browser, "?view=snoozed").await;
    assert_eq!(items(&snoozed).len(), 1, "{snoozed}");
    assert_eq!(items(&snoozed)[0]["id"], two, "{snoozed}");

    // A mention can be answered in place: it names its conversation.
    assert_eq!(
        items(&page)[0]["replyConversationId"],
        general.as_str(),
        "{page}"
    );
}

#[tokio::test]
async fn apps_connected_by_a_person_see_their_notifications() {
    let Some(setup) = setup("notify_mcp").await else {
        return;
    };
    let project = create_project(&setup, "MCN", "Mcp").await;
    let general = create_channel(&setup, &project, "general").await;
    let (mara, mara_browser) = add_person(&setup, &[&project], "mara").await;
    say(
        &setup,
        &setup.browser,
        &general,
        "c1",
        mention(mara, "Ping "),
    )
    .await;
    drain(&setup).await;

    let token = connect_app(&setup.app, &mara_browser, "Mara's app", "full").await;
    let session = initialize(&setup.app, &token).await.expect("MCP session");
    let briefing = tool(&setup.app, &token, &session, "briefing_get", json!({})).await;
    assert_eq!(briefing["outcome"], "ok", "{briefing}");
    // The mention is listed once, as a mention, not again as a
    // notification.
    assert_eq!(
        briefing["value"]["mentions"][0]["text"], "Ping @mara",
        "{briefing}"
    );

    let listed = tool(&setup.app, &token, &session, "notification_list", json!({})).await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    let id = listed["value"]["notifications"][0]["id"].clone();
    assert_eq!(listed["value"]["unreadCount"], 1);

    let marked = tool(
        &setup.app,
        &token,
        &session,
        "notification_update",
        json!({"ids": [id], "action": "archive"}),
    )
    .await;
    assert_eq!(marked["outcome"], "ok", "{marked}");
    assert_eq!(marked["value"]["unreadCount"], 0);
    assert!(items(&inbox(&setup, &mara_browser, "").await).is_empty());

    // A read-only connection can look but not change.
    let reader = connect_app(&setup.app, &mara_browser, "Reader", "read").await;
    let reader_session = initialize(&setup.app, &reader).await.expect("reader");
    let refused = tool(
        &setup.app,
        &reader,
        &reader_session,
        "notification_update",
        json!({"ids": [id], "action": "restore"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
}

fn text(text: &str) -> Value {
    json!({"version": 1, "nodes": [{"type": "text", "text": text}]})
}

#[tokio::test]
async fn everyone_reaches_the_people_who_can_see_the_conversation() {
    let Some(setup) = setup("notify_everyone").await else {
        return;
    };
    let project = create_project(&setup, "ALL", "Everyone").await;
    let general = create_channel(&setup, &project, "general").await;
    let space = direct_space(&setup).await;
    let (mara, mara_browser) = add_person(&setup, &[&project, &space], "mara").await;
    let (_ben, ben_browser) = add_person(&setup, &[&project], "ben").await;
    let (_pat, pat_browser) = add_person(&setup, &[&space], "pat").await;

    // An email address or a longer word isn't @everyone.
    say(
        &setup,
        &ben_browser,
        &general,
        "e0",
        text("Write to team@everyone.dev or @everyones"),
    )
    .await;
    drain(&setup).await;
    assert!(items(&inbox(&setup, &mara_browser, "").await).is_empty());

    // In a channel, every member who can see it hears, but not the author.
    say(
        &setup,
        &ben_browser,
        &general,
        "e1",
        text("@everyone standup in 5"),
    )
    .await;
    drain(&setup).await;
    for browser in [&setup.browser, &mara_browser] {
        let page = inbox(&setup, browser, "").await;
        assert_eq!(items(&page).len(), 1, "{page}");
        assert_eq!(items(&page)[0]["kind"], "mention");
    }
    assert!(items(&inbox(&setup, &ben_browser, "").await).is_empty());
    assert!(items(&inbox(&setup, &pat_browser, "").await).is_empty());

    // C2.16: @here reaches only the people online now who aren't away.
    let standup = create_channel(&setup, &project, "standup").await;
    let (sam, sam_browser) = add_person(&setup, &[&project], "sam").await;
    let (_lee, lee_browser) = add_person(&setup, &[&project], "lee").await;
    let owner = owner_id(&setup.pool).await;
    for online in [owner, mara, sam] {
        sqlx::query(
            "INSERT INTO realtime_connections (id, account_id, instance_id) VALUES ($1, $2, $3)",
        )
        .bind(Uuid::now_v7())
        .bind(online)
        .bind(Uuid::now_v7())
        .execute(&setup.pool)
        .await
        .expect("online");
    }
    sqlx::query(
        "INSERT INTO account_statuses (id, account_id, away_until) \
         VALUES ($1, $2, now() + interval '1 hour')",
    )
    .bind(Uuid::now_v7())
    .bind(mara)
    .execute(&setup.pool)
    .await
    .expect("away");
    say(
        &setup,
        &ben_browser,
        &standup,
        "e1h",
        text("@here quick one"),
    )
    .await;
    drain(&setup).await;
    assert_eq!(items(&inbox(&setup, &setup.browser, "").await).len(), 2);
    assert_eq!(items(&inbox(&setup, &sam_browser, "").await).len(), 1);
    assert_eq!(
        items(&inbox(&setup, &mara_browser, "").await).len(),
        1,
        "away"
    );
    assert!(
        items(&inbox(&setup, &lee_browser, "").await).is_empty(),
        "offline"
    );

    // In a group, only the people inside it, even though others share the
    // Messages space; naming someone as well notifies them once.
    let (status, group) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            "/api/v1/direct/groups",
            Some("group-everyone"),
            json!({ "memberIds": [mara] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    let group = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    say(
        &setup,
        &setup.browser,
        &group,
        "e2",
        json!({"version": 1, "nodes": [
            {"type": "text", "text": "@Everyone, and especially "},
            {"type": "mention", "actorId": mara}
        ]}),
    )
    .await;
    drain(&setup).await;
    let page = inbox(&setup, &mara_browser, "").await;
    let in_group = items(&page)
        .iter()
        .filter(|item| {
            item["href"]
                .as_str()
                .is_some_and(|href| href.starts_with(&format!("/w/-/dm/{group}")))
        })
        .collect::<Vec<_>>();
    assert_eq!(in_group.len(), 1, "{page}");
    assert_eq!(in_group[0]["count"], 1, "{page}");
    assert!(items(&inbox(&setup, &pat_browser, "").await).is_empty());
}

/// P0.5: a person reading through a connected app reads their mentions too,
/// with mark_read and with conversation_get's markRead, the same as in the
/// browser, so the inbox empties and no push or email goes out later.
#[tokio::test]
async fn reading_through_a_connected_app_reads_the_mentions() {
    let Some(setup) = setup("notify_app_reads").await else {
        return;
    };
    let project = create_project(&setup, "NTA", "Notify apps").await;
    let general = create_channel(&setup, &project, "general").await;
    let random = create_channel(&setup, &project, "random").await;
    let (mara, mara_browser) = add_person(&setup, &[&project], "mara").await;
    say(
        &setup,
        &setup.browser,
        &general,
        "a1",
        mention(mara, "One "),
    )
    .await;
    say(&setup, &setup.browser, &random, "a2", mention(mara, "Two ")).await;
    drain(&setup).await;
    assert_eq!(inbox(&setup, &mara_browser, "").await["unreadCount"], 2);

    let token = connect_app(&setup.app, &mara_browser, "Mara's app", "full").await;
    let session = initialize(&setup.app, &token).await.expect("app MCP");
    let marked = tool(
        &setup.app,
        &token,
        &session,
        "conversation_mark_read",
        json!({"conversationId": general}),
    )
    .await;
    assert_eq!(marked["outcome"], "ok", "{marked}");
    assert_eq!(inbox(&setup, &mara_browser, "").await["unreadCount"], 1);

    let read = tool(
        &setup.app,
        &token,
        &session,
        "conversation_get",
        json!({"conversationId": random, "markRead": true}),
    )
    .await;
    assert_eq!(read["outcome"], "ok", "{read}");
    assert_eq!(inbox(&setup, &mara_browser, "").await["unreadCount"], 0);
    let unread = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM notifications WHERE recipient_actor_id = $1 AND read_at IS NULL",
    )
    .bind(mara)
    .fetch_one(&setup.pool)
    .await
    .expect("unread notifications");
    assert_eq!(unread, 0);
}

/// P0.36: a page comment's notification holds ids, and the inbox reads the
/// comment's words live. Since C1.5 a page comment is a message in the
/// page's discussion, so the page's maker hears of it as a follower, and
/// its removal reaches the inbox.
#[tokio::test]
async fn page_comment_notifications_never_hold_the_words() {
    let Some(setup) = setup("notify_page_text").await else {
        return;
    };
    let work = create_project(&setup, "WORK", "Work").await;
    let (_, bea) = add_person(&setup, &[&work], "bea").await;
    let (status, page) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/pages"),
            None,
            json!({"title": "Quarterly plan", "body": "Numbers to come."}),
        ),
    )
    .await;
    assert!(status.is_success(), "{page}");
    let page = page["id"].as_str().expect("page").to_owned();
    let (status, comment) = send(
        &setup.app,
        bea.request(
            "POST",
            "/api/v2/ops/page_comment_create",
            Some(&uuid::Uuid::now_v7().to_string()),
            json!({"pageId": page, "text": "the budget is 40k"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{comment}");
    let comment_id = comment["value"]["commentId"]
        .as_str()
        .expect("comment id")
        .to_owned();
    drain(&setup).await;

    let owner = owner_id(&setup.pool).await;
    let stored = sqlx::query_scalar::<_, Value>(
        "SELECT detail FROM notifications WHERE kind = 'thing_comment' AND recipient_actor_id = $1",
    )
    .bind(owner)
    .fetch_one(&setup.pool)
    .await
    .expect("the page's maker has a notification")
    .to_string();
    assert!(!stored.contains("40k"), "{stored}");
    assert!(!stored.contains("Quarterly"), "{stored}");
    assert!(stored.contains(&page), "{stored}");

    let only = |page: Value| {
        let found = items(&page).clone();
        assert_eq!(found.len(), 1, "{page}");
        found[0].clone()
    };
    let item = only(inbox(&setup, &setup.browser, "").await);
    assert_eq!(item["preview"], "the budget is 40k", "{item}");

    // Removed: the inbox shows no words.
    let (status, removed) = send(
        &setup.app,
        bea.request(
            "POST",
            "/api/v2/ops/page_comment_update",
            Some(&uuid::Uuid::now_v7().to_string()),
            json!({"pageId": page, "commentId": comment_id, "delete": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    drain(&setup).await;
    let left = items(&inbox(&setup, &setup.browser, "").await).clone();
    assert!(
        left.iter().all(|item| item["preview"].is_null()),
        "{left:?}"
    );
}

/// C2.5: a DM or group tells its members (one row that counts up, and a
/// push), a thread you replied in tells you of the next reply, a level you
/// chose is never overwritten by following automatically, and a
/// conversation set to nothing tells you nothing.
#[tokio::test]
async fn dms_and_threads_reach_you() {
    let Some(world) = super::support::world::WorldBuilder::default()
        .project("TR")
        .person("lena", "member")
        .person("mara", "member")
        .person("nina", "member")
        .private_group("trio", &["lena", "mara", "nina"])
        .build("c2_5_reach")
        .await
    else {
        return;
    };
    let app = &world.app;
    let pool = world.pool();
    let project = world.project("TR").to_owned();
    let lena = &world.people["lena"];
    let mara = &world.people["mara"];
    let nina = &world.people["nina"];
    let group = world.conversations["trio"].clone();
    let post = |browser: &Browser, path: String, key: String, text: &str| {
        let request = browser.request(
            "POST",
            &path,
            Some(&key),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": text}]}}),
        );
        async move {
            let (status, sent) = send(app, request).await;
            assert!(status.is_success(), "{key}: {sent}");
        }
    };
    let level = |browser: &Browser, conversation: &str, level: Value| {
        let request = browser.request(
            "PUT",
            &format!("/api/v1/conversations/{conversation}/notification-level"),
            Some(&format!("level-{}", Uuid::now_v7())),
            json!({ "level": level }),
        );
        async move {
            let (status, body) = send(app, request).await;
            assert!(status.is_success(), "{body}");
            body
        }
    };
    let rows = |actor: Uuid, kind: &'static str| async move {
        sqlx::query_as::<_, (i32,)>(
            "SELECT repeat_count FROM notifications WHERE recipient_actor_id = $1 AND kind = $2",
        )
        .bind(actor)
        .bind(kind)
        .fetch_all(pool)
        .await
        .expect("notifications")
        .into_iter()
        .map(|(count,)| count)
        .collect::<Vec<_>>()
    };

    // Mara has a phone.
    let (status, device) = send(
        app,
        mara.browser.request(
            "POST",
            "/api/v1/push/subscriptions",
            Some("c2-5-phone"),
            json!({
                "endpoint": "https://fcm.googleapis.com/fcm/send/c2-5-reach",
                "keys": super::w9_capacity_and_push::device_keys(),
                "organizationId": world.organization,
            }),
        ),
    )
    .await;
    assert!(status.is_success(), "{device}");
    // Nina sets the group to nothing; Lena writes twice.
    level(&nina.browser, &group, json!("nothing")).await;
    for index in 0..2 {
        post(
            &lena.browser,
            format!("/api/v1/conversations/{group}/messages"),
            format!("trio-{index}"),
            "Lunch?",
        )
        .await;
    }
    super::support::callers::drain_outbox(&world.state).await;
    assert_eq!(
        rows(mara.actor, "direct_message").await,
        vec![2],
        "one row that counts up"
    );
    assert!(rows(nina.actor, "direct_message").await.is_empty());
    assert!(rows(lena.actor, "direct_message").await.is_empty());
    let pushes =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM background_jobs WHERE kind = $1")
            .bind(agent_workspace_server::push::DELIVER_KIND)
            .fetch_one(pool)
            .await
            .expect("push jobs");
    assert!(pushes > 0, "a DM pushes by default");

    // A thread Lena starts; Mara replies in it, so the next reply reaches her.
    let (status, channel) = send(
        app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{project}/channels"),
            Some("reach-general"),
            json!({"name": "general"}),
        ),
    )
    .await;
    assert!(status.is_success(), "{channel}");
    let channel = channel["conversation"]["id"]
        .as_str()
        .or_else(|| channel["id"].as_str())
        .expect("channel")
        .to_owned();
    let (status, thread) = send(
        app,
        lena.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/threads"),
            Some("reach-thread"),
            json!({"name": "Launch plan"}),
        ),
    )
    .await;
    assert!(status.is_success(), "{thread}");
    let thread = thread["conversation"]["id"]
        .as_str()
        .expect("thread")
        .to_owned();
    let in_thread = format!("/api/v1/threads/{thread}/messages");
    post(&mara.browser, in_thread.clone(), "reach-1".into(), "I'm in").await;
    // Nina chose mentions only for the thread before she posted there.
    let chosen = level(&nina.browser, &thread, json!("mentions")).await;
    assert_eq!(chosen["level"], "mentions", "{chosen}");
    post(&nina.browser, in_thread.clone(), "reach-2".into(), "Me too").await;
    post(&lena.browser, in_thread.clone(), "reach-3".into(), "Good").await;
    super::support::callers::drain_outbox(&world.state).await;
    assert_eq!(rows(mara.actor, "thread_reply").await.len(), 1);
    assert!(
        rows(nina.actor, "thread_reply").await.is_empty(),
        "her choice of mentions stands"
    );
    let (_, kept) = get_level(app, &nina.browser, &thread).await;
    assert_eq!(kept["level"], "mentions", "{kept}");
    // Lena started it: Mara's and Nina's replies reached her.
    assert_eq!(rows(lena.actor, "thread_reply").await.len(), 1);

    world.finish().await;
}

async fn get_level(
    app: &axum::Router,
    browser: &Browser,
    conversation: &str,
) -> (StatusCode, Value) {
    send(
        app,
        browser.request(
            "GET",
            &format!("/api/v1/conversations/{conversation}/notification-level"),
            None,
            Value::Null,
        ),
    )
    .await
}

/// C2.11: a saved inbox view is its owner's alone, filters only to spaces
/// they can open, never shows another space's rows, and keeps its place.
#[tokio::test]
async fn saved_inbox_views_keep_to_their_spaces() {
    let Some(setup) = setup("notify_views").await else {
        return;
    };
    let alpha = create_project(&setup, "ALP", "Alpha").await;
    let beta = create_project(&setup, "BET", "Beta").await;
    let gamma = create_project(&setup, "GAM", "Gamma").await;
    let general = create_channel(&setup, &alpha, "general").await;
    let other = create_channel(&setup, &beta, "general").await;
    let (mara, mara_browser) = add_person(&setup, &[&alpha, &beta], "mara").await;
    let (_, ben_browser) = add_person(&setup, &[&alpha, &beta], "ben").await;
    say(
        &setup,
        &setup.browser,
        &general,
        "v1",
        mention(mara, "Alpha "),
    )
    .await;
    say(&setup, &setup.browser, &other, "v2", mention(mara, "Beta ")).await;
    drain(&setup).await;

    // The list filtered to a space shows that space's rows only; the badge
    // still counts the whole inbox.
    let page = inbox(&setup, &mara_browser, &format!("?spaces={alpha}")).await;
    assert_eq!(items(&page).len(), 1, "{page}");
    assert_eq!(items(&page)[0]["projectId"], alpha.as_str());
    assert_eq!(page["unreadCount"], 2);
    let (status, _) = get(&setup, &mara_browser, "/api/v1/inbox?spaces=nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let workspace = setup.organization_id;
    let op = |browser: &Browser, name: &'static str, input: Value| {
        let request = browser.request(
            "POST",
            &format!("/api/v2/w/{workspace}/ops/{name}"),
            Some(&Uuid::now_v7().to_string()),
            input,
        );
        send(&setup.app, request)
    };
    // Unknown filter keys, and a space Mara can't open, are refused.
    for filter in [
        json!({"view": "unread", "who": "anyone"}),
        json!({"spaces": [gamma]}),
        json!({"spaces": [Uuid::now_v7()]}),
    ] {
        let (status, refused) = op(
            &mara_browser,
            "inbox_view_set",
            json!({"name": "Nope", "filter": filter}),
        )
        .await;
        assert!(!status.is_success(), "{refused}");
    }
    let (status, saved) = op(
        &mara_browser,
        "inbox_view_set",
        json!({"name": "Alpha", "filter": {"spaces": [alpha]}, "density": "compact"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, saved) = op(
        &mara_browser,
        "inbox_view_set",
        json!({"name": "Mentions", "filter": {"view": "unread", "category": "mentions"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let views = saved["value"]["views"].as_array().expect("views").clone();
    assert_eq!(views.len(), 2, "{saved}");
    assert_eq!(views[0]["name"], "Alpha");
    assert_eq!(views[0]["density"], "compact");
    assert_eq!(views[0]["filter"]["spaces"], json!([alpha]));
    let (alpha_view, mentions_view) = (views[0]["id"].clone(), views[1]["id"].clone());

    // Reordering persists.
    for (id, position) in [(&mentions_view, 0), (&alpha_view, 1)] {
        let (status, moved) = op(
            &mara_browser,
            "inbox_view_set",
            json!({"inboxViewId": id, "position": position}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{moved}");
    }
    let (_, listed) = op(&mara_browser, "inbox_view_list", json!({})).await;
    assert_eq!(listed["value"]["views"][0]["id"], mentions_view, "{listed}");
    assert_eq!(listed["value"]["views"][1]["id"], alpha_view, "{listed}");

    // Ben can't see, change or remove Mara's views.
    for input in [
        json!({"inboxViewId": alpha_view, "name": "Mine now"}),
        json!({"inboxViewId": alpha_view, "delete": true}),
    ] {
        let (status, refused) = op(&ben_browser, "inbox_view_set", input).await;
        assert!(!status.is_success(), "{refused}");
    }
    let (_, bens) = op(&ben_browser, "inbox_view_list", json!({})).await;
    assert_eq!(bens["value"]["views"], json!([]), "{bens}");
    let (_, listed) = op(&mara_browser, "inbox_view_list", json!({})).await;
    assert_eq!(listed["value"]["views"].as_array().map(Vec::len), Some(2));
}
