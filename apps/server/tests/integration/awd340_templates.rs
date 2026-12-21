//! AWD-340: the template library (`thing_template_list`, `thing_template_save`,
//! `thing_from_template`). The silent, costly failures: a template that
//! carries something its library's readers couldn't open (an embed, a card
//! or a binding of a thing in another space, a page's other files, the
//! original's comments), one that loses what makes it worth keeping (a
//! sheet's formulas, a board's frames, a page's pictures), a template used
//! by someone who doesn't read its library, a template that lets a role
//! make what it otherwise couldn't, and a thing that changes when the
//! template it came from does.

use serde_json::{Value, json};

use super::{
    awd340_artifacts::{CONTENT_ORIGIN, page},
    awd340_doc_move::{budget, id_of, ok, op, personal_space},
    support::world::{Workspace, WorldBuilder},
};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

async fn leave(world: &Workspace, who: &str, space: &str) {
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(space)
        .bind(world.people[who].actor)
        .execute(world.pool())
        .await
        .expect("leave the space");
}

async fn count(world: &Workspace, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(id)
        .fetch_one(world.pool())
        .await
        .expect("count")
}

/// How many comments `who` reads on a thing.
async fn comments_on(world: &Workspace, who: &str, kind: &str, id: &str) -> i64 {
    let thread = op(
        world,
        who,
        "comment_list",
        json!({"thing": {"kind": kind, "id": id}}),
    )
    .await;
    assert!(!thread.to_string().contains("numbatword"), "{thread}");
    ok(&thread)["messageCount"].as_i64().unwrap_or(0)
}

async fn save(world: &Workspace, who: &str, kind: &str, id: &str, to: Option<&str>) -> Value {
    let mut input = json!({"kind": kind, "id": id});
    if let Some(to) = to {
        input["toSpaceId"] = json!(to);
    }
    op(world, who, "thing_template_save", input).await
}

async fn start(world: &Workspace, who: &str, kind: &str, template: &str, to: &str) -> Value {
    op(
        world,
        who,
        "thing_from_template",
        json!({"kind": kind, "templateId": template, "toSpaceId": to}),
    )
    .await
}

async fn listed(world: &Workspace, who: &str, space: &str) -> Value {
    let list = op(world, who, "thing_template_list", json!({"spaceId": space})).await;
    ok(&list).clone()
}

fn entry<'a>(list: &'a Value, id: &str) -> Option<&'a Value> {
    list["templates"]
        .as_array()
        .and_then(|templates| templates.iter().find(|template| template["id"] == id))
}

fn cell<'a>(read: &'a Value, name: &str) -> &'a Value {
    ok(read)["cells"]
        .as_array()
        .and_then(|cells| cells.iter().find(|cell| cell["cell"] == name))
        .unwrap_or_else(|| panic!("cell {name} in {read}"))
}

async fn body_of(world: &Workspace, who: &str, page: &str) -> String {
    let read = op(world, who, "page_get", json!({"pageId": page})).await;
    ok(&read)["body"].as_str().expect("body").to_owned()
}

async fn cards_of(world: &Workspace, who: &str, board: &str) -> Vec<String> {
    let read = op(world, who, "whiteboard_get", json!({"whiteboardId": board})).await;
    ok(&read)["elements"]
        .as_array()
        .expect("elements")
        .iter()
        .filter_map(|element| element["card"]["id"].as_str())
        .map(str::to_owned)
        .collect()
}

/// What the owner has in WORK and in their own space, each holding
/// something of the other place.
struct Made {
    sheet: String,
    plan: String,
    private: String,
    board: String,
    artifact: String,
}

