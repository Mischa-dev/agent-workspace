//! AWD-340: a page, sheet or whiteboard moves between spaces (`doc_move`
//! with toSpaceId), such as a draft out of someone's own space into a
//! project, or is copied there (`doc_duplicate`). The silent, costly
//! failures: a private draft read before its owner moves it, a check that
//! moves it, a sheet arriving without its cells, chart or comments, a move
//! into a space the mover can't put things in or where its module is off,
//! an address kept from before the move that now leads nowhere; and for a
//! copy, one that still reads or changes the original, brings the
//! original's comments along, shows a file through the original's access,
//! or opens a restricted document to everyone beside it.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    world::{Workspace, WorldBuilder},
};

/// Calls `name` as `who`: a person through the v2 route, an agent through
/// its MCP tool. Both answer `{outcome, value}`.
pub(super) async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    let key = Uuid::now_v7().to_string();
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
        browser.request("POST", &route, Some(&key), input),
    )
    .await
    .1
}

pub(super) fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["outcome"], "ok", "{answer}");
    &answer["value"]
}

pub(super) fn id_of(answer: &Value) -> String {
    let value = ok(answer);
    value["id"]
        .as_str()
        .or_else(|| value["whiteboard"]["id"].as_str())
        .unwrap_or_else(|| panic!("an id in {answer}"))
        .to_owned()
}

pub(super) async fn personal_space(world: &Workspace, who: &str) -> String {
    let mine = op(world, who, "space_personal_get", json!({})).await;
    ok(&mine)["id"].as_str().expect("personal space").to_owned()
}

/// How many rows of `table` name `sheet` and sit in `space`.
async fn rows_in(world: &Workspace, table: &str, sheet: &str, space: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(&format!(
        "SELECT count(*) FROM {table} WHERE sheet_id = $1::uuid AND project_id = $2::uuid"
    ))
    .bind(sheet)
    .bind(space)
    .fetch_one(world.pool())
    .await
    .expect("count")
}

/// A sheet with a formula, made by `who` in `space`.
pub(super) async fn budget(world: &Workspace, who: &str, space: &str, name: &str) -> String {
    let made = op(
        world,
        who,
        "sheet_create",
        json!({
            "projectId": space,
            "name": name,
            "cells": [
                {"cell": "A1", "input": "Item"}, {"cell": "B1", "input": "Cost"},
                {"cell": "A2", "input": "Rent"}, {"cell": "B2", "input": "1200"},
                {"cell": "A3", "input": "Power"}, {"cell": "B3", "input": "80"},
                {"cell": "B4", "input": "=SUM(B2:B3)"},
            ],
        }),
    )
    .await;
    id_of(&made)
}

fn cell<'a>(read: &'a Value, name: &str) -> &'a Value {
    ok(read)["cells"]
        .as_array()
        .and_then(|cells| cells.iter().find(|cell| cell["cell"] == name))
        .unwrap_or_else(|| panic!("cell {name} in {read}"))
}

