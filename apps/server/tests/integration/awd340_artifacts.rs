//! AWD-340: artifacts. The silent, costly failures: an artifact read from
//! outside its space, a bundle reading a sheet its viewer can't, a retry
//! making two, a second agent overwriting a design it never saw, two votes
//! from one account, a response collected by something about to expire, a
//! move that carries private responses along unasked, a cleanup that
//! removes what something still needs, and a bundle's files answered from
//! the app's own address or without a pass.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{assert_absent, drain_events},
    world::{Workspace, WorldBuilder},
};

pub(super) const CONTENT_HOST: &str = "content.example.test";
pub(super) const CONTENT_ORIGIN: &str = "https://content.example.test";

/// Calls `name` as `who`: a person through the v2 route, an agent through
/// its MCP tool. Both answer `{outcome, value}`.
async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    op_with(world, who, name, input, &Uuid::now_v7().to_string()).await
}

/// [`op`] with the request id given, to retry a call.
async fn op_with(world: &Workspace, who: &str, name: &str, input: Value, key: &str) -> Value {
    if let Some(agent) = world.agents.get(who) {
        let mut input = input;
        input["clientRequestId"] = json!(key);
        return tool(&world.app, &agent.token, &agent.session, name, input).await;
    }
    let browser = if who == "owner" {
        &world.owner.browser
    } else {
        &world.people[who].browser
    };
    // The web asks for a check in the address; agents in the arguments.
    let mut input = input;
    let preview = input
        .as_object_mut()
        .and_then(|object| object.remove("preview"))
        .is_some_and(|preview| preview == json!(true));
    let route = format!(
        "/api/v2/w/{}/ops/{name}{}",
        world.organization,
        if preview { "?preview=true" } else { "" }
    );
    send(
        &world.app,
        browser.request("POST", &route, Some(key), input),
    )
    .await
    .1
}

fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["outcome"], "ok", "{answer}");
    &answer["value"]
}

fn artifact_id(answer: &Value) -> String {
    ok(answer)["artifact"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("artifact id in {answer}"))
        .to_owned()
}

pub(super) fn page(marker: &str) -> Value {
    json!([
        {"path": "index.html", "text": format!(
            "<!doctype html><title>t</title><script src=\"_aw/host.js\"></script>\
             <script src=\"app.js\"></script><p>{marker}</p>")},
        {"path": "app.js", "text": "workspace.ready().then(() => {});"},
    ])
}

async fn personal_space(world: &Workspace, who: &str) -> String {
    let mine = op(world, who, "space_personal_get", json!({})).await;
    ok(&mine)["id"].as_str().expect("personal space").to_owned()
}

async fn count(world: &Workspace, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(id)
        .fetch_one(world.pool())
        .await
        .expect("count")
}

/// A sheet in WORK with four rows, made by the owner.
async fn budget_sheet(world: &Workspace, space: &str) -> String {
    let made = op(
        world,
        "owner",
        "sheet_create",
        json!({
            "projectId": space,
            "name": "Budget",
            "cells": [
                {"cell": "A1", "input": "Item"}, {"cell": "B1", "input": "Cost"},
                {"cell": "A2", "input": "Rent"}, {"cell": "B2", "input": "1200"},
                {"cell": "A3", "input": "Power"}, {"cell": "B3", "input": "80"},
            ],
        }),
    )
    .await;
    ok(&made)["id"].as_str().expect("sheet").to_owned()
}

/// A request to the content site, as a browser's frame sends it.
pub(super) async fn content_get(
    world: &Workspace,
    host: &str,
    path: &str,
    dest: &str,
) -> (StatusCode, String, Value) {
    let response = world
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(path)
                .header(header::HOST, host)
                .header("sec-fetch-dest", dest)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                json!(value.to_str().unwrap_or_default()),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let bytes = to_bytes(response.into_body(), 8_000_000)
        .await
        .expect("body");
    (
        status,
        String::from_utf8_lossy(&bytes).into_owned(),
        Value::Object(headers),
    )
}

pub(super) fn path_of(content_url: &str) -> String {
    content_url
        .strip_prefix(CONTENT_ORIGIN)
        .unwrap_or_else(|| panic!("{content_url} is on the content site"))
        .to_owned()
}