async fn made(world: &Workspace, work: &str, mine: &str) -> Made {
    let sheet = budget(world, "owner", work, "Budget").await;
    let chart = op(
        world,
        "owner",
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "Costs", "source": "A1:B3"}),
    )
    .await;
    let chart = ok(&chart)["chartId"].as_str().expect("chart").to_owned();
    let noted = op(
        world,
        "owner",
        "comment_create",
        json!({"thing": {"kind": "sheet", "id": sheet}, "text": "numbatword on the sheet"}),
    )
    .await;
    assert_eq!(noted["outcome"], "ok", "{noted}");

    // A page only its owner opens, in their own space.
    let private = op(
        world,
        "owner",
        "page_create",
        json!({"projectId": mine, "title": "Salary notes", "body": "quollword private.\n"}),
    )
    .await;
    let private = id_of(&private);

    // The plan shows a picture, keeps another file, shows the sheet's chart
    // (same space) and the private page (another space).
    let plan = op(
        world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Launch plan", "body": "Step one."}),
    )
    .await;
    let plan = id_of(&plan);
    let mut embeds = Vec::new();
    for (name, input) in [
        ("seating.png", json!({"dataBase64": PNG})),
        ("costs.txt", json!({"text": "bilbyword in a file"})),
    ] {
        let mut input = input;
        input["pageId"] = json!(plan);
        input["name"] = json!(name);
        let kept = op(world, "owner", "page_file_upload", input).await;
        embeds.push(ok(&kept)["embed"].as_str().expect("embed").to_owned());
    }
    let organization = world.organization;
    let read = op(world, "owner", "page_get", json!({"pageId": plan})).await;
    let version = ok(&read)["version"].as_i64().expect("version");
    let body = format!(
        "# Plan for {{{{project}}}}\n\nStep one.\n\n{picture}\n\n\
         [Budget · Costs](/w/{organization}/s/{work}/sheets/{sheet}?chart={chart} \"embed\")\n\n\
         [Salary notes](/w/{organization}/s/{mine}/pages/{private} \"embed\")\n\nThe end.\n",
        picture = embeds[0],
    );
    let written = op(
        world,
        "owner",
        "page_update",
        json!({"pageId": plan, "expectedVersion": version, "body": body}),
    )
    .await;
    assert_eq!(written["outcome"], "ok", "{written}");
    let noted = op(
        world,
        "owner",
        "comment_create",
        json!({"thing": {"kind": "page", "id": plan}, "text": "numbatword on the page"}),
    )
    .await;
    assert_eq!(noted["outcome"], "ok", "{noted}");

    // A board with a frame, a card of the plan and a card of the private
    // page.
    let board = op(
        world,
        "owner",
        "whiteboard_create",
        json!({"title": "Workshop", "projectId": work, "operations": [
            {"op": "add", "type": "frame", "id": "now", "name": "Now"},
            {"op": "add", "type": "rectangle", "id": "box", "text": "First idea", "x": 40, "y": 40},
            {"op": "add", "type": "card", "id": "plan-card", "x": 0, "y": 700,
             "card": {"kind": "page", "id": plan}},
            {"op": "add", "type": "card", "id": "private-card", "x": 300, "y": 700,
             "card": {"kind": "page", "id": private}},
        ]}),
    )
    .await;
    let board = id_of(&board);

    // An artifact that reads the sheet.
    let artifact = op(
        world,
        "owner",
        "artifact_create",
        json!({"spaceId": work, "title": "What if", "retention": "kept",
               "files": page("wombatword-design"),
               "manifest": {"bindings": [{"name": "numbers",
                   "source": {"kind": "sheet_range", "sheetId": sheet, "range": "A1:B3"}}]}}),
    )
    .await;
    let artifact = ok(&artifact)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned();
    Made {
        sheet,
        plan,
        private,
        board,
        artifact,
    }
}