#[tokio::test]
async fn a_sheet_leaves_my_space_with_everything_it_holds_and_comes_back() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_sheet_move")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;

    // A draft in the owner's own space: a sheet with a formula, a chart, a
    // named range and a comment. Nobody else reads it there.
    let sheet = budget(&world, "owner", &mine, "Draft budget").await;
    let chart = op(
        &world,
        "owner",
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "Costs", "source": "A1:B3"}),
    )
    .await;
    let chart = ok(&chart)["chartId"].as_str().expect("chart").to_owned();
    let named = op(
        &world,
        "owner",
        "sheet_range_set",
        json!({"sheetId": sheet, "name": "Costs", "range": "B2:B3"}),
    )
    .await;
    assert_eq!(named["outcome"], "ok", "{named}");
    let noted = op(
        &world,
        "owner",
        "comment_create",
        json!({"thing": {"kind": "sheet", "id": sheet}, "text": "Check the rent."}),
    )
    .await;
    assert_eq!(noted["outcome"], "ok", "{noted}");
    let hidden = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": mine, "sheet": sheet}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    let cells = rows_in(&world, "sheet_cells", &sheet, &mine).await;
    assert_eq!(cells, 7);

    // A check says who could open it and who will, and moves nothing.
    let check = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": work, "preview": true}),
    )
    .await;
    assert_eq!(check["outcome"], "ok", "{check}");
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &mine).await, cells);
    let hidden = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");

    // The move: the same sheet, now the project's.
    let before_move = sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>("SELECT now()")
        .fetch_one(world.pool())
        .await
        .expect("now");
    let moved = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": work}),
    )
    .await;
    let value = ok(&moved);
    assert_eq!(value["id"], json!(sheet), "{moved}");
    assert_eq!(value["spaceId"], json!(work), "{moved}");
    assert_eq!(value["audienceBefore"]["private"], true, "{moved}");
    assert_eq!(value["audience"]["private"], false, "{moved}");
    assert_eq!(value["audience"]["spaceId"], json!(work), "{moved}");
    for table in ["sheet_cells", "sheet_tabs", "sheet_revisions"] {
        assert_eq!(
            rows_in(&world, table, &sheet, &mine).await,
            0,
            "{table} left behind"
        );
        assert!(
            rows_in(&world, table, &sheet, &work).await > 0,
            "{table} didn't follow"
        );
    }
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &work).await, cells);
    // Both spaces hear it, so an open tab and each list read again.
    let told = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT count(DISTINCT project_id) FROM {notices} notice \
         WHERE event_type = 'sheet.updated' AND resource_id = $1::uuid \
           AND project_id IN ($2::uuid, $3::uuid) AND created_at >= $4",
        notices = super::support::NOTICES
    ))
    .bind(&sheet)
    .bind(&mine)
    .bind(&work)
    .bind(before_move)
    .fetch_one(world.pool())
    .await
    .expect("events");
    assert_eq!(
        told, 2,
        "the move told the space it left and the one it joined"
    );
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1280.0), "{read}");
    assert_eq!(ok(&read)["namedRanges"][0]["name"], "Costs", "{read}");
    let drawn = op(
        &world,
        "lena",
        "sheet_chart_get",
        json!({"sheetId": sheet, "chartId": chart, "withoutPicture": true}),
    )
    .await;
    assert_eq!(drawn["outcome"], "ok", "{drawn}");
    // Its comments came along, and the project's people can add to them.
    let thread = op(
        &world,
        "lena",
        "comment_list",
        json!({"thing": {"kind": "sheet", "id": sheet}}),
    )
    .await;
    assert_eq!(ok(&thread)["messageCount"], 1, "{thread}");
    assert_eq!(ok(&thread)["spaceId"], json!(work), "{thread}");
    let talk = ok(&thread)["conversationId"]
        .as_str()
        .expect("comments")
        .to_owned();
    let said = op(
        &world,
        "lena",
        "conversation_get",
        json!({"conversationId": talk}),
    )
    .await;
    assert!(ok(&said).to_string().contains("Check the rent."), "{said}");
    let reply = op(
        &world,
        "lena",
        "comment_create",
        json!({"thing": {"kind": "sheet", "id": sheet}, "text": "Rent is right."}),
    )
    .await;
    assert_eq!(reply["outcome"], "ok", "{reply}");
    // It still computes where it is now.
    let changed = op(
        &world,
        "lena",
        "sheet_update",
        json!({"projectId": work, "sheet": sheet, "cells": [{"cell": "B3", "input": "100"}]}),
    )
    .await;
    assert_eq!(changed["outcome"], "ok", "{changed}");
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1300.0), "{read}");
    // The Docs tree of the project lists it; the owner's own no longer does.
    let tree = op(&world, "lena", "doc_list", json!({"spaceId": work})).await;
    assert!(ok(&tree).to_string().contains(&sheet), "{tree}");
    let left = op(&world, "owner", "doc_list", json!({"spaceId": mine})).await;
    assert!(!ok(&left).to_string().contains(&sheet), "{left}");

    // An address kept from before the move says where the sheet is now.
    let old = op(
        &world,
        "owner",
        "sheet_get",
        json!({"projectId": mine, "sheet": sheet}),
    )
    .await;
    assert_eq!(old["outcome"], "not_found", "{old}");
    assert!(old.to_string().contains(&work), "{old}");

    // Back into the owner's own space ("me"): private again, comments and
    // all, and the project's people lose it.
    let back = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": "me"}),
    )
    .await;
    assert_eq!(ok(&back)["audience"]["private"], true, "{back}");
    assert_eq!(ok(&back)["spaceId"], json!(mine), "{back}");
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &mine).await, cells);
    let gone = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_ne!(gone["outcome"], "ok", "{gone}");
    assert!(!gone.to_string().contains(&mine), "{gone}");
    let thread = op(
        &world,
        "lena",
        "comment_list",
        json!({"thing": {"kind": "sheet", "id": sheet}}),
    )
    .await;
    assert_ne!(thread["outcome"], "ok", "{thread}");
    let kept = op(
        &world,
        "owner",
        "comment_list",
        json!({"thing": {"kind": "sheet", "id": sheet}}),
    )
    .await;
    assert_eq!(ok(&kept)["messageCount"], 2, "{kept}");
    assert_eq!(ok(&kept)["spaceId"], json!(mine), "{kept}");
    let said = op(
        &world,
        "lena",
        "conversation_get",
        json!({"conversationId": talk}),
    )
    .await;
    assert_ne!(said["outcome"], "ok", "{said}");
    world.finish().await;
}

