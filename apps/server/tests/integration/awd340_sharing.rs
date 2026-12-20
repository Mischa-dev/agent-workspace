//! AWD-340: a sheet, a whiteboard and an artifact are shared by link, as a
//! page is, and whoever holds a working link can save a copy to their own
//! space. The silent, costly failures: a link that shows more than its one
//! thing (formulas, another sheet, the space), a link made by someone who
//! couldn't change the thing, a link that keeps working after it is
//! revoked, after its thing is kept to chosen people, archived, switched
//! off or moved to another audience, a published artifact that reads the
//! workspace, and a copy taken with a dead link or into another workspace.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};

use super::{
    awd340_artifacts::{CONTENT_HOST, CONTENT_ORIGIN, content_get, page, path_of},
    awd340_doc_move::{budget, id_of, ok, op, personal_space},
    support::{
        app::send,
        world::{Workspace, WorldBuilder},
    },
};

/// Opens a link as `who` (signed in), or as nobody on the public route.
async fn open(world: &Workspace, who: Option<&str>, token: &str) -> (StatusCode, Value) {
    match who {
        Some(who) => {
            let browser = if who == "owner" {
                &world.owner.browser
            } else {
                &world.people[who].browser
            };
            send(
                &world.app,
                browser.request("GET", &format!("/api/v1/shared/{token}"), None, Value::Null),
            )
            .await
        }
        None => {
            send(
                &world.app,
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/public/things/{token}"))
                    .header(header::HOST, "127.0.0.1")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
        }
    }
}

/// A link to the thing, made by `who`: its id and its secret.
async fn link(
    world: &Workspace,
    who: &str,
    kind: &str,
    id: &str,
    public: bool,
) -> (String, String) {
    let made = op(
        world,
        who,
        "thing_link_create",
        json!({"kind": kind, "id": id, "public": public}),
    )
    .await;
    let value = ok(&made);
    (
        value["id"].as_str().expect("link id").to_owned(),
        value["token"].as_str().expect("token").to_owned(),
    )
}

/// Takes `who` out of a space they were put in.
async fn leave(world: &Workspace, who: &str, space: &str) {
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(space)
        .bind(world.people[who].actor)
        .execute(world.pool())
        .await
        .expect("leave the space");
}

async fn board(world: &Workspace, who: &str, space: &str) -> String {
    let made = op(
        world,
        who,
        "whiteboard_create",
        json!({"title": "Sketch", "projectId": space, "operations": [
            {"op": "add", "type": "rectangle", "id": "box", "text": "First idea"},
        ]}),
    )
    .await;
    id_of(&made)
}

async fn artifact(world: &Workspace, who: &str, space: &str, retention: &str) -> String {
    let made = op(
        world,
        who,
        "artifact_create",
        json!({"spaceId": space, "title": "What if", "retention": retention,
               "files": page("wombatword-shared")}),
    )
    .await;
    ok(&made)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned()
}

#[tokio::test]
async fn a_link_opens_one_sheet_board_or_artifact_and_nothing_around_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vera", "viewer")
        .person("mara", "member")
        .config("AGENT_WORKSPACE_CONTENT_ORIGIN", CONTENT_ORIGIN)
        .build("awd340_share_kinds")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    leave(&world, "mara", &work).await;
    let sheet = budget(&world, "owner", &work, "Budget").await;
    let salaries = budget(&world, "owner", &work, "Salaries").await;
    let sketch = board(&world, "owner", &work).await;
    let tool = artifact(&world, "owner", &work, "kept").await;
    let things = [
        ("sheet", sheet.as_str()),
        ("whiteboard", sketch.as_str()),
        ("artifact", tool.as_str()),
    ];

    // Nobody shares what they couldn't change: a viewer is refused, and
    // someone outside the space doesn't learn the thing is there.
    for (kind, id) in things {
        let input = json!({"kind": kind, "id": id});
        let refused = op(&world, "vera", "thing_link_create", input.clone()).await;
        assert_eq!(refused["outcome"], "permission_denied", "{kind}: {refused}");
        let listed = op(&world, "vera", "thing_share_list", input.clone()).await;
        assert_eq!(listed["outcome"], "permission_denied", "{kind}: {listed}");
        let outside = op(&world, "mara", "thing_link_create", input).await;
        assert_ne!(outside["outcome"], "ok", "{kind}: {outside}");
        // Only a page is shared with a named person.
        let named = op(
            &world,
            "owner",
            "thing_share_add",
            json!({"kind": kind, "id": id, "account": world.people["mara"].actor}),
        )
        .await;
        assert_eq!(named["outcome"], "invalid_request", "{kind}: {named}");
    }
    // A scratch artifact expires, so no link is made to it.
    let scratch = artifact(&world, "owner", &work, "scratch").await;
    let refused = op(
        &world,
        "owner",
        "thing_link_create",
        json!({"kind": "artifact", "id": scratch}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");

    for (kind, id) in things {
        // A link for signed-in accounts: Mara, who isn't in the space,
        // reads that one thing; nobody reads it without signing in.
        let (link_id, token) = link(&world, "owner", kind, id, false).await;
        let (status, shown) = open(&world, Some("mara"), &token).await;
        assert_eq!(status, StatusCode::OK, "{kind}: {shown}");
        assert_eq!(shown["kind"], kind, "{shown}");
        assert_eq!(shown["id"], id, "{shown}");
        assert_eq!(
            shown["workspaceId"],
            world.organization.to_string(),
            "a member of the workspace can save a copy: {shown}"
        );
        let text = shown.to_string();
        assert!(!text.contains("Salaries"), "{kind}: {text}");
        assert!(!text.contains(&work), "{kind} names no space: {text}");
        let (status, _) = open(&world, None, &token).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{kind}: not a public link");
        let (status, _) = open(&world, Some("mara"), &format!("{token}x")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{kind}: a wrong token");

        // A public link: anyone reads it, and isn't told the workspace.
        let (public_id, public_token) = link(&world, "owner", kind, id, true).await;
        let (status, shown) = open(&world, None, &public_token).await;
        assert_eq!(status, StatusCode::OK, "{kind}: {shown}");
        assert!(shown.get("workspaceId").is_none(), "{shown}");
        match kind {
            "sheet" => {
                let cells = shown["tabs"][0]["cells"].as_array().expect("cells");
                let at = |row: i64, column: i64| {
                    cells
                        .iter()
                        .find(|cell| cell["row"] == row && cell["column"] == column)
                        .unwrap_or_else(|| panic!("cell {row},{column} in {shown}"))
                };
                assert_eq!(at(2, 1)["text"], "Rent", "{shown}");
                assert_eq!(at(4, 2)["text"], "1280", "the value, not the formula");
                assert_eq!(at(4, 2)["numeric"], true, "{shown}");
                assert!(!shown.to_string().contains("SUM"), "{shown}");
            }
            "whiteboard" => {
                let picture = shown["picture"].as_str().expect("picture");
                assert!(picture.starts_with("<svg"), "{picture}");
                assert!(picture.contains("First idea"), "{picture}");
            }
            _ => {
                // The design opens in the frame from the content site, on
                // a pass that belongs to the link.
                let entry = path_of(shown["frameUrl"].as_str().expect("frame"));
                let (status, body, _) = content_get(&world, CONTENT_HOST, &entry, "iframe").await;
                assert_eq!(status, StatusCode::OK, "{body}");
                assert!(body.contains("wombatword-shared"), "{body}");
                // Revoking the link ends the pass it gave out.
                let revoked = op(
                    &world,
                    "owner",
                    "thing_share_remove",
                    json!({"kind": kind, "id": id, "link": public_id}),
                )
                .await;
                assert_eq!(revoked["outcome"], "ok", "{revoked}");
                let (status, body, _) = content_get(&world, CONTENT_HOST, &entry, "iframe").await;
                assert_ne!(status, StatusCode::OK, "{body}");
                assert!(!body.contains("wombatword"), "{body}");
            }
        }

        // The share list names the links, never their secrets, and a
        // revoked link stops at once.
        let listed = op(
            &world,
            "owner",
            "thing_share_list",
            json!({"kind": kind, "id": id}),
        )
        .await;
        let links = ok(&listed)["links"].as_array().expect("links");
        assert!(links.iter().any(|link| link["id"] == link_id), "{listed}");
        assert!(!listed.to_string().contains(&token), "{listed}");
        for (link, token, who) in [
            (&link_id, &token, Some("mara")),
            (&public_id, &public_token, None),
        ] {
            let revoked = op(
                &world,
                "owner",
                "thing_share_remove",
                json!({"kind": kind, "id": id, "link": link}),
            )
            .await;
            // The artifact's public link was revoked above already.
            assert_ne!(revoked["outcome"], "permission_denied", "{revoked}");
            let (status, _) = open(&world, who, token).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{kind}: revoked");
        }
    }

    // Holding a link made Mara no reader of the space.
    let hidden = op(
        &world,
        "mara",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    let hidden = op(
        &world,
        "mara",
        "sheet_get",
        json!({"projectId": work, "sheet": salaries}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    world.finish().await;
}

#[tokio::test]
async fn a_link_stops_when_its_thing_is_closed_switched_off_archived_or_moved() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .person("lena", "member")
        .person("mara", "member")
        .build("awd340_share_stops")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    leave(&world, "mara", &work).await;
    leave(&world, "mara", &other).await;
    let sheet = budget(&world, "owner", &work, "Budget").await;
    let (_, token) = link(&world, "owner", "sheet", &sheet, true).await;
    let opens = async |token: &str| open(&world, None, token).await.0 == StatusCode::OK;
    assert!(opens(&token).await);

    // Kept to chosen people: the link opens nothing, and none can be made.
    let kept = op(
        &world,
        "owner",
        "doc_access_set",
        json!({"id": sheet, "restricted": true, "people": []}),
    )
    .await;
    assert_eq!(kept["outcome"], "ok", "{kept}");
    assert!(!opens(&token).await, "a restricted sheet");
    let refused = op(
        &world,
        "owner",
        "thing_link_create",
        json!({"kind": "sheet", "id": sheet}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    let opened = op(
        &world,
        "owner",
        "doc_access_set",
        json!({"id": sheet, "restricted": false}),
    )
    .await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    assert!(opens(&token).await, "open to its space again");

    // Sheets switched off where it is: nothing, until it is back on.
    for (on, expected) in [(false, false), (true, true)] {
        let switched = op(
            &world,
            "owner",
            "workspace_update",
            json!({"projectId": work, "inProjectOnly": true, "modules": {"sheets": on}}),
        )
        .await;
        assert_eq!(switched["outcome"], "ok", "{switched}");
        assert_eq!(opens(&token).await, expected, "Sheets on: {on}");
    }

    // Moving it to another space ends the link: the check says so first,
    // and bringing it back doesn't revive it.
    let check = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": other, "preview": true}),
    )
    .await;
    assert_eq!(check["value"]["linksEnded"], 1, "{check}");
    assert!(opens(&token).await, "a check ends nothing");
    let moved = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": other}),
    )
    .await;
    assert_eq!(ok(&moved)["linksEnded"], 1, "{moved}");
    assert!(!opens(&token).await, "moved away");
    let back = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": work}),
    )
    .await;
    assert_eq!(ok(&back)["linksEnded"], 0, "{back}");
    assert!(!opens(&token).await, "a link ended by a move stays ended");

    // Archived: nothing.
    let (_, token) = link(&world, "owner", "sheet", &sheet, true).await;
    assert!(opens(&token).await);
    let archived = op(
        &world,
        "owner",
        "sheet_update",
        json!({"projectId": work, "sheet": sheet, "archived": true}),
    )
    .await;
    assert_eq!(archived["outcome"], "ok", "{archived}");
    assert!(!opens(&token).await, "an archived sheet");

    // A page shared with Mara and by link, moved into its owner's own
    // space: "only you" is true afterwards.
    let page = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Plan", "body": "Step one."}),
    )
    .await;
    let page = id_of(&page);
    let shared = op(
        &world,
        "owner",
        "thing_share_add",
        json!({"kind": "page", "id": page, "account": world.people["mara"].actor}),
    )
    .await;
    assert_eq!(shared["outcome"], "ok", "{shared}");
    let (_, page_token) = link(&world, "owner", "page", &page, true).await;
    let read = op(&world, "mara", "page_get", json!({"pageId": page})).await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let mine = personal_space(&world, "owner").await;
    let check = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": page, "toSpaceId": mine, "preview": true}),
    )
    .await;
    assert_eq!(check["value"]["linksEnded"], 1, "{check}");
    assert_eq!(check["value"]["sharesEnded"], 1, "{check}");
    let moved = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": page, "toSpaceId": mine}),
    )
    .await;
    assert_eq!(ok(&moved)["sharesEnded"], 1, "{moved}");
    assert!(!opens(&page_token).await, "a page in My space");
    let read = op(&world, "mara", "page_get", json!({"pageId": page})).await;
    assert_ne!(read["outcome"], "ok", "only its owner reads it now: {read}");

    // The older page_move ends a page's links too.
    let second = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Notes", "body": "Text."}),
    )
    .await;
    let second = id_of(&second);
    let (_, second_token) = link(&world, "owner", "page", &second, true).await;
    let moved = op(
        &world,
        "owner",
        "page_move",
        json!({"pageId": second, "toSpaceId": other, "expectedVersion": 1}),
    )
    .await;
    assert_eq!(moved["outcome"], "ok", "{moved}");
    assert!(!opens(&second_token).await, "moved by page_move");

    // An artifact's links end with its move as well.
    let tool = artifact(&world, "owner", &work, "kept").await;
    let (_, tool_token) = link(&world, "owner", "artifact", &tool, true).await;
    assert!(opens(&tool_token).await);
    let moved = op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": tool, "toSpaceId": other}),
    )
    .await;
    assert_eq!(ok(&moved)["linksEnded"], 1, "{moved}");
    assert!(!opens(&tool_token).await, "a moved artifact");
    world.finish().await;
}

