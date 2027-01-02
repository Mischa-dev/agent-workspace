//! AWD-393: updates of the app, approved in the app. The silent failures: a
//! build that goes live on nobody's yes, on a yes to another build, or on
//! one given for less than it does; a yes from someone who doesn't run the
//! server, or from an app writing as them; and a build told to nobody.

use std::time::Duration;

use agent_workspace_server::server_updates::{
    self as updates, Act, Change, Ending, Measured, Offer, Said,
};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::support::{
    callers::{Call, Caller},
    world::{Workspace, WorldBuilder},
};

const RUNNING: &str = "0000000000000000000000000000000000000000";
const ROOM: u64 = 40 * 1024 * 1024 * 1024;

fn commit(letter: char) -> String {
    letter.to_string().repeat(40)
}

fn measured(migrations: u32) -> Measured {
    Measured {
        checks: "green".to_owned(),
        migrations,
        free_bytes: ROOM,
        rehearsed: true,
    }
}

fn build(letter: char, migrations: u32) -> Offer {
    Offer {
        commit: commit(letter),
        digest: letter.to_string().repeat(64),
        from_commit: RUNNING.to_owned(),
        measured: measured(migrations),
        safe_ones_go: true,
        code_address: None,
        changes: vec![Change {
            commit: commit(letter),
            title: "Rework the search index".to_owned(),
        }],
        detail: None,
    }
}

/// What the host's command does, in a transaction of its own as there.
macro_rules! on_host {
    ($world:expr, |$tx:ident| $does:expr) => {
        agent_workspace_server::tenancy::system("server.operator", async {
            let mut $tx = agent_workspace_server::db::scoped_tx($world.pool())
                .await
                .expect("transaction");
            let said = $does.await.expect("the updater's command");
            $tx.commit().await.expect("commit");
            said
        })
        .await
    };
}

async fn offer(world: &Workspace, offered: &Offer) -> Said {
    on_host!(world, |tx| updates::offer(
        &mut tx,
        &world.state.config,
        offered
    ))
}

async fn next(world: &Workspace, safe_ones_go: bool) -> Said {
    on_host!(world, |tx| updates::next(&mut tx, safe_ones_go, RUNNING))
}

async fn switch(world: &Workspace, id: Uuid, now: &Measured, backup: Option<u64>) -> Said {
    on_host!(world, |tx| updates::switch(
        &mut tx,
        &world.state.config,
        id,
        now,
        true,
        backup.map(Duration::from_secs)
    ))
}

async fn end(world: &Workspace, id: Uuid, ending: Ending, detail: &str) -> Said {
    on_host!(world, |tx| updates::end(
        &mut tx,
        &world.state.config,
        id,
        ending,
        detail
    ))
}

/// Everyone told about an update and not done with it: who, which kind,
/// and the row's detail.
async fn told(pool: &PgPool) -> Vec<(Uuid, String, Value)> {
    sqlx::query_as::<_, (Uuid, String, Value)>(
        "SELECT recipient_actor_id, kind, detail FROM notifications \
         WHERE subject_kind = 'server_update' AND archived_at IS NULL ORDER BY created_at",
    )
    .fetch_all(pool)
    .await
    .expect("told")
}

async fn list(world: &Workspace) -> Value {
    let (status, body) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_update_list",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn decide(world: &Workspace, input: Value) -> (StatusCode, Value) {
    world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_update_decide",
            input,
        )
        .await
}

fn yes(id: Uuid, letter: char, accepts: &[&str]) -> Value {
    json!({"updateId": id, "commit": commit(letter), "accepts": accepts, "approved": true})
}

