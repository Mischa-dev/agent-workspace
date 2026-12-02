//! AWD-76: workspace templates. Using one sets the modules, layout, roles,
//! default role and a starter project with channels and collections; using
//! it again changes nothing. Only people who manage the workspace use or
//! save templates; agents read them and suggest one. Since AWD-205 they are
//! listed and used through the package directory (directory_list,
//! package_preview, package_install), like any package.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    agent_interface::{connect_app, create_agent, initialize, send, tool},
    mcp_admin::{Setup, create_project, setup},
    mcp_tasks::space,
    message_edits::add_person,
};

/// The directory's templates: the built-in workspace packages and the ones
/// saved here, as `directory_list` lists them.
async fn listed(setup: &Setup, who: &super::agent_interface::Browser) -> (StatusCode, Value) {
    who.op_in(
        &setup.app,
        setup.organization_id,
        "directory_list",
        json!({"shapes": false}),
    )
    .await
}

/// Uses a template as the web does: the plan previewed, then installed.
async fn use_as(
    setup: &Setup,
    who: &super::agent_interface::Browser,
    entry: &str,
) -> (StatusCode, Value) {
    let (status, plan) = who
        .op_in(
            &setup.app,
            setup.organization_id,
            "package_preview",
            json!({"entry": entry}),
        )
        .await;
    if status != StatusCode::OK {
        return (status, plan);
    }
    who.op_in(
        &setup.app,
        setup.organization_id,
        "package_install",
        json!({"entry": entry, "planHash": plan["planHash"]}),
    )
    .await
}

async fn apply(setup: &Setup, entry: &str) -> (StatusCode, Value) {
    use_as(setup, &setup.browser, entry).await
}

/// The same through an MCP connection.
async fn use_by_tool(app: &axum::Router, token: &str, session: &str, entry: &str) -> Value {
    let plan = tool(
        app,
        token,
        session,
        "package_preview",
        json!({"entry": entry}),
    )
    .await;
    if plan["outcome"] != "ok" {
        return plan;
    }
    tool(
        app,
        token,
        session,
        "package_install",
        json!({"entry": entry, "planHash": plan["value"]["planHash"]}),
    )
    .await
}

