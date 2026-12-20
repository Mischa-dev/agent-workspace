//! K3.25: history is never cut. The silent, costly failures: retention
//! deleting a fact no file holds, an audit trail or activity feed that gets
//! shorter once its facts are archived, and a page version whose body is
//! gone (or whose history entry is) once it went cold.

use std::collections::HashSet;

use agent_workspace_server::{
    events::{self, archive, upkeep},
    files::store::FileStore,
    history::cold,
};
use serde_json::{Value, json};

use super::support::{
    app::{send, tool},
    world::WorldBuilder,
};

#[tokio::test]
async fn archived_facts_and_cold_page_versions_still_answer() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("k3_25_cold")
        .await
    else {
        return;
    };
    let app = &world.app;
    let pool = world.pool();
    let state = &world.state;
    let workspace = world.organization;
    let rook = &world.agents["rook"];
    let call = |name: &'static str, arguments: Value| async move {
        let result = tool(app, &rook.token, &rook.session, name, arguments).await;
        assert!(
            matches!(result["outcome"].as_str(), Some("ok" | "applied")),
            "{name}: {result}"
        );
        result
    };

    // A task with a few changes, all in the log.
    let created = call(
        "task_create",
        json!({"spaceId": world.project("WORK"), "title": "Paint", "clientRequestId": "k3-25-task"}),
    )
    .await;
    let task = created["taskId"]
        .as_str()
        .or_else(|| created["value"]["taskId"].as_str())
        .unwrap_or_else(|| panic!("task in {created}"))
        .to_owned();
    for (version, title) in [(1, "Paint the gate"), (2, "Paint the hall")] {
        call(
            "task_update",
            json!({"taskId": task, "title": title, "expectedVersion": version}),
        )
        .await;
    }
    // And something rook said in a DM, whose facts live in the direct scope.
    call(
        "conversation_start",
        json!({"people": ["@owner"], "text": "The gate is painted."}),
    )
    .await;
    events::catch_up(pool).await.expect("catch up");
    let activity = async |before: Option<i64>| {
        let mut arguments = json!({"thing": task, "limit": 2});
        if let Some(before) = before {
            arguments["before"] = json!(before);
        }
        call("activity_list", arguments).await["value"]["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| entry["position"].as_i64().expect("position"))
            .collect::<Vec<_>>()
    };
    // Every page of it, two at a time.
    let all_activity = async || {
        let mut all = Vec::new();
        loop {
            let page = activity(all.last().copied()).await;
            if page.is_empty() {
                return all;
            }
            all.extend(page);
        }
    };
    let audit_path = format!("/api/v1/organizations/{workspace}/audit-events?limit=100");
    let audit = async || {
        let (status, body) = send(
            app,
            world
                .owner
                .browser
                .request("GET", &audit_path, None, Value::Null),
        )
        .await;
        assert!(status.is_success(), "{status} {body}");
        body["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|event| event["id"].as_str().expect("id").to_owned())
            .collect::<Vec<_>>()
    };
    // What rook did, as its agent home shows it, two at a time.
    let all_acted = async || {
        let mut all = Vec::new();
        let mut before: Option<i64> = None;
        loop {
            let mut arguments = json!({"limit": 2});
            if let Some(before) = before {
                arguments["before"] = json!(before);
            }
            let page = call("agent_activity_list", arguments).await;
            all.extend(
                page["value"]["entries"]
                    .as_array()
                    .expect("entries")
                    .iter()
                    .map(|entry| entry["position"].as_i64().expect("position")),
            );
            match page["value"]["nextBefore"].as_i64() {
                Some(next) => before = Some(next),
                None => return all,
            }
        }
    };
    let activity_before = all_activity().await;
    assert!(activity_before.len() >= 3, "{activity_before:?}");
    let acted_before = all_acted().await;
    assert!(acted_before.len() >= 3, "{acted_before:?}");
    let audit_before = audit().await;

    // Nothing is deleted before a file holds it.
    assert_eq!(
        upkeep::retain(pool, 36_500, 0).await.expect("retain"),
        0,
        "no fact goes before it is archived"
    );
    assert!(
        archive::archive_once(state, workspace, 0)
            .await
            .expect("archive")
    );
    assert!(
        !archive::archive_once(state, workspace, 0)
            .await
            .expect("archive again"),
        "a second run has nothing new"
    );
    assert!(
        archive::archive_once(state, agent_workspace_server::spaces::DIRECT, 0)
            .await
            .expect("archive the direct scope")
    );
    // A fact after the file: retention keeps it.
    call(
        "task_update",
        json!({"taskId": task, "title": "Paint the hall white", "expectedVersion": 3}),
    )
    .await;
    events::catch_up(pool).await.expect("catch up");
    let gone = upkeep::retain(pool, 36_500, 0).await.expect("retain");
    assert!(gone > 0, "the archived facts go");
    let left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE workspace_id = $1 AND class = 'fact' \
           AND thing_id = $2::uuid",
    )
    .bind(workspace)
    .bind(&task)
    .fetch_one(pool)
    .await
    .expect("left");
    assert_eq!(left, 1, "only the fact no file holds stays live");

    // The feed and the trail are as long as before: slower, same rows.
    let activity_after = all_activity().await;
    assert_eq!(activity_after.len(), activity_before.len() + 1);
    assert_eq!(&activity_after[1..], &activity_before[..], "same rows");
    // An agent's Activity reads on into the files too.
    let acted_after = all_acted().await;
    assert_eq!(acted_after.len(), acted_before.len() + 1, "{acted_after:?}");
    assert_eq!(&acted_after[1..], &acted_before[..], "same rows");
    // A first page that holds exactly what is still live goes on into the files.
    let live = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE actor_account_id = $1 AND class = 'fact' \
           AND audience <> 'account'",
    )
    .bind(rook.actor)
    .fetch_one(pool)
    .await
    .expect("live");
    let first = call("agent_activity_list", json!({"limit": live})).await;
    assert_eq!(
        first["value"]["entries"].as_array().map(Vec::len),
        Some(usize::try_from(live).expect("count")),
        "{first}"
    );
    assert!(first["value"]["nextBefore"].is_i64(), "{first}");
    let audit_after = audit().await;
    let after = audit_after.iter().collect::<HashSet<_>>();
    assert!(
        audit_before.iter().all(|id| after.contains(id)),
        "nothing missing from the trail: {audit_before:?} {audit_after:?}"
    );
    assert_eq!(audit_after.len(), audit_before.len() + 1, "{audit_after:?}");

    // A page with three versions; the two older ones go cold.
    let page = call(
        "page_create",
        json!({"spaceId": world.project("WORK"), "title": "Gate", "body": "Paint it red."}),
    )
    .await;
    let page = page["value"]["id"].as_str().expect("page").to_owned();
    for (version, body) in [(1, "Paint it blue."), (2, "Paint it green.")] {
        call(
            "page_update",
            json!({"pageId": page, "body": body, "expectedVersion": version}),
        )
        .await;
    }
    let history =
        async || call("history_list", json!({"thing": page})).await["value"]["entries"].clone();
    let history_before = history().await;
    let page_id = page.parse().expect("page id");
    assert!(
        cold::archive_page(state, workspace, page_id, 0)
            .await
            .expect("archive page")
    );
    let bodies = sqlx::query_as::<_, (i64, Option<String>)>(
        "SELECT version, body FROM project_page_revisions WHERE page_id = $1 ORDER BY version",
    )
    .bind(page_id)
    .fetch_all(pool)
    .await
    .expect("bodies");
    assert_eq!(
        bodies,
        vec![
            (1, None),
            (2, None),
            (3, Some("Paint it green.".to_owned()))
        ],
        "the newest stays; no version count goes down"
    );
    assert_eq!(
        history().await,
        history_before,
        "the list still says what changed"
    );
    let shown = call("history_get", json!({"thing": page, "version": 1})).await;
    assert_eq!(
        shown["value"]["content"]["body"], "Paint it red.",
        "{shown}"
    );
    let restored = call(
        "history_restore",
        json!({"thing": page, "version": 2, "expectedVersion": 3}),
    )
    .await;
    assert_eq!(restored["value"]["version"], 4, "{restored}");
    let body = sqlx::query_scalar::<_, String>("SELECT body FROM project_pages WHERE id = $1")
        .bind(page_id)
        .fetch_one(pool)
        .await
        .expect("page body");
    assert_eq!(body, "Paint it blue.");

    FileStore::from_config(&state.config)
        .delete_workspace(workspace)
        .await
        .expect("clean up");
    world.finish().await;
}

