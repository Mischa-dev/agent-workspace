//! AWD-100: limits someone with the authority sets stick.
//!
//! - A cap an owner or admin puts on someone's apps is theirs to lift, not
//!   the person's: the person narrows their apps further with their own
//!   cap, and both apply on every call.
//! - A space's own owner (who doesn't manage the workspace's members)
//!   restricts the members below them there, agents and people alike: a
//!   lesser role, out, or an earlier end. Never more, never in another
//!   space, never the workspace's caps.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{Browser, connect_app, initialize, send, tool},
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, browser: &Browser, name: &str, input: Value) -> (StatusCode, Value) {
    browser
        .op_in(&world.app, world.organization, name, input)
        .await
}

fn refused(status: StatusCode, body: &Value) {
    assert!(!status.is_success(), "{body}");
    assert!(
        matches!(
            body["outcome"].as_str(),
            Some("permission_denied" | "not_found")
        ),
        "{body}"
    );
}

async fn task_create(app: &axum::Router, token: &str, session: &str, project: &str) -> Value {
    tool(
        app,
        token,
        session,
        "task_create",
        json!({"spaceId": project, "title": "A task", "clientRequestId": Uuid::now_v7().to_string()}),
    )
    .await
}

#[tokio::test]
async fn an_admins_cap_on_someones_apps_sticks() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("ada", "member")
        .build("awd100_managed_cap")
        .await
    else {
        return;
    };
    let app = &world.app;
    let work = world.project("WORK").to_owned();
    let lena = &world.people["lena"];
    let ada = &world.people["ada"];
    sqlx::query(
        "UPDATE organization_memberships SET role = 'admin' WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(ada.actor)
    .execute(world.pool())
    .await
    .expect("ada is an admin");
    let lena_app = connect_app(app, &lena.browser, "Lena's app", "full").await;
    let lena_session = initialize(app, &lena_app).await.expect("lena's app");

    // An admin caps Lena's apps to reading tasks.
    let (status, capped) = op(
        &world,
        &ada.browser,
        "app_limit_set",
        json!({"account": "@lena", "permissions": ["tasks.view"]}),
    )
    .await;
    assert!(status.is_success(), "{capped}");
    assert_eq!(capped["managed"], true, "{capped}");
    let made = task_create(app, &lena_app, &lena_session, &work).await;
    assert_eq!(made["outcome"], "permission_denied", "{made}");

    // Lena lifting a cap on the web lifts her own, not the admin's.
    let (status, lifted) = op(
        &world,
        &lena.browser,
        "app_limit_set",
        json!({"lift": true}),
    )
    .await;
    assert!(status.is_success(), "{lifted}");
    assert_eq!(lifted["managed"], false, "{lifted}");
    let (status, widened) = op(
        &world,
        &lena.browser,
        "app_limit_set",
        json!({"account": "@lena", "permissions": ["tasks.view", "tasks.edit", "tasks.create"]}),
    )
    .await;
    assert!(status.is_success(), "{widened}");
    assert_eq!(widened["managed"], false, "{widened}");
    let made = task_create(app, &lena_app, &lena_session, &work).await;
    assert_eq!(made["outcome"], "permission_denied", "{made}");
    // Her app can't lift either.
    let lifted = tool(
        app,
        &lena_app,
        &lena_session,
        "app_limit_set",
        json!({"lift": true}),
    )
    .await;
    assert_eq!(lifted["outcome"], "permission_denied", "{lifted}");

    // What she and the admin see says so.
    let (status, mine) = op(&world, &lena.browser, "permissions_get", json!({})).await;
    assert!(status.is_success(), "{mine}");
    // Reading keys come with any cap.
    let managed = mine["managedAgentLimit"].as_array().expect("managed cap");
    assert!(managed.contains(&json!("tasks.view")), "{mine}");
    assert!(!managed.contains(&json!("tasks.create")), "{mine}");
    let for_apps = mine["workspace"]["forApps"].as_array().expect("forApps");
    assert!(!for_apps.contains(&json!("tasks.create")), "{mine}");
    let (status, members) = send(
        app,
        ada.browser.request(
            "GET",
            &format!("/api/v1/organizations/{}/members", world.organization),
            None,
            Value::Null,
        ),
    )
    .await;
    assert!(status.is_success(), "{members}");
    let row = members["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["actorId"] == json!(lena.actor))
        .expect("lena listed")
        .clone();
    let listed_cap = row["managedAgentLimit"]
        .as_array()
        .expect("managed cap listed");
    assert!(listed_cap.contains(&json!("tasks.view")), "{row}");
    assert!(!listed_cap.contains(&json!("tasks.create")), "{row}");

    // Lena narrows further with her own cap: both apply.
    let (status, narrowed) = op(
        &world,
        &lena.browser,
        "app_limit_set",
        json!({"permissions": ["tasks.create"]}),
    )
    .await;
    assert!(status.is_success(), "{narrowed}");
    let (_, mine) = op(&world, &lena.browser, "permissions_get", json!({})).await;
    let for_apps = mine["workspace"]["forApps"].as_array().expect("forApps");
    // Reading stays (it always does); creating is in neither cap's reach.
    assert!(!for_apps.contains(&json!("tasks.create")), "{mine}");
    assert!(!for_apps.contains(&json!("tasks.edit")), "{mine}");

    // A member can't cap or lift anyone else's.
    let (status, body) = op(
        &world,
        &lena.browser,
        "app_limit_set",
        json!({"account": "@ada", "permissions": ["tasks.view"]}),
    )
    .await;
    refused(status, &body);

    // The admin who set it lifts it; with Lena's own lifted too, her app
    // does what she can.
    let (status, body) = op(
        &world,
        &lena.browser,
        "app_limit_set",
        json!({"lift": true}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = op(
        &world,
        &ada.browser,
        "app_limit_set",
        json!({"account": "@lena", "lift": true}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert_eq!(body["managed"], true, "{body}");
    let made = task_create(app, &lena_app, &lena_session, &work).await;
    assert_eq!(made["outcome"], "ok", "{made}");
    world.finish().await;
}

#[tokio::test]
async fn a_spaces_own_owner_restricts_members_there_and_nowhere_else() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .person("paz", "member")
        .person("lena", "member")
        .agent("rook", "member")
        .build("awd100_space_owner")
        .await
    else {
        return;
    };
    let app = &world.app;
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    let paz = &world.people["paz"];
    let rook = &world.agents["rook"];
    // Paz owns WORK; in the workspace and in OTHER they're a member.
    sqlx::query(
        "UPDATE project_memberships SET role = 'owner' WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(paz.actor)
    .execute(world.pool())
    .await
    .expect("paz owns WORK");
    let made = task_create(app, &rook.token, &rook.session, &work).await;
    assert_eq!(made["outcome"], "ok", "{made}");

    // Paz makes the agent a viewer in WORK: it can't write there, and it
    // still can in OTHER.
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@rook", "role": "viewer"}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let made = task_create(app, &rook.token, &rook.session, &work).await;
    assert_eq!(made["outcome"], "permission_denied", "{made}");
    let made = task_create(app, &rook.token, &rook.session, &other).await;
    assert_eq!(made["outcome"], "ok", "{made}");

    // The members list offers Paz only roles holding no more than the
    // agent's, and no way to bring someone back.
    let (status, members) = send(
        app,
        paz.browser.request(
            "GET",
            &format!("/api/v1/projects/{work}/members"),
            None,
            Value::Null,
        ),
    )
    .await;
    assert!(status.is_success(), "{members}");
    let listed = |actor: Uuid| {
        members["members"]
            .as_array()
            .expect("members")
            .iter()
            .find(|member| member["actorId"] == json!(actor))
            .expect("listed")
            .clone()
    };
    let agent_row = listed(rook.actor);
    assert_eq!(agent_row["capabilities"]["changeRole"], true, "{agent_row}");
    let offered = agent_row["assignableRoles"].as_array().expect("roles");
    assert!(!offered.is_empty(), "{agent_row}");
    assert!(offered.iter().all(|role| role == "viewer"), "{agent_row}");
    let owner_row = listed(world.owner.actor);
    assert_eq!(
        owner_row["capabilities"]["changeRole"], false,
        "{owner_row}"
    );

    // Restricting only: no raising it back, no ending it later than set.
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@rook", "role": "member"}),
    )
    .await;
    refused(status, &body);
    let soon = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@rook", "role": "viewer", "expiresAt": soon}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@rook", "role": "viewer", "expiresAt": ""}),
    )
    .await;
    refused(status, &body);

    // Out, but not back in.
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_remove",
        json!({"spaceId": work, "account": "@lena"}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_add",
        json!({"spaceId": work, "account": "@lena"}),
    )
    .await;
    refused(status, &body);

    // Nowhere else: not OTHER, not the workspace owner, not the
    // workspace's caps, and not adding people.
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": other, "account": "@rook", "role": "viewer"}),
    )
    .await;
    refused(status, &body);
    let (status, body) = op(
        &world,
        &paz.browser,
        "space_member_update",
        json!({"spaceId": work, "account": world.owner.actor.to_string(), "role": "viewer"}),
    )
    .await;
    refused(status, &body);
    let (status, body) = op(
        &world,
        &paz.browser,
        "app_limit_set",
        json!({"account": "@lena", "permissions": ["tasks.view"]}),
    )
    .await;
    refused(status, &body);

    // The workspace's owner gives more back.
    let (status, body) = op(
        &world,
        &world.owner.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@rook", "role": "member"}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = op(
        &world,
        &world.owner.browser,
        "space_member_add",
        json!({"spaceId": work, "account": "@lena"}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let made = task_create(app, &rook.token, &rook.session, &work).await;
    assert_eq!(made["outcome"], "ok", "{made}");
    world.finish().await;
}

/// A space's own owner only restricts, judged by the roles as the workspace
/// keeps them: a starting role the workspace narrowed holds what it holds
/// now, and a role that holds its holder's apps back isn't traded for one
/// that doesn't.
#[tokio::test]
async fn a_restriction_is_judged_by_the_roles_as_the_workspace_keeps_them() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("paz", "member")
        .person("lena", "member")
        .person("mara", "member")
        .custom_role("Narrow", &["tasks.view"])
        .custom_role("Wider", &["tasks.view", "channels.post"])
        .build("awd100_roles_as_kept")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let paz = &world.people["paz"];
    let owner = &world.owner.browser;
    sqlx::query(
        "UPDATE project_memberships SET role = 'owner' WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(paz.actor)
    .execute(world.pool())
    .await
    .expect("paz owns WORK");
    let narrow = world.roles["Narrow"].clone();
    let wider = world.roles["Wider"].clone();
    let moved = |who: &'static str, role: String| {
        let work = work.clone();
        let world = &world;
        async move {
            op(
                world,
                &paz.browser,
                "space_member_update",
                json!({"spaceId": work, "account": who, "role": role}),
            )
            .await
        }
    };

    // Mara's role lets her apps only read tasks. One with the same
    // permissions and no such limit would let them post: not a restriction.
    let (status, careful) = op(
        &world,
        owner,
        "role_create",
        json!({"name": "Careful", "baseRole": "member", "permissions": ["tasks.view", "channels.post"], "agentLimit": ["tasks.view"]}),
    )
    .await;
    assert!(status.is_success(), "{careful}");
    let (status, body) = op(
        &world,
        owner,
        "space_member_update",
        json!({"spaceId": work, "account": "@mara", "role": careful["id"]}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = moved("@mara", wider.clone()).await;
    refused(status, &body);

    // The workspace narrows its Member role to reading tasks. Lena holds
    // that, so a role that also posts is more than she has.
    let (status, roles) = op(&world, owner, "role_list", json!({})).await;
    assert!(status.is_success(), "{roles}");
    let member = roles["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["key"] == "member")
        .cloned()
        .expect("the Member role");
    let (status, body) = op(
        &world,
        owner,
        "role_update",
        json!({"role": member["id"], "permissions": ["tasks.view"], "expectedVersion": member["version"]}),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = moved("@lena", wider).await;
    refused(status, &body);
    // The same permissions under another name is still a restriction.
    let (status, body) = moved("@lena", narrow).await;
    assert!(status.is_success(), "{body}");
    world.finish().await;
}

/// An end date on a seat that comes from a group isn't said to be set: the
/// group decides how long they stay.
#[tokio::test]
async fn an_end_date_on_a_seat_from_a_group_is_refused() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd100_group_seat_end")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let lena = &world.people["lena"];
    sqlx::query(
        "UPDATE project_memberships SET via_group = true WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(lena.actor)
    .execute(world.pool())
    .await
    .expect("lena is here through a group");
    let soon = (chrono::Utc::now() + chrono::Duration::days(1)).to_rfc3339();
    let (status, body) = op(
        &world,
        &world.owner.browser,
        "space_member_update",
        json!({"spaceId": work, "account": "@lena", "role": "member", "expiresAt": soon}),
    )
    .await;
    assert!(!status.is_success(), "{body}");
    assert_eq!(body["outcome"], "invalid_request", "{body}");
    let ends = sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
        "SELECT expires_at FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(work.parse::<Uuid>().expect("project"))
    .bind(lena.actor)
    .fetch_one(world.pool())
    .await
    .expect("seat");
    assert_eq!(ends, None);
    world.finish().await;
}

/// The cap an admin set on someone's apps goes when they become the owner:
/// nobody is above an owner to lift it.
#[tokio::test]
async fn handing_over_ownership_lifts_the_cap_on_the_new_owners_apps() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd100_owner_cap")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"];
    let (status, capped) = op(
        &world,
        &world.owner.browser,
        "app_limit_set",
        json!({"account": "@lena", "permissions": ["tasks.view"]}),
    )
    .await;
    assert!(status.is_success(), "{capped}");
    assert_eq!(capped["managed"], true, "{capped}");
    let (status, body) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!(
                "/api/v1/organizations/{}/transfer-ownership",
                world.organization
            ),
            Some("hand-over-to-lena"),
            json!({"actorId": lena.actor}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cap = sqlx::query_scalar::<_, Option<Vec<String>>>(
        "SELECT managed_agent_limit FROM organization_memberships \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(lena.actor)
    .fetch_one(world.pool())
    .await
    .expect("lena's membership");
    assert_eq!(cap, None);
    world.finish().await;
}