async fn onboarding(setup: &Setup) -> Value {
    let (status, body) = send(
        &setup.app,
        setup.browser.request(
            "GET",
            &format!("/api/v1/organizations/{}/onboarding", setup.organization_id),
            None,
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn step_ids(onboarding: &Value) -> Vec<String> {
    onboarding["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|step| step["id"].as_str().expect("id").to_owned())
        .collect()
}

async fn count(setup: &Setup, sql: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(setup.organization_id)
        .fetch_one(&setup.pool)
        .await
        .expect(sql)
}

#[tokio::test]
async fn a_template_sets_up_the_workspace_and_using_it_again_changes_nothing() {
    let Some(setup) = setup("awd76_templates").await else {
        return;
    };
    let (status, directory) = listed(&setup, &setup.browser).await;
    assert_eq!(status, StatusCode::OK, "{directory}");
    let ids = directory["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|entry| entry["source"] == "built_in" && entry["target"] == "workspace")
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect::<Vec<_>>();
    for id in [
        "everything",
        "chat_with_agents",
        "personal",
        "small_team",
        "software_team",
        "company",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }

    // Setup starts with picking a template, then who gets what.
    let before = onboarding(&setup).await;
    assert_eq!(&step_ids(&before)[..3], ["template", "workspace", "roles"]);
    assert_eq!(before["nextStep"], "template");

    let (status, applied) = apply(&setup, "software_team").await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let changes = applied["changes"].to_string();
    assert!(changes.contains("Added the Contractor role."), "{changes}");
    assert!(
        changes.contains("Made the project Engineering (ENG)."),
        "{changes}"
    );
    assert!(changes.contains("#releases"), "{changes}");
    assert!(changes.contains("Releases collection"), "{changes}");
    let project = applied["spaceId"].as_str().expect("project").to_owned();
    let project_id = project.parse::<Uuid>().expect("project ID");

    let channels = sqlx::query_scalar::<_, String>(
        "SELECT name FROM conversations WHERE project_id = $1 AND kind = 'channel' ORDER BY name",
    )
    .bind(project_id)
    .fetch_all(&setup.pool)
    .await
    .expect("channels");
    assert_eq!(channels, ["general", "incidents", "releases"]);
    let fields = sqlx::query_scalar::<_, String>(
        r#"
        SELECT field.name FROM field_definitions field
        JOIN collections collection ON field.collection_id = collection.id
        WHERE collection.project_id = $1 AND collection.name = 'Releases'
        ORDER BY field.position
        "#,
    )
    .bind(project_id)
    .fetch_all(&setup.pool)
    .await
    .expect("collection fields");
    assert_eq!(fields, ["Date", "Status", "Notes"]);
    let layout = sqlx::query_scalar::<_, String>(
        "SELECT value->>'preset' FROM settings WHERE organization_id = $1 AND scope = 'workspace' AND key = 'layout.default'",
    )
    .bind(setup.organization_id)
    .fetch_one(&setup.pool)
    .await
    .expect("layout");
    assert_eq!(layout, "software_team");

    // The path carries on in the project it made.
    let after = onboarding(&setup).await;
    assert_eq!(after["steps"][0]["done"], true, "{after}");
    assert_eq!(after["projectId"], project.as_str());

    // Using it again finds everything there.
    let roles_before = count(
        &setup,
        "SELECT count(*) FROM workspace_roles WHERE organization_id = $1",
    )
    .await;
    let projects_before = count(
        &setup,
        "SELECT count(*) FROM projects WHERE organization_id = $1",
    )
    .await;
    let (status, again) = apply(&setup, "software_team").await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["changes"], json!([]), "{again}");
    assert_eq!(again["spaceId"], project.as_str());
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workspace_roles WHERE organization_id = $1"
        )
        .await,
        roles_before
    );
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM projects WHERE organization_id = $1"
        )
        .await,
        projects_before
    );

    // Company: stricter roles, Employee by default, and Contractor's agents
    // limited, with no automations for it.
    let (status, company) = apply(&setup, "company").await;
    assert_eq!(status, StatusCode::OK, "{company}");
    let (default_role, contractor_limit, contractor_off) =
        sqlx::query_as::<_, (String, Option<Vec<String>>, Vec<String>)>(
            r#"
            SELECT (SELECT name FROM workspace_roles WHERE organization_id = $1 AND is_default),
                   contractor.agent_limit, contractor.modules_off
            FROM workspace_roles contractor
            WHERE contractor.organization_id = $1 AND contractor.name = 'Contractor'
            "#,
        )
        .bind(setup.organization_id)
        .fetch_one(&setup.pool)
        .await
        .expect("roles");
    assert_eq!(default_role, "Employee");
    assert!(contractor_limit.is_some_and(|limit| !limit.contains(&"tasks.create".to_owned())));
    assert_eq!(contractor_off, ["automations"]);
    // Using Company again changes nothing, roles with agent limits included.
    let (status, again) = apply(&setup, "company").await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["changes"], json!([]), "{again}");

    // Chat with my agents: projects go off, and with them every setup step
    // that belongs to a project. Nothing is deleted.
    let projects_before = count(
        &setup,
        "SELECT count(*) FROM projects WHERE organization_id = $1 AND archived_at IS NULL",
    )
    .await;
    let (status, chat) = apply(&setup, "chat_with_agents").await;
    assert_eq!(status, StatusCode::OK, "{chat}");
    assert!(chat["changes"].to_string().contains("Turned off"), "{chat}");
    let steps = step_ids(&onboarding(&setup).await);
    assert_eq!(steps, ["template", "workspace", "roles", "agent"]);
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM projects WHERE organization_id = $1 AND archived_at IS NULL"
        )
        .await,
        projects_before
    );
    let (status, everything) = apply(&setup, "everything").await;
    assert_eq!(status, StatusCode::OK, "{everything}");
    assert!(step_ids(&onboarding(&setup).await).contains(&"github".to_owned()));

    // A template naming a project key someone else holds gets another key.
    let (status, personal) = apply(&setup, "personal").await;
    assert_eq!(status, StatusCode::OK, "{personal}");
    assert!(
        personal["changes"]
            .to_string()
            .contains("Reading list collection"),
        "{personal}"
    );
}