#[tokio::test]
async fn an_artifact_is_made_once_and_read_only_where_its_space_is() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build("awd340_made_once")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();

    // One operation gives an agent a working private-to-the-space preview:
    // an id, a revision, an address and who can open it. It is kept.
    let input = json!({
        "spaceId": work, "title": "Layout options", "files": page("wombatword-layout"),
    });
    let made = op_with(&world, "rook", "artifact_create", input.clone(), "make-1").await;
    let id = artifact_id(&made);
    let value = ok(&made);
    assert_eq!(value["artifact"]["revision"], 1, "{made}");
    assert_eq!(value["artifact"]["retention"], "kept", "{made}");
    assert!(value["artifact"]["expiresAt"].is_null(), "{made}");
    assert!(
        value["artifact"]["url"]
            .as_str()
            .is_some_and(|url| url.ends_with(&id)),
        "{made}"
    );
    assert_eq!(value["audience"]["spaceId"], json!(work), "{made}");
    assert_eq!(value["audience"]["private"], false, "{made}");
    assert_eq!(value["can"]["edit"], true, "{made}");

    // A retry answers the first call and makes nothing; the same id with
    // other input is refused.
    let again = op_with(&world, "rook", "artifact_create", input, "make-1").await;
    assert_eq!(artifact_id(&again), id, "{again}");
    let other = op_with(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "Another", "files": page("x")}),
        "make-1",
    )
    .await;
    assert_eq!(other["outcome"], "conflict", "{other}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifacts WHERE space_id = $1::uuid",
            &work
        )
        .await,
        1
    );

    // A person and an agent holding the same role get the same answer.
    let by_agent = op(&world, "rook", "artifact_get", json!({"artifactId": id})).await;
    let by_person = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(
        ok(&by_agent)["can"],
        ok(&by_person)["can"],
        "{by_agent} {by_person}"
    );
    assert_eq!(ok(&by_person)["artifact"]["title"], "Layout options");
    let files = op(
        &world,
        "lena",
        "artifact_get",
        json!({"artifactId": id, "includeFiles": true, "includeSource": true}),
    )
    .await;
    assert!(files.to_string().contains("wombatword-layout"), "{files}");

    // A viewer reads it and changes nothing.
    let seen = op(&world, "vera", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(ok(&seen)["can"]["edit"], false, "{seen}");
    for (name, input) in [
        (
            "artifact_create",
            json!({"spaceId": work, "title": "Mine", "files": page("y")}),
        ),
        (
            "artifact_update",
            json!({"artifactId": id, "title": "Renamed"}),
        ),
        ("artifact_archive", json!({"artifactId": id})),
    ] {
        let refused = op(&world, "vera", name, input).await;
        assert_eq!(refused["outcome"], "permission_denied", "{name}: {refused}");
    }

    // In someone's own space it is theirs alone: nobody else finds it by
    // id, in a list, through its data or through a viewer.
    let mine = personal_space(&world, "owner").await;
    let private = op(
        &world,
        "owner",
        "artifact_create",
        json!({"spaceId": mine, "title": "Wombatword draft", "files": page("wombatword-private")}),
    )
    .await;
    let private_id = artifact_id(&private);
    assert_eq!(ok(&private)["audience"]["private"], true, "{private}");
    for who in ["lena", "rook", "vera"] {
        for (name, input) in [
            (
                "artifact_get",
                json!({"artifactId": private_id, "includeFiles": true}),
            ),
            ("artifact_history", json!({"artifactId": private_id})),
            ("artifact_data_get", json!({"artifactId": private_id})),
            ("artifact_view_start", json!({"artifactId": private_id})),
            (
                "artifact_update",
                json!({"artifactId": private_id, "title": "Taken"}),
            ),
            (
                "artifact_duplicate",
                json!({"artifactId": private_id, "toSpaceId": work}),
            ),
            ("artifact_list", json!({"spaceId": mine})),
        ] {
            let answer = op(&world, who, name, input).await;
            assert_ne!(answer["outcome"], "ok", "{who} {name}: {answer}");
            assert_absent(&answer, &["wombatword"]);
        }
        let listed = op(&world, who, "artifact_list", json!({"spaceId": work})).await;
        assert_absent(&listed, &["wombatword draft", &private_id]);
    }
    world.finish().await;
}