#[tokio::test]
async fn whoever_holds_a_working_link_saves_a_copy_to_their_own_space() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("mara", "member")
        .agent("rook", "member")
        .build("awd340_share_copy")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    leave(&world, "mara", &work).await;
    let sheet = budget(&world, "owner", &work, "Budget").await;
    // What a link doesn't show stays behind in a copy made from it: how
    // a figure is worked out, a rule, a named range.
    let more = op(
        &world,
        "owner",
        "sheet_update",
        json!({"projectId": work, "sheet": sheet, "cells": [
            {"cell": "C1", "input": "=\"00\"&\"12\""},
            {"cell": "D1", "input": "wombatrate"}, {"cell": "D2", "input": "0.5"},
        ]}),
    )
    .await;
    assert_eq!(more["outcome"], "ok", "{more}");
    let named = op(
        &world,
        "owner",
        "sheet_range_set",
        json!({"sheetId": sheet, "name": "wombatrate", "range": "D2"}),
    )
    .await;
    assert_eq!(named["outcome"], "ok", "{named}");
    let worked = op(
        &world,
        "owner",
        "sheet_update",
        json!({"projectId": work, "sheet": sheet, "cells": [
            {"cell": "C2", "input": "=B2*D2"},
        ]}),
    )
    .await;
    assert_eq!(worked["outcome"], "ok", "{worked}");
    let noted = op(
        &world,
        "owner",
        "comment_create",
        json!({"thing": {"kind": "sheet", "id": sheet}, "text": "Check the rent."}),
    )
    .await;
    assert_eq!(noted["outcome"], "ok", "{noted}");
    let page = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Plan", "body": "Step one."}),
    )
    .await;
    let page = id_of(&page);
    let sketch = board(&world, "owner", &work).await;
    let tool = artifact(&world, "owner", &work, "kept").await;
    let mine = personal_space(&world, "mara").await;

    for (kind, id) in [
        ("sheet", sheet.as_str()),
        ("page", page.as_str()),
        ("whiteboard", sketch.as_str()),
        ("artifact", tool.as_str()),
    ] {
        let (link_id, token) = link(&world, "owner", kind, id, false).await;
        // A wrong secret copies nothing.
        let wrong = op(
            &world,
            "mara",
            "shared_thing_duplicate",
            json!({"token": format!("{token}x"), "toSpaceId": "me"}),
        )
        .await;
        assert_eq!(wrong["outcome"], "not_found", "{kind}: {wrong}");
        // Not into a space she can't put things in.
        let elsewhere = op(
            &world,
            "mara",
            "shared_thing_duplicate",
            json!({"token": token, "toSpaceId": work}),
        )
        .await;
        assert_ne!(elsewhere["outcome"], "ok", "{kind}: {elsewhere}");

        let saved = op(
            &world,
            "mara",
            "shared_thing_duplicate",
            json!({"token": token, "toSpaceId": "me"}),
        )
        .await;
        let copy = ok(&saved);
        assert_eq!(copy["kind"], kind, "{saved}");
        assert_eq!(copy["spaceId"], mine, "{saved}");
        assert_eq!(copy["audience"]["private"], true, "{saved}");
        let copy_id = copy["id"].as_str().expect("copy").to_owned();
        assert_ne!(copy_id, id, "{saved}");
        match kind {
            "sheet" => {
                let read = op(
                    &world,
                    "mara",
                    "sheet_get",
                    json!({"projectId": mine, "sheet": copy_id}),
                )
                .await;
                let text = ok(&read).to_string();
                assert!(text.contains("Rent") && text.contains("1280"), "{text}");
                // Values, never the formulas behind them: the total is a
                // number she can edit, and text that looks like a number
                // stays text.
                let inputs = sqlx::query_as::<_, (i32, i32, String)>(
                    "SELECT row_number, column_number, input FROM sheet_cells \
                     WHERE sheet_id = $1::uuid ORDER BY row_number, column_number",
                )
                .bind(&copy_id)
                .fetch_all(world.pool())
                .await
                .expect("the copy's cells");
                assert!(
                    inputs.iter().all(|(_, _, input)| !input.starts_with('=')),
                    "{inputs:?}"
                );
                let input = |row: i32, column: i32| {
                    inputs
                        .iter()
                        .find(|(r, c, _)| (*r, *c) == (row, column))
                        .map(|(_, _, input)| input.as_str())
                };
                assert_eq!(input(4, 2), Some("1280"), "{inputs:?}");
                assert_eq!(input(1, 3), Some("'0012"), "{inputs:?}");
                assert_eq!(input(2, 3), Some("600"), "{inputs:?}");
                assert_eq!(input(2, 2), Some("1200"), "{inputs:?}");
                let ranges = sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM sheet_named_ranges WHERE sheet_id = $1::uuid",
                )
                .bind(&copy_id)
                .fetch_one(world.pool())
                .await
                .expect("the copy's named ranges");
                assert_eq!(ranges, 0);
                // The copy still works as a sheet: a change recalculates it.
                let changed = op(
                    &world,
                    "mara",
                    "sheet_update",
                    json!({"projectId": mine, "sheet": copy_id, "cells": [
                        {"cell": "E1", "input": "=B4+1"},
                    ]}),
                )
                .await;
                assert_eq!(changed["outcome"], "ok", "{changed}");
                let comments = sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM conversations \
                     WHERE subject_kind = 'sheet' AND subject_id = $1::uuid",
                )
                .bind(&copy_id)
                .fetch_one(world.pool())
                .await
                .expect("count");
                assert_eq!(comments, 0, "the original's comments stay with it");
            }
            "page" => {
                let read = op(&world, "mara", "page_get", json!({"pageId": copy_id})).await;
                assert!(ok(&read).to_string().contains("Step one."), "{read}");
            }
            "whiteboard" => {
                let read = op(
                    &world,
                    "mara",
                    "whiteboard_get",
                    json!({"whiteboardId": copy_id}),
                )
                .await;
                assert!(ok(&read).to_string().contains("First idea"), "{read}");
            }
            _ => {
                let read = op(
                    &world,
                    "mara",
                    "artifact_get",
                    json!({"artifactId": copy_id}),
                )
                .await;
                assert_eq!(ok(&read)["artifact"]["retention"], "kept", "{read}");
            }
        }
        // The owner of the original doesn't find the copy.
        let hidden = match kind {
            "sheet" => {
                op(
                    &world,
                    "owner",
                    "sheet_get",
                    json!({"projectId": mine, "sheet": copy_id}),
                )
                .await
            }
            "page" => op(&world, "owner", "page_get", json!({"pageId": copy_id})).await,
            "whiteboard" => {
                op(
                    &world,
                    "owner",
                    "whiteboard_get",
                    json!({"whiteboardId": copy_id}),
                )
                .await
            }
            _ => {
                op(
                    &world,
                    "owner",
                    "artifact_get",
                    json!({"artifactId": copy_id}),
                )
                .await
            }
        };
        assert_ne!(hidden["outcome"], "ok", "{kind}: {hidden}");

        // An agent saves one to its own space the same way.
        let saved = op(
            &world,
            "rook",
            "shared_thing_duplicate",
            json!({"token": token, "toSpaceId": "me"}),
        )
        .await;
        assert_eq!(ok(&saved)["audience"]["private"], true, "{saved}");

        // A revoked link copies nothing.
        let revoked = op(
            &world,
            "owner",
            "thing_share_remove",
            json!({"kind": kind, "id": id, "link": link_id}),
        )
        .await;
        assert_eq!(revoked["outcome"], "ok", "{revoked}");
        let late = op(
            &world,
            "mara",
            "shared_thing_duplicate",
            json!({"token": token, "toSpaceId": "me"}),
        )
        .await;
        assert_eq!(late["outcome"], "not_found", "{kind}: {late}");
    }
    world.finish().await;
}