#[tokio::test]
async fn only_people_who_manage_the_workspace_use_or_save_templates() {
    let Some(setup) = setup("awd76_template_access").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;

    // A member reads them but can't use or save one.
    let (bea_id, bea) = add_person(&setup, &[&work], "bea").await;
    let (status, directory) = listed(&setup, &bea).await;
    assert_eq!(status, StatusCode::OK, "{directory}");
    let (status, refused) = use_as(&setup, &bea, "chat_with_agents").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, refused) = bea
        .op_in(
            app,
            setup.organization_id,
            "workspace_template_save",
            json!({"projectId": "workspace", "name": "Bea's"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workspace_template_uses WHERE organization_id = $1"
        )
        .await
            + count(
                &setup,
                "SELECT count(*) FROM workspace_templates WHERE organization_id = $1"
            )
            .await,
        0
    );

    // An agent reads them and can suggest one, but never uses one.
    let (agent, agent_token) =
        create_agent(app, &setup.browser, &space(&setup).await, "Mara", "mara").await;
    super::mcp_tasks::add_member(&setup, &work, agent, "member").await;
    let agent_session = initialize(app, &agent_token).await.expect("agent");
    let read = tool(
        app,
        &agent_token,
        &agent_session,
        "directory_list",
        json!({}),
    )
    .await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let refused = use_by_tool(app, &agent_token, &agent_session, "chat_with_agents").await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let refused = tool(
        app,
        &agent_token,
        &agent_session,
        "workspace_template_save",
        json!({"projectId": work, "name": "Mara's"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");

    // An admin's app with an agent limit that leaves out making channels
    // can't use a template that makes them, even where it may change
    // settings and roles; nothing is applied.
    sqlx::query(
        "UPDATE organization_memberships SET role = 'admin', role_explicit = true WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(setup.organization_id)
    .bind(bea_id)
    .execute(&setup.pool)
    .await
    .expect("make admin");
    let (status, limit) = setup.browser.op_in(app, setup.organization_id, "app_limit_set", json!({"account": bea_id, "permissions": ["settings.manage", "roles.manage", "modules.manage", "projects.view", "projects.create"]})).await;
    assert_eq!(status, StatusCode::OK, "{limit}");
    let bea_app = connect_app(app, &bea, "Bea's app", "full").await;
    let bea_session = initialize(app, &bea_app).await.expect("bea app");
    let refused = use_by_tool(app, &bea_app, &bea_session, "personal").await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    assert!(refused.to_string().contains("channels"), "{refused}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM projects WHERE organization_id = $1 AND project_key = 'LIFE'"
        )
        .await,
        0,
        "{refused}"
    );
    // With making channels and building collections in her limit, her app
    // uses it, in the project it makes.
    let (status, limit) = setup.browser.op_in(app, setup.organization_id, "app_limit_set", json!({"account": bea_id, "permissions": ["settings.manage", "roles.manage", "modules.manage", "projects.view", "projects.create", "channels.create", "collections.build"]})).await;
    assert_eq!(status, StatusCode::OK, "{limit}");
    let bea_session = initialize(app, &bea_app).await.expect("bea app");
    let used = use_by_tool(app, &bea_app, &bea_session, "personal").await;
    assert_eq!(used["outcome"], "ok", "{used}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM projects WHERE organization_id = $1 AND project_key = 'LIFE'"
        )
        .await,
        1,
        "{used}"
    );

    // The owner's app saves the workspace with the project's channels and
    // collections, and uses templates.
    let collection = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/collections"),
            Some("make-playtests"),
            json!({"name": "Playtests"}),
        ),
    )
    .await;
    assert!(collection.0.is_success(), "{}", collection.1);
    // A layout with a part hidden and a noun renamed, which saving keeps.
    let custom = json!({
        "preset": "software_team",
        "changes": {"area.timeline": false},
        "words": {"task": {"one": "ticket", "many": "tickets"}},
    });
    let layout = send(
        app,
        setup.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/layout_update", setup.organization_id),
            Some("custom-layout"),
            json!({"projectId": "workspace", "wholeWorkspace": true, "preset": "software_team",
                "show": {"area.timeline": false},
                "words": {"task": {"one": "ticket", "many": "tickets"}}}),
        ),
    )
    .await;
    assert!(layout.0.is_success(), "{}", layout.1);
    let owner_app = connect_app(app, &setup.browser, "Owner's app", "full").await;
    let owner_session = initialize(app, &owner_app).await.expect("owner app");
    let saved = tool(
        app,
        &owner_app,
        &owner_session,
        "workspace_template_save",
        json!({"projectId": work, "name": "Our way", "includeProject": true}),
    )
    .await;
    assert_eq!(saved["outcome"], "ok", "{saved}");
    let definition = &saved["value"]["template"]["definition"];
    assert_eq!(definition["project"]["key"], "WORK", "{definition}");
    assert_eq!(
        definition["project"]["collections"][0]["name"], "Playtests",
        "{definition}"
    );
    assert_eq!(definition["defaultRole"], "Member", "{definition}");
    assert_eq!(
        definition["layoutChanges"], custom["changes"],
        "{definition}"
    );
    assert_eq!(definition["layoutWords"], custom["words"], "{definition}");
    let ours = format!(
        "template:{}",
        saved["value"]["template"]["id"].as_str().expect("saved id")
    );
    let used = use_by_tool(app, &owner_app, &owner_session, &ours).await;
    assert_eq!(used["outcome"], "ok", "{used}");
    // Nothing changed: it's this workspace as it is.
    assert_eq!(used["value"]["changes"], json!([]), "{used}");
    // After another layout, using it again brings the whole layout back.
    let (status, body) = apply(&setup, "small_team").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let used = use_by_tool(app, &owner_app, &owner_session, &ours).await;
    assert_eq!(used["outcome"], "ok", "{used}");
    let restored = sqlx::query_scalar::<_, Value>(
        "SELECT value FROM settings WHERE organization_id = $1 AND scope = 'workspace' AND key = 'layout.default'",
    )
    .bind(setup.organization_id)
    .fetch_one(&setup.pool)
    .await
    .expect("layout");
    assert_eq!(restored["changes"], custom["changes"], "{restored}");
    assert_eq!(restored["words"], custom["words"], "{restored}");
    let removed = tool(
        app,
        &owner_app,
        &owner_session,
        "workspace_template_save",
        json!({"projectId": work, "remove": "Our way"}),
    )
    .await;
    assert_eq!(removed["value"]["done"], "removed", "{removed}");
    let gone = use_by_tool(app, &owner_app, &owner_session, &ours).await;
    assert_ne!(gone["outcome"], "ok", "{gone}");
}