#[tokio::test]
async fn a_template_keeps_the_structure_and_leaves_what_belongs_elsewhere() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .person("lena", "member")
        .config("AGENT_WORKSPACE_CONTENT_ORIGIN", CONTENT_ORIGIN)
        .build("awd340_template_copies")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    let mine = personal_space(&world, "owner").await;
    let things = made(&world, &work, &mine).await;

    // The page, saved beside the original: the embed of the private page
    // and the other file stay behind; the chart of a sheet in the same
    // space and the picture come along, and the placeholder is kept for
    // whoever starts from it.
    let saved = save(&world, "owner", "page", &things.plan, None).await;
    let page_template = id_of(&saved);
    let saved = ok(&saved);
    assert_eq!(saved["title"], "Launch plan template", "{saved}");
    assert_eq!(saved["library"], "space", "{saved}");
    assert_eq!(saved["spaceId"], work.as_str(), "{saved}");
    assert_eq!(saved["leftOut"]["outsideThings"], 1, "{saved}");
    assert_eq!(saved["leftOut"]["files"], 1, "{saved}");
    let body = body_of(&world, "lena", &page_template).await;
    assert!(body.contains("{{project}}"), "{body}");
    assert!(body.contains(&things.sheet), "{body}");
    assert!(!body.contains(&things.private), "{body}");
    assert!(!body.contains("Salary"), "{body}");
    assert!(body.contains("seating.png"), "{body}");
    assert!(body.contains("The end."), "{body}");
    assert_eq!(comments_on(&world, "lena", "page", &page_template).await, 0);
    // The original is as it was.
    let original = body_of(&world, "owner", &things.plan).await;
    assert!(original.contains(&things.private), "{original}");

    // The sheet goes to the workspace's library with its formula, and
    // without its comment.
    let list = listed(&world, "owner", &work).await;
    let everyone = list["libraries"]
        .as_array()
        .and_then(|places| places.iter().find(|place| place["library"] == "workspace"))
        .unwrap_or_else(|| panic!("the workspace's library in {list}"))["spaceId"]
        .as_str()
        .expect("space")
        .to_owned();
    let saved = save(&world, "owner", "sheet", &things.sheet, Some(&everyone)).await;
    let sheet_template = id_of(&saved);
    assert_eq!(ok(&saved)["library"], "workspace", "{saved}");
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": everyone, "sheet": sheet_template}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["formula"], "=SUM(B2:B3)", "{read}");
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1280.0), "{read}");
    assert_eq!(
        comments_on(&world, "lena", "sheet", &sheet_template).await,
        0
    );
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM sheet_charts WHERE sheet_id = $1::uuid",
            &sheet_template
        )
        .await,
        1
    );

    // The board goes to the owner's own library: the card of the private
    // page is at home there, the card of the plan is not.
    let saved = save(&world, "owner", "whiteboard", &things.board, Some("me")).await;
    let board_template = id_of(&saved);
    assert_eq!(ok(&saved)["library"], "personal", "{saved}");
    assert_eq!(ok(&saved)["leftOut"]["outsideThings"], 1, "{saved}");
    assert_eq!(
        cards_of(&world, "owner", &board_template).await,
        vec![things.private.clone()]
    );

    // The artifact, saved beside its sheet, keeps reading it.
    let saved = save(&world, "owner", "artifact", &things.artifact, None).await;
    let artifact_template = id_of(&saved);
    assert_eq!(ok(&saved)["leftOut"]["bindings"], json!([]), "{saved}");

    // A template is in no list of the things themselves, and in the
    // library of whoever reads its space.
    for (name, input) in [
        ("doc_list", json!({"spaceId": work})),
        ("doc_list", json!({"spaceId": everyone})),
        ("sheet_list", json!({"projectId": everyone})),
        ("artifact_list", json!({"spaceId": work})),
    ] {
        let read = op(&world, "owner", name, input).await;
        let text = ok(&read).to_string();
        for template in [&page_template, &sheet_template, &artifact_template] {
            assert!(!text.contains(template.as_str()), "{name}: {read}");
        }
    }
    let list = listed(&world, "lena", &other).await;
    assert!(entry(&list, &page_template).is_none(), "{list}");
    assert_eq!(
        entry(&list, &sheet_template).map(|entry| &entry["library"]),
        Some(&json!("workspace")),
        "{list}"
    );
    assert!(entry(&list, &board_template).is_none(), "{list}");
    let list = listed(&world, "lena", &work).await;
    let found = entry(&list, &page_template).unwrap_or_else(|| panic!("{list}"));
    assert_eq!(found["usable"], true, "{list}");
    assert_eq!(found["startWith"], "thing_from_template", "{list}");
    assert!(
        list["templates"]
            .as_array()
            .is_some_and(|all| all.iter().any(|one| one["library"] == "built_in"
                && one["kind"] == "artifact"
                && one["startWith"] == "artifact_create"
                && one["inputs"].is_object())),
        "{list}"
    );
    // Words narrow it, and a kind does.
    let narrowed = op(
        &world,
        "lena",
        "thing_template_list",
        json!({"spaceId": work, "kind": "page", "query": "launch"}),
    )
    .await;
    let narrowed = ok(&narrowed)["templates"].as_array().expect("templates");
    assert_eq!(narrowed.len(), 1, "{narrowed:?}");

    // A template isn't saved from a template.
    let twice = save(&world, "owner", "sheet", &sheet_template, None).await;
    assert_eq!(twice["outcome"], "not_found", "{twice}");

    // Started in another project, the page loses the chart of the sheet
    // that isn't there and names the project it is in.
    let begun = start(&world, "lena", "page", &page_template, &other).await;
    let page_made = id_of(&begun);
    assert_eq!(ok(&begun)["leftOut"]["outsideThings"], 1, "{begun}");
    assert_eq!(ok(&begun)["title"], "Launch plan template", "{begun}");
    let body = body_of(&world, "lena", &page_made).await;
    assert!(!body.contains("{{project}}"), "{body}");
    assert!(!body.contains(&things.sheet), "{body}");
    assert!(body.contains("seating.png"), "{body}");
    // Its picture is its own file, not the template's.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM files WHERE thing_kind = 'page' AND thing_id = $1::uuid",
            &page_made
        )
        .await,
        1
    );
    // A template's own title has its blanks filled in as its text has; a
    // title someone typed is taken as typed.
    let dated = op(
        &world,
        "owner",
        "thing_template_save",
        json!({"kind": "page", "id": things.plan, "title": "Notes {{date}} for {{project}}"}),
    )
    .await;
    let dated = id_of(&dated);
    let begun = start(&world, "lena", "page", &dated, &other).await;
    let title = ok(&begun)["title"].as_str().expect("title").to_owned();
    assert!(title.starts_with("Notes 20"), "{begun}");
    assert!(!title.contains("{{"), "{begun}");
    let typed = op(
        &world,
        "lena",
        "thing_from_template",
        json!({"kind": "page", "templateId": dated, "toSpaceId": other, "title": "Kept {{date}}"}),
    )
    .await;
    assert_eq!(ok(&typed)["title"], "Kept {{date}}", "{typed}");

    // The owner starts a board from their own library in the other
    // project: the card of their private page doesn't come.
    let begun = start(&world, "owner", "whiteboard", &board_template, &other).await;
    let board_made = id_of(&begun);
    assert_eq!(ok(&begun)["leftOut"]["outsideThings"], 1, "{begun}");
    assert!(cards_of(&world, "lena", &board_made).await.is_empty());
    let read = op(
        &world,
        "lena",
        "whiteboard_get",
        json!({"whiteboardId": board_made}),
    )
    .await;
    let elements = ok(&read)["elements"].as_array().expect("elements");
    assert!(
        elements
            .iter()
            .any(|element| element["type"] == "frame" && element["name"] == "Now"),
        "{read}"
    );
    assert!(!read.to_string().contains("Salary"), "{read}");

    // The artifact started elsewhere asks for its numbers and gets none
    // until someone binds a sheet there.
    let begun = start(&world, "lena", "artifact", &artifact_template, &other).await;
    let artifact_made = id_of(&begun);
    assert_eq!(
        ok(&begun)["leftOut"]["bindings"],
        json!(["numbers"]),
        "{begun}"
    );
    let data = op(
        &world,
        "lena",
        "artifact_data_get",
        json!({"artifactId": artifact_made}),
    )
    .await;
    assert!(!data.to_string().contains("Rent"), "{data}");
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM artifact_responses WHERE artifact_id = $1::uuid",
            &artifact_made
        )
        .await,
        0
    );

    // The sheet started from the workspace's library records the version
    // it came from, and stays as made when the template changes.
    let begun = start(&world, "lena", "sheet", &sheet_template, &other).await;
    let sheet_made = id_of(&begun);
    let version = ok(&begun)["templateVersion"].as_i64().expect("version");
    let parts = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT parts FROM links \
         WHERE from_thing_id = $1::uuid AND to_thing_id = $2::uuid AND kind = 'made_from'",
    )
    .bind(&sheet_made)
    .bind(&sheet_template)
    .fetch_one(world.pool())
    .await
    .expect("the link to its template");
    assert_eq!(parts, vec![format!("version:{version}")]);
    // Two people starting from the same template at the same moment both
    // get their sheet: neither waits on the other for the template's row
    // while holding it.
    for _ in 0..4 {
        let (first, second) = tokio::join!(
            start(&world, "lena", "sheet", &sheet_template, &other),
            start(&world, "lena", "sheet", &sheet_template, &other),
        );
        assert_ne!(id_of(&first), id_of(&second), "{first} {second}");
        assert_eq!(ok(&first)["templateVersion"].as_i64(), Some(version));
        assert_eq!(ok(&second)["templateVersion"].as_i64(), Some(version));
    }
    let changed = op(
        &world,
        "owner",
        "sheet_update",
        json!({"projectId": everyone, "sheet": sheet_template,
               "cells": [{"cell": "B2", "input": "2000"}]}),
    )
    .await;
    assert_eq!(changed["outcome"], "ok", "{changed}");
    let read = op(
        &world,
        "lena",
        "sheet_get",
        json!({"projectId": other, "sheet": sheet_made}),
    )
    .await;
    assert_eq!(cell(&read, "B4")["value"].as_f64(), Some(1280.0), "{read}");
    let list = listed(&world, "lena", &other).await;
    let now = entry(&list, &sheet_template).unwrap_or_else(|| panic!("{list}"))["version"]
        .as_i64()
        .expect("version");
    assert!(now > version, "{list}");

    world.finish().await;
}