#[tokio::test]
async fn a_page_and_a_whiteboard_move_the_same_way() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("scout", "member")
        .build("awd340_page_board_move")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;

    let board = op(
        &world,
        "owner",
        "whiteboard_create",
        json!({"title": "Sketch", "projectId": mine, "operations": [
            {"op": "add", "type": "rectangle", "id": "box", "text": "First idea"},
        ]}),
    )
    .await;
    let board = id_of(&board);
    let page = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": mine, "title": "Plan draft", "body": "Step one."}),
    )
    .await;
    let page = id_of(&page);
    for (name, input) in [
        ("whiteboard_get", json!({"whiteboardId": board})),
        ("page_get", json!({"pageId": page})),
    ] {
        for who in ["lena", "scout"] {
            let hidden = op(&world, who, name, input.clone()).await;
            assert_ne!(hidden["outcome"], "ok", "{who} {name}: {hidden}");
        }
    }

    // Into a folder of the project's tree, named in the same call.
    let folder = op(
        &world,
        "owner",
        "doc_folder_create",
        json!({"spaceId": work, "title": "Drafts"}),
    )
    .await;
    let folder = id_of(&folder);
    let moved = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": board, "toSpaceId": work, "folderId": folder}),
    )
    .await;
    assert_eq!(ok(&moved)["parentId"], json!(folder), "{moved}");
    assert_eq!(ok(&moved)["audience"]["private"], false, "{moved}");
    let seen = op(
        &world,
        "scout",
        "whiteboard_get",
        json!({"whiteboardId": board}),
    )
    .await;
    assert!(ok(&seen).to_string().contains("First idea"), "{seen}");
    let inside = op(
        &world,
        "lena",
        "doc_list",
        json!({"spaceId": work, "folderId": folder}),
    )
    .await;
    assert!(ok(&inside).to_string().contains(&board), "{inside}");

    // A folder of the space it left isn't a place in the one it goes to.
    let own_folder = op(
        &world,
        "owner",
        "doc_folder_create",
        json!({"spaceId": mine, "title": "Mine"}),
    )
    .await;
    let own_folder = id_of(&own_folder);
    let wrong = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": page, "toSpaceId": work, "folderId": own_folder}),
    )
    .await;
    assert_eq!(wrong["outcome"], "invalid_request", "{wrong}");
    // A folder itself stays where it is.
    let whole = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": own_folder, "toSpaceId": work}),
    )
    .await;
    assert_eq!(whole["outcome"], "invalid_request", "{whole}");

    let moved = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": page, "toSpaceId": work}),
    )
    .await;
    assert_eq!(ok(&moved)["spaceId"], json!(work), "{moved}");
    let read = op(&world, "lena", "page_get", json!({"pageId": page})).await;
    assert_eq!(ok(&read)["projectId"], json!(work), "{read}");
    assert!(
        ok(&read)["body"].to_string().contains("Step one."),
        "{read}"
    );

    // An agent with a member's role moves a project's page into its own
    // space, and it is then the agent's alone: "me" is the caller's.
    let taken = op(
        &world,
        "scout",
        "doc_move",
        json!({"id": page, "toSpaceId": "me"}),
    )
    .await;
    assert_eq!(ok(&taken)["audience"]["private"], true, "{taken}");
    assert_ne!(ok(&taken)["spaceId"], json!(mine), "{taken}");
    let lost = op(&world, "lena", "page_get", json!({"pageId": page})).await;
    assert_ne!(lost["outcome"], "ok", "{lost}");
    let kept = op(&world, "scout", "page_get", json!({"pageId": page})).await;
    assert_eq!(kept["outcome"], "ok", "{kept}");
    world.finish().await;
}