#[tokio::test]
async fn a_link_of_another_workspace_is_read_but_never_copied_across() {
    let Some(fixture) = super::support::two_workspaces::two_workspaces("awd340_share_across").await
    else {
        return;
    };
    let (a, b) = (&fixture.a, &fixture.b);
    let (_, made) = b
        .browser
        .op_in(
            &fixture.app,
            b.organization,
            "thing_link_create",
            json!({"kind": "sheet", "id": b.sheet}),
        )
        .await;
    let token = made["token"].as_str().unwrap_or_else(|| panic!("{made}"));
    // A's owner holds the link: it opens the sheet for any signed-in
    // account, without saying which workspace it is in.
    let (status, shown) = send(
        &fixture.app,
        a.browser
            .request("GET", &format!("/api/v1/shared/{token}"), None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shown}");
    assert_eq!(shown["id"], b.sheet.to_string(), "{shown}");
    assert!(shown.get("workspaceId").is_none(), "{shown}");
    // But nothing of B's is copied into A.
    let sheets = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sheets WHERE workspace_id = $1")
            .bind(a.organization)
            .fetch_one(&fixture.pool)
            .await
            .expect("count")
    };
    let before = sheets().await;
    let (_, refused) = a
        .browser
        .op_in(
            &fixture.app,
            a.organization,
            "shared_thing_duplicate",
            json!({"token": token, "toSpaceId": "me"}),
        )
        .await;
    assert_eq!(refused["outcome"], "not_found", "{refused}");
    assert_eq!(sheets().await, before);
    fixture.finish().await;
}