#[tokio::test]
async fn a_build_waits_for_a_yes_to_exactly_it_from_who_runs_the_server() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "admin")
        .agent("rook", "member")
        .connected_app("codex")
        .build("server_updates_yes")
        .await
    else {
        return;
    };
    let pool = world.pool();
    assert_eq!(list(&world).await["updater"], Value::Null);

    // It changes the database, so it isn't a safe one even where those go.
    for _ in 0..3 {
        let said = offer(&world, &build('a', 2)).await;
        assert_eq!(said.act, Act::Wait);
        assert_eq!(said.asks, ["changes_database"]);
    }
    let heard = told(pool).await;
    assert_eq!(heard.len(), 1, "told once, and only who runs the server");
    assert_eq!(heard[0].0, world.owner.actor);
    assert_eq!(heard[0].1, "server_update");
    // Made from states and counts: no title of a change goes to a phone.
    assert!(!heard[0].2.to_string().contains("search"));
    assert_eq!(next(&world, true).await.act, Act::Wait);

    let shown = list(&world).await;
    let open = &shown["open"];
    assert_eq!(open["commit"], json!(commit('a')), "{shown}");
    assert_eq!(open["asks"], json!(["changes_database"]), "{shown}");
    assert_eq!(open["undoesItself"], false, "{shown}");
    assert_eq!(open["canGo"], true, "{shown}");
    let id: Uuid = open["id"].as_str().expect("id").parse().expect("id");

    // Not whoever manages the workspace, not an agent, and not an app
    // working as the very person who may.
    let (status, refused) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_update_decide",
            yes(id, 'a', &["changes_database"]),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let arguments = yes(id, 'a', &["changes_database"]);
    for refused in [
        world.agents["rook"]
            .call(
                &world.app,
                Call::Tool {
                    name: "server_update_decide",
                    arguments: arguments.clone(),
                },
            )
            .await,
        world.apps["codex"]
            .call(
                &world.app,
                Call::Tool {
                    name: "server_update_decide",
                    arguments: arguments.clone(),
                },
            )
            .await,
        world.apps["codex"]
            .call(
                &world.app,
                Call::PublicApi {
                    tool: "server_update_decide",
                    arguments: arguments.clone(),
                },
            )
            .await,
    ] {
        assert!(
            refused.1["outcome"] != "ok" && refused.1["value"]["approvedBy"].is_null(),
            "{refused:?}"
        );
    }
    assert_eq!(next(&world, true).await.act, Act::Wait);

    // Not for another commit, and not for less than it does.
    for input in [
        yes(id, 'b', &["changes_database"]),
        yes(id, 'a', &[]),
        yes(id, 'a', &["little_room"]),
    ] {
        let (status, refused) = decide(&world, input).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    }
    assert_eq!(next(&world, true).await.act, Act::Wait);

    let (status, approved) = decide(&world, yes(id, 'a', &["changes_database"])).await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert!(approved["approvedBy"].is_string(), "{approved}");
    assert_eq!(told(pool).await, [], "nobody is asked any more");
    let said = next(&world, true).await;
    assert_eq!(said.act, Act::Go);
    assert_eq!(said.commit, Some(commit('a')));
    // It is taken: it doesn't start twice, and a newer build waits.
    assert_eq!(next(&world, true).await.act, Act::Busy);
    assert_eq!(offer(&world, &build('b', 0)).await.update_id, None);
    let (status, late) = decide(
        &world,
        json!({"updateId": id, "commit": commit('a'), "approved": false}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");

    assert_eq!(
        switch(&world, id, &measured(2), Some(60)).await.act,
        Act::Go
    );
    end(&world, id, Ending::Live, "").await;
    end(&world, id, Ending::WentBack, "said twice").await;
    let shown = list(&world).await;
    assert_eq!(shown["open"], Value::Null, "{shown}");
    assert_eq!(shown["past"][0]["state"], "live", "{shown}");
    let heard = told(pool).await;
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].1, "server_updated");
}

