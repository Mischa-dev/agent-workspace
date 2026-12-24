//! AWD-272: the accounts a workspace adds to every new project. The silent
//! failures: someone added to a project whose maker left them out, or who
//! may not add anyone; someone taken out of a project let back in by the
//! list; and a sub-project that ends up with more than its parent's people.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::drain_events,
    world::{Workspace, WorldBuilder},
};

/// Calls `name` as `who`: a person through the v2 route, an agent through
/// its MCP tool.
async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    if let Some(agent) = world.agents.get(who) {
        return tool(&world.app, &agent.token, &agent.session, name, input).await;
    }
    let browser = match who {
        "owner" => &world.owner.browser,
        _ => &world.people[who].browser,
    };
    let route = format!("/api/v2/w/{}/ops/{name}", world.organization);
    let key = Uuid::now_v7().to_string();
    send(
        &world.app,
        browser.request("POST", &route, Some(&key), input),
    )
    .await
    .1
}

async fn done(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    let answer = op(world, who, name, input).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// Makes a project as `who`, and answers its id.
async fn make(world: &Workspace, who: &str, key: &str, more: Value) -> String {
    let mut input = json!({"key": key, "name": format!("Project {key}")});
    for (field, value) in more.as_object().expect("fields") {
        input[field] = value.clone();
    }
    done(world, who, "space_create", input).await["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

/// The role `account` holds in a space, while it is in it.
async fn role(world: &Workspace, space: &str, account: Uuid) -> Option<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT role FROM project_memberships \
         WHERE project_id = $1::uuid AND actor_id = $2 AND enabled",
    )
    .bind(space)
    .bind(account)
    .fetch_optional(world.pool())
    .await
    .expect("seat")
}

fn some(role: &str) -> Option<String> {
    Some(role.to_owned())
}

#[tokio::test]
async fn new_projects_start_with_the_usual_accounts_unless_left_out() {
    let Some(world) = WorldBuilder::default()
        .project("OLD")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("usual_members")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let pawn = world.agents["pawn"].actor;
    let lena = world.people["lena"].actor;
    let old = world.project("OLD").to_owned();
    done(
        &world,
        "owner",
        "space_member_remove",
        json!({"spaceId": old, "account": rook}),
    )
    .await;

    // Nobody is on the list to begin with, and only someone who manages the
    // workspace's members changes it.
    let bare = make(&world, "owner", "BARE", json!({})).await;
    assert_eq!(role(&world, &bare, rook).await, None);
    for (who, name, input) in [
        (
            "lena",
            "usual_member_set",
            json!({"account": rook, "role": "member"}),
        ),
        (
            "rook",
            "usual_member_set",
            json!({"account": rook, "role": "member"}),
        ),
        ("lena", "usual_member_remove", json!({"account": rook})),
    ] {
        let refused = op(&world, who, name, input).await;
        assert_eq!(
            refused["outcome"], "permission_denied",
            "{who} {name}: {refused}"
        );
    }
    for (account, role) in [("@rook", "member"), ("@pawn", "viewer")] {
        done(
            &world,
            "owner",
            "usual_member_set",
            json!({"account": account, "role": role}),
        )
        .await;
    }
    // Said twice, it is on the list once.
    let listed = done(
        &world,
        "owner",
        "usual_member_set",
        json!({"account": "@rook", "role": "member"}),
    )
    .await;
    assert_eq!(listed["members"].as_array().expect("list").len(), 2);
    drain_events(&world.state).await;
    let said = sqlx::query_scalar::<_, Value>(
        "SELECT payload FROM events WHERE type = 'usual_members.changed' AND audience = 'space'",
    )
    .fetch_all(world.pool())
    .await
    .expect("events");
    assert_eq!(said.len(), 3, "one for each change: {said:?}");
    assert_eq!(
        said[0],
        json!({"workspaceId": world.organization}),
        "which workspace's, not whose"
    );
    let read = done(&world, "lena", "usual_member_list", json!({})).await;
    assert_eq!(read, listed, "everyone in the workspace sees who joins");

    // The projects that were there stay as they were.
    assert_eq!(role(&world, &old, rook).await, None, "taken out of OLD");
    assert_eq!(role(&world, &bare, rook).await, None);

    // One made now starts with them, in their roles, and they can be
    // mentioned there at once.
    let fresh = make(&world, "owner", "FRESH", json!({})).await;
    assert_eq!(role(&world, &fresh, rook).await, some("member"));
    assert_eq!(role(&world, &fresh, pawn).await, some("viewer"));
    assert_eq!(role(&world, &fresh, lena).await, None);
    let opened = op(&world, "rook", "space_get", json!({"spaceId": fresh})).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    let told = sqlx::query_scalar::<_, Value>(
        "SELECT metadata -> 'added' FROM audit_events \
         WHERE target_id::text = $1 AND action LIKE '%space_create'",
    )
    .bind(&fresh)
    .fetch_one(world.pool())
    .await
    .expect("the audit entry");
    assert_eq!(told.as_array().expect("added").len(), 2, "{told}");

    // Whoever makes the project picks: some of them, or nobody. A name that
    // isn't on the list is refused, and no project is made.
    let picked = make(
        &world,
        "owner",
        "PICKED",
        json!({"usualMembers": ["@pawn"]}),
    )
    .await;
    assert_eq!(role(&world, &picked, rook).await, None);
    assert_eq!(role(&world, &picked, pawn).await, some("viewer"));
    let closed = make(&world, "owner", "CLOSED", json!({"usualMembers": []})).await;
    assert_eq!(role(&world, &closed, rook).await, None);
    assert_eq!(role(&world, &closed, pawn).await, None);
    let refused = op(
        &world,
        "owner",
        "space_create",
        json!({"key": "NOPE", "name": "Nope", "usualMembers": ["@lena"]}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    let made =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM spaces WHERE key = 'NOPE')")
            .fetch_one(world.pool())
            .await
            .expect("spaces");
    assert!(!made);

    // A project with its parent's people has those and no others; one with
    // its own people starts like any other.
    let inside = make(&world, "owner", "INSIDE", json!({"parentId": closed})).await;
    assert_eq!(role(&world, &inside, rook).await, None);
    let own = make(
        &world,
        "owner",
        "OWN",
        json!({"parentId": closed, "people": "own"}),
    )
    .await;
    assert_eq!(role(&world, &own, rook).await, some("member"));

    // Off the list: later projects do without, and the earlier ones keep it.
    done(
        &world,
        "owner",
        "usual_member_remove",
        json!({"account": "@rook"}),
    )
    .await;
    let later = make(&world, "owner", "LATER", json!({})).await;
    assert_eq!(role(&world, &later, rook).await, None);
    assert_eq!(role(&world, &later, pawn).await, some("viewer"));
    assert_eq!(role(&world, &fresh, rook).await, some("member"));
    world.finish().await;
}

/// Someone who may make projects and not manage the workspace's members
/// makes one with only themselves in it: the list lends them no right to
/// add anyone.
#[tokio::test]
async fn the_list_adds_nobody_for_someone_who_may_not() {
    let Some(world) = WorldBuilder::default()
        .project("OLD")
        .person("lena", "member")
        .agent("rook", "member")
        .custom_role_on(
            "Maker",
            "admin",
            &[
                "projects.view",
                "projects.create",
                "directory.view",
                "channels.post",
                "tasks.view",
                "tasks.create",
            ],
        )
        .build("usual_members_maker")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let lena = world.people["lena"].actor;
    done(
        &world,
        "owner",
        "usual_member_set",
        json!({"account": rook, "role": "member"}),
    )
    .await;
    let version = sqlx::query_scalar::<_, i64>(
        "SELECT version FROM organization_memberships WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(lena)
    .fetch_one(world.pool())
    .await
    .expect("version");
    done(
        &world,
        "owner",
        "role_assign",
        json!({"account": lena, "role": world.roles["Maker"], "expectedVersion": version}),
    )
    .await;
    let made = make(&world, "lena", "HERS", json!({})).await;
    assert_eq!(role(&world, &made, lena).await, some("owner"));
    assert_eq!(role(&world, &made, rook).await, None);
    let named = op(
        &world,
        "lena",
        "space_create",
        json!({"key": "TWO", "name": "Two", "usualMembers": [rook]}),
    )
    .await;
    assert_eq!(named["outcome"], "permission_denied", "{named}");
    world.finish().await;
}
