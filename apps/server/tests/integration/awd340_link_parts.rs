//! AWD-340: a link remembers which part of a thing it names. A page that
//! shows a sheet's chart, a message that links a named range and an
//! artifact that reads a block of cells all link to the sheet; the sheet
//! now says which chart, range or cells each of them names, so nobody
//! removes one that is shown elsewhere without knowing. The quiet
//! failures: a part reported for a link that names another, a removed
//! chart still reported as there, and someone's own view named to a reader
//! it isn't theirs to see.

use serde_json::{Value, json};

use super::awd340_doc_move::{budget, id_of, ok, op};
use super::support::world::{Workspace, WorldBuilder};

/// The links of `thing` that come from `from`, as `who` reads them.
async fn links_from(
    world: &Workspace,
    who: &str,
    kind: &str,
    thing: &str,
    from: &str,
) -> Vec<Value> {
    let read = op(world, who, "thing_get", json!({"kind": kind, "id": thing})).await;
    ok(&read)["links"]
        .as_array()
        .expect("links")
        .iter()
        .filter(|link| link["direction"] == "incoming" && link["other"]["id"] == from)
        .cloned()
        .collect()
}

fn part<'a>(link: &'a Value, kind: &str) -> &'a Value {
    link["parts"]
        .as_array()
        .and_then(|parts| parts.iter().find(|part| part["kind"] == kind))
        .unwrap_or_else(|| panic!("a {kind} part in {link}"))
}

