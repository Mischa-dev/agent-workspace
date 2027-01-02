//! Opportunities: what an account noticed, what a person taught it, the
//! four-part feedback, the wait and the expiry, and promotion into a task.
//! A private one exists only for who recorded it, its holder and who it is
//! for: not by id, not in the list, and its events reach them alone.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::drain_events,
    db::{MIGRATOR, db_before},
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
        .agent("pike", "member")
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
    // And it reaches the agent where it listens; another agent in the same
    // space hears nothing of it.
    let heard = heard(&world, "rook").await;
    assert!(heard.contains("opportunity.taught"), "{heard}");
    let other = self::heard(&world, "pike").await;
    assert!(!other.contains(&id), "{other}");
    world.finish().await;
}

/// What an agent's event feed answers, as text.
async fn heard(world: &Workspace, who: &str) -> String {
    let feed = op(
        world,
        who,
        "event_list",
        json!({"limit": 50, "waitSeconds": 0}),
    )
    .await;
    assert_eq!(feed["outcome"], "ok", "{feed}");
    feed.to_string()
}

/// The workspaces there are when the module arrives keep it off until
/// someone turns it on: a module with no switch counts as on.
#[tokio::test]
async fn a_workspace_that_was_there_before_starts_with_it_off() {
    let Some(db) = db_before("opp_off", 20261216025917).await else {
        return;
    };
    let workspace = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Acme', 'acme')")
        .bind(workspace)
        .execute(&db.pool)
        .await
        .expect("workspace");
    MIGRATOR.run(&db.pool).await.expect("the rest");
    let mut connection = db.pool.acquire().await.expect("connection");
    let on = agent_workspace_server::modules::state::workspace(&mut connection, workspace)
        .await
        .expect("modules");
    assert!(!on.contains("opportunities"));
    assert!(on.contains("tasks"), "nothing else is switched");
    drop(connection);
    db.finish().await;
}

/// Anyone who changes tasks may move a shared one on; only its own people
/// choose who sees it.
#[tokio::test]
async fn only_its_own_people_hide_a_shared_one() {
    let Some(world) = world("opp_hide").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let shared = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Tidy the old branches", "holder": "me"}),
    )
    .await;
    let id = ok(&shared)["id"].as_str().expect("id").to_owned();
    let refused = op(
        &world,
        "mara",
        "opportunity_update",
        json!({"opportunityId": id, "private": true}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let moved = op(
        &world,
        "mara",
        "opportunity_update",
        json!({"opportunityId": id, "stage": "checked", "private": false}),
    )
    .await;
    assert_eq!(ok(&moved)["stage"], "checked");
    // Nor by taking it over first.
    let taken = op(
        &world,
        "mara",
        "opportunity_update",
        json!({"opportunityId": id, "holder": "me"}),
    )
    .await;
    assert_eq!(ok(&taken)["holderId"], json!(world.people["mara"].actor));
    let refused = op(
        &world,
        "mara",
        "opportunity_update",
        json!({"opportunityId": id, "private": true}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let back = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": id, "holder": "me"}),
    )
    .await;
    ok(&back);
    let hidden = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": id, "private": true}),
    )
    .await;
    assert_eq!(ok(&hidden)["private"], true);
    let list = op(&world, "mara", "opportunity_list", json!({"spaceId": work})).await;
    assert!(ids(&list).is_empty(), "{list}");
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
    let expired = read(expiring.clone()).await;
    assert_eq!(ok(&expired)["stage"], "expired");
    // A closed one doesn't expire again.
    let still = read(dismissed.clone()).await;
    assert_eq!(ok(&still)["stage"], "dismissed");

    // Opened again, it stays open: the time that already passed is over.
    for id in [&expiring, &dismissed] {
        let reopened = op(
            &world,
            "rook",
            "opportunity_update",
            json!({"opportunityId": id, "stage": "noticed"}),
        )
        .await;
        assert!(ok(&reopened).get("expiresAt").is_none(), "{reopened}");
    }
    agent_workspace_server::opportunities::sweep(world.pool(), 100)
        .await
        .expect("sweep again");
    for id in [&expiring, &dismissed] {
        let open = read(id.clone()).await;
        assert_eq!(ok(&open)["stage"], "noticed", "{open}");
    }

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
    let heard = heard(&world, "rook").await;
    assert!(heard.contains("opportunity.due"), "{heard}");
    world.finish().await;
}

/// An agent held to who asked for the work (K1.25) finds only what that
/// person could: not in the list, not by id, and not by changing it.
#[tokio::test]
async fn an_agent_held_to_its_requester_finds_only_what_they_may_see() {
    let Some(world) = world("opp_requester").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let taught = op(
        &world,
        "lena",
        "opportunity_teach",
        json!({"spaceId": work, "holder": "@rook", "title": "Lena's private idea"}),
    )
    .await;
    let taught = ok(&taught)["id"].as_str().expect("id").to_owned();
    let shared = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "A shared idea"}),
    )
    .await;
    let shared = ok(&shared)["id"].as_str().expect("id").to_owned();
    let own = op(&world, "rook", "opportunity_list", json!({"spaceId": work})).await;
    assert!(ids(&own).contains(&taught), "{own}");

    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(&work)
    .bind(world.agents["rook"].actor)
    .execute(world.pool())
    .await
    .expect("rook's role is held to its requester");
    let run = op(
        &world,
        "rook",
        "run_create",
        json!({"spaceId": work, "title": "For Mara", "cause": {"kind": "manual"}}),
    )
    .await;
    let run = ok(&run)["run"]["runId"].as_str().expect("run").to_owned();
    sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
        .bind(&run)
        .bind(world.people["mara"].actor)
        .execute(world.pool())
        .await
        .expect("Mara asked for it");
    let context = json!({"runId": run});
    let list = op(
        &world,
        "rook",
        "opportunity_list",
        json!({"spaceId": work, "context": context}),
    )
    .await;
    assert_eq!(ids(&list), vec![shared], "{list}");
    for (name, input) in [
        ("opportunity_get", json!({})),
        ("opportunity_update", json!({"stage": "checked"})),
        ("opportunity_respond", json!({"note": "Seen"})),
        ("opportunity_promote", json!({})),
    ] {
        let mut input = input;
        input["opportunityId"] = json!(taught);
        input["context"] = context.clone();
        let answer = op(&world, "rook", name, input).await;
        assert_eq!(answer["outcome"], "not_found", "{name}: {answer}");
        assert!(!answer.to_string().contains("private idea"), "{answer}");
    }
    world.finish().await;
}