#[tokio::test]
async fn a_second_agent_checks_and_updates_against_the_design_it_read() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("scout", "member")
        .build("awd340_revisions")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();

    // A check changes nothing and names everything wrong at once.
    let checked = op(
        &world,
        "rook",
        "artifact_create",
        json!({
            "spaceId": work, "title": "Broken", "preview": true,
            "files": [
                {"path": "index.html", "text": "<p>ok</p>"},
                {"path": "../up.js", "text": "x"},
                {"path": "_aw/host.js", "text": "mine"},
            ],
            "manifest": {"entry": "missing.html", "polls": [{"id": "p", "choices": ["only"]}]},
        }),
    )
    .await;
    assert_eq!(checked["outcome"], "invalid_request", "{checked}");
    let said = checked.to_string();
    for part in [
        "../up.js",
        "_aw/host.js",
        "manifest.entry",
        "manifest.polls[0]",
    ] {
        assert!(said.contains(part), "{part} in {checked}");
    }
    let fine = op(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "Fine", "preview": true, "files": page("v1")}),
    )
    .await;
    assert_eq!(fine["outcome"], "ok", "{fine}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifacts WHERE space_id = $1::uuid",
            &work
        )
        .await,
        0,
        "a check makes nothing"
    );

    let made = op(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "Options", "files": page("v1")}),
    )
    .await;
    let id = artifact_id(&made);

    // A design change says which design it was made from.
    let blind = op(
        &world,
        "scout",
        "artifact_update",
        json!({"artifactId": id, "files": [{"path": "app.js", "text": "// blind"}]}),
    )
    .await;
    assert_eq!(blind["outcome"], "invalid_request", "{blind}");

    // The second agent reads, then updates against what it read.
    let read = op(
        &world,
        "scout",
        "artifact_get",
        json!({"artifactId": id, "includeFiles": true}),
    )
    .await;
    assert_eq!(ok(&read)["artifact"]["revision"], 1, "{read}");
    let update = json!({
        "artifactId": id, "expectedRevision": 1, "note": "Second option",
        "files": [{"path": "app.js", "text": "// scout's"}],
    });
    let second = op_with(&world, "scout", "artifact_update", update.clone(), "rev-2").await;
    assert_eq!(ok(&second)["artifact"]["revision"], 2, "{second}");
    // A retried update answers the same design and saves no third.
    let retried = op_with(&world, "scout", "artifact_update", update, "rev-2").await;
    assert_eq!(ok(&retried)["artifact"]["revision"], 2, "{retried}");

    // The first agent, still holding design 1, is told what is current.
    let stale = op(
        &world,
        "rook",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 1,
               "files": [{"path": "app.js", "text": "// rook's"}]}),
    )
    .await;
    assert_eq!(stale["outcome"], "conflict", "{stale}");
    assert!(stale.to_string().contains("\"revision\":2"), "{stale}");
    let third = op(
        &world,
        "rook",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 2,
               "files": [{"path": "app.js", "text": "// rook's"}]}),
    )
    .await;
    assert_eq!(ok(&third)["artifact"]["revision"], 3, "{third}");

    // Designs are kept as they were saved: the first still reads as made,
    // and bringing it back saves a fourth instead of rewriting any.
    let first = op(
        &world,
        "rook",
        "artifact_get",
        json!({"artifactId": id, "revision": 1, "includeFiles": true, "includeSource": true}),
    )
    .await;
    assert!(first.to_string().contains("workspace.ready()"), "{first}");
    assert!(!first.to_string().contains("rook's"), "{first}");
    let back = op(
        &world,
        "rook",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 3, "restoreRevision": 1}),
    )
    .await;
    assert_eq!(ok(&back)["artifact"]["revision"], 4, "{back}");
    let history = op(
        &world,
        "scout",
        "artifact_history",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(
        ok(&history)["revisions"].as_array().map(Vec::len),
        Some(4),
        "{history}"
    );
    // The unchanged page is stored once however many designs hold it.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_blobs WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        4,
        "index.html once, and three app.js contents"
    );
    world.finish().await;
}

#[tokio::test]
async fn a_binding_reads_only_what_its_viewer_and_its_saver_can() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("awd340_bindings")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;
    let shared_sheet = budget_sheet(&world, &work).await;
    let private_sheet = budget_sheet(&world, &mine).await;
    let binding = |sheet: &str| {
        json!({"bindings": [{"name": "numbers",
            "source": {"kind": "sheet_range", "sheetId": sheet, "range": "A1:B3"}}]})
    };

    // An agent can't bind a sheet it can't read: the save is refused and
    // says nothing about the sheet.
    let reach = op(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "Reach", "files": page("r"),
               "manifest": binding(&private_sheet)}),
    )
    .await;
    assert_eq!(reach["outcome"], "invalid_request", "{reach}");
    assert_absent(&reach, &["Budget", "Rent"]);

    // Its saver and a viewer who can both read the sheet get the values.
    let made = op(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "What if", "files": page("w"),
               "manifest": binding(&shared_sheet)}),
    )
    .await;
    let id = artifact_id(&made);
    assert_eq!(ok(&made)["dependencies"][0]["state"], "ok", "{made}");
    let read = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id}),
    )
    .await;
    let numbers = &ok(&read)["bindings"][0];
    assert_eq!(numbers["state"], "ok", "{read}");
    assert_eq!(numbers["rows"][1], json!(["Rent", 1200.0]), "{read}");
    // A bundle asks by the names its design declares, and nothing else.
    let other = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id, "bindings": ["anything"]}),
    )
    .await;
    assert!(!other.to_string().contains("Rent"), "{other}");
    // The sheet shows what depends on it, through the link store.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM links WHERE from_thing_id = $1::uuid AND kind = 'about'",
            &id
        )
        .await,
        1
    );

    // The owner binds their private sheet into an artifact in WORK. They
    // read the values there; nobody else does, whoever opens the artifact.
    let owners = op(
        &world,
        "owner",
        "artifact_create",
        json!({"spaceId": work, "title": "Owner's numbers", "files": page("o"),
               "manifest": binding(&private_sheet)}),
    )
    .await;
    let owners_id = artifact_id(&owners);
    let as_owner = op(
        &world,
        "owner",
        "artifact_data_get",
        json!({"artifactId": owners_id}),
    )
    .await;
    assert_eq!(ok(&as_owner)["bindings"][0]["state"], "ok", "{as_owner}");
    for who in ["lena", "rook"] {
        let narrowed = op(
            &world,
            who,
            "artifact_data_get",
            json!({"artifactId": owners_id}),
        )
        .await;
        assert_eq!(
            ok(&narrowed)["bindings"][0]["state"],
            "unavailable",
            "{narrowed}"
        );
        assert_absent(&narrowed, &["Rent", "1200", "Budget"]);
        let detail = op(
            &world,
            who,
            "artifact_get",
            json!({"artifactId": owners_id}),
        )
        .await;
        assert_absent(&detail, &["Rent", "Budget"]);
    }

    // Once the design's saver can't read the sheet any more, nobody is
    // served through it until someone who can saves a design again.
    sqlx::query("UPDATE project_memberships SET enabled = false WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(&work)
        .bind(world.agents["rook"].actor)
        .execute(world.pool())
        .await
        .expect("remove rook");
    let orphaned = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(
        ok(&orphaned)["bindings"][0]["state"],
        "needs_review",
        "{orphaned}"
    );
    assert_absent(&orphaned, &["Rent", "1200"]);
    let resaved = op(
        &world,
        "lena",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 1, "note": "Checked the numbers",
               "files": [{"path": "app.js", "text": "// checked"}]}),
    )
    .await;
    assert_eq!(ok(&resaved)["artifact"]["revision"], 2, "{resaved}");
    let again = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(ok(&again)["bindings"][0]["state"], "ok", "{again}");

    // With Sheets switched off where the sheet lives, the artifact still
    // opens and says its numbers are off, with no values.
    let off = op(
        &world,
        "owner",
        "workspace_update",
        json!({"projectId": work, "inProjectOnly": true, "modules": {"sheets": false}}),
    )
    .await;
    assert_eq!(off["outcome"], "ok", "{off}");
    let without = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(
        ok(&without)["bindings"][0]["state"],
        "module_off",
        "{without}"
    );
    assert_absent(&without, &["Rent", "1200"]);
    world.finish().await;
}