#[tokio::test]
async fn activity_reads_live_facts_below_another_scopes_file() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("agent_home_cold_scopes")
        .await
    else {
        return;
    };
    let (app, pool, state) = (&world.app, world.pool(), &world.state);
    let rook = &world.agents["rook"];
    let call = |name: &'static str, arguments: Value| async move {
        let result = tool(app, &rook.token, &rook.session, name, arguments).await;
        assert_eq!(result["outcome"], "ok", "{name}: {result}");
        result
    };
    // A workspace fact first, then a DM: only the direct scope gets a file.
    call(
        "task_create",
        json!({"spaceId": world.project("WORK"), "title": "Paint", "clientRequestId": "cold-scopes"}),
    )
    .await;
    call(
        "conversation_start",
        json!({"people": ["@owner"], "text": "The gate is painted."}),
    )
    .await;
    events::catch_up(pool).await.expect("catch up");
    let all = async |limit: i64| {
        let mut all = Vec::new();
        let mut before: Option<i64> = None;
        loop {
            let mut arguments = json!({"limit": limit});
            if let Some(before) = before {
                arguments["before"] = json!(before);
            }
            let page = call("agent_activity_list", arguments).await;
            all.extend(
                page["value"]["entries"]
                    .as_array()
                    .expect("entries")
                    .iter()
                    .map(|entry| entry["position"].as_i64().expect("position")),
            );
            match page["value"]["nextBefore"].as_i64() {
                Some(next) => before = Some(next),
                None => return all,
            }
        }
    };
    let before = all(50).await;
    assert!(
        archive::archive_once(state, agent_workspace_server::spaces::DIRECT, 0)
            .await
            .expect("archive the direct scope")
    );
    upkeep::retain(pool, 36_500, 0).await.expect("retain");
    // Small pages too: a full live page of older workspace facts must not
    // hide the newer facts in the direct scope's file.
    for limit in [50, 2, 1] {
        assert_eq!(
            all(limit).await,
            before,
            "every fact stays reachable in order, {limit} to a page"
        );
    }
}
