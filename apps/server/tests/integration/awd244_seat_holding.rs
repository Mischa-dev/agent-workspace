//! What an account's seat holds (`access::holding_of`, AWD-244).
//!
//! The rule for giving someone a role ("nobody gives more than they hold")
//! is asked by routes and operations that are handed an account's id. They
//! once read the membership by themselves (`roles::project_holding`), and so
//! missed what the access core knows: a group's role, a switched-off
//! workspace membership, an archived space, a role held to its requester.
//! Now they ask the core, and this holds its answer to the caller's own.

use std::collections::HashMap;

use agent_workspace_server::{
    access::{self, Scope, acting::Acting},
    db::scoped_tx,
    policy::{ActorKind, AgentLimits, Permission, PermissionSet, with_agent_limits},
};
use uuid::Uuid;

use super::support::{as_member, world::WorldBuilder};

async fn seat(pool: &sqlx::PgPool, account: Uuid, space: Uuid) -> Option<PermissionSet> {
    as_member(account, async {
        let mut connection = scoped_tx(pool).await.expect("begin");
        access::holding_of(&mut connection, account, Scope::Space(space))
            .await
            .expect("the seat")
            .map(|holding| holding.permissions())
    })
    .await
}

#[tokio::test]
async fn a_seat_holds_what_the_access_core_gives_its_caller() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vic", "viewer")
        .agent("rook", "member")
        .custom_role("Makers", &["projects.view", "tasks.view", "tasks.create"])
        .build("awd244_seat_holding")
        .await
    else {
        return;
    };
    let pool = world.pool();
    let rook = &world.agents["rook"];
    let lena = world.people["lena"].actor;
    let vic = world.people["vic"].actor;
    let work: Uuid = world.project("WORK").parse().expect("work");
    let create = Permission::from_key("tasks.create").expect("key");

    // A person's seat is what the core gives them as a caller.
    let as_caller = as_member(lena, async {
        let mut connection = scoped_tx(pool).await.expect("begin");
        access::holding(
            &mut connection,
            &access::Caller::person(lena, ActorKind::Human),
            Scope::Space(work),
        )
        .await
        .expect("holding")
        .expect("in the space")
        .permissions()
    })
    .await;
    assert_eq!(seat(pool, lena, work).await, Some(as_caller));
    assert!(as_caller.contains(create));

    // An agent has no sign-in of a person's, only its connection: its seat
    // is what it holds through that.
    let mut through_connection = access::Caller::person(rook.actor, ActorKind::ExternalAgent);
    through_connection.connection_id = Some(rook.connection);
    let agent_as_caller = as_member(rook.actor, async {
        let mut connection = scoped_tx(pool).await.expect("begin");
        access::holding(&mut connection, &through_connection, Scope::Space(work))
            .await
            .expect("holding")
            .expect("in the space")
            .permissions()
    })
    .await;
    assert_eq!(seat(pool, rook.actor, work).await, Some(agent_as_caller));

    // Through an app, within the app's limit; an app acting for someone
    // else changes nothing.
    let narrow = |account| AgentLimits {
        actor_id: account,
        organizations: HashMap::from([(world.organization, PermissionSet::all())]),
        projects: HashMap::from([(
            work,
            PermissionSet::EMPTY.with(Permission::from_key("projects.view").expect("key")),
        )]),
    };
    let through_app = with_agent_limits(narrow(lena), seat(pool, lena, work)).await;
    assert!(through_app.is_some_and(|held| !held.contains(create)));
    let someone_elses_app = with_agent_limits(narrow(vic), seat(pool, lena, work)).await;
    assert_eq!(someone_elses_app, Some(as_caller));
    // An app whose limit doesn't name the space holds nothing in it.
    let elsewhere = AgentLimits {
        actor_id: lena,
        ..Default::default()
    };
    assert_eq!(
        with_agent_limits(elsewhere, seat(pool, lena, work)).await,
        None
    );

    // A role held to its requester (K1.25): acting on a viewer's request,
    // the seat holds no more than the viewer does.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1 AND actor_id = $2)",
    )
    .bind(work)
    .bind(rook.actor)
    .execute(pool)
    .await
    .expect("rook's role is held to its requester");
    let asked_by = |account, requester| Acting {
        account: Some(account),
        requested_by: Some(requester),
        ..Default::default()
    };
    let for_vic =
        access::acting::within(asked_by(rook.actor, vic), seat(pool, rook.actor, work)).await;
    assert!(for_vic.is_some_and(|held| !held.contains(create)));
    let for_lena =
        access::acting::within(asked_by(rook.actor, lena), seat(pool, rook.actor, work)).await;
    assert!(for_lena.is_some_and(|held| held.contains(create)));
    // Someone else's call, asked for by a viewer, doesn't narrow rook.
    let in_lenas_call =
        access::acting::within(asked_by(lena, vic), seat(pool, rook.actor, work)).await;
    assert_eq!(in_lenas_call, Some(agent_as_caller));

    // A role given to one of the account's groups there counts (K1.27):
    // a viewer in a group of makers makes tasks.
    assert!(
        seat(pool, vic, work)
            .await
            .is_some_and(|held| !held.contains(create))
    );
    let makers: Uuid = world.roles["Makers"].parse().expect("role");
    let group = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO account_groups (id, workspace_id, handle, name) \
         VALUES (gen_random_uuid(), $1, 'makers', 'Makers') RETURNING id",
    )
    .bind(world.organization)
    .fetch_one(pool)
    .await
    .expect("group");
    sqlx::query(
        "INSERT INTO account_group_members (group_id, workspace_id, account_id) VALUES ($1, $2, $3)",
    )
    .bind(group)
    .bind(world.organization)
    .bind(vic)
    .execute(pool)
    .await
    .expect("group member");
    sqlx::query(
        "INSERT INTO role_grants (id, workspace_id, space_id, group_id, role_id, granted_by_actor_id) \
         VALUES (gen_random_uuid(), $1, $2, $3, $4, $5)",
    )
    .bind(world.organization)
    .bind(work)
    .bind(group)
    .bind(makers)
    .bind(world.owner.actor)
    .execute(pool)
    .await
    .expect("the group's role in the space");
    assert!(
        seat(pool, vic, work)
            .await
            .is_some_and(|held| held.contains(create))
    );

    // A workspace membership switched off holds nothing in its spaces,
    // though the space's own membership row is still on.
    sqlx::query(
        "UPDATE organization_memberships SET enabled = false \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(vic)
    .execute(pool)
    .await
    .expect("switch vic off");
    assert_eq!(seat(pool, vic, work).await, None);

    // Nobody holds anything in an archived space, and an account that
    // doesn't exist holds nothing anywhere.
    sqlx::query("UPDATE projects SET archived_at = now(), archived_by_actor_id = $2 WHERE id = $1")
        .bind(work)
        .bind(world.owner.actor)
        .execute(pool)
        .await
        .expect("archive the space");
    assert_eq!(seat(pool, lena, work).await, None);
    assert_eq!(seat(pool, Uuid::now_v7(), work).await, None);

    world.finish().await;
}
