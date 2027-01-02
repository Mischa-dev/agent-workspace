//! Layouts (AWD-66): which parts of the app each person sees. They're visual
//! only, but who may set one for whom is easy to get silently wrong: members
//! can't change a project's layout or its rules, a rule for one person beats
//! the one for their role, a member's "Show hidden parts" does nothing, a
//! removed preset keeps working where it's used, and one workspace's saved
//! presets never reach another's projects.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::Executor;
use uuid::Uuid;

use super::{
    agent_interface::{Browser, connect_app, create_agent, initialize, send, tool},
    mcp_admin::{create_project, setup},
    mcp_tasks::{add_member, space},
    workspace_isolation::{add_person, login_as},
};

async fn get(app: &axum::Router, browser: &Browser, path: &str) -> Value {
    let (status, body) = send(app, browser.request("GET", path, None, Value::Null)).await;
    assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
    body
}

/// One operation, in a workspace, as the browser calls it.
async fn op(
    app: &axum::Router,
    browser: &Browser,
    workspace: impl std::fmt::Display,
    name: &str,
    input: Value,
) -> (StatusCode, Value) {
    send(
        app,
        browser.request(
            "POST",
            &format!("/api/v2/w/{workspace}/ops/{name}"),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn owners_choose_layouts_for_roles_and_people_and_members_only_hide_more() {
    let Some(setup) = setup("layouts").await else {
        return;
    };
    let app = &setup.app;
    let owner = &setup.browser;
    let organization = setup.organization_id;
    let work = create_project(&setup, "WORK", "Work").await;
    let rook = add_person(&setup, &[&work], "rook", "rook", "Rook").await;
    let wren = add_person(&setup, &[&work], "wren", "wren", "Wren").await;
    add_person(&setup, &[&work], "finch", "finch", "Finch").await;
    sqlx::query("UPDATE project_memberships SET role = 'viewer' WHERE actor_id = $1")
        .bind(wren)
        .execute(&setup.pool)
        .await
        .expect("make Wren a viewer");
    let rook_browser = login_as(app, "rook").await;
    let wren_browser = login_as(app, "wren").await;
    let finch_browser = login_as(app, "finch").await;
    let project_layout = format!("/api/v1/projects/{work}/layout");

    // Nothing chosen: everything shows but what's off by default, and members can't change it.
    let fresh = get(app, &rook_browser, &project_layout).await;
    assert_eq!(fresh["effective"]["source"], "default", "{fresh}");
    assert_eq!(
        strings(&fresh["effective"]["hidden"]),
        ["home.brief", "workspace.app_panels"],
        "{fresh}"
    );
    assert_eq!(fresh["capabilities"]["manage"], false);
    for (name, input) in [
        (
            "layout_update",
            json!({"projectId": work, "preset": "minimal"}),
        ),
        (
            "layout_update",
            json!({"projectId": work, "rules": [{"person": rook.to_string(), "preset": "software_team"}]}),
        ),
        (
            "layout_update",
            json!({"projectId": "workspace", "wholeWorkspace": true, "preset": "minimal"}),
        ),
        (
            "layout_preset_create",
            json!({"projectId": "workspace", "name": "Mine", "base": "minimal"}),
        ),
    ] {
        let (status, body) = op(app, &rook_browser, organization, name, input).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {body}");
    }

    // The owner makes the project Personal life, gives Rook Bug reporting
    // and viewers Stakeholder, and members a preset the workspace saved.
    let (status, chores) = op(
        app,
        owner,
        organization,
        "layout_preset_create",
        json!({
            "projectId": "workspace",
            "name": "Chores",
            "base": "household",
            "show": {"area.runs": true},
            "words": {"task": {"one": "chore", "many": "chores"}},
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{chores}");
    let chores = chores["value"]["id"]
        .as_str()
        .expect("preset id")
        .to_owned();
    let (status, set) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "preset": "personal_life", "expectedVersion": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["value"]["version"], 1);
    let (status, ruled) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "rules": [
            {"person": rook.to_string(), "preset": "bug_reporting"},
            {"role": "viewer", "preset": "stakeholder"},
            {"role": "member", "preset": chores},
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ruled}");
    assert_eq!(ruled["value"]["rules"], 3, "{ruled}");

    // A rule for one person beats the one for their role.
    let rook_view = get(app, &rook_browser, &project_layout).await;
    assert_eq!(rook_view["effective"]["source"], "person", "{rook_view}");
    assert_eq!(rook_view["effective"]["words"]["task"]["one"], "bug");
    let rook_hidden = strings(&rook_view["effective"]["hidden"]);
    assert!(rook_hidden.contains(&"area.chat") && !rook_hidden.contains(&"area.tasks"));
    // Only owners and admins see who gets what.
    assert!(
        rook_view["rules"].as_array().is_some_and(Vec::is_empty),
        "{rook_view}"
    );

    let wren_view = get(app, &wren_browser, &project_layout).await;
    assert_eq!(wren_view["effective"]["source"], "role", "{wren_view}");
    assert_eq!(wren_view["effective"]["preset"]["id"], "stakeholder");
    // Stakeholder renames nothing, so the project's words stay.
    assert_eq!(wren_view["effective"]["words"]["task"]["many"], "to-dos");

    let finch_view = get(app, &finch_browser, &project_layout).await;
    assert_eq!(finch_view["effective"]["preset"]["name"], "Chores");
    assert_eq!(finch_view["effective"]["words"]["task"]["many"], "chores");
    assert!(!strings(&finch_view["effective"]["hidden"]).contains(&"area.runs"));

    let owner_view = get(app, owner, &project_layout).await;
    assert_eq!(owner_view["effective"]["source"], "project", "{owner_view}");
    assert_eq!(owner_view["rules"].as_array().map(Vec::len), Some(3));
    assert_eq!(owner_view["capabilities"]["manage"], true);

    // A removed preset leaves pickers but keeps working where it's used.
    let (status, removed) = op(
        app,
        owner,
        organization,
        "layout_preset_update",
        json!({"projectId": "workspace", "preset": chores, "remove": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    let finch_view = get(app, &finch_browser, &project_layout).await;
    assert_eq!(
        finch_view["effective"]["preset"]["removed"], true,
        "{finch_view}"
    );
    assert_eq!(finch_view["effective"]["words"]["task"]["many"], "chores");
    // Saving the rules again keeps the one that uses it, as the settings page
    // sends them all, and so does a layout or a preset based on it.
    let (status, ruled) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "rules": [
            {"person": rook.to_string(), "preset": "bug_reporting"},
            {"role": "viewer", "preset": "stakeholder"},
            {"role": "member", "preset": chores},
        ]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ruled}");
    assert_eq!(ruled["value"]["rules"], 3, "{ruled}");
    let (status, kept) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": "workspace", "wholeWorkspace": true, "preset": chores,
            "show": {"area.runs": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let (status, copied) = op(
        app,
        owner,
        organization,
        "layout_preset_create",
        json!({"projectId": "workspace", "name": "Chores again", "base": chores}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    // By name it's gone from pickers.
    let (status, refused) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "preset": "Chores"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let (status, reset) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": "workspace", "wholeWorkspace": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reset}");

    // "Show hidden parts" works for owners and admins only; anyone can hide
    // more for themselves.
    let (status, mine) = send(
        app,
        rook_browser.request(
            "PUT",
            &format!("/api/v1/organizations/{organization}/layout/mine"),
            None,
            json!({"hidden": ["task.labels"], "showHidden": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let rook_view = get(app, &rook_browser, &project_layout).await;
    let rook_hidden = strings(&rook_view["effective"]["hidden"]);
    assert!(rook_hidden.contains(&"area.chat") && rook_hidden.contains(&"task.labels"));
    assert_eq!(rook_view["effective"]["showingHidden"], false);
    assert_eq!(rook_view["myView"]["canShowHidden"], false);
    let (status, mine) = send(
        app,
        owner.request(
            "PUT",
            &format!("/api/v1/organizations/{organization}/layout/mine"),
            None,
            json!({"hidden": [], "showHidden": true}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let owner_view = get(app, owner, &project_layout).await;
    // What nobody turned on stays off: it isn't hidden.
    assert_eq!(
        strings(&owner_view["effective"]["hidden"]),
        ["home.brief", "workspace.app_panels"],
        "{owner_view}"
    );
    assert!(!strings(&owner_view["effective"]["layoutHidden"]).is_empty());

    // Unknown parts and presets, and stale versions, are refused.
    for input in [
        json!({"projectId": work, "preset": "minimal", "show": {"area.nothing": true}}),
        json!({"projectId": work, "preset": "no_such_preset"}),
        json!({"projectId": work, "preset": "minimal", "words": {"robot": {"one": "a", "many": "b"}}}),
        json!({"projectId": work, "show": {"area.runs": true}}),
    ] {
        let (status, refused) = op(app, owner, organization, "layout_update", input).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    }
    let (status, stale) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "preset": "kanban", "expectedVersion": 0}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    // A preset with its parts and words, as the settings page saves one.
    let (status, shaped) = op(
        app,
        owner,
        organization,
        "layout_update",
        json!({"projectId": work, "preset": "minimal", "show": {"area.runs": true},
            "words": {"task": {"one": "job", "many": "jobs"}}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shaped}");
    let owner_view = get(app, owner, &project_layout).await;
    assert_eq!(
        owner_view["layout"]["changes"]["area.runs"], true,
        "{owner_view}"
    );
    assert_eq!(
        owner_view["layout"]["words"]["task"]["many"], "jobs",
        "{owner_view}"
    );

    // Another workspace's preset can't be used or changed from here.
    let elsewhere = Uuid::now_v7();
    let stranger = Uuid::now_v7();
    let foreign = Uuid::now_v7();
    setup
        .pool
        .execute(
            format!(
                "INSERT INTO organizations (id, name, slug) VALUES ('{elsewhere}', 'Elsewhere', 'elsewhere-{}');
                 INSERT INTO actors (id, kind) VALUES ('{stranger}', 'human');
                 INSERT INTO organization_memberships (organization_id, actor_id, role) VALUES ('{elsewhere}', '{stranger}', 'owner');
                 INSERT INTO layout_presets (id, organization_id, name, base, created_by_actor_id, updated_by_actor_id)
                 VALUES ('{foreign}', '{elsewhere}', 'Theirs', 'minimal', '{stranger}', '{stranger}');",
                elsewhere.simple()
            )
            .as_str(),
        )
        .await
        .expect("another workspace and its preset");
    for input in [
        json!({"projectId": work, "preset": foreign}),
        json!({"projectId": work, "rules": [{"role": "member", "preset": foreign}]}),
        json!({"projectId": "workspace", "wholeWorkspace": true, "preset": foreign}),
    ] {
        let (status, refused) = op(app, owner, organization, "layout_update", input).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    }
    let (status, refused) = op(
        app,
        owner,
        organization,
        "layout_preset_update",
        json!({"projectId": "workspace", "preset": foreign, "name": "Mine now"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    let (status, refused) = op(
        app,
        owner,
        elsewhere,
        "layout_preset_update",
        json!({"projectId": "workspace", "preset": foreign, "name": "Mine now"}),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{refused}");
    let (status, hidden) = send(
        app,
        owner.request(
            "GET",
            &format!("/api/v1/organizations/{elsewhere}/layout"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{hidden}");

    // Through MCP: the owner's connected app sets the preset by name and
    // project_open names it; an agent may not.
    let app_token = connect_app(app, owner, "Desk", "full").await;
    let session = initialize(app, &app_token).await.expect("app session");
    let chosen = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "preset": "Simple to-do list"}),
    )
    .await;
    assert_eq!(chosen["outcome"], "ok", "{chosen}");
    assert_eq!(chosen["value"]["layout"]["preset"], "Simple to-do list");
    let unknown = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "preset": "Spaceship"}),
    )
    .await;
    assert_eq!(unknown["outcome"], "invalid_request", "{unknown}");
    let opened = tool(
        app,
        &app_token,
        &session,
        "space_overview_get",
        json!({"spaceId": work}),
    )
    .await;
    assert_eq!(
        opened["value"]["layout"]["preset"], "Simple to-do list",
        "{opened}"
    );
    assert!(
        opened["value"]["layout"]["tone"]
            .as_str()
            .is_some_and(|tone| !tone.is_empty())
    );
    let messages = space(&setup).await;
    let (agent, agent_token) = create_agent(app, owner, &messages, "Mara", "mara").await;
    add_member(&setup, &work, agent, "member").await;
    let agent_session = initialize(app, &agent_token).await.expect("agent session");
    let refused = tool(
        app,
        &agent_token,
        &agent_session,
        "layout_update",
        json!({"spaceId": work, "preset": "Minimal"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");

    // A person's app goes by their role in the project, as the settings page
    // does: a member can't, a project admin who is only a member of the
    // workspace can.
    let rook_token = connect_app(app, &rook_browser, "Rook's desk", "full").await;
    let rook_session = initialize(app, &rook_token).await.expect("Rook's session");
    let as_member = tool(
        app,
        &rook_token,
        &rook_session,
        "layout_update",
        json!({"spaceId": work, "preset": "Minimal"}),
    )
    .await;
    assert_eq!(as_member["outcome"], "permission_denied", "{as_member}");
    sqlx::query(
        "UPDATE project_memberships SET role = 'admin' WHERE actor_id = $1 AND project_id = $2",
    )
    .bind(rook)
    .bind(Uuid::parse_str(&work).expect("project id"))
    .execute(&setup.pool)
    .await
    .expect("make Rook a project admin");
    let as_admin = tool(
        app,
        &rook_token,
        &rook_session,
        "layout_update",
        json!({"spaceId": work, "preset": "Minimal"}),
    )
    .await;
    assert_eq!(as_admin["outcome"], "ok", "{as_admin}");
    assert_eq!(as_admin["value"]["layout"]["preset"], "Minimal");

    // The workspace's default takes a workspace owner or admin: not a
    // project admin who is only a member of the workspace.
    let not_workspace_admin = tool(
        app,
        &rook_token,
        &rook_session,
        "layout_update",
        json!({"spaceId": work, "preset": "Minimal", "wholeWorkspace": true}),
    )
    .await;
    assert_eq!(
        not_workspace_admin["outcome"], "permission_denied",
        "{not_workspace_admin}"
    );
    let workspace_default = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "preset": "Software team", "wholeWorkspace": true}),
    )
    .await;
    assert_eq!(workspace_default["outcome"], "ok", "{workspace_default}");

    // Rules: which preset each role or person here gets, replaced whole.
    let ruled = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "rules": [
            {"role": "member", "preset": "Simple to-do list"},
            {"person": rook.to_string(), "preset": "Minimal"},
        ]}),
    )
    .await;
    assert_eq!(ruled["outcome"], "ok", "{ruled}");
    assert_eq!(ruled["value"]["rules"], 2, "{ruled}");
    let mixed = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "preset": "Minimal", "rules": []}),
    )
    .await;
    assert_eq!(mixed["outcome"], "invalid_request", "{mixed}");
    let both = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "rules": [{"role": "member", "person": rook.to_string(), "preset": "Minimal"}]}),
    )
    .await;
    assert_eq!(both["outcome"], "invalid_request", "{both}");
    let agent_rules = tool(
        app,
        &agent_token,
        &agent_session,
        "layout_update",
        json!({"spaceId": work, "rules": []}),
    )
    .await;
    assert_eq!(agent_rules["outcome"], "permission_denied", "{agent_rules}");
    let cleared = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "rules": [{"role": "viewer", "preset": "Minimal"}]}),
    )
    .await;
    assert_eq!(cleared["value"]["rules"], 1, "{cleared}");
    let stored = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM project_layout_rules WHERE project_id = $1",
    )
    .bind(Uuid::parse_str(&work).expect("project id"))
    .fetch_one(&setup.pool)
    .await
    .expect("rules");
    assert_eq!(stored, 1);

    // Saved presets: the workspace's owners save, change and remove them,
    // and project_layout_set picks them by name. Agents may not.
    let saved = tool(
        app,
        &app_token,
        &session,
        "layout_preset_create",
        json!({"spaceId": work, "name": "Desk crew", "base": "Software team",
            "show": {"area.runs": false},
            "words": {"task": {"one": "chore", "many": "chores"}}}),
    )
    .await;
    assert_eq!(saved["outcome"], "ok", "{saved}");
    assert_eq!(saved["value"]["done"], "saved");
    assert_eq!(saved["value"]["preset"]["words"]["task"]["many"], "chores");
    let preset_id = saved["value"]["id"].as_str().expect("id").to_owned();
    let picked = tool(
        app,
        &app_token,
        &session,
        "layout_update",
        json!({"spaceId": work, "preset": "Desk crew"}),
    )
    .await;
    assert_eq!(picked["outcome"], "ok", "{picked}");
    let taken = tool(
        app,
        &app_token,
        &session,
        "layout_preset_create",
        json!({"spaceId": work, "name": "desk crew", "base": "Minimal"}),
    )
    .await;
    assert_eq!(taken["outcome"], "conflict", "{taken}");
    let builtin = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": "Minimal", "name": "Mine"}),
    )
    .await;
    assert_eq!(builtin["outcome"], "invalid_request", "{builtin}");
    let bad_part = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": "Desk crew", "show": {"area.nothing": true}}),
    )
    .await;
    assert_eq!(bad_part["outcome"], "invalid_request", "{bad_part}");
    let renamed = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": preset_id, "name": "Desk team",
            "words": {"page": {"one": "note", "many": "notes"}},
            "expectedVersion": saved["value"]["preset"]["version"]}),
    )
    .await;
    assert_eq!(renamed["outcome"], "ok", "{renamed}");
    assert_eq!(renamed["value"]["name"], "Desk team");
    // Words given on a change add to the ones it had.
    assert_eq!(renamed["value"]["preset"]["words"]["task"]["one"], "chore");
    let stale = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": "Desk team", "description": "Old",
            "expectedVersion": saved["value"]["preset"]["version"]}),
    )
    .await;
    assert_eq!(stale["outcome"], "conflict", "{stale}");
    let agent_preset = tool(
        app,
        &agent_token,
        &agent_session,
        "layout_preset_create",
        json!({"spaceId": work, "name": "Bots", "base": "Minimal"}),
    )
    .await;
    assert_eq!(
        agent_preset["outcome"], "permission_denied",
        "{agent_preset}"
    );
    let removed = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": "Desk team", "remove": true}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    assert_eq!(removed["value"]["done"], "removed");
    let gone = tool(
        app,
        &app_token,
        &session,
        "layout_preset_update",
        json!({"spaceId": work, "preset": preset_id, "remove": true}),
    )
    .await;
    assert_eq!(gone["outcome"], "not_found", "{gone}");
}