/// A wrapped command keeps its own transaction: with a request id and a
/// pool of one connection, using a template (which makes a space the
/// caller joins) still finishes, and a retry with the same id replays it.
#[tokio::test]
async fn a_template_is_used_on_a_one_connection_pool() {
    let Some(setup) = setup("awd76_one_connection").await else {
        return;
    };
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_with((*setup.pool.connect_options()).clone())
        .await
        .expect("a pool of one");
    let app = super::support::app::test_app(one, "postgres://fixture/unused");
    let key = Uuid::now_v7().to_string();
    let (status, plan) = setup
        .browser
        .op_in(
            &setup.app,
            setup.organization_id,
            "package_preview",
            json!({"entry": "software_team"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let path = format!("/api/v2/w/{}/ops/package_install", setup.organization_id);
    let input = json!({"entry": "software_team", "planHash": plan["planHash"]});
    for attempt in ["first", "retry"] {
        let request = setup
            .browser
            .request("POST", &path, Some(&key), input.clone());
        let (status, body) =
            tokio::time::timeout(std::time::Duration::from_secs(60), send(&app, request))
                .await
                .unwrap_or_else(|_| panic!("the {attempt} call waited on itself"));
        assert_eq!(status, StatusCode::OK, "{attempt}: {body}");
        assert_eq!(body["outcome"], "ok", "{attempt}: {body}");
        assert_eq!(body["replayed"], attempt == "retry", "{attempt}: {body}");
    }
}