#[tokio::test]
async fn a_move_is_refused_where_the_mover_cant_put_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SIDE")
        .person("lena", "member")
        .person("vera", "viewer")
        .build("awd340_move_refusals")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let side = world.project("SIDE").to_owned();
    let mine = personal_space(&world, "owner").await;
    let sheet = budget(&world, "owner", &work, "Budget").await;

    // Someone else's own space isn't a place anyone can put things, and
    // the answer doesn't say it exists.
    let theirs = op(
        &world,
        "lena",
        "doc_move",
        json!({"id": sheet, "toSpaceId": mine}),
    )
    .await;
    assert_eq!(theirs["outcome"], "not_found", "{theirs}");
    // A viewer moves nothing, not even into their own space.
    let viewer = op(
        &world,
        "vera",
        "doc_move",
        json!({"id": sheet, "toSpaceId": "me"}),
    )
    .await;
    assert_eq!(viewer["outcome"], "permission_denied", "{viewer}");
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &work).await, 7);

    // A sheet of the same name is already there.
    let same = budget(&world, "owner", &side, "budget").await;
    let clash = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": side}),
    )
    .await;
    assert_eq!(clash["outcome"], "invalid_request", "{clash}");
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &work).await, 7);
    assert_eq!(rows_in(&world, "sheet_cells", &same, &side).await, 7);

    // Sheets is off where it would go: nothing arrives somewhere it can't
    // be opened.
    let off = op(
        &world,
        "owner",
        "workspace_update",
        json!({"projectId": side, "inProjectOnly": true, "modules": {"sheets": false}}),
    )
    .await;
    assert_eq!(off["outcome"], "ok", "{off}");
    let renamed = op(
        &world,
        "owner",
        "sheet_update",
        json!({"projectId": work, "sheet": sheet, "name": "Budget 2"}),
    )
    .await;
    assert_eq!(renamed["outcome"], "ok", "{renamed}");
    let closed = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": sheet, "toSpaceId": side}),
    )
    .await;
    assert_eq!(closed["outcome"], "invalid_request", "{closed}");
    assert!(closed.to_string().contains("turned off"), "{closed}");
    assert_eq!(rows_in(&world, "sheet_cells", &sheet, &work).await, 7);
    world.finish().await;
}

/// The id after `/files/` in a page's text.
/// A space keeps a hundred active sheets, however a sheet gets there: a
/// move into a full space is refused like a new sheet or a copy would be,
/// and the sheet stays where it was. Past the limit the space's list would
/// silently stop showing its oldest sheets.
#[tokio::test]
async fn a_sheet_isnt_moved_into_a_space_that_is_full_of_sheets() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("FULL")
        .build("awd340_sheet_move_full")
        .await
    else {
        return;
    };
    let (work, full) = (
        world.project("WORK").to_owned(),
        world.project("FULL").to_owned(),
    );
    for number in 1..=100 {
        let made = op(
            &world,
            "owner",
            "sheet_create",
            json!({"projectId": full, "name": format!("Sheet {number}")}),
        )
        .await;
        assert_eq!(made["outcome"], "ok", "{made}");
    }
    let sheet = budget(&world, "owner", &work, "One more").await;
    for preview in [true, false] {
        let moved = op(
            &world,
            "owner",
            "doc_move",
            json!({"id": sheet, "toSpaceId": full, "preview": preview}),
        )
        .await;
        assert_eq!(moved["outcome"], "invalid_request", "{moved}");
        assert!(
            moved["message"]
                .as_str()
                .unwrap_or_default()
                .contains("as many sheets as it can keep"),
            "{moved}"
        );
    }
    let read = op(
        &world,
        "owner",
        "sheet_get",
        json!({"projectId": work, "sheet": sheet}),
    )
    .await;
    assert_eq!(read["outcome"], "ok", "{read}");
}