/// Data is measured as the table keeps it, so what it won't take is
/// refused with the reason instead of failing.
#[tokio::test]
async fn data_too_big_as_kept_is_refused() {
    let Some(world) = world("opp_data").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    // Each comma gains a space in the table: under 8 KB sent, over it kept.
    let data = json!({"list": vec![1; 3500]});
    assert!(data.to_string().len() < 8192);
    let input = json!({"spaceId": work, "title": "Counts", "data": data});
    let refused = op(&world, "rook", "opportunity_record", input).await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    let small = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Counts"}),
    )
    .await;
    let refused = op(
        &world,
        "rook",
        "opportunity_update",
        json!({"opportunityId": ok(&small)["id"], "data": data}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    world.finish().await;
}

/// Switched off, in the whole workspace or in one space, every operation
/// refuses with the reason, for a person and for an agent alike, and
/// nothing is lost: on again, what was there is there.
#[tokio::test]
async fn switched_off_every_operation_refuses() {
    let Some(world) = world("opp_off").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = op(
        &world,
        "rook",
        "opportunity_record",
        json!({"spaceId": work, "title": "Kept while it is off", "holder": "me"}),
    )
    .await;
    let id = ok(&mine)["id"].as_str().expect("id").to_owned();
    for (only_here, place) in [(false, "the workspace"), (true, "the space")] {
        let switch = async |on: bool| {
            let input = json!({
                "projectId": work, "modules": {"opportunities": on}, "inProjectOnly": only_here,
            });
            ok(&op(&world, "owner", "workspace_update", input).await);
        };
        switch(false).await;
        for (name, input) in [
            (
                "opportunity_record",
                json!({"spaceId": work, "title": "New"}),
            ),
            (
                "opportunity_teach",
                json!({"spaceId": work, "holder": "@pike", "title": "New"}),
            ),
            ("opportunity_list", json!({"spaceId": work})),
            ("opportunity_get", json!({"opportunityId": id})),
            (
                "opportunity_update",
                json!({"opportunityId": id, "stage": "checked"}),
            ),
            (
                "opportunity_respond",
                json!({"opportunityId": id, "note": "Seen"}),
            ),
            ("opportunity_promote", json!({"opportunityId": id})),
        ] {
            for who in ["lena", "rook"] {
                let refused = op(&world, who, name, input.clone()).await;
                assert_eq!(
                    (&refused["outcome"], &refused["retryCategory"]),
                    (&json!("permission_denied"), &json!("module")),
                    "{name} by {who}, off in {place}: {refused}"
                );
                assert!(!refused.to_string().contains("Kept while"), "{refused}");
            }
        }
        switch(true).await;
        let list = op(&world, "rook", "opportunity_list", json!({"spaceId": work})).await;
        assert_eq!(ids(&list), vec![id.clone()], "on again in {place}");
        assert_eq!(ok(&list)["opportunities"][0]["stage"], "noticed");
    }
    world.finish().await;
}

async fn review_rule(world: &Workspace, work: &str, operations: Value, reviewers: Value) {
    ok(&op(
        world,
        "owner",
        "guard_set",
        json!({
            "name": "Look first", "action": "review", "space": work,
            "operations": operations, "reviewers": reviewers,
        }),
    )
    .await);
}

/// A workspace's review rule asks only reviewers a private opportunity is
/// open to, and nobody else in the space reads what was held.
#[tokio::test]
async fn a_review_rule_keeps_a_private_one_to_its_people() {
    let Some(world) = world("opp_guard").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mara = world.people["mara"].actor;
    review_rule(
        &world,
        &work,
        json!([
            "opportunity_teach",
            "opportunity_record",
            "opportunity_update"
        ]),
        json!([world.owner.actor, mara]),
    )
    .await;
    for who in ["pike", "rook"] {
        ok(&op(
            &world,
            who,
            "follow_set",
            json!({"kind": "space", "id": work, "level": "everything"}),
        )
        .await);
    }

    // No reviewer is in it: refused, and nothing is asked of anyone.
    let refused = op(
        &world,
        "lena",
        "opportunity_teach",
        json!({"spaceId": work, "holder": "@rook", "title": "Hushed plan", "why": "Hushed reason"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM requests")
            .fetch_one(world.pool())
            .await
            .expect("requests"),
        0
    );

    // Mara is its holder, so Mara alone is asked, though the owner
    // reviews too.
    let teach = json!({
        "spaceId": work, "holder": "@mara",
        "title": "Hushed plan", "why": "Hushed reason",
    });
    let held = op(&world, "lena", "opportunity_teach", teach.clone()).await;
    let request = ok(&held)["requestId"].as_str().expect("held").to_owned();
    let asked = op(&world, "mara", "request_get", json!({"requestId": request})).await;
    assert!(ok(&asked).to_string().contains("Hushed reason"), "{asked}");
    for who in ["owner", "vera", "pike", "rook"] {
        let got = op(&world, who, "request_get", json!({"requestId": request})).await;
        assert_eq!(got["outcome"], "not_found", "{who}: {got}");
        for input in [json!({}), json!({"role": "raised"})] {
            let list = op(&world, who, "request_list", input).await;
            assert_eq!(list["outcome"], "ok", "{who}: {list}");
            assert!(!list.to_string().contains(&request), "{who}: {list}");
        }
    }
    drain_events(&world.state).await;
    for who in ["pike", "rook"] {
        let heard = heard(&world, who).await;
        assert!(!heard.contains(&request), "{who}: {heard}");
    }

    // Allowed by Mara, the same call goes through.
    ok(&op(
        &world,
        "mara",
        "request_respond",
        json!({"requestId": request, "optionId": "allow"}),
    )
    .await);
    let taught = op(&world, "lena", "opportunity_teach", teach).await;
    let id = ok(&taught)["id"].as_str().expect("taught").to_owned();

    // So with one written down as private, and with a change to one that is.
    for (name, input) in [
        (
            "opportunity_record",
            json!({
                "spaceId": work, "title": "Hushed idea", "private": true,
                "holder": "@rook", "forAccount": "@mara",
            }),
        ),
        (
            "opportunity_update",
            json!({"opportunityId": id, "detail": "Hushed detail"}),
        ),
    ] {
        let held = op(&world, "lena", name, input).await;
        let request = ok(&held)["requestId"].as_str().expect("held").to_owned();
        for (who, outcome) in [
            ("mara", "ok"),
            ("owner", "not_found"),
            ("rook", "not_found"),
            ("pike", "not_found"),
        ] {
            let got = op(&world, who, "request_get", json!({"requestId": request})).await;
            assert_eq!(got["outcome"], outcome, "{name}, {who}: {got}");
        }
    }

    // A shared one is reviewed as anything in the space is.
    let held = op(
        &world,
        "lena",
        "opportunity_record",
        json!({"spaceId": work, "title": "Open to all"}),
    )
    .await;
    let request = ok(&held)["requestId"].as_str().expect("held").to_owned();
    for who in ["owner", "mara", "pike"] {
        ok(&op(&world, who, "request_get", json!({"requestId": request})).await);
    }
    world.finish().await;
}

/// Making a task of one is making a task: a rule on that holds here too,
/// and one that looks for words reads the opportunity's.
#[tokio::test]
async fn a_rule_on_new_tasks_holds_for_promotion() {
    let Some(world) = world("opp_promote_rule").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    ok(&op(
        &world,
        "owner",
        "guard_set",
        json!({
            "name": "No payroll tasks", "action": "deny", "space": work,
            "operations": ["task_create"], "terms": ["payroll"],
        }),
    )
    .await);
    for (title, outcome) in [
        ("Tidy Payroll", "permission_denied"),
        ("Tidy the docs", "ok"),
    ] {
        let direct = op(
            &world,
            "lena",
            "task_create",
            json!({"projectId": work, "title": title}),
        )
        .await;
        assert_eq!(direct["outcome"], outcome, "{direct}");
        let one = op(
            &world,
            "lena",
            "opportunity_record",
            json!({"spaceId": work, "title": title}),
        )
        .await;
        let id = ok(&one)["id"].clone();
        let promoted = op(
            &world,
            "lena",
            "opportunity_promote",
            json!({"opportunityId": id}),
        )
        .await;
        assert_eq!(promoted["outcome"], outcome, "{promoted}");
    }
    world.finish().await;
}

/// An agent hears of opportunities only where it sees the space's tasks,
/// which is who the list answers.
#[tokio::test]
async fn who_sees_no_tasks_hears_of_no_opportunity() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("pike", "member")
        .custom_role("Reader", &["projects.view", "channels.post"])
        .build("opp_no_tasks")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    sqlx::query(
        "UPDATE project_memberships SET role_id = $3::uuid \
         WHERE project_id = $1::uuid AND actor_id = $2",
    )
    .bind(&work)
    .bind(world.agents["pike"].actor)
    .bind(&world.roles["Reader"])
    .execute(world.pool())
    .await
    .expect("pike sees no tasks");
    for who in ["pike", "rook"] {
        ok(&op(
            &world,
            who,
            "follow_set",
            json!({"kind": "space", "id": work, "level": "everything"}),
        )
        .await);
    }
    let one = op(
        &world,
        "lena",
        "opportunity_record",
        json!({"spaceId": work, "title": "Shared"}),
    )
    .await;
    let id = ok(&one)["id"].as_str().expect("id").to_owned();
    drain_events(&world.state).await;
    let rook = heard(&world, "rook").await;
    assert!(rook.contains(&id), "{rook}");
    let pike = heard(&world, "pike").await;
    assert!(!pike.contains(&id), "{pike}");
    world.finish().await;
}

/// The workspace's export holds the shared ones. A private one stays out,
/// with its feedback and the review of it, as a DM does.
#[tokio::test]
async fn an_export_leaves_private_ones_out() {
    use std::io::Read as _;
    let Some(world) = world("opp_export").await else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let taught = op(
        &world,
        "lena",
        "opportunity_teach",
        json!({"spaceId": work, "holder": "@rook", "title": "Hushed plan", "why": "Hushed reason"}),
    )
    .await;
    let taught = ok(&taught)["id"].as_str().expect("id").to_owned();
    ok(&op(
        &world,
        "rook",
        "opportunity_respond",
        json!({"opportunityId": taught, "note": "Hushed note"}),
    )
    .await);
    let shared = op(
        &world,
        "lena",
        "opportunity_record",
        json!({"spaceId": work, "title": "Open to all"}),
    )
    .await;
    let shared = ok(&shared)["id"].as_str().expect("id").to_owned();
    ok(&op(
        &world,
        "rook",
        "opportunity_respond",
        json!({"opportunityId": shared, "note": "Open note"}),
    )
    .await);
    review_rule(
        &world,
        &work,
        json!(["opportunity_teach"]),
        json!([world.people["mara"].actor]),
    )
    .await;
    let held = op(
        &world,
        "lena",
        "opportunity_teach",
        json!({"spaceId": work, "holder": "@mara", "title": "Hushed again"}),
    )
    .await;
    assert!(ok(&held)["requestId"].is_string(), "{held}");

    let started = op(&world, "owner", "workspace_export_start", json!({})).await;
    let transfer = ok(&started)["id"].as_str().expect("export").to_owned();
    crate::support::run_export(&world.state, transfer.parse().expect("id"))
        .await
        .expect("export");
    let done = op(
        &world,
        "owner",
        "workspace_transfer_get",
        json!({"transferId": transfer}),
    )
    .await;
    let url = ok(&done)["downloadUrl"].as_str().expect("download");
    let response = tower::ServiceExt::oneshot(
        world.app.clone(),
        world.owner.browser.request("GET", url, None, Value::Null),
    )
    .await
    .expect("response");
    let bytes = axum::body::to_bytes(response.into_body(), 64_000_000)
        .await
        .expect("archive");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("zip");
    let mut all = String::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("entry");
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).expect("contents");
        let contents = String::from_utf8_lossy(&contents).into_owned();
        assert!(!contents.contains("Hushed"), "{:?}", entry.name());
        all.push_str(&contents);
    }
    for kept in [&shared, "Open to all", "Open note"] {
        assert!(all.contains(kept), "{kept} is in the export");
    }
    world.finish().await;
}