#[tokio::test]
async fn a_sheet_says_which_chart_and_range_each_page_and_artifact_names() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_link_parts")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let sheet = budget(&world, "owner", &work, "Budget").await;
    let chart = op(
        &world,
        "owner",
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "Costs by item", "source": "A1:B3"}),
    )
    .await;
    let chart = ok(&chart)["chartId"].as_str().expect("chart").to_owned();
    let named = op(
        &world,
        "owner",
        "sheet_range_set",
        json!({"sheetId": sheet, "name": "Totals", "range": "B2:B3"}),
    )
    .await;
    assert_eq!(named["outcome"], "ok", "{named}");
    let address = format!("/w/{}/s/{work}/sheets/{sheet}", world.organization);

    // One page shows the chart and links the named range (as a browser
    // writes the address); another only links the sheet.
    let showing = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Review", "body": format!(
            "Costs:\n\n[Budget · Costs by item]({address}?chart={chart} \"embed\")\n\n\
             See [the totals]({address}?name=totals) too.\n")}),
    )
    .await;
    let showing = id_of(&showing);
    let plain = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Notes", "body": format!("The [budget]({address}).\n")}),
    )
    .await;
    let plain = id_of(&plain);

    let links = links_from(&world, "lena", "sheet", &sheet, &showing).await;
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(links[0]["kind"], "embeds", "{links:?}");
    let shown = part(&links[0], "chart");
    assert_eq!(shown["key"], chart.as_str(), "{shown}");
    assert_eq!(shown["label"], "Costs by item", "{shown}");
    assert_eq!(shown["gone"], false, "{shown}");
    // The range is named as the sheet spells it, whatever the link wrote.
    let range = part(&links[0], "range");
    assert_eq!(range["key"], "Totals", "{range}");
    assert_eq!(range["gone"], false, "{range}");
    let links = links_from(&world, "lena", "sheet", &sheet, &plain).await;
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(links[0]["parts"], json!([]), "{links:?}");

    // From the page's side the same link names the same parts.
    let read = op(
        &world,
        "lena",
        "thing_get",
        json!({"kind": "page", "id": showing}),
    )
    .await;
    let outgoing = ok(&read)["links"]
        .as_array()
        .expect("links")
        .iter()
        .find(|link| link["direction"] == "outgoing" && link["other"]["id"] == sheet.as_str())
        .unwrap_or_else(|| panic!("the page's link in {read}"))
        .clone();
    assert_eq!(
        part(&outgoing, "chart")["label"],
        "Costs by item",
        "{outgoing}"
    );

    // An artifact that reads the named range and a block of cells says so.
    let made = op(
        &world,
        "owner",
        "artifact_create",
        json!({"spaceId": work, "title": "What if", "files": [
                   {"path": "index.html", "text":
                    "<!doctype html><title>t</title><script src=\"_aw/host.js\"></script><p>x</p>"}],
               "manifest": {"bindings": [
                   {"name": "totals", "source": {"kind": "sheet_named_range", "sheetId": sheet, "name": "Totals"}},
                   {"name": "items", "source": {"kind": "sheet_range", "sheetId": sheet, "range": "A1:B3"}}]}}),
    )
    .await;
    let artifact = ok(&made)["artifact"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("artifact id in {made}"))
        .to_owned();
    let links = links_from(&world, "lena", "sheet", &sheet, &artifact).await;
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(part(&links[0], "range")["key"], "Totals", "{links:?}");
    let cells = part(&links[0], "cells");
    assert!(
        cells["key"]
            .as_str()
            .is_some_and(|key| key.ends_with("!A1:B3")),
        "{cells}"
    );
    assert_eq!(cells["gone"], false, "{cells}");

    // The chart and the range go: what still names them is told so.
    let removed = op(
        &world,
        "owner",
        "sheet_chart_set",
        json!({"sheetId": sheet, "chartId": chart, "remove": true}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let removed = op(
        &world,
        "owner",
        "sheet_range_set",
        json!({"sheetId": sheet, "name": "Totals", "remove": true}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let links = links_from(&world, "lena", "sheet", &sheet, &showing).await;
    assert_eq!(part(&links[0], "chart")["gone"], true, "{links:?}");
    assert_eq!(part(&links[0], "chart")["label"], "", "{links:?}");
    assert_eq!(part(&links[0], "range")["gone"], true, "{links:?}");
    let links = links_from(&world, "lena", "sheet", &sheet, &artifact).await;
    assert_eq!(part(&links[0], "range")["gone"], true, "{links:?}");
    assert_eq!(part(&links[0], "cells")["gone"], false, "{links:?}");

    // The page stops showing the chart: the link names no part any more.
    let read = op(&world, "owner", "page_get", json!({"pageId": showing})).await;
    let version = ok(&read)["version"].as_i64().expect("version");
    let written = op(
        &world,
        "owner",
        "page_update",
        json!({"pageId": showing, "expectedVersion": version,
               "body": format!("The [budget]({address}) again.\n")}),
    )
    .await;
    assert_eq!(written["outcome"], "ok", "{written}");
    let links = links_from(&world, "lena", "sheet", &sheet, &showing).await;
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(links[0]["parts"], json!([]), "{links:?}");
}

/// A link to one part of a page says how that part starts, and says so
/// when the page no longer has it: a synced excerpt whose source was
/// removed must not read as one that is still there.
#[tokio::test]
async fn a_page_says_which_of_its_parts_another_page_shows() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .build("awd340_page_parts")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let plan = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Plan", "body":
            "# Goals\n\nShip the beta to forty teams and keep the launch calm through \
             the whole of its first week.\n\nA last line.\n"}),
    )
    .await;
    let plan = id_of(&plan);
    let read = op(&world, "owner", "page_blocks_get", json!({"pageId": plan})).await;
    let blocks = ok(&read)["blocks"].as_array().expect("blocks").clone();
    assert_eq!(blocks.len(), 3, "{read}");
    let (heading, long) = (
        blocks[0]["id"].as_str().expect("id").to_owned(),
        blocks[1]["id"].as_str().expect("id").to_owned(),
    );
    let address = format!("/w/{}/s/{work}/pages/{plan}", world.organization);
    let update = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Update", "body": format!(
            "As planned:\n\n[Plan]({address}?block={heading} \"embed\")\n\n\
             And [the detail]({address}?block={long}).\n")}),
    )
    .await;
    let update = id_of(&update);

    let links = links_from(&world, "lena", "page", &plan, &update).await;
    assert_eq!(links.len(), 1, "{links:?}");
    let parts = links[0]["parts"].as_array().expect("parts").clone();
    let named = |key: &str| {
        parts
            .iter()
            .find(|part| part["kind"] == "block" && part["key"] == key)
            .unwrap_or_else(|| panic!("the part {key} in {parts:?}"))
            .clone()
    };
    assert_eq!(named(&heading)["label"], "Goals", "{parts:?}");
    assert_eq!(named(&heading)["gone"], false, "{parts:?}");
    let label = named(&long)["label"].as_str().expect("label").to_owned();
    assert!(label.starts_with("Ship the beta to forty teams"), "{label}");
    assert!(label.ends_with('…'), "{label}");
    assert!(label.chars().count() <= 60, "{label}");

    // The heading is taken out of the plan: the link still names it, as gone.
    let cut = op(
        &world,
        "owner",
        "page_update_blocks",
        json!({"pageId": plan, "edits": [{
            "op": "delete", "blockId": heading, "hash": blocks[0]["hash"]}]}),
    )
    .await;
    assert_eq!(cut["outcome"], "ok", "{cut}");
    let links = links_from(&world, "lena", "page", &plan, &update).await;
    let parts = links[0]["parts"].as_array().expect("parts").clone();
    let gone = parts
        .iter()
        .find(|part| part["key"] == heading.as_str())
        .expect("the removed part");
    assert_eq!(gone["gone"], true, "{parts:?}");
    assert_eq!(gone["label"], "", "{parts:?}");
    let kept = parts
        .iter()
        .find(|part| part["key"] == long.as_str())
        .expect("the kept part");
    assert_eq!(kept["gone"], false, "{parts:?}");
}