#[tokio::test]
async fn votes_are_one_per_account_and_only_a_kept_artifact_collects() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build("awd340_votes")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let made = op(
        &world,
        "rook",
        "artifact_create",
        json!({
            "spaceId": work, "title": "Which mix", "retention": "scratch",
            "template": {"key": "compare", "inputs": {
                "heading": "Which mix?",
                "options": [{"id": "a", "title": "Mix A"}, {"id": "b", "title": "Mix B"}],
                "vote": true, "notes": true,
            }},
        }),
    )
    .await;
    let id = artifact_id(&made);
    let vote = |choice: &str| json!({"artifactId": id, "poll": "pick", "choice": choice});

    // A scratch expires, so it takes no real submissions.
    let early = op(&world, "lena", "artifact_vote_set", vote("a")).await;
    assert_eq!(early["outcome"], "conflict", "{early}");
    let early = op(
        &world,
        "lena",
        "artifact_response_send",
        json!({"artifactId": id, "channel": "notes", "payload": {"note": "early"}}),
    )
    .await;
    assert_eq!(early["outcome"], "conflict", "{early}");
    let data = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(ok(&data)["collecting"], false, "{data}");
    // The agent made it; the person who keeps it owns it from then on, and
    // who made it stays on record.
    assert_eq!(
        ok(&made)["artifact"]["owner"],
        world.agents["rook"].actor.to_string()
    );
    let kept = op(
        &world,
        "lena",
        "artifact_update",
        json!({"artifactId": id, "retention": "kept"}),
    )
    .await;
    assert_eq!(ok(&kept)["artifact"]["retention"], "kept", "{kept}");
    assert!(ok(&kept)["artifact"]["expiresAt"].is_null(), "{kept}");
    assert_eq!(
        ok(&kept)["artifact"]["owner"],
        world.people["lena"].actor.to_string()
    );
    assert_eq!(
        ok(&kept)["artifact"]["createdBy"],
        world.agents["rook"].actor.to_string()
    );
    // A later change by someone else leaves the owner alone.
    let renamed = op(
        &world,
        "rook",
        "artifact_update",
        json!({"artifactId": id, "title": "Which mix?"}),
    )
    .await;
    assert_eq!(
        ok(&renamed)["artifact"]["owner"],
        world.people["lena"].actor.to_string()
    );

    // One vote per account, however many times and ways it is sent.
    let first = op_with(&world, "lena", "artifact_vote_set", vote("a"), "vote-1").await;
    assert_eq!(ok(&first)["poll"]["myChoice"], "a", "{first}");
    let retry = op_with(&world, "lena", "artifact_vote_set", vote("a"), "vote-1").await;
    assert_eq!(retry["outcome"], "ok", "{retry}");
    let same = op(&world, "lena", "artifact_vote_set", vote("a")).await;
    assert_eq!(same["outcome"], "ok", "{same}");
    let changed = op(&world, "lena", "artifact_vote_set", vote("b")).await;
    let theirs = op(&world, "rook", "artifact_vote_set", vote("a")).await;
    assert_eq!(theirs["outcome"], "ok", "{theirs}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_votes WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        2,
        "one row per account: {changed}"
    );
    let unknown = op(&world, "lena", "artifact_vote_set", vote("z")).await;
    assert_eq!(unknown["outcome"], "invalid_request", "{unknown}");
    let nowhere = op(
        &world,
        "lena",
        "artifact_vote_set",
        json!({"artifactId": id, "poll": "other", "choice": "a"}),
    )
    .await;
    assert_eq!(nowhere["outcome"], "invalid_request", "{nowhere}");
    // Reading is not using: a viewer sees it and can't vote or respond.
    let viewer = op(&world, "vera", "artifact_vote_set", vote("a")).await;
    assert_eq!(viewer["outcome"], "permission_denied", "{viewer}");

    // Responses append, and only those who manage them read them back.
    let note =
        json!({"artifactId": id, "channel": "notes", "payload": {"note": "wombatword note"}});
    let sent = op_with(
        &world,
        "lena",
        "artifact_response_send",
        note.clone(),
        "note-1",
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let resent = op_with(&world, "lena", "artifact_response_send", note, "note-1").await;
    assert_eq!(resent["outcome"], "ok", "{resent}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        1,
        "a retried response is one response"
    );
    let undeclared = op(
        &world,
        "lena",
        "artifact_response_send",
        json!({"artifactId": id, "channel": "elsewhere", "payload": {}}),
    )
    .await;
    assert_eq!(undeclared["outcome"], "invalid_request", "{undeclared}");
    for who in ["lena", "rook", "vera"] {
        let read = op(
            &world,
            who,
            "artifact_response_list",
            json!({"artifactId": id}),
        )
        .await;
        assert_eq!(read["outcome"], "permission_denied", "{who}: {read}");
        assert_absent(&read, &["wombatword"]);
    }
    let read = op(
        &world,
        "owner",
        "artifact_response_list",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(
        ok(&read)["responses"][0]["payload"]["note"],
        "wombatword note",
        "{read}"
    );

    // Events about it carry no response or vote content.
    drain_events(&world.state).await;
    let events =
        sqlx::query_scalar::<_, Value>("SELECT payload FROM events WHERE thing_id = $1::uuid")
            .bind(&id)
            .fetch_all(world.pool())
            .await
            .expect("events");
    assert!(!events.is_empty());
    assert_absent(&json!(events), &["wombatword", "Mix A"]);

    // A vote names the design on screen: against an older one it is
    // refused, so nobody votes on choices that changed under them.
    let revised = op(
        &world,
        "rook",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 1,
               "template": {"key": "compare", "inputs": {
                   "heading": "Which mix now?",
                   "options": [{"id": "a", "title": "Mix A"}, {"id": "c", "title": "Mix C"}],
                   "vote": true, "notes": true}}}),
    )
    .await;
    assert_eq!(ok(&revised)["artifact"]["revision"], 2, "{revised}");
    let old = op(
        &world,
        "lena",
        "artifact_vote_set",
        json!({"artifactId": id, "revision": 1, "poll": "pick", "choice": "a"}),
    )
    .await;
    assert_eq!(old["outcome"], "conflict", "{old}");
    world.finish().await;
}