fn file_in(body: &str) -> String {
    let at = body.find("/files/").expect("a file in the page") + "/files/".len();
    body[at..at + 36].to_owned()
}

#[tokio::test]
async fn a_copied_sheet_is_whole_and_its_own() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_sheet_copy")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;
    let sheet = budget(&world, "owner", &mine, "Draft budget").await;
    for (name, input) in [
        (
            "sheet_chart_set",
            json!({"sheetId": sheet, "title": "Costs", "source": "A1:B3"}),
        ),
        (
            "sheet_range_set",
            json!({"sheetId": sheet, "name": "Costs", "range": "B2:B3"}),
        ),
        (
            "comment_create",
            json!({"thing": {"kind": "sheet", "id": sheet}, "text": "Private note."}),
        ),
    ] {
        let done = op(&world, "owner", name, input).await;
        assert_eq!(done["outcome"], "ok", "{name}: {done}");
    }
    let sheets_in = async |space: &str| {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM sheets WHERE project_id = $1::uuid")
            .bind(space)
            .fetch_one(world.pool())
            .await
            .expect("count")
    };

    // A check says who will be able to open the copy, and makes nothing.
    let check = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": sheet, "toSpaceId": work, "preview": true}),
    )
    .await;
    assert_eq!(check["outcome"], "ok", "{check}");
    assert_eq!(sheets_in(&work).await, 0);

    let copied = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": sheet, "toSpaceId": work}),
    )
    .await;
    let value = ok(&copied);
    let copy = value["id"].as_str().expect("copy").to_owned();
    assert_ne!(copy, sheet, "{copied}");
    assert_eq!(value["kind"], "sheet", "{copied}");
    assert_eq!(value["title"], "Draft budget", "{copied}");
    assert_eq!(value["spaceId"], json!(work), "{copied}");
    assert_eq!(value["copiedFromId"], json!(sheet), "{copied}");
    assert_eq!(value["audience"]["private"], false, "{copied}");
    assert_eq!(value["restricted"], false, "{copied}");

    // The project's people read the copy whole: values, the formula, the
    // named range and the chart, which reads the copy.
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": copy}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1280.0), "{read}");
    assert_eq!(ok(&read)["namedRanges"][0]["name"], "Costs", "{read}");
    assert_eq!(rows_in(&world, "sheet_cells", &copy, &work).await, 7);
    let chart = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM sheet_charts WHERE sheet_id = $1::uuid AND space_id = $2::uuid",
    )
    .bind(&copy)
    .bind(&work)
    .fetch_one(world.pool())
    .await
    .expect("the copy's chart");
    let drawn = op(
        &world,
        "lena",
        "sheet_chart_get",
        json!({"sheetId": copy, "chartId": chart, "withoutPicture": true}),
    )
    .await;
    assert_eq!(drawn["outcome"], "ok", "{drawn}");
    // It lists in the project's tree, with a history that starts here.
    let tree = op(&world, "lena", "doc_list", json!({"spaceId": work})).await;
    assert!(ok(&tree).to_string().contains(&copy), "{tree}");
    assert_eq!(rows_in(&world, "sheet_revisions", &copy, &work).await, 1);

    // None of the original's comments came along, and the original is as
    // private as it was.
    let thread = op(
        &world,
        "lena",
        "comment_list",
        json!({"thing": {"kind": "sheet", "id": copy}}),
    )
    .await;
    assert!(!thread.to_string().contains("Private note."), "{thread}");
    assert_eq!(
        ok(&thread)["messageCount"].as_i64().unwrap_or(0),
        0,
        "{thread}"
    );
    let hidden = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": mine, "sheet": sheet}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");

    // A change to the copy leaves the original, and the other way round.
    let changed = op(
        &world,
        "lena",
        "sheet_update",
        json!({"projectId": work, "sheet": copy, "cells": [{"cell": "B3", "input": "100"}]}),
    )
    .await;
    assert_eq!(changed["outcome"], "ok", "{changed}");
    let original = op(
        &world,
        "owner",
        "sheet_get",
        json!({"projectId": mine, "sheet": sheet}),
    )
    .await;
    assert_eq!(
        cell(&original, "B4")["value"].as_f64(),
        Some(1280.0),
        "{original}"
    );
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": work, "sheet": copy}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1300.0), "{read}");

    // In the same space it is "Copy of …", numbered the second time; a
    // second copy into the project is numbered too.
    for expected in ["Copy of Draft budget", "Copy of Draft budget (2)"] {
        let again = op(&world, "owner", "doc_duplicate", json!({"id": sheet})).await;
        assert_eq!(ok(&again)["title"], expected, "{again}");
        assert_eq!(ok(&again)["spaceId"], json!(mine), "{again}");
        assert_eq!(ok(&again)["audience"]["private"], true, "{again}");
    }
    let second = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": sheet, "toSpaceId": work}),
    )
    .await;
    assert_eq!(ok(&second)["title"], "Draft budget (2)", "{second}");
    world.finish().await;
}