#[tokio::test]
async fn a_yes_ends_with_time_with_a_newer_build_and_when_taken_back() {
    let Some(world) = WorldBuilder::default().build("server_updates_lapse").await else {
        return;
    };
    let pool = world.pool();
    let first = offer(&world, &build('a', 1)).await.update_id.expect("id");
    let ask = ["changes_database"];

    // Taken back.
    assert_eq!(
        decide(&world, yes(first, 'a', &ask)).await.0,
        StatusCode::OK
    );
    let (status, back) = decide(
        &world,
        json!({"updateId": first, "commit": commit('a'), "approved": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(next(&world, true).await.act, Act::Wait);

    // Not started in an hour: the card asks again.
    decide(&world, yes(first, 'a', &ask)).await;
    sqlx::query("UPDATE server_updates SET approved_at = now() - interval '61 minutes'")
        .execute(pool)
        .await
        .expect("an hour later");
    assert_eq!(next(&world, true).await.act, Act::Wait);
    assert_eq!(list(&world).await["open"]["approvedBy"], Value::Null);

    // A newer build takes its place, and not its yes.
    decide(&world, yes(first, 'a', &ask)).await;
    let second = offer(&world, &build('b', 1)).await.update_id.expect("id");
    assert_ne!(first, second);
    assert_eq!(next(&world, true).await.act, Act::Wait);
    let (status, late) = decide(&world, yes(first, 'a', &ask)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{late}");
    assert_eq!(
        told(pool).await.len(),
        1,
        "only about the one that waits now"
    );

    // The commit the same, built again: another build, so no yes either.
    decide(&world, yes(second, 'b', &ask)).await;
    let again = Offer {
        digest: "9".repeat(64),
        ..build('b', 1)
    };
    assert_ne!(offer(&world, &again).await.update_id, Some(second));
    assert_eq!(next(&world, true).await.act, Act::Wait);
}

#[tokio::test]
async fn a_safe_one_goes_by_itself_only_where_the_host_says_so() {
    let Some(world) = WorldBuilder::default().build("server_updates_safe").await else {
        return;
    };
    let pool = world.pool();
    let careful = Offer {
        safe_ones_go: false,
        ..build('a', 0)
    };
    assert_eq!(offer(&world, &careful).await.asks, ["always"]);
    assert_eq!(told(pool).await.len(), 1);
    assert_eq!(next(&world, false).await.act, Act::Wait);

    let said = offer(&world, &build('b', 0)).await;
    assert_eq!(said.asks, Vec::<String>::new());
    assert_eq!(told(pool).await, [], "nobody is asked about a safe one");
    let id = said.update_id.expect("id");
    assert_eq!(next(&world, true).await.act, Act::Go);

    // The checks turned red and the disk filled up during the backup.
    let worse = Measured {
        checks: "failed".to_owned(),
        free_bytes: 1024,
        ..measured(0)
    };
    let said = switch(&world, id, &worse, Some(60)).await;
    assert_eq!(said.act, Act::Wait);
    assert_eq!(said.asks, ["checks_not_green", "little_room"]);
    assert_eq!(list(&world).await["open"]["state"], "waiting");
    assert_eq!(told(pool).await.len(), 1);

    // Approved as it is now. Without a fresh backup it still doesn't go,
    // and one that was stopped can be approved again.
    for backup in [None, Some(2 * 60 * 60)] {
        let (status, approved) =
            decide(&world, yes(id, 'b', &["checks_not_green", "little_room"])).await;
        assert_eq!(status, StatusCode::OK, "{approved}");
        assert_eq!(next(&world, true).await.act, Act::Go);
        assert_eq!(switch(&world, id, &worse, backup).await.act, Act::Done);
        assert_eq!(list(&world).await["past"][0]["state"], "stopped");
    }
}

#[tokio::test]
async fn a_build_that_failed_its_own_checks_never_goes() {
    let Some(world) = WorldBuilder::default().build("server_updates_bad").await else {
        return;
    };
    let bad = Offer {
        measured: Measured {
            rehearsed: false,
            ..measured(1)
        },
        detail: Some("FAIL a migration stops on the live data".to_owned()),
        ..build('a', 1)
    };
    let said = offer(&world, &bad).await;
    assert_eq!(said.act, Act::Done);
    let shown = list(&world).await;
    assert_eq!(shown["past"][0]["state"], "stopped", "{shown}");
    assert_eq!(shown["past"][0]["canGo"], false, "{shown}");
    let id = said.update_id.expect("id");
    let (status, refused) = decide(&world, yes(id, 'a', &["changes_database"])).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    // Offered again, it stays as it ended.
    assert_eq!(offer(&world, &bad).await.act, Act::Done);
    assert_eq!(told(world.pool()).await.len(), 1);
}

#[tokio::test]
async fn a_change_is_said_in_plain_words_by_who_runs_the_server() {
    let Some(world) = WorldBuilder::default()
        .person("lena", "admin")
        .connected_app("codex")
        .build("server_updates_words")
        .await
    else {
        return;
    };
    let note = json!({"commit": commit('a'), "words": "Search finds more of what you meant."});
    let (status, refused) = world.people["lena"]
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_change_note_set",
            note.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    // An app working as the operator writes it, when it merges.
    let (_, written) = world.apps["codex"]
        .call(
            &world.app,
            Call::Tool {
                name: "server_change_note_set",
                arguments: note,
            },
        )
        .await;
    assert_eq!(written["outcome"], "ok", "{written}");
    offer(&world, &build('a', 1)).await;
    let change = &list(&world).await["open"]["changes"][0];
    assert_eq!(change["words"], "Search finds more of what you meant.");
    assert_eq!(change["title"], "Rework the search index");

    let (status, refused) = world
        .owner
        .browser
        .op_in(
            &world.app,
            world.organization,
            "server_change_note_set",
            json!({"commit": commit('a'), "words": "With a picture.", "pictures": [Uuid::now_v7()]}),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "a file nobody can open: {refused}");
}