#[tokio::test]
async fn a_move_names_the_new_audience_and_asks_about_what_was_collected() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_move")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;

    // A private draft is private: made in the owner's own space, nobody
    // else reads it until the owner moves it.
    let made = op(
        &world,
        "owner",
        "artifact_create",
        json!({
            "spaceId": mine, "title": "Listening notes", "retention": "kept",
            "template": {"key": "form", "inputs": {
                "heading": "Notes", "fields": [{"id": "note", "label": "Note"}]}},
        }),
    )
    .await;
    let id = artifact_id(&made);
    let sent = op(
        &world,
        "owner",
        "artifact_response_send",
        json!({"artifactId": id, "channel": "responses", "payload": {"note": "wombatword private"}}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let hidden = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");

    // A check says who will be able to open it, and changes nothing.
    let preview = op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": id, "toSpaceId": work, "collected": "discard", "preview": true}),
    )
    .await;
    assert_eq!(preview["outcome"], "ok", "{preview}");
    let still = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(still["outcome"], "not_found", "{still}");

    // It holds a response, so the mover says what happens to it: nothing
    // private comes along unasked.
    let unasked = op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": id, "toSpaceId": work}),
    )
    .await;
    assert_eq!(unasked["outcome"], "invalid_request", "{unasked}");
    let moved = op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": id, "toSpaceId": work, "collected": "discard"}),
    )
    .await;
    let value = ok(&moved);
    assert_eq!(value["audienceBefore"]["private"], true, "{moved}");
    assert_eq!(value["audience"]["private"], false, "{moved}");
    assert_eq!(value["audience"]["spaceId"], json!(work), "{moved}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        0
    );
    let seen = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(ok(&seen)["artifact"]["spaceId"], json!(work), "{seen}");

    // Brought along when the mover says so.
    let note = op(
        &world,
        "lena",
        "artifact_response_send",
        json!({"artifactId": id, "channel": "responses", "payload": {"note": "from the team"}}),
    )
    .await;
    assert_eq!(note["outcome"], "ok", "{note}");
    // A response is any JSON but null: a rating is a number, a choice a word.
    for payload in [
        json!(4),
        json!("the second one"),
        json!(["a", "b"]),
        json!(true),
    ] {
        let sent = op(
            &world,
            "lena",
            "artifact_response_send",
            json!({"artifactId": id, "channel": "responses", "payload": payload}),
        )
        .await;
        assert_eq!(sent["outcome"], "ok", "{sent}");
    }
    // Someone who may edit artifacts but not read their responses can't
    // move one that holds responses: into her own space she would own it
    // and read them all, and clearing them is not hers to do either.
    let _ = personal_space(&world, "lena").await;
    for collected in ["bring", "discard"] {
        for preview in [true, false] {
            let taken = op(
                &world,
                "lena",
                "artifact_move",
                json!({"artifactId": id, "toSpaceId": "me", "collected": collected,
                       "preview": preview}),
            )
            .await;
            assert_eq!(taken["outcome"], "permission_denied", "{taken}");
            assert!(
                taken["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("read artifact responses")),
                "{taken}"
            );
        }
    }
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        5
    );
    let stayed = op(&world, "owner", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(ok(&stayed)["artifact"]["spaceId"], json!(work), "{stayed}");
    let back = op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": id, "toSpaceId": mine, "collected": "bring"}),
    )
    .await;
    assert_eq!(ok(&back)["audience"]["private"], true, "{back}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        5
    );
    let gone = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
    assert_eq!(gone["outcome"], "not_found", "{gone}");

    // A copy into the project is a new artifact with the design and none
    // of what the original collected; the original stays private.
    let copy = op(
        &world,
        "owner",
        "artifact_duplicate",
        json!({"artifactId": id, "toSpaceId": work, "title": "Notes for the team"}),
    )
    .await;
    let copy_id = artifact_id(&copy);
    assert_ne!(copy_id, id);
    assert_eq!(ok(&copy)["artifact"]["revision"], 1, "{copy}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &copy_id
        )
        .await,
        0
    );
    let theirs = op(
        &world,
        "lena",
        "artifact_get",
        json!({"artifactId": copy_id}),
    )
    .await;
    assert_eq!(theirs["outcome"], "ok", "{theirs}");
    assert_absent(&theirs, &["from the team", "wombatword"]);

    // A member can't move something into a space they can't put things in.
    let lenas = op(
        &world,
        "lena",
        "artifact_move",
        json!({"artifactId": copy_id, "toSpaceId": mine}),
    )
    .await;
    assert_ne!(lenas["outcome"], "ok", "{lenas}");
    // One that holds nothing collected she moves to her own space freely.
    let hers = op(
        &world,
        "lena",
        "artifact_move",
        json!({"artifactId": copy_id, "toSpaceId": "me"}),
    )
    .await;
    assert_eq!(ok(&hers)["audience"]["private"], true, "{hers}");
    world.finish().await;
}