#[tokio::test]
async fn a_copied_page_has_its_own_files_and_a_board_its_drawing() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("scout", "member")
        .build("awd340_page_board_copy")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let mine = personal_space(&world, "owner").await;

    // A private page that keeps a file and shows it.
    let page = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": mine, "title": "Plan draft", "body": "Step one."}),
    )
    .await;
    let page = id_of(&page);
    let kept = op(
        &world,
        "owner",
        "page_file_upload",
        json!({"pageId": page, "name": "figures.txt", "text": "Rent 1200"}),
    )
    .await;
    let old_file = ok(&kept)["fileId"].as_str().expect("file").to_owned();
    let embed = ok(&kept)["embed"].as_str().expect("embed").to_owned();
    let read = op(&world, "owner", "page_get", json!({"pageId": page})).await;
    let version = ok(&read)["version"].as_i64().expect("version");
    let written = op(
        &world,
        "owner",
        "page_update",
        json!({"pageId": page, "expectedVersion": version,
               "body": format!("Step one.\n\n{embed}\n")}),
    )
    .await;
    assert_eq!(written["outcome"], "ok", "{written}");
    let noted = op(
        &world,
        "owner",
        "comment_create",
        json!({"thing": {"kind": "page", "id": page}, "text": "Private note."}),
    )
    .await;
    assert_eq!(noted["outcome"], "ok", "{noted}");

    let copied = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": page, "toSpaceId": work, "title": "Plan"}),
    )
    .await;
    let copy = ok(&copied)["id"].as_str().expect("copy").to_owned();
    assert_ne!(copy, page);
    assert_eq!(ok(&copied)["title"], "Plan", "{copied}");

    // The project reads the copy and the file it shows, which is the
    // copy's own: the original's file stays the owner's alone.
    let read = op(&world, "lena", "page_get", json!({"pageId": copy})).await;
    let body = ok(&read)["body"].as_str().expect("body").to_owned();
    assert!(body.contains("Step one."), "{read}");
    assert_eq!(ok(&read)["projectId"], json!(work), "{read}");
    let new_file = file_in(&body);
    assert_ne!(new_file, old_file, "{body}");
    assert!(!body.contains(&old_file), "{body}");
    for who in ["lena", "scout"] {
        let file = op(&world, who, "file_get", json!({"fileId": new_file})).await;
        assert!(ok(&file).to_string().contains("Rent 1200"), "{who}: {file}");
        let theirs = op(&world, who, "file_get", json!({"fileId": old_file})).await;
        assert_ne!(theirs["outcome"], "ok", "{who}: {theirs}");
        let original = op(&world, who, "page_get", json!({"pageId": page})).await;
        assert_ne!(original["outcome"], "ok", "{who}: {original}");
    }
    let thread = op(
        &world,
        "lena",
        "comment_list",
        json!({"thing": {"kind": "page", "id": copy}}),
    )
    .await;
    assert_eq!(
        ok(&thread)["messageCount"].as_i64().unwrap_or(0),
        0,
        "{thread}"
    );
    // The owner's page still shows its own file.
    let original = op(&world, "owner", "page_get", json!({"pageId": page})).await;
    assert!(
        ok(&original)["body"].to_string().contains(&old_file),
        "{original}"
    );
    let file = op(&world, "owner", "file_get", json!({"fileId": old_file})).await;
    assert_eq!(file["outcome"], "ok", "{file}");

    // A board: an agent with a member's role copies a project's board into
    // its own space ("me" is the caller's), and the copy is its alone.
    let board = op(
        &world,
        "owner",
        "whiteboard_create",
        json!({"title": "Sketch", "projectId": work, "operations": [
            {"op": "add", "type": "rectangle", "id": "box", "text": "First idea"},
        ]}),
    )
    .await;
    let board = id_of(&board);
    let taken = op(
        &world,
        "scout",
        "doc_duplicate",
        json!({"id": board, "toSpaceId": "me"}),
    )
    .await;
    let own = ok(&taken)["id"].as_str().expect("copy").to_owned();
    assert_eq!(ok(&taken)["audience"]["private"], true, "{taken}");
    assert_ne!(ok(&taken)["spaceId"], json!(mine), "{taken}");
    assert_eq!(ok(&taken)["title"], "Sketch", "{taken}");
    let seen = op(
        &world,
        "scout",
        "whiteboard_get",
        json!({"whiteboardId": own}),
    )
    .await;
    assert!(ok(&seen).to_string().contains("First idea"), "{seen}");
    for who in ["owner", "lena"] {
        let hidden = op(&world, who, "whiteboard_get", json!({"whiteboardId": own})).await;
        assert_ne!(hidden["outcome"], "ok", "{who}: {hidden}");
    }
    let still = op(
        &world,
        "lena",
        "whiteboard_get",
        json!({"whiteboardId": board}),
    )
    .await;
    assert!(ok(&still).to_string().contains("First idea"), "{still}");
    world.finish().await;
}