/// An artifact is found in search by its title and summary, only by people
/// who read its space, and not once it is archived or Artifacts is off there.
#[tokio::test]
async fn search_finds_an_artifact_only_for_readers_of_its_space() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .build("awd340_artifact_search")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    leave(&world, "mara", &work).await;
    let made = op(
        &world,
        "lena",
        "artifact_create",
        json!({"spaceId": work, "title": "Quokkaplan pricing", "summary": "Try a numbatprice",
               "retention": "kept", "files": page("hidden-in-the-design")}),
    )
    .await;
    let id = ok(&made)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned();
    let found = async |who: &str, query: &str| {
        let found = op(
            &world,
            who,
            "workspace_search",
            json!({"query": query, "kinds": ["artifacts"]}),
        )
        .await;
        ok(&found)["results"]
            .as_array()
            .expect("results")
            .iter()
            .filter(|hit| hit["kind"] == "artifact")
            .map(|hit| {
                (
                    hit["id"].as_str().unwrap_or_default().to_owned(),
                    hit["url"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };

    // By title and by summary, with the address it opens at.
    let hits = found("lena", "quokkaplan").await;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].0, id);
    assert!(hits[0].1.ends_with(&format!("/artifacts/{id}")), "{hits:?}");
    assert_eq!(found("owner", "numbatprice").await.len(), 1);
    // The design's own text is not searched.
    assert!(found("lena", "hidden-in-the-design").await.is_empty());
    // Someone who can't read the space finds nothing.
    assert!(found("mara", "quokkaplan").await.is_empty());

    // Artifacts off in the space: not found. On again: found.
    for on in [false, true] {
        let set = op(
            &world,
            "owner",
            "workspace_update",
            json!({"projectId": work, "inProjectOnly": true, "modules": {"artifacts": on}}),
        )
        .await;
        assert_eq!(set["outcome"], "ok", "{set}");
        assert_eq!(found("lena", "quokkaplan").await.len(), usize::from(on));
    }

    // Archived: not found.
    let archived = op(
        &world,
        "lena",
        "artifact_archive",
        json!({"artifactId": id}),
    )
    .await;
    assert_eq!(archived["outcome"], "ok", "{archived}");
    assert!(found("lena", "quokkaplan").await.is_empty());
    world.finish().await;
}