#[tokio::test]
async fn cleanup_archives_expired_scratch_and_removes_only_what_nothing_needs() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_cleanup")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let make = |title: &'static str, retention: &'static str| {
        let world = &world;
        let work = work.clone();
        async move {
            let made = op(
                world,
                "lena",
                "artifact_create",
                json!({"spaceId": work, "title": title, "retention": retention,
                       "template": {"key": "form", "inputs": {
                           "heading": title, "fields": [{"id": "note", "label": "Note"}]}}}),
            )
            .await;
            artifact_id(&made)
        }
    };
    let scratch = make("Scratch", "scratch").await;
    let fresh = make("Fresh scratch", "scratch").await;
    let kept = make("Kept", "kept").await;
    let answered = make("Answered", "kept").await;
    let sent = op(
        &world,
        "lena",
        "artifact_response_send",
        json!({"artifactId": answered, "channel": "responses", "payload": {"note": "keep me"}}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");

    // A scratch past its time is archived, not removed; nothing else is.
    sqlx::query(
        "UPDATE artifacts SET expires_at = now() - interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(&scratch)
    .execute(world.pool())
    .await
    .expect("expire");
    let swept = agent_workspace_server::artifacts::cleanup::sweep(world.pool())
        .await
        .expect("sweep");
    assert_eq!((swept.expired, swept.purged), (1, 0), "{swept:?}");
    let read = op(
        &world,
        "lena",
        "artifact_get",
        json!({"artifactId": scratch}),
    )
    .await;
    assert_eq!(ok(&read)["artifact"]["archivedReason"], "expired", "{read}");
    assert!(
        ok(&read)["artifact"]["restorableUntil"].is_string(),
        "{read}"
    );
    for id in [&fresh, &kept, &answered] {
        let read = op(&world, "lena", "artifact_get", json!({"artifactId": id})).await;
        assert!(ok(&read)["artifact"]["archivedAt"].is_null(), "{read}");
    }

    // Days to last and nothing else said is a temporary one, and a kept one
    // can't be given any.
    let short = op(
        &world,
        "lena",
        "artifact_create",
        json!({"spaceId": work, "title": "Short", "expiresInDays": 2, "files": page("short")}),
    )
    .await;
    assert_eq!(ok(&short)["artifact"]["retention"], "scratch", "{short}");
    assert!(ok(&short)["artifact"]["expiresAt"].is_string(), "{short}");
    let both = op(
        &world,
        "lena",
        "artifact_create",
        json!({"spaceId": work, "title": "Both", "retention": "kept", "expiresInDays": 2,
               "files": page("both")}),
    )
    .await;
    assert_eq!(both["outcome"], "invalid_request", "{both}");

    // It can be brought back, and kept this time.
    let restored = op(
        &world,
        "lena",
        "artifact_restore",
        json!({"artifactId": scratch, "keep": true}),
    )
    .await;
    assert_eq!(ok(&restored)["artifact"]["retention"], "kept", "{restored}");

    // Archived and past the recovery window: removed for good, unless it
    // holds responses, which a cleanup never destroys by itself.
    for id in [&scratch, &answered] {
        let archived = op(
            &world,
            "lena",
            "artifact_archive",
            json!({"artifactId": id}),
        )
        .await;
        assert_eq!(archived["outcome"], "ok", "{archived}");
    }
    sqlx::query("UPDATE artifacts SET purge_after = now() - interval '1 minute' WHERE archived_at IS NOT NULL")
        .execute(world.pool())
        .await
        .expect("past recovery");
    let swept = agent_workspace_server::artifacts::cleanup::sweep(world.pool())
        .await
        .expect("sweep");
    assert_eq!((swept.purged, swept.held), (1, 1), "{swept:?}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifacts WHERE id = $1::uuid",
            &scratch
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_blobs WHERE artifact_id = $1::uuid",
            &scratch
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &answered
        )
        .await,
        1
    );
    // What was held is looked at again later, not on every pass.
    let swept = agent_workspace_server::artifacts::cleanup::sweep(world.pool())
        .await
        .expect("sweep");
    assert_eq!(
        (swept.expired, swept.purged, swept.held),
        (0, 0, 0),
        "{swept:?}"
    );
    world.finish().await;
}

#[tokio::test]
async fn a_design_is_served_only_on_the_content_site_and_only_with_a_pass() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .config("AGENT_WORKSPACE_CONTENT_ORIGIN", CONTENT_ORIGIN)
        .build("awd340_content_site")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let made = op(
        &world,
        "lena",
        "artifact_create",
        json!({"spaceId": work, "title": "Shown", "files": page("wombatword-one")}),
    )
    .await;
    let id = artifact_id(&made);
    let started = op(
        &world,
        "lena",
        "artifact_view_start",
        json!({"artifactId": id}),
    )
    .await;
    let url = ok(&started)["contentUrl"]
        .as_str()
        .expect("content url")
        .to_owned();
    let entry = path_of(&url);
    assert!(entry.ends_with("/index.html"), "{url}");
    let base = entry.trim_end_matches("index.html").to_owned();

    // On the content site, inside a frame, the pass opens the design and
    // the host script; every answer is sandboxed and locked to that site.
    let (status, body, headers) = content_get(&world, CONTENT_HOST, &entry, "iframe").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("wombatword-one"), "{body}");
    let policy = headers["content-security-policy"].as_str().expect("policy");
    for part in [
        "default-src 'none'",
        "sandbox allow-scripts;",
        "connect-src https://content.example.test;",
        "form-action 'none'",
        "frame-src 'none'",
        "base-uri 'none'",
    ] {
        assert!(policy.contains(part), "{part} in {policy}");
    }
    assert!(!policy.contains("allow-same-origin"), "{policy}");
    assert!(
        policy.contains("frame-ancestors http"),
        "only the app frames it: {policy}"
    );
    assert_eq!(headers["x-content-type-options"], "nosniff", "{headers}");
    assert!(headers.get("set-cookie").is_none(), "{headers}");
    let (status, sdk, _) = content_get(
        &world,
        CONTENT_HOST,
        &format!("{base}_aw/host.js"),
        "script",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(sdk.contains("workspace-artifact"), "{sdk}");

    // Opened as a page of its own, it is refused.
    let (status, body, _) = content_get(&world, CONTENT_HOST, &entry, "document").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(!body.contains("wombatword"), "{body}");

    // The app's own address never serves a bundle's file, pass or not, and
    // the content site answers nothing but bundles.
    for host in ["127.0.0.1:3100", "localhost:3100", "workspace.example.test"] {
        let (status, body, _) = content_get(&world, host, &entry, "iframe").await;
        assert_ne!(status, StatusCode::OK, "{host}");
        assert!(!body.contains("wombatword"), "{host}: {body}");
    }
    for path in ["/api/v1/session", "/api/v1/health", "/", "/health/version"] {
        let (status, _, _) = content_get(&world, CONTENT_HOST, path, "empty").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    // A signed-in request to the content site is no more than anyone's.
    let cookie = world
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v2/w/{}/ops/artifact_get", world.organization))
                .header(header::HOST, CONTENT_HOST)
                .header("cookie", &world.owner.browser.cookie)
                .header("x-csrf-token", &world.owner.browser.csrf)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"artifactId": id}).to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(cookie.status(), StatusCode::NOT_FOUND);

    // No pass, a made-up pass or another file's name opens nothing.
    let made_up = format!("/a/{}/index.html", "A".repeat(43));
    for path in [
        made_up.as_str(),
        "/a/short/index.html",
        &format!("{base}nothing.js"),
        &format!("{base}../index.html"),
    ] {
        let (status, body, _) = content_get(&world, CONTENT_HOST, path, "iframe").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(!body.contains("wombatword"), "{path}: {body}");
    }
    // The pass is kept as a digest, never as written.
    let ticket = entry.split('/').nth(2).expect("ticket").to_owned();
    let stored = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifact_view_tickets WHERE encode(digest, 'escape') LIKE '%' || $1 || '%'",
    )
    .bind(&ticket)
    .fetch_one(world.pool())
    .await
    .expect("tickets");
    assert_eq!(stored, 0);

    // A pass is for one design: after a new one is saved it still shows the
    // design it was made for, and a new pass shows the new one.
    let revised = op(
        &world,
        "lena",
        "artifact_update",
        json!({"artifactId": id, "expectedRevision": 1, "files": page("wombatword-two")}),
    )
    .await;
    assert_eq!(ok(&revised)["artifact"]["revision"], 2, "{revised}");
    let (_, body, _) = content_get(&world, CONTENT_HOST, &entry, "iframe").await;
    assert!(
        body.contains("wombatword-one") && !body.contains("wombatword-two"),
        "{body}"
    );
    let second = op(
        &world,
        "lena",
        "artifact_view_start",
        json!({"artifactId": id}),
    )
    .await;
    let second = path_of(ok(&second)["contentUrl"].as_str().expect("content url"));
    let (_, body, _) = content_get(&world, CONTENT_HOST, &second, "iframe").await;
    assert!(body.contains("wombatword-two"), "{body}");

    // A pass that ran out, or whose artifact was archived, opens nothing.
    sqlx::query("UPDATE artifact_view_tickets SET expires_at = now() - interval '1 second' WHERE revision = 1")
        .execute(world.pool())
        .await
        .expect("expire");
    let (status, _, _) = content_get(&world, CONTENT_HOST, &entry, "iframe").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let archived = op(
        &world,
        "lena",
        "artifact_archive",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(archived["outcome"], "ok", "{archived}");
    let (status, body, _) = content_get(&world, CONTENT_HOST, &second, "iframe").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let closed = op(
        &world,
        "lena",
        "artifact_view_start",
        json!({"artifactId": id}),
    )
    .await;
    assert!(ok(&closed)["contentUrl"].is_null(), "{closed}");
    assert_eq!(ok(&closed)["unavailable"], "archived", "{closed}");
    world.finish().await;
}