#[tokio::test]
async fn a_copy_is_refused_where_the_copier_cant_put_it_and_keeps_a_restriction() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SIDE")
        .person("lena", "member")
        .person("vera", "viewer")
        .build("awd340_copy_refusals")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let side = world.project("SIDE").to_owned();
    let mine = personal_space(&world, "owner").await;
    let private = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": mine, "title": "Private", "body": "Mine."}),
    )
    .await;
    let private = id_of(&private);
    let page = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Plan", "body": "Shared."}),
    )
    .await;
    let page = id_of(&page);
    let pages = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM project_pages WHERE body = 'Shared.'")
            .fetch_one(world.pool())
            .await
            .expect("count")
    };

    // What someone can't open can't be copied, and the answer doesn't say
    // it exists.
    let theirs = op(
        &world,
        "lena",
        "doc_duplicate",
        json!({"id": private, "toSpaceId": work}),
    )
    .await;
    assert_eq!(theirs["outcome"], "not_found", "{theirs}");
    // Nor into someone else's own space.
    let into = op(
        &world,
        "lena",
        "doc_duplicate",
        json!({"id": page, "toSpaceId": mine}),
    )
    .await;
    assert_eq!(into["outcome"], "not_found", "{into}");
    // A viewer makes nothing in the project, but takes a copy of what they
    // can read into their own space.
    let viewer = op(&world, "vera", "doc_duplicate", json!({"id": page})).await;
    assert_eq!(viewer["outcome"], "permission_denied", "{viewer}");
    assert_eq!(pages().await, 1);
    let own = op(
        &world,
        "vera",
        "doc_duplicate",
        json!({"id": page, "toSpaceId": "me"}),
    )
    .await;
    assert_eq!(ok(&own)["audience"]["private"], true, "{own}");
    assert_eq!(pages().await, 2);
    // A folder of another space isn't a place in the one the copy goes to,
    // and a folder isn't copied whole.
    let folder = op(
        &world,
        "owner",
        "doc_folder_create",
        json!({"spaceId": work, "title": "Drafts"}),
    )
    .await;
    let folder = id_of(&folder);
    let wrong = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": page, "toSpaceId": side, "folderId": folder}),
    )
    .await;
    assert_eq!(wrong["outcome"], "invalid_request", "{wrong}");
    let whole = op(&world, "owner", "doc_duplicate", json!({"id": folder})).await;
    assert_eq!(whole["outcome"], "invalid_request", "{whole}");
    assert_eq!(pages().await, 2);

    // Pages is off where it would go.
    let off = op(
        &world,
        "owner",
        "workspace_update",
        json!({"projectId": side, "inProjectOnly": true, "modules": {"pages": false}}),
    )
    .await;
    assert_eq!(off["outcome"], "ok", "{off}");
    let closed = op(
        &world,
        "owner",
        "doc_duplicate",
        json!({"id": page, "toSpaceId": side}),
    )
    .await;
    assert_eq!(closed["outcome"], "invalid_request", "{closed}");
    assert!(closed.to_string().contains("turned off"), "{closed}");
    assert_eq!(pages().await, 2);

    // A page kept to its owner: a copy made beside it is the copier's
    // alone, not everyone's in the project.
    let kept = op(
        &world,
        "owner",
        "doc_access_set",
        json!({"id": page, "restricted": true, "people": []}),
    )
    .await;
    assert_eq!(kept["outcome"], "ok", "{kept}");
    let beside = op(&world, "owner", "doc_duplicate", json!({"id": page})).await;
    assert_eq!(ok(&beside)["restricted"], true, "{beside}");
    assert_eq!(ok(&beside)["title"], "Copy of Plan", "{beside}");
    let copy = ok(&beside)["id"].as_str().expect("copy").to_owned();
    let hidden = op(&world, "lena", "page_get", json!({"pageId": copy})).await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    let tree = op(&world, "lena", "doc_list", json!({"spaceId": work})).await;
    assert!(!ok(&tree).to_string().contains(&copy), "{tree}");
    let mine_still = op(&world, "owner", "page_get", json!({"pageId": copy})).await;
    assert!(
        ok(&mine_still)["body"].to_string().contains("Shared."),
        "{mine_still}"
    );
    // In a restricted folder, a copy stays in the folder.
    let closed_folder = op(
        &world,
        "owner",
        "doc_access_set",
        json!({"id": folder, "restricted": true, "people": []}),
    )
    .await;
    assert_eq!(closed_folder["outcome"], "ok", "{closed_folder}");
    let board = op(
        &world,
        "owner",
        "whiteboard_create",
        json!({"title": "Sketch", "projectId": work}),
    )
    .await;
    let board = id_of(&board);
    let placed = op(
        &world,
        "owner",
        "doc_move",
        json!({"id": board, "folderId": folder}),
    )
    .await;
    assert_eq!(placed["outcome"], "ok", "{placed}");
    let inside = op(&world, "owner", "doc_duplicate", json!({"id": board})).await;
    assert_eq!(ok(&inside)["parentId"], json!(folder), "{inside}");
    assert_eq!(ok(&inside)["restricted"], true, "{inside}");
    let copy = ok(&inside)["id"].as_str().expect("copy").to_owned();
    let hidden = op(
        &world,
        "lena",
        "whiteboard_get",
        json!({"whiteboardId": copy}),
    )
    .await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    world.finish().await;
}

