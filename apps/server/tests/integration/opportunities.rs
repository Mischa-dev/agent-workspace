//! Opportunities: what an account noticed, what a person taught it, the
//! four-part feedback, the wait and the expiry, and promotion into a task.
//! A private one exists only for who recorded it, its holder and who it is
//! for: not by id, not in the list, and its events reach them alone.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::drain_events,
    world::{Workspace, WorldBuilder},
};

/// Calls `name` as `who`: a person through the v2 route, an agent through
/// its MCP tool. Both answer `{outcome, value}`.
async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    if let Some(agent) = world.agents.get(who) {
        return tool(&world.app, &agent.token, &agent.session, name, input).await;
    }
    let browser = if who == "owner" {
        &world.owner.browser
    } else {
        &world.people[who].browser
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

fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["outcome"], "ok", "{answer}");
    &answer["value"]
}

fn ids(list: &Value) -> Vec<String> {
    ok(list)["opportunities"]
        .as_array()
        .expect("opportunities")
        .iter()
        .map(|one| one["id"].as_str().expect("id").to_owned())
        .collect()
}

async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build(name)
        .await
}

#[tokio::test]
async fn a_taught_opportunity_is_private_to_its_teacher_and_holder() {
    let Some(world) = world("opp_taught").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let taught = op(
        &world,
        "lena",
        "opportunity_teach",
        json!({
            "spaceId": work,
            "holder": "@rook",
            "title": "Tell me when a review waits a day",
            "why": "Reviews that wait block the release",
            "permission": "tell_me",
        }),
    )
    .await;
    let taught = ok(&taught).clone();
    let id = taught["id"].as_str().expect("id").to_owned();
    assert_eq!(taught["origin"], "taught");
    assert_eq!(taught["private"], true);
    assert_eq!(taught["stage"], "noticed");

    // The agent taught sees it on its own agenda, with the teacher's
    // permission kept as the first feedback.
    let agenda = op(
        &world,
        "rook",
        "opportunity_list",
        json!({"spaceId": work, "holder": "me"}),
    )
    .await;
    assert_eq!(ids(&agenda), vec![id.clone()]);
    let read = op(
        &world,
        "rook",
        "opportunity_get",
        json!({"opportunityId": id}),
    )
    .await;
    assert_eq!(ok(&read)["feedback"][0]["permission"], "tell_me");

    // Someone else in the space: not in the list, not by id, can't change it.
    let list = op(&world, "mara", "opportunity_list", json!({"spaceId": work})).await;
    assert!(ids(&list).is_empty(), "{list}");
    for (name, input) in [
        ("opportunity_get", json!({"opportunityId": id})),
        (
            "opportunity_update",
            json!({"opportunityId": id, "stage": "dismissed"}),
        ),
        (
            "opportunity_respond",
            json!({"opportunityId": id, "interest": "no"}),
        ),
        ("opportunity_promote", json!({"opportunityId": id})),
    ] {
        let answer = op(&world, "mara", name, input).await;
        assert_eq!(answer["outcome"], "not_found", "{name}: {answer}");
    }

    // Its events went to the teacher and the agent alone, never the space;
    // the agent was told it was taught, and nothing carries its words.
    drain_events(&world.state).await;
    let events = sqlx::query_as::<_, (String, String, Option<Uuid>, Value)>(
        "SELECT type, audience, audience_account_id, payload FROM events \
         WHERE thing_id = $1 ORDER BY position",
    )
    .bind(Uuid::parse_str(&id).expect("uuid"))
    .fetch_all(world.pool())
    .await
    .expect("events");
    let rook = world.agents["rook"].actor;
    let lena = world.people["lena"].actor;
    assert!(!events.is_empty());
    for (kind, audience, account, payload) in &events {
        assert_eq!(audience, "account", "{kind} went to {audience}");
        assert!(
            *account == Some(rook) || *account == Some(lena),
            "{kind} went to {account:?}"
        );
        assert!(!payload.to_string().contains("review"), "{kind}: {payload}");
    }
    assert!(
        events
            .iter()
            .any(|(kind, _, account, _)| kind == "opportunity.taught" && *account == Some(rook))
    );
    world.finish().await;
}