#[tokio::test]
async fn without_a_content_site_an_artifact_is_read_but_never_shown() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("awd340_no_content_site")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let made = op(
        &world,
        "rook",
        "artifact_create",
        json!({"spaceId": work, "title": "Unshown", "files": page("wombatword-unshown")}),
    )
    .await;
    let id = artifact_id(&made);
    let started = op(
        &world,
        "rook",
        "artifact_view_start",
        json!({"artifactId": id}),
    )
    .await;
    assert!(ok(&started)["contentUrl"].is_null(), "{started}");
    assert_eq!(ok(&started)["unavailable"], "no_content_site", "{started}");
    let listed = op(&world, "rook", "artifact_list", json!({"spaceId": work})).await;
    assert_eq!(ok(&listed)["viewerAvailable"], false, "{listed}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_view_tickets WHERE artifact_id = $1::uuid",
            &id
        )
        .await,
        0
    );
    // Nothing on the app's own address stands in for it.
    for path in [
        format!("/a/{}/index.html", "A".repeat(43)),
        format!("/api/v1/artifacts/{id}/files/index.html"),
    ] {
        let (status, body, _) = content_get(&world, "127.0.0.1:3100", &path, "iframe").await;
        assert_ne!(status, StatusCode::OK, "{path}");
        assert!(!body.contains("wombatword"), "{body}");
    }
    world.finish().await;
}

#[tokio::test]
async fn a_server_refuses_a_content_site_on_the_apps_own_host() {
    use agent_workspace_server::config::AppConfig;
    use std::collections::BTreeMap;
    let values = |content: &str| {
        BTreeMap::from([
            (
                "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
                "postgres://fixture/unused".to_owned(),
            ),
            (
                "AGENT_WORKSPACE_PUBLIC_ORIGIN".to_owned(),
                "https://workspace.example.test".to_owned(),
            ),
            (
                "AGENT_WORKSPACE_CONTENT_ORIGIN".to_owned(),
                content.to_owned(),
            ),
        ])
    };
    for shared in [
        "https://workspace.example.test",
        "https://workspace.example.test:8443",
    ] {
        assert!(AppConfig::from_values(&values(shared)).is_err(), "{shared}");
    }
    let config = AppConfig::from_values(&values(CONTENT_ORIGIN)).expect("its own host");
    assert_eq!(config.content_origin.as_deref(), Some(CONTENT_ORIGIN));
}