#[tokio::test]
async fn a_message_from_a_dm_becomes_a_page_only_its_maker_reads() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .dm("lena", "mara")
        .build("awd340_dm_page")
        .await
    else {
        return;
    };
    let talk = world.conversations["lena+mara"].clone();
    let said = op(
        &world,
        "mara",
        "message_send",
        json!({"conversationId": talk, "text": "The supplier quoted 4200."}),
    )
    .await;
    let message = ok(&said)["messageId"]
        .as_str()
        .or_else(|| ok(&said)["message"]["id"].as_str())
        .unwrap_or_else(|| panic!("a message id in {said}"))
        .to_owned();

    // Lena keeps it as a page in her own space ("me"): no project is named.
    let made = op(
        &world,
        "lena",
        "page_make",
        json!({"spaceId": "me", "messages": [message], "title": "Supplier quote"}),
    )
    .await;
    let page = id_of(&made);
    let mine = personal_space(&world, "lena").await;
    assert_eq!(ok(&made)["spaceId"], json!(mine), "{made}");
    let read = op(&world, "lena", "page_get", json!({"pageId": page})).await;
    assert!(
        ok(&read)["body"]
            .to_string()
            .contains("The supplier quoted 4200."),
        "{read}"
    );
    // Not the person who wrote the message, nor the workspace's owner.
    for who in ["mara", "owner"] {
        let hidden = op(&world, who, "page_get", json!({"pageId": page})).await;
        assert_ne!(hidden["outcome"], "ok", "{who}: {hidden}");
    }
    // Someone who isn't in the conversation can't make a page of it.
    let stranger = op(
        &world,
        "owner",
        "page_make",
        json!({"spaceId": "me", "messages": [message]}),
    )
    .await;
    assert_ne!(stranger["outcome"], "ok", "{stranger}");
    world.finish().await;
}