/// A Word or PDF download writes out a part of another page that the page
/// shows, as its words are at that moment. The source is read with the
/// downloader's access: someone who can't open it gets the link the page
/// holds and none of the source's words.
#[tokio::test]
async fn a_download_shows_a_part_of_another_page_only_to_its_readers() {
    use agent_workspace_server::page_docs::{docx, pdf};
    use axum::{body::to_bytes, http::StatusCode};
    use tower::ServiceExt;

    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("PLANS")
        .person("lena", "member")
        .build("awd340_excerpt_download")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let plans = world.project("PLANS").to_owned();
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(&plans)
        .bind(world.people["lena"].actor)
        .execute(world.pool())
        .await
        .expect("lena leaves the plans");
    let plan = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": plans, "title": "Plan", "body":
            "# Goals\n\nShip the beta to forty teams.\n\n# Later\n\nNot part of it.\n"}),
    )
    .await;
    let plan = id_of(&plan);
    let read = op(&world, "owner", "page_blocks_get", json!({"pageId": plan})).await;
    let heading = ok(&read)["blocks"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{read}"))
        .to_owned();
    let address = format!("/w/{}/s/{plans}/pages/{plan}", world.organization);
    let update = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Update", "body": format!(
            "As planned:\n\n[Plan]({address}?block={heading} \"embed\")\n\nThat is all.\n")}),
    )
    .await;
    let update = id_of(&update);

    let download = async |who: &str, format: &str| {
        let browser = if who == "owner" {
            &world.owner.browser
        } else {
            &world.people[who].browser
        };
        let response = world
            .app
            .clone()
            .oneshot(browser.request(
                "GET",
                &format!("/api/v1/pages/{update}/export?format={format}"),
                None,
                Value::Null,
            ))
            .await
            .expect("response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 10_000_000)
            .await
            .expect("body")
            .to_vec();
        (status, bytes)
    };
    let words = |bytes: &[u8]| {
        let read = docx::import(bytes, None).expect("a Word document");
        format!("{:?}", read.blocks)
    };

    // Someone who can open the plan gets the section the page shows, and
    // where it came from; the plan's next section isn't part of it.
    let (status, word) = download("owner", "docx").await;
    assert_eq!(status, StatusCode::OK);
    let text = words(&word);
    assert!(text.contains("Ship the beta to forty teams."), "{text}");
    assert!(text.contains("From") && text.contains("Plan"), "{text}");
    assert!(!text.contains("Not part of it."), "{text}");
    assert!(text.contains("That is all."), "{text}");

    // Someone who can't gets the page's own words and a link, nothing of
    // the plan's.
    let (status, word) = download("lena", "docx").await;
    assert_eq!(status, StatusCode::OK);
    let text = words(&word);
    assert!(
        text.contains("As planned:") && text.contains("That is all."),
        "{text}"
    );
    assert!(
        !text.contains("Ship the beta") && !text.contains("Goals"),
        "{text}"
    );

    // The PDF takes the same path.
    let (status, with) = download("owner", "pdf").await;
    assert_eq!(status, StatusCode::OK);
    let text = pdf::text_of(&with);
    assert!(text.contains("Ship the beta to forty teams."), "{text}");
    assert!(!text.contains("Not part of it."), "{text}");
    let (status, without) = download("lena", "pdf").await;
    assert_eq!(status, StatusCode::OK);
    let text = pdf::text_of(&without);
    assert!(text.contains("That is all."), "{text}");
    assert!(
        !text.contains("Ship the beta") && !text.contains("Goals"),
        "{text}"
    );
    world.finish().await;
}