#[tokio::test]
async fn an_opportunity_moves_takes_feedback_and_becomes_a_task() {
    let Some(world) = world("opp_lifecycle").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let noticed = op(
        &world,
        "rook",
        "opportunity_record",
        json!({
            "spaceId": work,
            "title": "The nightly build has failed three times",
            "why": "Nobody has looked",
            "kind": "fix",
            "holder": "me",
            "confidence": 0.7,
            "waitNote": "the next nightly",
            "data": {"failures": 3},
        }),
    )
    .await;
    let noticed = ok(&noticed).clone();
    let id = noticed["id"].as_str().expect("id").to_owned();
    assert_eq!(noticed["private"], false);
    assert_eq!(noticed["holderId"], json!(world.agents["rook"].actor));

    // Everyone in the space sees a shared one; a viewer can't change it.
    let list = op(&world, "mara", "opportunity_list", json!({"spaceId": work})).await;
    assert_eq!(ids(&list), vec![id.clone()]);
    let refused = op(
        &world,
        "vera",
        "opportunity_update",
        json!({"opportunityId": id, "stage": "dismissed"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");

    // Moving on: a stale version is refused, promoted and expired are not
    // stages a caller sets.
    let stale = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": id, "stage": "investigating", "expectedVersion": 99}),
    )
    .await;
    assert_eq!(stale["outcome"], "conflict", "{stale}");
    let promoted = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": id, "stage": "promoted"}),
    )
    .await;
    assert_eq!(promoted["outcome"], "invalid_request", "{promoted}");
    let suggested = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": id, "stage": "suggested", "expectedVersion": 1}),
    )
    .await;
    assert_eq!(ok(&suggested)["stage"], "suggested");

    // Four-part feedback: at least one part; kept as history.
    let empty = op(
        &world,
        "lena",
        "opportunity_respond",
        json!({"opportunityId": id}),
    )
    .await;
    assert_eq!(empty["outcome"], "invalid_request", "{empty}");
    let feedback = op(
        &world,
        "lena",
        "opportunity_respond",
        json!({
            "opportunityId": id,
            "interest": "yes",
            "timing": "too_late",
            "execution": "good",
            "permission": "just_do",
        }),
    )
    .await;
    let given = &ok(&feedback)["feedback"][0];
    assert_eq!(given["timing"], "too_late");
    assert_eq!(given["permission"], "just_do");

    // Promoted: a task in the space, linked, and the opportunity closed.
    let made = op(
        &world,
        "lena",
        "opportunity_promote",
        json!({"opportunityId": id}),
    )
    .await;
    let made = ok(&made).clone();
    assert_eq!(made["opportunity"]["stage"], "promoted");
    assert_eq!(made["opportunity"]["closed"], true);
    assert_eq!(made["opportunity"]["taskId"], made["taskId"]);
    assert!(
        made["taskKey"]
            .as_str()
            .is_some_and(|key| key.starts_with("WORK-"))
    );
    let task = op(
        &world,
        "lena",
        "task_get",
        json!({"taskId": made["taskId"]}),
    )
    .await;
    assert!(
        ok(&task)
            .to_string()
            .contains("The nightly build has failed three times"),
        "{task}"
    );
    let again = op(
        &world,
        "lena",
        "opportunity_promote",
        json!({"opportunityId": id}),
    )
    .await;
    assert_eq!(again["outcome"], "conflict", "{again}");

    // Closed ones leave the open list.
    let open = op(&world, "mara", "opportunity_list", json!({"spaceId": work})).await;
    assert!(ids(&open).is_empty(), "{open}");
    let closed = op(
        &world,
        "mara",
        "opportunity_list",
        json!({"spaceId": work, "stages": ["promoted"]}),
    )
    .await;
    assert_eq!(ids(&closed), vec![id]);
    world.finish().await;
}

#[tokio::test]
async fn waits_end_and_open_ones_expire() {
    let Some(world) = world("opp_sweep").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let past = "2026-01-01T00:00:00Z";
    let waiting = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Look again after the release", "holder": "me",
               "stage": "revisit", "waitUntil": past}),
    )
    .await;
    let waiting = ok(&waiting)["id"].as_str().expect("id").to_owned();
    let expiring = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Try the new cache", "expiresAt": past}),
    )
    .await;
    let expiring = ok(&expiring)["id"].as_str().expect("id").to_owned();
    let dismissed = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Rename the repo", "stage": "dismissed",
               "expiresAt": past}),
    )
    .await;
    let dismissed = ok(&dismissed)["id"].as_str().expect("id").to_owned();

    agent_workspace_server::opportunities::sweep(world.pool(), 100)
        .await
        .expect("sweep");

    let read = |id: String| {
        let world = &world;
        async move {
            op(
                world,
                "lena",
                "opportunity_get",
                json!({"opportunityId": id}),
            )
            .await
        }
    };
    let woke = read(waiting.clone()).await;
    assert!(ok(&woke).get("wait").is_none(), "{woke}");
    assert_eq!(ok(&woke)["stage"], "revisit");
    let expired = read(expiring).await;
    assert_eq!(ok(&expired)["stage"], "expired");
    // A closed one doesn't expire again.
    let still = read(dismissed).await;
    assert_eq!(ok(&still)["stage"], "dismissed");

    // Its holder was told the wait ended.
    drain_events(&world.state).await;
    let due = sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT audience_account_id FROM events \
         WHERE thing_id = $1 AND type = 'opportunity.due'",
    )
    .bind(Uuid::parse_str(&waiting).expect("uuid"))
    .fetch_all(world.pool())
    .await
    .expect("events");
    assert_eq!(due, vec![Some(world.agents["rook"].actor)]);
    world.finish().await;
}