#[tokio::test]
async fn a_template_is_for_readers_of_its_library_and_grants_nothing() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .person("lena", "member")
        .person("mara", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build("awd340_template_access")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    // Mara reads OTHER and not WORK.
    leave(&world, "mara", &work).await;

    let sheet = budget(&world, "owner", &work, "Quokkaledger").await;
    let saved = save(&world, "owner", "sheet", &sheet, None).await;
    let in_work = id_of(&saved);
    let saved = save(&world, "owner", "sheet", &sheet, Some("me")).await;
    let own = id_of(&saved);

    // Someone who doesn't read a library neither sees its templates nor
    // starts from them, and the answer says nothing of them.
    let list = listed(&world, "mara", &other).await;
    assert!(entry(&list, &in_work).is_none(), "{list}");
    assert!(entry(&list, &own).is_none(), "{list}");
    assert!(!list.to_string().contains("Quokkaledger"), "{list}");
    for template in [&in_work, &own] {
        let begun = start(&world, "mara", "sheet", template, &other).await;
        assert_eq!(begun["outcome"], "not_found", "{begun}");
        assert!(!begun.to_string().contains("Quokkaledger"), "{begun}");
    }
    // Nor does a library's reader reach someone's own library.
    let begun = start(&world, "lena", "sheet", &own, &work).await;
    assert_eq!(begun["outcome"], "not_found", "{begun}");
    // A listing of a space is for its readers.
    let closed = op(
        &world,
        "mara",
        "thing_template_list",
        json!({"spaceId": work}),
    )
    .await;
    assert_ne!(closed["outcome"], "ok", "{closed}");
    // Nothing is saved from what the saver can't read, or into a space
    // they don't.
    let reach = save(&world, "mara", "sheet", &sheet, Some(&other)).await;
    assert_eq!(reach["outcome"], "not_found", "{reach}");
    let reach = save(
        &world,
        "lena",
        "sheet",
        &sheet,
        Some(&own_space(&world).await),
    )
    .await;
    assert_eq!(reach["outcome"], "not_found", "{reach}");

    // A viewer sees the template and is told they can't use it; neither
    // starting from it nor saving one makes a sheet for them.
    let list = listed(&world, "vera", &work).await;
    let found = entry(&list, &in_work).unwrap_or_else(|| panic!("{list}"));
    assert_eq!(found["usable"], false, "{list}");
    assert!(found["whyNot"].as_str().is_some(), "{list}");
    let begun = start(&world, "vera", "sheet", &in_work, &work).await;
    assert_eq!(begun["outcome"], "permission_denied", "{begun}");
    let kept = save(&world, "vera", "sheet", &sheet, None).await;
    assert_eq!(kept["outcome"], "permission_denied", "{kept}");
    let sheets = count(
        &world,
        "SELECT count(*) FROM sheets WHERE project_id = $1::uuid",
        &work,
    )
    .await;
    assert_eq!(sheets, 2, "the original and its template");

    // An agent with a member's role uses the library as a person does.
    let list = listed(&world, "rook", &work).await;
    assert_eq!(
        entry(&list, &in_work).map(|entry| &entry["usable"]),
        Some(&json!(true)),
        "{list}"
    );
    let begun = start(&world, "rook", "sheet", &in_work, &other).await;
    assert_eq!(begun["outcome"], "ok", "{begun}");
    assert_eq!(ok(&begun)["spaceId"], other.as_str(), "{begun}");

    // A built-in page starts by name; a built-in artifact is filled with
    // inputs, and says how.
    let list = listed(&world, "lena", &work).await;
    let built_in = list["templates"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|one| one["library"] == "built_in" && one["kind"] == "page")
        })
        .unwrap_or_else(|| panic!("a built-in page template in {list}"))["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let begun = start(&world, "lena", "page", &built_in, &work).await;
    assert_eq!(begun["outcome"], "ok", "{begun}");
    assert_eq!(ok(&begun)["templateId"], built_in.as_str(), "{begun}");
    // A title of the starter's own that the space already has is numbered,
    // not refused.
    for expected in ["Launch notes", "Launch notes (2)"] {
        let named = op(
            &world,
            "lena",
            "thing_from_template",
            json!({"kind": "page", "templateId": built_in, "toSpaceId": work, "title": "Launch notes"}),
        )
        .await;
        assert_eq!(named["outcome"], "ok", "{named}");
        assert_eq!(ok(&named)["title"], expected, "{named}");
    }
    let artifact = list["templates"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|one| one["library"] == "built_in" && one["kind"] == "artifact")
        })
        .map(|one| one["id"].as_str().expect("key").to_owned());
    if let Some(key) = artifact {
        let begun = start(&world, "lena", "artifact", &key, &work).await;
        assert_eq!(begun["outcome"], "invalid_request", "{begun}");
        assert!(begun.to_string().contains("artifact_create"), "{begun}");
    }
    // A template of one kind isn't started as another.
    let begun = start(&world, "lena", "page", &in_work, &work).await;
    assert_eq!(begun["outcome"], "not_found", "{begun}");

    // With Sheets off in a space its templates say why they can't be used
    // there, the built-in ones of that kind aren't offered, and starting
    // is refused.
    let switched = op(
        &world,
        "owner",
        "workspace_update",
        json!({"projectId": other, "inProjectOnly": true, "modules": {"sheets": false}}),
    )
    .await;
    assert_eq!(switched["outcome"], "ok", "{switched}");
    let everyone = listed(&world, "owner", &work).await["libraries"]
        .as_array()
        .and_then(|places| {
            places
                .iter()
                .find(|place| place["library"] == "workspace")
                .cloned()
        })
        .expect("the workspace's library")["spaceId"]
        .as_str()
        .expect("space")
        .to_owned();
    let saved = save(&world, "owner", "sheet", &sheet, Some(&everyone)).await;
    let shared = id_of(&saved);
    let list = listed(&world, "lena", &other).await;
    let found = entry(&list, &shared).unwrap_or_else(|| panic!("{list}"));
    assert_eq!(found["usable"], false, "{list}");
    assert!(
        found["whyNot"]
            .as_str()
            .is_some_and(|why| why.contains("turned off")),
        "{list}"
    );
    let begun = start(&world, "lena", "sheet", &shared, &other).await;
    assert_eq!(begun["outcome"], "invalid_request", "{begun}");
    let places = list["libraries"].as_array().expect("libraries");
    let here = places
        .iter()
        .find(|place| place["spaceId"] == other.as_str())
        .unwrap_or_else(|| panic!("{list}"));
    assert!(
        !here["kinds"]
            .as_array()
            .is_some_and(|kinds| kinds.contains(&json!("sheet"))),
        "{list}"
    );

    world.finish().await;
}

/// The owner's own space, which only they read.
async fn own_space(world: &Workspace) -> String {
    personal_space(world, "owner").await
}
