//! AWD-75: modules. The silent, costly failures: a module that's switched
//! off still reachable by an agent, a member switching modules, a role
//! narrowing that grants instead of narrows, the owner role losing a module,
//! and switching off deleting anything.

use super::{
    agent_interface::{Browser, connect_app, initialize, send, tool},
    mcp_admin::{Setup, create_project, setup},
    mcp_tasks::space,
    message_edits::{add_person, create_channel, direct_space, say, text},
    roles_and_access::{listed_tools, public_call},
    w20_files::{send_with, upload, upload_to, with_data_root},
};
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

fn modules_path(setup: &Setup) -> String {
    format!("/api/v1/organizations/{}/modules", setup.organization_id)
}

async fn modules(setup: &Setup, browser: &Browser) -> Value {
    let (status, body) = send(
        &setup.app,
        browser.request("GET", &modules_path(setup), None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn module<'a>(listed: &'a Value, id: &str) -> &'a Value {
    listed["modules"]
        .as_array()
        .expect("modules")
        .iter()
        .find(|module| module["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {listed}"))
}

/// Switches modules as the settings page does, through `workspace_update`
/// in the workspace's own space (or, with `space`, in that space only), and
/// answers with the modules as the switcher then reads them.
pub(super) async fn switch(setup: &Setup, browser: &Browser, body: Value) -> (StatusCode, Value) {
    let mut input = json!({"projectId": "workspace"});
    if let Some(preset) = body.get("preset") {
        input["preset"] = preset.clone();
    }
    if let Some(switches) = body.get("switches") {
        input["modules"] = switches.clone();
    }
    if let Some(space) = body.get("space").filter(|space| !space.is_null()) {
        input["projectId"] = space.clone();
        input["inProjectOnly"] = json!(true);
    }
    let (status, answer) = send(
        &setup.app,
        browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/workspace_update", setup.organization_id),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await;
    if status != StatusCode::OK {
        return (status, answer);
    }
    (status, modules(setup, browser).await)
}

async fn layout(setup: &Setup, browser: &Browser, project: &str) -> Value {
    let (status, body) = send(
        &setup.app,
        browser.request(
            "GET",
            &format!("/api/v1/projects/{project}/layout"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["effective"].clone()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn search_titles(setup: &Setup, browser: &Browser, text: &str) -> Vec<String> {
    let (status, body) = send(
        &setup.app,
        browser.request(
            "GET",
            &format!("/api/v1/search?q={text}&kinds=tasks"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["title"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn a_module_switched_off_is_hidden_for_people_and_agents_and_comes_back_whole() {
    let Some(setup) = setup("awd75_switches").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (_bea, bea_browser) = add_person(&setup, &[&work], "bea").await;
    let (status, made) = crate::support::tasks::send(
        app,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{work}/work-items"),
        Some("awd75-lantern"),
        json!({"title": "Lantern repair"}),
    )
    .await;
    assert!(status.is_success(), "{status}: {made}");
    assert_eq!(
        search_titles(&setup, &setup.browser, "Lantern").await.len(),
        1
    );

    // Everything starts on, and members can read but not switch.
    let listed = modules(&setup, &bea_browser).await;
    assert_eq!(listed["canManage"], false);
    assert!(
        listed["modules"]
            .as_array()
            .expect("modules")
            .iter()
            .all(|module| module["on"] == true)
    );
    let (status, body) = switch(&setup, &bea_browser, json!({"switches": {"tasks": false}})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // The workspace itself can't be switched, and unknown modules are refused.
    let (status, _) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"workspace": false}}),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    let (status, _) = switch(&setup, &setup.browser, json!({"switches": {"nope": false}})).await;
    assert!(status.is_client_error(), "{status}");

    // The owner turns Tasks off; Runs needs it, so it goes too.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"tasks": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(module(&changed, "tasks")["on"], false);
    assert_eq!(module(&changed, "runs")["on"], false);
    assert_eq!(module(&changed, "runs")["switchedOn"], true);
    assert!(
        module(&changed, "runs")["offBecause"]
            .as_str()
            .is_some_and(|why| why.contains("needs Tasks")),
        "{changed}"
    );
    assert_eq!(module(&changed, "pages")["on"], true);
    let audited = sqlx::query_scalar::<_, Value>(
        "SELECT metadata FROM audit_events WHERE action = 'modules.changed' AND target_id = $1",
    )
    .bind(setup.organization_id)
    .fetch_one(&setup.pool)
    .await
    .expect("audit row");
    assert_eq!(strings(&audited["after"]["off"]), ["tasks"], "{audited}");
    assert_eq!(strings(&audited["before"]["off"]), Vec::<String>::new());

    // What people see follows: the layout hides Tasks' parts and says why.
    let effective = layout(&setup, &bea_browser, &work).await;
    assert!(strings(&effective["modulesOff"]).contains(&"tasks".to_owned()));
    assert!(strings(&effective["modulesOff"]).contains(&"runs".to_owned()));
    assert!(strings(&effective["hidden"]).contains(&"area.board".to_owned()));
    assert!(!strings(&effective["hidden"]).contains(&"area.pages".to_owned()));
    // Search leaves tasks out.
    assert!(
        search_titles(&setup, &setup.browser, "Lantern")
            .await
            .is_empty()
    );

    // Agents: an app connected for Bea doesn't list Tasks' tools, and a call
    // says the module is off, over MCP and the public API alike.
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let tools = listed_tools(app, &bea_app, &session).await;
    for gone in ["task_list", "task_create", "run_start", "milestone_list"] {
        assert!(!tools.contains(&gone.to_owned()), "{gone} in {tools:?}");
    }
    for kept in ["module_list", "message_send", "page_list"] {
        assert!(tools.contains(&kept.to_owned()), "{kept} not in {tools:?}");
    }
    let refused = tool(
        app,
        &bea_app,
        &session,
        "task_list",
        json!({"spaceId": work}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    assert_eq!(refused["retryCategory"], "module", "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .is_some_and(|message| message.contains("Tasks") && message.contains("turned off")),
        "{refused}"
    );
    let (status, refused) =
        public_call(app, &bea_app, "task_list", json!({"projectId": work})).await;
    assert!(
        !status.is_success() || refused["outcome"] == "permission_denied",
        "{status}: {refused}"
    );
    let described = tool(
        app,
        &bea_app,
        &session,
        "module_list",
        json!({"spaceId": work}),
    )
    .await;
    assert_eq!(described["outcome"], "ok", "{described}");
    assert_eq!(module(&described["value"], "tasks")["on"], false);

    // Off means hidden, never deleted: on again, everything is back.
    let (status, changed) =
        switch(&setup, &setup.browser, json!({"switches": {"tasks": true}})).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(module(&changed, "runs")["on"], true);
    assert_eq!(
        search_titles(&setup, &setup.browser, "Lantern").await.len(),
        1
    );
    let listed = tool(
        app,
        &bea_app,
        &session,
        "task_list",
        json!({"spaceId": work}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");

    // A preset switches many at once: Chat with my agents leaves projects out.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"preset": "chat_with_agents"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["preset"], "chat_with_agents");
    for off in ["projects", "channels", "tasks", "pages", "runs"] {
        assert_eq!(module(&changed, off)["on"], false, "{off}");
    }
    assert_eq!(module(&changed, "messages")["on"], true);
}

#[tokio::test]
async fn roles_narrow_modules_and_never_widen_them() {
    let Some(setup) = setup("awd75_roles").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (bea, bea_browser) = add_person(&setup, &[&work], "bea").await;
    let roles_path = format!("/api/v1/organizations/{}/roles", setup.organization_id);
    let (status, listed) = send(
        app,
        setup.browser.request("GET", &roles_path, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let role_of = |key: &str| {
        listed["roles"]
            .as_array()
            .expect("roles")
            .iter()
            .find(|role| role["key"] == key)
            .cloned()
            .unwrap_or_else(|| panic!("{key}"))
    };
    let member = role_of("member");
    let owner = role_of("owner");

    // Only modules that can be switched off, and never for owners.
    let (status, body) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_create",
            json!({"name": "Odd", "baseRole": "member", "permissions": member["permissions"], "modulesOff": ["workspace"]}),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {body}");
    let (status, body) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_update",
            json!({"role": owner["id"], "modulesOff": ["runs"], "expectedVersion": owner["version"]}),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {body}");

    // A role without Runs.
    let (status, made) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_create",
            json!({"name": "No runs", "baseRole": "member", "permissions": member["permissions"], "modulesOff": ["runs"]}),
        )
        .await;
    assert!(status.is_success(), "{status}: {made}");
    assert_eq!(strings(&made["modulesOff"]), ["runs"], "{made}");
    let version = sqlx::query_scalar::<_, i64>(
        "SELECT version FROM organization_memberships WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(setup.organization_id)
    .bind(bea)
    .fetch_one(&setup.pool)
    .await
    .expect("membership version");
    let (status, body) = setup.browser.op_in(app, setup.organization_id, "role_assign", json!({"account": bea, "role": made["id"], "applyToProjects": true, "expectedVersion": version})).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Bea doesn't get Runs; the owner still does, and so does the workspace.
    let bea_layout = layout(&setup, &bea_browser, &work).await;
    assert_eq!(strings(&bea_layout["modulesOff"]), ["runs"], "{bea_layout}");
    assert!(strings(&bea_layout["hidden"]).contains(&"area.runs".to_owned()));
    let owner_layout = layout(&setup, &setup.browser, &work).await;
    assert!(
        strings(&owner_layout["modulesOff"]).is_empty(),
        "{owner_layout}"
    );
    let listed = modules(&setup, &bea_browser).await;
    assert_eq!(module(&listed, "runs")["on"], false);
    assert_eq!(module(&listed, "runs")["switchedOn"], true);
    assert!(
        module(&listed, "runs")["offBecause"]
            .as_str()
            .is_some_and(|why| why.contains("your role"))
    );

    // Her app follows her role: no run tools, task tools as before.
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let tools = listed_tools(app, &bea_app, &session).await;
    assert!(!tools.contains(&"run_start".to_owned()), "{tools:?}");
    assert!(tools.contains(&"task_list".to_owned()), "{tools:?}");
    // Questions aren't part of Runs: her app still asks for her, where her
    // role may ask at all.
    let ask =
        |title: &str| json!({"spaceId": work, "title": title, "audience": {"roles": ["owner"]}});
    let asked = tool(app, &bea_app, &session, "request_create", ask("Ship it?")).await;
    assert_eq!(asked["outcome"], "ok", "{asked}");
    // She answers a question put to her by name, but not one whose answer
    // would start a run or set one going.
    let ask_bea = async |title: &str| {
        let (status, asked) = setup
            .browser
            .op(
                app,
                "request_create",
                json!({"projectId": work, "title": title, "options": [{"id": "approve", "label": "Yes"}],
                       "audience": {"accounts": [bea]}}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{asked}");
        asked["id"].as_str().expect("request").to_owned()
    };
    let answers = async |browser: &Browser, request: &str| {
        browser
            .op(
                app,
                "request_respond",
                json!({"requestId": request, "optionId": "approve"}),
            )
            .await
            .0
    };
    let question = ask_bea("Lunch?").await;
    assert_eq!(answers(&bea_browser, &question).await, StatusCode::OK);
    let approval = ask_bea("Start a run?").await;
    sqlx::query(
        "UPDATE requests SET kind = 'approval', answer_permission = 'runs.approve' \
         WHERE id = $1::uuid",
    )
    .bind(&approval)
    .execute(&setup.pool)
    .await
    .expect("as a sponsored run asks");
    let (_, shown) = bea_browser
        .op(app, "request_get", json!({"requestId": approval}))
        .await;
    assert_eq!(shown["mayAnswer"], false, "{shown}");
    assert!(answers(&bea_browser, &approval).await.is_client_error());
    let open = sqlx::query_scalar::<_, String>("SELECT status FROM requests WHERE id = $1::uuid")
        .bind(&approval)
        .fetch_one(&setup.pool)
        .await
        .expect("status");
    assert_eq!(open, "open");

    let without_asking = strings(&member["permissions"])
        .into_iter()
        .filter(|key| key != "requests.raise")
        .collect::<Vec<_>>();
    let (status, made) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_update",
            json!({"role": made["id"], "permissions": without_asking, "expectedVersion": made["version"]}),
        )
        .await;
    assert!(status.is_success(), "{status}: {made}");
    let refused = tool(app, &bea_app, &session, "request_create", ask("And now?")).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let refused = tool(
        app,
        &bea_app,
        &session,
        "launch_list",
        json!({"spaceId": work}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");

    // Narrowing the role tells every holder's live connections their access
    // changed, as a membership change does.
    let signals = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT count(*) FROM event_staging \
                     WHERE type = 'account.access_changed' AND audience_account_id = $1) \
                  + (SELECT count(*) FROM events \
                     WHERE type = 'account.access_changed' AND audience_account_id = $1)",
        )
        .bind(bea)
        .fetch_one(&setup.pool)
        .await
        .expect("signals")
    };
    let before = signals().await;
    let (status, body) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_update",
            json!({"role": made["id"], "modulesOff": ["runs", "pages"], "expectedVersion": made["version"]}),
        )
        .await;
    assert!(status.is_success(), "{status}: {body}");
    assert!(
        signals().await > before,
        "narrowing a role signals its holders"
    );

    // A role can't turn on what the workspace has off.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"pages": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let bea_layout = layout(&setup, &bea_browser, &work).await;
    let off = strings(&bea_layout["modulesOff"]);
    assert!(
        off.contains(&"pages".to_owned()) && off.contains(&"runs".to_owned()),
        "{off:?}"
    );
}

/// The ids of the files a search for `text` finds for `browser`.
async fn found_files(setup: &Setup, browser: &Browser, text: &str) -> Vec<String> {
    let (status, body) = send(
        &setup.app,
        browser.request(
            "GET",
            &format!("/api/v1/search?q={text}&kinds=files"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["id"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn file_search_follows_the_module_each_file_came_from() {
    let Some((setup, _root)) = with_data_root("awd75_file_search").await else {
        return;
    };
    let owner = &setup.browser;
    let space = space(&setup).await;
    let work = create_project(&setup, "WORK", "Work").await;
    let (rook, _rook_browser) = add_person(&setup, &[&space, &work], "rook").await;

    // One file in a channel, one in a DM, one on a task, all named alike.
    let channel = super::message_edits::create_channel(&setup, &work, "general").await;
    let in_channel = upload_to(&setup, owner, &channel, "ledger-channel.txt").await;
    let (status, sent) = send_with(
        &setup,
        owner,
        &channel,
        "ledger-channel",
        "",
        &[&in_channel],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let (status, dm) = send(
        &setup.app,
        owner.request("POST", "/api/v1/direct/dms", None, json!({"actorId": rook})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let dm = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    let in_dm = upload_to(&setup, owner, &dm, "ledger-dm.txt").await;
    let (status, sent) = send_with(&setup, owner, &dm, "ledger-dm", "", &[&in_dm]).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let (status, task) = crate::support::tasks::send(
        &setup.app,
        owner,
        "POST",
        &format!("/api/v1/projects/{work}/work-items"),
        Some("awd75-ledger-task"),
        json!({"title": "Close the books"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    let task = task["id"].as_str().expect("task").to_owned();
    let (status, on_task) = upload(
        &setup,
        owner,
        &format!("/api/v1/projects/{work}/work-items/{task}/files?name=ledger-task.txt"),
        "text/plain",
        b"ledger",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{on_task}");
    let on_task = on_task["id"].as_str().expect("file").to_owned();
    let mut all = vec![in_channel.clone(), in_dm.clone(), on_task.clone()];
    all.sort();
    let mut found = found_files(&setup, owner, "ledger").await;
    found.sort();
    assert_eq!(found, all);

    // Channels off: the channel's file goes, the DM's and the task's stay.
    let (status, changed) = switch(&setup, owner, json!({"switches": {"channels": false}})).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let found = found_files(&setup, owner, "ledger").await;
    assert!(!found.contains(&in_channel), "{found:?}");
    assert!(
        found.contains(&in_dm) && found.contains(&on_task),
        "{found:?}"
    );

    // Tasks off instead: the task's file goes, the channel's comes back.
    let (status, changed) = switch(
        &setup,
        owner,
        json!({"switches": {"channels": true, "tasks": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let found = found_files(&setup, owner, "ledger").await;
    assert!(!found.contains(&on_task), "{found:?}");
    assert!(
        found.contains(&in_channel) && found.contains(&in_dm),
        "{found:?}"
    );

    // Off means hidden, never deleted: all on, all three are found again.
    let (status, changed) = switch(&setup, owner, json!({"switches": {"tasks": true}})).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let mut found = found_files(&setup, owner, "ledger").await;
    found.sort();
    assert_eq!(found, all);
}

/// A thread in `conversation` started from `origin`, as its owner.
async fn start_thread(setup: &Setup, conversation: &str, origin: &str, key: &str) -> String {
    let (status, thread) = send(
        &setup.app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/threads"),
            Some(key),
            json!({"name": "Follow-up", "originMessageId": origin}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{thread}");
    thread["conversation"]["id"]
        .as_str()
        .expect("thread")
        .to_owned()
}

#[tokio::test]
async fn conversation_tools_follow_the_module_where_the_conversation_lives() {
    let Some(setup) = setup("awd75_conversation_tools").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let direct = direct_space(&setup).await;
    let (bea, bea_browser) = add_person(&setup, &[&work, &direct], "bea").await;
    let channel = create_channel(&setup, &work, "general").await;
    // Made now: with Channels off, its route answers "turned off" (AWD-97).
    let elsewhere = create_project(&setup, "ELSE", "Elsewhere").await;
    let unseen = create_channel(&setup, &elsewhere, "private-plans").await;
    let in_channel = say(
        &setup,
        &setup.browser,
        &channel,
        "awd75-c1",
        text("Release notes"),
    )
    .await;
    let channel_thread = start_thread(&setup, &channel, &in_channel, "awd75-ct").await;
    let (status, dm) = send(
        app,
        setup
            .browser
            .request("POST", "/api/v1/direct/dms", None, json!({"actorId": bea})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let dm = dm["conversation"]["id"].as_str().expect("dm").to_owned();
    let in_dm = say(&setup, &setup.browser, &dm, "awd75-d1", text("Lunch?")).await;
    let dm_thread = start_thread(&setup, &dm, &in_dm, "awd75-dt").await;

    let token = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(app, &token).await.expect("app");
    let call = |name: &'static str, arguments: Value| {
        let token = token.clone();
        let session = session.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };

    let listed_ids = |listed: &Value| -> Vec<String> {
        listed["value"]["conversations"]
            .as_array()
            .expect("conversations")
            .iter()
            .filter_map(|conversation| conversation["id"].as_str().map(str::to_owned))
            .collect()
    };
    let listed = call("conversation_list", json!({})).await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert!(listed_ids(&listed).contains(&channel), "{listed}");
    assert!(listed_ids(&listed).contains(&dm), "{listed}");

    // Channels off, Messages on: a project's channel and its thread are
    // turned off for the conversation tools, which say so.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"channels": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    for (name, arguments) in [
        ("conversation_get", json!({"conversationId": channel})),
        (
            "conversation_get",
            json!({"conversationId": channel_thread}),
        ),
        (
            "message_send",
            json!({"conversationId": channel, "text": "Still here?", "clientRequestId": "awd75-off-1"}),
        ),
        (
            "message_send",
            json!({"conversationId": channel_thread, "text": "Still here?", "clientRequestId": "awd75-off-2"}),
        ),
    ] {
        let refused = call(name, arguments).await;
        assert_eq!(refused["outcome"], "permission_denied", "{name}: {refused}");
        assert_eq!(refused["retryCategory"], "module", "{name}: {refused}");
        assert!(
            refused["message"]
                .as_str()
                .is_some_and(|message| message.contains("Channels")),
            "{name}: {refused}"
        );
        assert!(
            !refused.to_string().contains("Release notes"),
            "{name}: {refused}"
        );
    }
    let posted = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM messages WHERE plain_text = 'Still here?'",
    )
    .fetch_one(&setup.pool)
    .await
    .expect("count");
    assert_eq!(posted, 0, "a message went into a channel that's off");

    // As things too: the channel's thread is turned off, a DM thread isn't.
    let hidden = call("thing_get", json!({"kind": "thread", "id": channel_thread})).await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");
    let shown = call("thing_get", json!({"kind": "thread", "id": dm_thread})).await;
    assert_eq!(shown["outcome"], "ok", "{shown}");
    // It links where DM threads open, not to the Channels page.
    assert_eq!(
        shown["value"]["thing"]["href"],
        format!("/w/-/dm/{dm}?thread={dm_thread}"),
        "{shown}"
    );
    // And the thread tools stay listed for DMs; creating a channel doesn't.
    let tools = listed_tools(app, &token, &session).await;
    for listed in ["thread_start", "thread_update"] {
        assert!(
            tools.iter().any(|tool| tool == listed),
            "{listed}: {tools:?}"
        );
    }
    assert!(
        !tools.iter().any(|tool| tool == "channel_create"),
        "{tools:?}"
    );

    // A group's thread links the same way, opened itself or linked from a
    // task.
    let (status, group) = send(
        app,
        setup.browser.request(
            "POST",
            "/api/v1/direct/groups",
            Some("awd75-group"),
            json!({"memberIds": [bea]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{group}");
    let group = group["conversation"]["id"]
        .as_str()
        .expect("group")
        .to_owned();
    let in_group = say(&setup, &setup.browser, &group, "awd75-g1", text("Plans?")).await;
    let group_thread = start_thread(&setup, &group, &in_group, "awd75-gt").await;
    let group_href = format!("/w/-/dm/{group}?thread={group_thread}");
    let opened = call("thing_get", json!({"kind": "thread", "id": group_thread})).await;
    assert_eq!(opened["value"]["thing"]["href"], group_href, "{opened}");
    let created = call(
        "task_create",
        json!({"spaceId": work, "title": "Follow the group's plans"}),
    )
    .await;
    assert_eq!(created["outcome"], "ok", "{created}");
    let task = created["value"]["taskId"]
        .as_str()
        .expect("task")
        .to_owned();
    sqlx::query(
        r#"
        INSERT INTO links
            (workspace_id, from_thing_id, to_thing_id, kind, origin, created_by_account_id)
        SELECT task.workspace_id, task.id, $2::uuid, 'about', 'explicit', membership.actor_id
        FROM things task
        JOIN organization_memberships membership
          ON membership.organization_id = $3 AND membership.role = 'owner'
        WHERE task.id = $1::uuid
        "#,
    )
    .bind(&task)
    .bind(&group_thread)
    .bind(setup.organization_id)
    .execute(&setup.pool)
    .await
    .expect("link");
    let linked = call("thing_get", json!({"kind": "task", "id": task})).await;
    assert_eq!(linked["outcome"], "ok", "{linked}");
    assert!(
        linked["value"]["links"]
            .as_array()
            .is_some_and(|links| links.iter().any(|link| {
                link["other"]["id"] == group_thread.as_str()
                    && link["other"]["href"] == group_href.as_str()
            })),
        "{linked}"
    );

    // And conversation_list leaves the project.s channels and threads out,
    // previews and all, while DMs stay.
    let listed = call("conversation_list", json!({})).await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    let ids = listed_ids(&listed);
    assert!(ids.contains(&dm), "{listed}");
    assert!(
        !ids.contains(&channel) && !ids.contains(&channel_thread),
        "{listed}"
    );
    assert!(!listed.to_string().contains("Release notes"), "{listed}");

    // DMs and their threads follow Messages, which is on.
    let read = call("conversation_get", json!({"conversationId": dm})).await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let opened = call("conversation_get", json!({"conversationId": dm_thread})).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let sent = call(
        "message_send",
        json!({"conversationId": dm_thread, "text": "Noon works", "clientRequestId": "awd75-on-1"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");

    // The conversation tools follow the conversation's project whichever
    // module lists them: editing a message in the channel needs Channels,
    // and starting a thread in the DM needs only Messages.
    let edited = call(
        "message_update",
        json!({"messageId": in_channel, "text": "Release notes, edited", "clientRequestId": "awd75-off-3"}),
    )
    .await;
    assert_eq!(edited["outcome"], "permission_denied", "{edited}");
    assert_eq!(edited["retryCategory"], "module", "{edited}");
    assert!(
        edited["message"]
            .as_str()
            .is_some_and(|message| message.contains("Channels")),
        "{edited}"
    );
    let in_dm_again = say(&setup, &setup.browser, &dm, "awd75-d2", text("And Friday?")).await;
    let threaded = call(
        "thread_start",
        json!({"conversationId": dm, "fromMessageId": in_dm_again}),
    )
    .await;
    assert_eq!(threaded["outcome"], "ok", "{threaded}");

    // A channel that is there, in a project Bea isn't in, with Channels off:
    // her app is refused as before (the tool gate answers "forbidden" for a
    // project she isn't in, before any module check), and never told that
    // the module is off or anything about the channel.
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let bea_session = initialize(app, &bea_app).await.expect("Bea's app");
    let ask = |name: &'static str, conversation: String, key: &'static str| {
        let token = bea_app.clone();
        let session = bea_session.clone();
        let arguments = if name == "message_send" {
            json!({"conversationId": conversation, "text": "Hello", "clientRequestId": key})
        } else {
            json!({"conversationId": conversation})
        };
        async move { tool(app, &token, &session, name, arguments).await }
    };
    for name in ["conversation_get", "conversation_get", "message_send"] {
        let hidden = ask(name, unseen.clone(), "awd75-unseen").await;
        let missing = ask(name, Uuid::now_v7().to_string(), "awd75-missing").await;
        assert!(
            hidden["outcome"] == "forbidden" || hidden["outcome"] == "not_found",
            "{name}: {hidden}"
        );
        assert_eq!(missing["outcome"], "not_found", "{name}: {missing}");
        assert_ne!(hidden["retryCategory"], "module", "{name}: {hidden}");
        let said = hidden.to_string();
        assert!(
            !said.contains("Channels") && !said.contains("private-plans"),
            "{name}: {hidden}"
        );
    }

    // A conversation that isn't there still says only that.
    let nowhere = Uuid::now_v7().to_string();
    for (name, arguments) in [
        ("conversation_get", json!({"conversationId": nowhere})),
        (
            "message_send",
            json!({"conversationId": nowhere, "text": "Hello", "clientRequestId": "awd75-none"}),
        ),
    ] {
        let missing = call(name, arguments).await;
        assert_eq!(missing["outcome"], "not_found", "{name}: {missing}");
    }

    // Off means hidden, never deleted: Channels on again, the channel reads.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"channels": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let read = call("conversation_get", json!({"conversationId": channel})).await;
    assert_eq!(read["outcome"], "ok", "{read}");
    assert!(read.to_string().contains("Release notes"), "{read}");
}

#[tokio::test]
async fn task_lists_leave_out_projects_where_tasks_is_off() {
    let Some(setup) = setup("awd75_task_lists").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let other = create_project(&setup, "OTHER", "Other").await;
    let (bea, bea_browser) = add_person(&setup, &[&work, &other], "bea").await;
    for (project, title, key) in [
        (&work, "Lantern repair", "awd75-t1"),
        (&other, "Harbour survey", "awd75-t2"),
    ] {
        let (status, made) = crate::support::tasks::send(
            app,
            &setup.browser,
            "POST",
            &format!("/api/v1/projects/{project}/work-items"),
            Some(key),
            json!({"title": title}),
        )
        .await;
        assert!(status.is_success(), "{status}: {made}");
    }
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let titles = |result: &Value| {
        let mut titles = result["value"]["tasks"]
            .as_array()
            .unwrap_or_else(|| panic!("tasks: {result}"))
            .iter()
            .map(|task| task["title"].as_str().expect("title").to_owned())
            .collect::<Vec<_>>();
        titles.sort();
        titles
    };
    let mixed = json!({"projectIds": [work, other]});
    let listed = tool(app, &bea_app, &session, "task_list", json!({})).await;
    assert_eq!(
        titles(&listed),
        ["Harbour survey", "Lantern repair"],
        "{listed}"
    );

    // In Other only, Bea's role leaves Tasks out; she still may see tasks.
    let roles_path = format!("/api/v1/organizations/{}/roles", setup.organization_id);
    let (status, roles) = send(
        app,
        setup.browser.request("GET", &roles_path, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    let member = roles["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["key"] == "member")
        .cloned()
        .expect("member");
    let (status, made) = setup
        .browser
        .op_in(
            app,
            setup.organization_id,
            "role_create",
            json!({"name": "No tasks module", "baseRole": "member", "permissions": member["permissions"], "modulesOff": ["tasks"]}),
        )
        .await;
    assert!(status.is_success(), "{status}: {made}");
    let version = sqlx::query_scalar::<_, i64>(
        "SELECT version FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(other.parse::<Uuid>().expect("project"))
    .bind(bea)
    .fetch_one(&setup.pool)
    .await
    .expect("version");
    let (status, changed) = setup.browser.op(app, "space_member_update", json!({"spaceId": other, "account": bea, "expectedVersion": version, "role": made["id"]}))
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");

    // Unscoped and with both projects named, only Work's task is listed; the
    // tool still works, since Tasks is on in Work.
    for arguments in [json!({}), mixed] {
        let listed = tool(app, &bea_app, &session, "task_list", arguments.clone()).await;
        assert_eq!(listed["outcome"], "ok", "{arguments}: {listed}");
        assert_eq!(titles(&listed), ["Lantern repair"], "{arguments}: {listed}");
        assert!(
            !listed.to_string().contains("Harbour survey"),
            "{arguments}: {listed}"
        );
    }
    // The owner's role doesn't narrow modules: she still lists both.
    let token = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let owner_session = initialize(app, &token).await.expect("owner app");
    let listed = tool(
        app,
        &token,
        &owner_session,
        "task_list",
        json!({"spaceIds": [work, other]}),
    )
    .await;
    assert_eq!(
        titles(&listed),
        ["Harbour survey", "Lantern repair"],
        "{listed}"
    );
}

/// A role with these modules off, as the member role otherwise is, put on
/// `actor` in `project`.
pub(super) async fn narrow_in_project(
    setup: &Setup,
    project: &str,
    actor: Uuid,
    modules_off: &[&str],
    key: &str,
) {
    let roles_path = format!("/api/v1/organizations/{}/roles", setup.organization_id);
    let (status, roles) = send(
        &setup.app,
        setup.browser.request("GET", &roles_path, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    let member = roles["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["key"] == "member")
        .cloned()
        .expect("member");
    let (status, made) = setup
        .browser
        .op_in(
            &setup.app,
            setup.organization_id,
            "role_create",
            json!({"name": format!("Narrowed {key}"), "baseRole": "member", "permissions": member["permissions"], "modulesOff": modules_off}),
        )
        .await;
    assert!(status.is_success(), "{status}: {made}");
    let version = sqlx::query_scalar::<_, i64>(
        "SELECT version FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(project.parse::<Uuid>().expect("project"))
    .bind(actor)
    .fetch_one(&setup.pool)
    .await
    .expect("version");
    let (status, changed) = setup.browser.op(&setup.app, "space_member_update", json!({"spaceId": project, "account": actor, "expectedVersion": version, "role": made["id"]}))
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
}

#[tokio::test]
async fn things_follow_the_modules_of_their_own_project() {
    let Some(setup) = setup("awd75_things").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let other = create_project(&setup, "OTHER", "Other").await;
    let (bea, bea_browser) = add_person(&setup, &[&work, &other], "bea").await;
    let in_work = create_channel(&setup, &work, "general").await;
    let in_other = create_channel(&setup, &other, "harbour").await;
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let open = |channel: &str| {
        let token = bea_app.clone();
        let session = session.clone();
        let channel = channel.to_owned();
        async move {
            tool(
                app,
                &token,
                &session,
                "thing_get",
                json!({"kind": "channel", "id": channel}),
            )
            .await
        }
    };
    let browse = |channel: &str| {
        let request = bea_browser.request(
            "GET",
            &format!("/api/v1/things/channel/{channel}"),
            None,
            Value::Null,
        );
        async move { send(app, request).await }
    };
    for channel in [&in_work, &in_other] {
        assert_eq!(open(channel).await["outcome"], "ok");
        assert_eq!(browse(channel).await.0, StatusCode::OK);
    }

    // In Other only, Bea's role leaves Channels out. Channels is still on for
    // her in Work, so the union of her modules has it; Other's channel goes.
    narrow_in_project(&setup, &other, bea, &["channels"], "awd75-things-bea").await;
    let hidden = open(&in_other).await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");
    assert!(!hidden.to_string().contains("harbour"), "{hidden}");
    // Her browser is told why, so a card that names it can say it comes
    // back: she could open it with Channels on. Nothing of it is in the answer.
    let (status, body) = browse(&in_other).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "module_off", "{body}");
    assert_eq!(body["error"]["details"]["module"], "channels", "{body}");
    assert!(!body.to_string().contains("harbour"), "{body}");
    assert_eq!(open(&in_work).await["outcome"], "ok");
    assert_eq!(browse(&in_work).await.0, StatusCode::OK);
}

#[tokio::test]
async fn notifications_follow_the_recipient_s_role_modules() {
    let Some(setup) = setup("awd75_notification_roles").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (bea, bea_browser) = add_person(&setup, &[&work], "bea").await;
    let (status, task) = crate::support::tasks::send(
        app,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{work}/work-items"),
        Some("awd75-notified-task"),
        json!({"title": "Ledger review"}),
    )
    .await;
    assert!(status.is_success(), "{status}: {task}");
    let task = task["id"]
        .as_str()
        .expect("task")
        .parse::<Uuid>()
        .expect("task id");
    sqlx::query(
        r#"
        INSERT INTO notifications (
            id, project_id, recipient_actor_id, kind, subject_kind, subject_id,
            work_item_id, group_key
        ) VALUES ($1, $2, $3, 'assigned', 'work_item', $4, $4, $5)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(bea)
    .bind(task)
    .bind(format!("assigned:{task}"))
    .execute(&setup.pool)
    .await
    .expect("notification");
    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let count = |result: &Value| {
        result["value"]["notifications"]
            .as_array()
            .unwrap_or_else(|| panic!("notifications: {result}"))
            .len()
    };
    let listed = tool(app, &bea_app, &session, "notification_list", json!({})).await;
    assert_eq!(count(&listed), 1, "{listed}");

    // Her role in Work turns Tasks off: the notification she already has
    // leaves every read, though it's kept.
    narrow_in_project(&setup, &work, bea, &["tasks"], "awd75-notified-bea").await;
    let listed = tool(app, &bea_app, &session, "notification_list", json!({})).await;
    assert_eq!(count(&listed), 0, "{listed}");
    let kept = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM notifications WHERE recipient_actor_id = $1",
    )
    .bind(bea)
    .fetch_one(&setup.pool)
    .await
    .expect("count");
    assert_eq!(kept, 1, "turning a module off deleted a notification");

    // Back on a role that leaves Tasks on, it's back.
    narrow_in_project(&setup, &work, bea, &[], "awd75-notified-bea-again").await;
    let listed = tool(app, &bea_app, &session, "notification_list", json!({})).await;
    assert_eq!(count(&listed), 1, "{listed}");
}

#[tokio::test]
async fn task_lists_count_and_page_only_workspaces_with_tasks_on() {
    let Some(setup) = setup("awd75_task_pages").await else {
        return;
    };
    let app = &setup.app;
    // The owner is in two workspaces: this test's, and a second one.
    let owner = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM organization_memberships WHERE organization_id = $1 AND role = 'owner'",
    )
    .bind(setup.organization_id)
    .fetch_one(&setup.pool)
    .await
    .expect("owner");
    let second = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Second', $2)")
        .bind(second)
        .bind(format!("second-{}", second.simple()))
        .execute(&setup.pool)
        .await
        .expect("second workspace");
    sqlx::query(
        "INSERT INTO organization_memberships (organization_id, actor_id, role, enabled) VALUES ($1, $2, 'owner', true)",
    )
    .bind(second)
    .bind(owner)
    .execute(&setup.pool)
    .await
    .expect("second membership");
    let first_project = create_project(&setup, "AAA", "A work").await;
    let (status, made) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/space_create", second),
            Some("create-BBB"),
            json!({"key": "BBB", "name": "B work", "shape": {}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let made = made["value"].clone();
    let second_project = made["id"].as_str().expect("project").to_owned();
    let mut first_tasks = Vec::new();
    for (project, title) in [
        (&first_project, "A one"),
        (&first_project, "A two"),
        (&second_project, "B one"),
        (&second_project, "B two"),
        (&second_project, "B three"),
    ] {
        let key = format!("awd75-{title}").replace(' ', "-");
        let (status, made) = crate::support::tasks::send(
            app,
            &setup.browser,
            "POST",
            &format!("/api/v1/projects/{project}/work-items"),
            Some(key.as_str()),
            json!({"title": title}),
        )
        .await;
        assert!(status.is_success(), "{status}: {made}");
        if project == &first_project {
            first_tasks.push(made["id"].as_str().expect("task").to_owned());
        }
    }
    let token = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(app, &token).await.expect("owner app");

    // Every page, one task at a time: the titles, and each page's total.
    let pages = |arguments: Value| {
        let token = token.clone();
        let session = session.clone();
        async move {
            let (mut titles, mut totals, mut cursor) = (Vec::new(), Vec::new(), None::<String>);
            for _ in 0..10 {
                let mut asked = arguments.clone();
                asked["limit"] = json!(1);
                if let Some(cursor) = &cursor {
                    asked["cursor"] = json!(cursor);
                }
                let listed = tool(app, &token, &session, "task_list", asked).await;
                assert_eq!(listed["outcome"], "ok", "{listed}");
                totals.push(listed["value"]["total"].as_i64().expect("total"));
                for task in listed["value"]["tasks"].as_array().expect("tasks") {
                    titles.push(task["title"].as_str().expect("title").to_owned());
                }
                cursor = listed["value"]["nextCursor"].as_str().map(str::to_owned);
                if cursor.is_none() {
                    break;
                }
            }
            assert!(cursor.is_none(), "the pages never ended");
            titles.sort();
            (titles, totals)
        }
    };
    let (titles, totals) = pages(json!({})).await;
    assert_eq!(titles, ["A one", "A two", "B one", "B three", "B two"]);
    assert!(totals.iter().all(|total| *total == 5), "{totals:?}");

    // Tasks off in this test's workspace, on in the second: unscoped and with
    // both projects named, only the second's tasks are counted and paged.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"tasks": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    for arguments in [
        json!({}),
        json!({"projectIds": [first_project, second_project]}),
    ] {
        let (titles, totals) = pages(arguments.clone()).await;
        assert_eq!(titles, ["B one", "B three", "B two"], "{arguments}");
        assert_eq!(totals.len(), 3, "{arguments}: {totals:?}");
        assert!(
            totals.iter().all(|total| *total == 3),
            "{arguments}: {totals:?}"
        );
    }
    // A batch change of the first's tasks, naming no project, is refused as
    // Tasks being off there, and changes nothing.
    let refused = tool(
        app,
        &token,
        &session,
        "task_update_many",
        json!({"taskIds": first_tasks, "priority": "urgent"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    assert_eq!(refused["retryCategory"], "module", "{refused}");
    let urgent =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM work_items WHERE priority = 'urgent'")
            .fetch_one(&setup.pool)
            .await
            .expect("count");
    assert_eq!(urgent, 0, "a batch changed tasks where Tasks is off");

    // Only the first's project named: nothing, and a total of none.
    let listed = tool(
        app,
        &token,
        &session,
        "task_list",
        json!({"spaceIds": [first_project]}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert_eq!(listed["value"]["total"], 0, "{listed}");
    assert_eq!(
        listed["value"]["tasks"].as_array().map(Vec::len),
        Some(0),
        "{listed}"
    );
}

#[tokio::test]
async fn a_project_role_s_modules_reach_boards_links_and_module_list() {
    let Some(setup) = setup("awd75_project_role_reach").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let other = create_project(&setup, "OTHER", "Other").await;
    let (bea, bea_browser) = add_person(&setup, &[&work, &other], "bea").await;
    let (status, task) = crate::support::tasks::send(
        app,
        &setup.browser,
        "POST",
        &format!("/api/v1/projects/{other}/work-items"),
        Some("awd75-reach-task"),
        json!({"title": "Harbour survey"}),
    )
    .await;
    assert!(status.is_success(), "{status}: {task}");
    let task = task["id"].as_str().expect("task").to_owned();
    let owner_app = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let owner_session = initialize(app, &owner_app).await.expect("owner app");
    let mut boards = Vec::new();
    for (project, title) in [(&work, "Work map"), (&other, "Harbour map")] {
        let made = tool(
            app,
            &owner_app,
            &owner_session,
            "whiteboard_create",
            json!({"spaceId": project, "title": title}),
        )
        .await;
        assert_eq!(made["outcome"], "ok", "{made}");
        boards.push(
            made["value"]["whiteboard"]["id"]
                .as_str()
                .expect("board")
                .to_owned(),
        );
    }
    let (in_work, in_other) = (boards[0].clone(), boards[1].clone());
    // Work's board links to Other's task (links stay within the workspace).
    let linked = tool(
        app,
        &owner_app,
        &owner_session,
        "whiteboard_link",
        json!({"whiteboardId": in_work, "targetKind": "task", "targetId": task}),
    )
    .await;
    assert_eq!(linked["outcome"], "ok", "{linked}");

    let bea_app = connect_app(app, &bea_browser, "Bea's app", "full").await;
    let session = initialize(app, &bea_app).await.expect("Bea's app");
    let call = |name: &'static str, arguments: Value| {
        let token = bea_app.clone();
        let session = session.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };
    let read = call("whiteboard_get", json!({"whiteboardId": in_other})).await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let opened = call("thing_get", json!({"kind": "whiteboard", "id": in_work})).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    assert!(opened.to_string().contains("Harbour survey"), "{opened}");
    let listed = call("module_list", json!({"spaceId": other})).await;
    assert_eq!(module(&listed["value"], "tasks")["on"], true, "{listed}");

    // In Other only, Bea's role leaves Whiteboards and Tasks out.
    narrow_in_project(
        &setup,
        &other,
        bea,
        &["whiteboards", "tasks"],
        "awd75-reach-bea",
    )
    .await;
    for (name, arguments) in [
        ("whiteboard_get", json!({"whiteboardId": in_other})),
        (
            "whiteboard_update",
            json!({"whiteboardId": in_other, "title": "Renamed"}),
        ),
    ] {
        let refused = call(name, arguments).await;
        assert_eq!(refused["outcome"], "permission_denied", "{name}: {refused}");
        assert_eq!(refused["retryCategory"], "module", "{name}: {refused}");
    }
    let still = call("whiteboard_get", json!({"whiteboardId": in_work})).await;
    assert_eq!(still["outcome"], "ok", "{still}");
    let renamed =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM whiteboards WHERE title = 'Renamed'")
            .fetch_one(&setup.pool)
            .await
            .expect("count");
    assert_eq!(renamed, 0, "a board in a module that's off was changed");
    // Work's board still opens, but its link to Other's task is left out.
    let opened = call("thing_get", json!({"kind": "whiteboard", "id": in_work})).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    assert!(!opened.to_string().contains("Harbour survey"), "{opened}");
    // module_list says so for Other, not for Work or the workspace.
    let listed = call("module_list", json!({"spaceId": other})).await;
    assert_eq!(module(&listed["value"], "tasks")["on"], false, "{listed}");
    assert_eq!(
        module(&listed["value"], "whiteboards")["on"],
        false,
        "{listed}"
    );
    let listed = call("module_list", json!({"spaceId": work})).await;
    assert_eq!(module(&listed["value"], "tasks")["on"], true, "{listed}");
    let listed = call("module_list", json!({})).await;
    assert_eq!(module(&listed["value"], "tasks")["on"], true, "{listed}");
}

#[tokio::test]
async fn boards_across_a_workspace_follow_its_modules_and_credential_scope() {
    use agent_workspace_server::mcp::{IssueCredentialCommand, issue_credential};
    let Some(setup) = setup("awd75_workspace_boards").await else {
        return;
    };
    let app = &setup.app;
    let owner =
        sqlx::query_scalar::<_, Uuid>("SELECT actor_id FROM users WHERE login_name = 'owner'")
            .fetch_one(&setup.pool)
            .await
            .expect("owner");
    let work = create_project(&setup, "WORK", "Work").await;
    // A second workspace the owner is also in, where Whiteboards stays on.
    let second = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Second', $2)")
        .bind(second)
        .bind(format!("second-{}", second.simple()))
        .execute(&setup.pool)
        .await
        .expect("second workspace");
    sqlx::query(
        "INSERT INTO organization_memberships (organization_id, actor_id, role, enabled) VALUES ($1, $2, 'owner', true)",
    )
    .bind(second)
    .bind(owner)
    .execute(&setup.pool)
    .await
    .expect("second membership");
    let token = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(app, &token).await.expect("owner app");
    let call = |name: &'static str, arguments: Value| {
        let token = token.clone();
        let session = session.clone();
        async move { tool(app, &token, &session, name, arguments).await }
    };
    let mut made = Vec::new();
    for arguments in [
        json!({"title": "Team board", "workspaceId": setup.organization_id}),
        json!({"title": "Work board", "spaceId": work}),
        json!({"title": "Second board", "workspaceId": second}),
    ] {
        let board = call("whiteboard_create", arguments.clone()).await;
        assert_eq!(board["outcome"], "ok", "{arguments}: {board}");
        made.push(
            board["value"]["whiteboard"]["id"]
                .as_str()
                .expect("board")
                .to_owned(),
        );
    }
    let (across, in_work, in_second) = (made[0].clone(), made[1].clone(), made[2].clone());

    // An older credential confined to Work opens Work's board but never one
    // across the workspace, as whiteboards::access has it.
    let confined = issue_credential(
        &setup.pool,
        IssueCredentialCommand {
            actor_id: owner,
            project_id: work.parse().expect("work"),
            client_name: "Confined".to_owned(),
            scopes: vec!["read".to_owned()],
            expires_in_days: 1,
        },
    )
    .await
    .expect("credential");
    let confined_session = initialize(app, &confined.token).await.expect("session");
    let opened = tool(
        app,
        &confined.token,
        &confined_session,
        "thing_get",
        json!({"kind": "whiteboard", "id": in_work}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let refused = tool(
        app,
        &confined.token,
        &confined_session,
        "thing_get",
        json!({"kind": "whiteboard", "id": across}),
    )
    .await;
    assert_eq!(refused["outcome"], "not_found", "{refused}");
    assert!(!refused.to_string().contains("Team board"), "{refused}");

    // Whiteboards off in this workspace, on in the second: this workspace's
    // boards, across it or in a project, are hidden as things and in lists.
    let (status, changed) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"whiteboards": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    let hidden = call("thing_get", json!({"kind": "whiteboard", "id": across})).await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");
    let (status, body) = send(
        app,
        setup.browser.request(
            "GET",
            &format!("/api/v1/things/whiteboard/{across}"),
            None,
            Value::Null,
        ),
    )
    .await;
    // The browser's read says which module is off, to someone who could
    // open the board with it on; nothing of the board is in the answer.
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "module_off", "{body}");
    assert_eq!(body["error"]["details"]["module"], "whiteboards", "{body}");
    assert!(!body.to_string().contains("Team board"), "{body}");
    let shown = call("thing_get", json!({"kind": "whiteboard", "id": in_second})).await;
    assert_eq!(shown["outcome"], "ok", "{shown}");
    let listed = call("whiteboard_list", json!({})).await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    let ids = listed["value"]["whiteboards"]
        .as_array()
        .expect("whiteboards")
        .iter()
        .map(|board| board["id"].as_str().expect("id").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![in_second.clone()], "{listed}");
    assert!(
        !ids.contains(&across) && !ids.contains(&in_work),
        "{listed}"
    );

    // Emptying the trash acts in one workspace: it is refused where
    // Whiteboards is off, and the second workspace's leaves this one's
    // boards alone.
    sqlx::query("UPDATE whiteboards SET deleted_at = now(), deleted_by_actor_id = created_by_actor_id WHERE id = ANY($1)")
        .bind(
            [&across, &in_work, &in_second]
                .iter()
                .map(|id| id.parse::<Uuid>().expect("board"))
                .collect::<Vec<_>>(),
        )
        .execute(&setup.pool)
        .await
        .expect("trash the boards");
    let refused = call("whiteboard_trash_empty", json!({})).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    assert_eq!(refused["retryCategory"], "module", "{refused}");
    let emptied = call("whiteboard_trash_empty", json!({"workspaceId": second})).await;
    assert_eq!(emptied["outcome"], "ok", "{emptied}");
    assert_eq!(emptied["value"]["deleted"], 1, "{emptied}");
    let kept = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM whiteboards WHERE id = ANY($1)")
        .bind(
            [&across, &in_work]
                .iter()
                .map(|id| id.parse::<Uuid>().expect("board"))
                .collect::<Vec<_>>(),
        )
        .fetch_one(&setup.pool)
        .await
        .expect("kept boards");
    assert_eq!(kept, 2);
}

#[tokio::test]
async fn an_off_module_s_routes_answer_turned_off_until_it_comes_back() {
    let Some(setup) = setup("awd97_routes").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "GATE", "Gate").await;
    // Made now: with Projects off, nobody makes a project.
    let elsewhere = create_project(&setup, "GATX", "Elsewhere").await;
    let tasks = format!("/api/v1/projects/{work}/work-items");
    let get = |path: &str| setup.browser.request("GET", path, None, Value::Null);
    let (status, body) = send(app, get(&tasks)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Off: the module's routes answer a typed error naming it, reads and
    // writes alike; the workspace's own routes still answer.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"tasks": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(app, get(&tasks)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "module_off", "{body}");
    assert_eq!(body["error"]["details"]["module"], "tasks", "{body}");
    let (status, body) = crate::support::tasks::send(
        app,
        &setup.browser,
        "POST",
        &tasks,
        Some("awd97-refused"),
        json!({"title": "Never made"}),
    )
    .await;
    assert_eq!(body["code"], "module_off", "{status}: {body}");
    let (status, body) = send(app, get(&modules_path(&setup))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Turning Projects off turns what needs it off too, Tasks included.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"tasks": true, "projects": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = send(app, get(&tasks)).await;
    assert_eq!(body["error"]["code"], "module_off", "{body}");
    // The same project spelled with an encoded hyphen is the same route,
    // and just as off.
    let encoded = tasks.replacen('-', "%2D", 1);
    assert_ne!(encoded, tasks);
    let (_, body) = send(app, get(&encoded)).await;
    assert_eq!(body["error"]["code"], "module_off", "{body}");
    // Only people who can see the project learn what's off in it: signed
    // out, or in the workspace but not the project, the handler answers as
    // it always has.
    let signed_out = Browser {
        cookie: String::new(),
        csrf: String::new(),
    };
    let (status, body) = send(app, signed_out.request("GET", &tasks, None, Value::Null)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (_, outsider) = add_person(&setup, &[elsewhere.as_str()], "awd97-outsider").await;
    let (status, body) = send(app, outsider.request("GET", &tasks, None, Value::Null)).await;
    assert_ne!(body["error"]["code"], "module_off", "{status}: {body}");
    let unknown = format!("/api/v1/projects/{}/work-items", Uuid::now_v7());
    let (unknown_status, _) = send(app, outsider.request("GET", &unknown, None, Value::Null)).await;
    assert_eq!(status, unknown_status, "{body}");

    // Back on, the routes answer at once: the switch drops what was kept.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"projects": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(app, get(&tasks)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A project that doesn't exist is still the handler's to answer.
    let (status, _) = send(
        app,
        get(&format!("/api/v1/projects/{}/work-items", Uuid::now_v7())),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN);
}

/// P0.7: pages and whiteboards named by id answer `module_off` where their
/// module is off, for the workspace and (a role's modules off being a
/// permission) for a role that turns it off; the board list leaves out
/// boards where Whiteboards is off.
#[tokio::test]
async fn the_gate_covers_pages_and_boards_named_by_id() {
    let Some(setup) = setup("p07_id_gate").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let (bea, bea_browser) = add_person(&setup, &[&work], "bea").await;
    let (status, page) = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/pages"),
            None,
            json!({"title": "Plan", "body": "Steps"}),
        ),
    )
    .await;
    assert!(status.is_success(), "{page}");
    let page = page["id"].as_str().expect("page").to_owned();
    let (status, board) = setup
        .browser
        .op(
            app,
            "whiteboard_create",
            json!({"title": "Sketch", "projectId": work}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let board = board["whiteboard"]["id"]
        .as_str()
        .expect("board")
        .to_owned();
    let get = |browser: &Browser, uri: String| {
        let request = browser.request("GET", &uri, None, Value::Null);
        async move { send(app, request).await }
    };
    let off = |(status, body): (StatusCode, Value)| {
        // A route answers with an error body; an operation names the code
        // at the top.
        status == StatusCode::FORBIDDEN
            && (body["error"]["code"] == "module_off" || body["code"] == "module_off")
    };
    let listed_boards = |browser: &Browser| {
        let request = browser.request("GET", "/api/v1/whiteboards", None, Value::Null);
        async move {
            let (status, body) = send(app, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["whiteboards"]
                .as_array()
                .expect("whiteboards")
                .iter()
                .filter_map(|board| board["id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        }
    };

    // Both on: nothing changes.
    assert_eq!(
        get(&bea_browser, format!("/api/v1/pages/{page}")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(&bea_browser, format!("/api/v1/whiteboards/{board}"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        listed_boards(&bea_browser).await,
        std::slice::from_ref(&board)
    );

    // Off in the workspace.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"pages": false, "whiteboards": false}}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    assert!(off(get(&bea_browser, format!("/api/v1/pages/{page}")).await));
    assert!(off(get(
        &bea_browser,
        format!("/api/v1/pages/{page}/document")
    )
    .await));
    let (status, body) = send(
        app,
        bea_browser.request(
            "PATCH",
            &format!("/api/v1/pages/{page}"),
            None,
            json!({"title": "Renamed"}),
        ),
    )
    .await;
    assert!(off((status, body)));
    assert!(off(get(
        &bea_browser,
        format!("/api/v1/whiteboards/{board}")
    )
    .await));
    assert!(listed_boards(&bea_browser).await.is_empty());

    // Back on, then off only in Bea's role in the project.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"pages": true, "whiteboards": true}}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    narrow_in_project(&setup, &work, bea, &["pages", "whiteboards"], "p07-narrow").await;
    assert!(off(get(&bea_browser, format!("/api/v1/pages/{page}")).await));
    // K1.11: the live editor's document follows the role's switches too.
    assert!(off(get(
        &bea_browser,
        format!("/api/v1/pages/{page}/document")
    )
    .await));
    assert!(off(get(
        &bea_browser,
        format!("/api/v1/whiteboards/{board}")
    )
    .await));
    assert!(listed_boards(&bea_browser).await.is_empty());
    // The owner's role leaves both on.
    assert_eq!(
        get(&setup.browser, format!("/api/v1/pages/{page}")).await.0,
        StatusCode::OK
    );
    assert_eq!(listed_boards(&setup.browser).await, [board]);
}

/// M1.2: the first migration of `module_installs`.
const MODULE_INSTALLS_MIGRATION: i64 = 20261114231000;

/// M1.2: a switch written before the migration reads as off after it, with
/// its version; once M1.11's contract step has run, the old settings rows
/// are gone and the old path mirrors nothing; a role can name a dotted
/// module key.
#[tokio::test]
async fn module_switches_carry_across_to_their_table() {
    use super::a1_runs_record::{schema_before, seed};
    let Some((pool, full, root)) = schema_before("m12_installs", MODULE_INSTALLS_MIGRATION).await
    else {
        return;
    };
    let seeded = seed(&pool, &root).await;
    let organization = seeded.organization_id;
    let owner = seeded.human_actor_id;
    let write_setting = |key: &'static str, value: Value, version: i64| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                r#"
                INSERT INTO settings (id, organization_id, scope, key, value, version, updated_by_actor_id)
                VALUES ($1, $2, 'workspace', $3, $4, $5, $6)
                ON CONFLICT (organization_id, key) WHERE scope = 'workspace'
                DO UPDATE SET value = EXCLUDED.value, version = settings.version + 1
                "#,
            )
            .bind(Uuid::now_v7())
            .bind(organization)
            .bind(key)
            .bind(value)
            .bind(version)
            .bind(owner)
            .execute(&pool)
            .await
            .expect("setting");
        }
    };
    write_setting("modules.whiteboards", json!(false), 3).await;
    write_setting("modules.sheets", json!(true), 1).await;
    full.run(&pool).await.expect("migrate");

    let installs = || {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, String, i64)>(
                "SELECT module_key, state, version FROM module_installs \
                 WHERE workspace_id = $1 AND space_id IS NULL ORDER BY module_key",
            )
            .bind(organization)
            .fetch_all(&pool)
            .await
            .expect("installs")
        }
    };
    // Later migrations add switches of their own, such as a new module that
    // starts off in every workspace there is (agent homes, opportunities,
    // private notes).
    let (carried, started): (Vec<_>, Vec<_>) = installs()
        .await
        .into_iter()
        .partition(|(module, ..)| ["sheets", "whiteboards"].contains(&module.as_str()));
    assert_eq!(
        carried,
        [
            ("sheets".to_owned(), "on".to_owned(), 1),
            ("whiteboards".to_owned(), "off".to_owned(), 3)
        ]
    );
    for module in ["agent_home", "knowledge", "opportunities"] {
        assert!(
            started.contains(&(module.to_owned(), "off".to_owned(), 1)),
            "{module}: {started:?}"
        );
    }
    let mut connection = pool.acquire().await.expect("connection");
    let switches = agent_workspace_server::modules::state::switches(&mut connection, organization)
        .await
        .expect("switches");
    assert!(switches.is_off("whiteboards") && !switches.is_off("sheets"));
    drop(connection);

    // M1.11's contract step: the old settings rows are gone, and nothing
    // mirrors a write through the old path any more (no server reads it).
    let left = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM settings WHERE organization_id = $1 AND key LIKE 'modules.%'",
    )
    .bind(organization)
    .fetch_one(&pool)
    .await
    .expect("old rows");
    assert_eq!(left, 0);
    let before = installs().await;
    write_setting("modules.pages", json!(false), 1).await;
    assert_eq!(installs().await, before);

    // Roles name module keys, a built one's included.
    let named = sqlx::query(
        "UPDATE workspace_roles SET modules_off = ARRAY['pages', 'local.playtest'] \
         WHERE organization_id = $1 AND key = 'member'",
    )
    .bind(organization)
    .execute(&pool)
    .await
    .expect("dotted keys");
    assert_eq!(named.rows_affected(), 1);
    assert!(
        sqlx::query(
            "UPDATE workspace_roles SET modules_off = ARRAY['Not A Key'] \
             WHERE organization_id = $1 AND key = 'member'",
        )
        .bind(organization)
        .execute(&pool)
        .await
        .is_err()
    );
}

/// M1.2: a space narrows its own modules and nobody else's; it can't turn
/// on what the workspace has off; only the workspace's managers narrow it,
/// on the web or through the agent tool; and another workspace's space is
/// refused.
#[tokio::test]
async fn a_space_narrows_its_own_modules_only() {
    let Some(setup) = setup("m12_space_switch").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let other = create_project(&setup, "OTHER", "Other").await;
    let (_, bea_browser) = add_person(&setup, &[&work, &other], "bea").await;
    let mut boards = Vec::new();
    for project in [&work, &other] {
        let (status, board) = setup
            .browser
            .op(
                app,
                "whiteboard_create",
                json!({"title": "Sketch", "projectId": project}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{board}");
        boards.push(
            board["whiteboard"]["id"]
                .as_str()
                .expect("board")
                .to_owned(),
        );
    }
    let listed_boards = |browser: &Browser| {
        let request = browser.request("GET", "/api/v1/whiteboards", None, Value::Null);
        async move {
            let (status, body) = send(app, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let mut found = body["whiteboards"]
                .as_array()
                .expect("whiteboards")
                .iter()
                .filter_map(|board| board["id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            found.sort();
            found
        }
    };
    let off = |(status, body): (StatusCode, Value)| {
        status == StatusCode::FORBIDDEN && body["error"]["code"] == "module_off"
    };
    let open_board = |browser: &Browser, board: &str| {
        let request = browser.request(
            "GET",
            &format!("/api/v1/whiteboards/{board}"),
            None,
            Value::Null,
        );
        async move { send(app, request).await }
    };
    let mut both = boards.clone();
    both.sort();
    assert_eq!(listed_boards(&bea_browser).await, both);

    // A member can't narrow a space.
    let (status, body) = switch(
        &setup,
        &bea_browser,
        json!({"switches": {"whiteboards": false}, "space": work}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // The owner turns boards off in Work only.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"whiteboards": false}, "space": work}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    // Other tabs and processes hear of it: ids and module ids only.
    let events = sqlx::query_scalar::<_, Value>(&format!(
        "SELECT payload FROM {n} notice \
         WHERE event_type = 'space.modules_changed' \
           AND resource_id = $1 AND project_id = $1",
        n = crate::support::NOTICES
    ))
    .bind(Uuid::parse_str(&work).expect("work"))
    .fetch_all(&setup.pool)
    .await
    .expect("events");
    assert_eq!(
        events,
        [json!({
            "workspaceId": setup.organization_id,
            "projectId": work,
            "changed": {"whiteboards": false},
        })]
    );
    assert!(off(open_board(&bea_browser, &boards[0]).await));
    assert_eq!(open_board(&bea_browser, &boards[1]).await.0, StatusCode::OK);
    assert_eq!(listed_boards(&bea_browser).await, [boards[1].clone()]);
    // The workspace's own switch is still on.
    let listed = modules(&setup, &setup.browser).await;
    assert_eq!(
        module(&listed, "whiteboards")["switchedOn"],
        true,
        "{listed}"
    );

    // A preset is for the whole workspace, and another workspace's space
    // can't be narrowed (DMs live in no space, K4.17).
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"preset": "everything", "space": work}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"whiteboards": false}, "space": Uuid::now_v7()}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Back on in Work, through the agent tool of an app the owner connected.
    let token = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let session = initialize(app, &token).await.expect("owner MCP");
    let back = tool(
        app,
        &token,
        &session,
        "workspace_update",
        json!({"spaceId": work, "modules": {"whiteboards": true}, "inProjectOnly": true}),
    )
    .await;
    assert_eq!(back["outcome"], "ok", "{back}");
    assert_eq!(back["value"]["switched"]["whiteboards"], true, "{back}");
    assert_eq!(listed_boards(&bea_browser).await, both);

    // Off in the workspace: a space can't turn it on.
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"whiteboards": false}}),
    )
    .await;
    assert!(status.is_success(), "{status}: {body}");
    let (status, body) = switch(
        &setup,
        &setup.browser,
        json!({"switches": {"whiteboards": true}, "space": work}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let refused = tool(
        app,
        &token,
        &session,
        "workspace_update",
        json!({"spaceId": work, "modules": {"whiteboards": true}, "inProjectOnly": true}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert!(listed_boards(&bea_browser).await.is_empty());
}
