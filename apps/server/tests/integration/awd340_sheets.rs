//! AWD-340: sheet editing. The silent, costly failures: a paste that lands
//! as thousands of separate changes (and undoes one cell at a time), a
//! block that overwrites a cell someone else changed since it was read, a
//! block half applied, and a refusal that points at the wrong change.

use std::time::Instant;

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{
    agent_interface::{connect_app, initialize, send, tool},
    mcp_admin::{create_project, setup},
};

/// A cell's value in a sheet's body, by row and column.
fn value_in(body: &Value, row: i64, column: i64) -> Value {
    body["cells"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|cell| cell["row"] == row && cell["column"] == column)
        .map(|cell| cell["value"].clone())
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_pasted_block_is_one_change_and_one_revision() {
    let Some(setup) = setup("awd340_sheet_blocks").await else {
        return;
    };
    let app = &setup.app;
    let work = create_project(&setup, "WORK", "Work").await;
    let codex = connect_app(app, &setup.browser, "Codex", "full").await;
    let session = initialize(app, &codex).await.expect("Codex MCP");
    let call = |name: &'static str, arguments: Value| {
        let codex = codex.clone();
        let session = session.clone();
        async move { tool(app, &codex, &session, name, arguments).await }
    };
    let made = call(
        "sheet_create",
        json!({"spaceId": "WORK", "name": "Costs",
               "cells": [{"cell": "A1", "input": "Item"}],
               "clientRequestId": "blocks-0"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    let sheet = made["value"]["id"].as_str().expect("id").to_owned();
    let tab = "Sheet1";
    let uri = format!("/api/v1/projects/{work}/sheets/{sheet}/changes");
    let browser = &setup.browser;
    let change = |key: &'static str, changes: Value| {
        let request = browser.request("POST", &uri, Some(key), json!({ "changes": changes }));
        async move { send(app, request).await }
    };
    let read = || {
        let request = browser.request(
            "GET",
            &format!("/api/v1/projects/{work}/sheets/{sheet}"),
            None,
            Value::Null,
        );
        async move {
            let (status, body) = send(app, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let start = read().await["sheet"]["revision"]
        .as_i64()
        .expect("revision");

    // 3,000 cells, more than a request holds as separate changes, with a
    // formula on each row: one revision, and the formulas are worked out.
    let rows = (1..=60)
        .map(|row| {
            let mut line = (1..=49)
                .map(|column| (row * column).to_string())
                .collect::<Vec<_>>();
            line.push(format!("=SUM(A{row}:AW{row})", row = row + 1));
            line
        })
        .collect::<Vec<_>>();
    let (status, pasted) = change(
        "blocks-1",
        json!([{"type": "block", "tab": tab, "row": 2, "column": 1, "rows": rows,
                "ifRevision": start}]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pasted}");
    assert_eq!(pasted["revision"], start + 1, "{pasted}");
    assert_eq!(pasted["inputsChanged"], 3_000, "{pasted}");
    let body = read().await;
    // Row 2 holds 1×1 … 1×49: 1,225 in all.
    assert_eq!(value_in(&body, 2, 50), json!(1225.0));
    assert_eq!(value_in(&body, 61, 49), json!(2940.0));

    // The same cells one by one are more changes than a request takes.
    let singly = (1..=2_001)
        .map(|row| json!({"type": "cell", "tab": tab, "row": row, "column": 60, "input": "x"}))
        .collect::<Vec<_>>();
    let (status, refused) = change("blocks-2", json!(singly)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");

    // A block bigger than other requests may be (20,000 cells of text) is
    // still one request and one revision.
    let wide = (0..400)
        .map(|row| {
            (0..50)
                .map(|column| format!("row {row} column {column} text"))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let before = Instant::now();
    let (status, big) = change(
        "blocks-3",
        json!([{"type": "block", "tab": tab, "row": 100, "column": 1, "rows": wide}]),
    )
    .await;
    eprintln!("a block of 20,000 cells took {:?}", before.elapsed());
    assert_eq!(status, StatusCode::OK, "{big}");
    assert_eq!(big["revision"], start + 2, "{big}");
    assert_eq!(big["inputsChanged"], 20_000, "{big}");

    // Someone changes one cell; a block read before that is refused whole,
    // and the refusal names the block as it was sent, not one of its cells.
    let (status, theirs) = change(
        "blocks-4",
        json!([{"type": "cell", "tab": tab, "row": 3, "column": 2, "input": "theirs"}]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    let (status, stale) = change(
        "blocks-5",
        json!([
            {"type": "cell", "tab": tab, "row": 70, "column": 1, "input": "mine"},
            {"type": "block", "tab": tab, "row": 2, "column": 1,
             "rows": [["a", "b"], ["c", "d"]], "ifRevision": start + 2},
        ]),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["details"]["index"], 1, "{stale}");
    let body = read().await;
    assert_eq!(body["sheet"]["revision"], start + 3);
    assert_eq!(value_in(&body, 3, 2), json!("theirs"));
    assert_eq!(value_in(&body, 2, 1), json!(1.0));
    assert_eq!(value_in(&body, 70, 1), Value::Null);

    // A block that runs off the grid names its rows.
    let (status, off) = change(
        "blocks-6",
        json!([{"type": "block", "tab": tab, "row": 10_000, "column": 1, "rows": [["a"], ["b"]]}]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{off}");
    assert_eq!(off["error"]["details"]["field"], "changes[0].rows", "{off}");

    // An agent writes a table the same way: a block is one change of its
    // call however many cells it holds.
    let table = (1..=500)
        .map(|row| {
            (1..=5)
                .map(|column| (row + column).to_string())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let written = call(
        "sheet_update",
        json!({"spaceId": "WORK", "sheet": "Costs",
               "tabs": [{"add": "Table"}],
               "cells": [{"tab": "Table", "cell": "H1", "input": "=SUM(A1:E500)"}],
               "blocks": [{"tab": "Table", "cell": "A1", "rows": table}],
               "clientRequestId": "blocks-7"}),
    )
    .await;
    assert_eq!(written["outcome"], "ok", "{written}");
    assert_eq!(written["value"]["revision"], start + 4, "{written}");
    let total = call(
        "sheet_get",
        json!({"spaceId": "WORK", "sheet": "Costs", "tab": "Table", "range": "H1"}),
    )
    .await;
    assert_eq!(total["outcome"], "ok", "{total}");
    // Σ (row + column) over 500 rows and 5 columns.
    assert_eq!(
        total["value"]["cells"][0]["value"],
        json!(633_750.0),
        "{total}"
    );

    // A block an agent read too long ago is refused by its place in blocks.
    let late = call(
        "sheet_update",
        json!({"spaceId": "WORK", "sheet": "Costs",
               "cells": [{"cell": "A70", "input": "first"}],
               "blocks": [{"cell": "A2", "rows": [["a", "b"], ["c", "d"]], "ifRevision": start + 2}],
               "clientRequestId": "blocks-8"}),
    )
    .await;
    // The refusal names the first cell of the block someone changed since.
    assert_eq!(late["outcome"], "conflict", "{late}");
    assert!(
        late["message"]
            .as_str()
            .is_some_and(|text| text.contains("B3")),
        "{late}"
    );
    let shaped = call(
        "sheet_update",
        json!({"spaceId": "WORK", "sheet": "Costs",
               "blocks": [{"cell": "nowhere", "rows": [["a"]]}],
               "clientRequestId": "blocks-9"}),
    )
    .await;
    assert!(shaped.to_string().contains("blocks[0].cell"), "{shaped}");

    // For the record, not asserted: the same 20,000 cells the way the web
    // sent a paste before blocks, 2,000 cells a request and a revision each.
    let before = Instant::now();
    let keys = [
        "old-0", "old-1", "old-2", "old-3", "old-4", "old-5", "old-6", "old-7", "old-8", "old-9",
    ];
    for (part, key) in keys.into_iter().enumerate() {
        let cells = (0..2_000)
            .map(|index| {
                let row = 600 + part * 40 + index / 50;
                let column = 1 + index % 50;
                json!({"type": "cell", "tab": tab, "row": row, "column": column,
                       "input": format!("row {row} column {column} text")})
            })
            .collect::<Vec<_>>();
        let (status, saved) = change(key, json!(cells)).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    eprintln!(
        "the same 20,000 cells as ten requests of 2,000 took {:?}",
        before.elapsed()
    );
}

/// A summary is worked out when it is read. The silent failures: figures
/// that stop following the cells, a column that went away answering with a
/// server error or with stale numbers, and a copy of the sheet that draws
/// the block plain because its summary stayed behind.
#[tokio::test]
async fn a_summary_groups_a_blocks_rows_and_follows_its_cells() {
    let Some(setup) = setup("awd340_sheet_summaries").await else {
        return;
    };
    let app = &setup.app;
    create_project(&setup, "SUMS", "Summaries").await;
    let codex = connect_app(app, &setup.browser, "Codex", "full").await;
    let session = initialize(app, &codex).await.expect("Codex MCP");
    let call = |name: &'static str, arguments: Value| {
        let codex = codex.clone();
        let session = session.clone();
        async move { tool(app, &codex, &session, name, arguments).await }
    };
    let made = call(
        "sheet_create",
        json!({"spaceId": "SUMS", "name": "Sales",
               "blocks": [{"cell": "A1", "rows": [
                   ["Region", "Quarter", "Amount"],
                   ["North", "Q1", "100"],
                   ["South", "Q1", "40"],
                   ["North", "Q2", "60"],
                   ["South", "Q2", "10"],
               ]}],
               "clientRequestId": "sums-0"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    let sheet = made["value"]["id"].as_str().expect("id").to_owned();
    // The name covers room for rows to come.
    let named = call(
        "sheet_range_set",
        json!({"sheetId": sheet, "name": "Sales", "range": "A1:C40", "clientRequestId": "sums-1"}),
    )
    .await;
    assert_eq!(named["outcome"], "ok", "{named}");

    // A table needs a summary, and a summary's columns must be there.
    let bare = call(
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "By region", "style": "table", "source": "Sales",
               "clientRequestId": "sums-2"}),
    )
    .await;
    assert_eq!(bare["outcome"], "invalid_request", "{bare}");
    let wrong = call(
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "By region", "style": "table", "source": "Sales",
               "summary": {"by": "Area", "value": "Amount"}, "clientRequestId": "sums-3"}),
    )
    .await;
    assert_eq!(wrong["outcome"], "invalid_request", "{wrong}");
    assert!(wrong.to_string().contains("Area"), "{wrong}");

    let charted = call(
        "sheet_chart_set",
        json!({"sheetId": sheet, "title": "By region", "style": "table", "source": "Sales",
               "summary": {"by": "Region", "across": "Quarter", "value": "Amount"},
               "clientRequestId": "sums-4"}),
    )
    .await;
    assert_eq!(charted["outcome"], "ok", "{charted}");
    assert_eq!(
        charted["value"]["charts"][0]["summary"],
        json!({"by": "Region", "across": "Quarter", "measure": "sum", "value": "Amount"}),
        "{charted}"
    );
    let chart = charted["value"]["chartId"]
        .as_str()
        .expect("chart")
        .to_owned();
    let read = || {
        let chart = chart.clone();
        let sheet = sheet.clone();
        let call = &call;
        async move {
            call(
                "sheet_chart_get",
                json!({"sheetId": sheet, "chartId": chart}),
            )
            .await
        }
    };
    let first = read().await;
    assert_eq!(first["outcome"], "ok", "{first}");
    assert_eq!(
        first["value"]["columns"],
        json!(["Region", "Q1", "Q2", "Total"]),
        "{first}"
    );
    assert_eq!(
        first["value"]["rows"],
        json!([
            ["North", 100.0, 60.0, 160.0],
            ["South", 40.0, 10.0, 50.0],
            ["Total", 140.0, 70.0, 210.0],
        ]),
        "{first}"
    );
    assert_eq!(first["value"]["measure"], "sum of Amount", "{first}");
    assert_eq!(first["value"]["total"], json!(210.0), "{first}");
    assert_eq!(
        first["value"]["points"],
        json!([{"label": "North", "value": 160.0}, {"label": "South", "value": 50.0}]),
        "{first}"
    );
    assert!(
        first["value"]["svg"]
            .as_str()
            .is_some_and(|svg| svg.contains("North") && svg.contains(">210<")),
        "{first}"
    );

    // A row is added under the others, with a region and a quarter of its
    // own: the summary has it the next time it is read.
    let added = call(
        "sheet_update",
        json!({"spaceId": "SUMS", "sheet": "Sales",
               "blocks": [{"cell": "A6", "rows": [["East", "Q3", "=5*5"]]}],
               "clientRequestId": "sums-5"}),
    )
    .await;
    assert_eq!(added["outcome"], "ok", "{added}");
    let second = read().await;
    assert_eq!(
        second["value"]["columns"],
        json!(["Region", "Q1", "Q2", "Q3", "Total"]),
        "{second}"
    );
    assert_eq!(
        second["value"]["rows"][0],
        json!(["East", null, null, 25.0, 25.0]),
        "{second}"
    );
    assert_eq!(second["value"]["total"], json!(235.0), "{second}");

    // A copy of the sheet keeps the summary.
    let copied = call(
        "doc_duplicate",
        json!({"id": sheet, "clientRequestId": "sums-6"}),
    )
    .await;
    assert_eq!(copied["outcome"], "ok", "{copied}");
    let copy = copied["value"]["id"].as_str().expect("copy").to_owned();
    let copy_chart = sqlx::query_scalar::<_, Value>(
        "SELECT summary FROM sheet_charts WHERE sheet_id = $1::uuid",
    )
    .bind(&copy)
    .fetch_one(&setup.pool)
    .await
    .expect("the copy's chart");
    assert_eq!(copy_chart["by"], "Region", "{copy_chart}");

    // The header it groups by is renamed: the chart says so instead of
    // failing or showing old figures.
    let renamed = call(
        "sheet_update",
        json!({"spaceId": "SUMS", "sheet": "Sales",
               "cells": [{"cell": "A1", "input": "Area"}], "clientRequestId": "sums-7"}),
    )
    .await;
    assert_eq!(renamed["outcome"], "ok", "{renamed}");
    let lost = read().await;
    assert_eq!(lost["outcome"], "ok", "{lost}");
    assert!(
        lost["value"]["problem"]
            .as_str()
            .is_some_and(|problem| problem.contains("Region")),
        "{lost}"
    );
    assert_eq!(lost["value"]["rows"], serde_json::json!([]), "{lost}");

    // Naming the column by its letter holds through a rename; a count
    // needs no value column.
    let lettered = call(
        "sheet_chart_set",
        json!({"sheetId": sheet, "chartId": chart, "style": "bar",
               "summary": {"by": "A", "measure": "count"}, "clientRequestId": "sums-8"}),
    )
    .await;
    assert_eq!(lettered["outcome"], "ok", "{lettered}");
    let counted = read().await;
    assert_eq!(
        counted["value"]["points"],
        json!([
            {"label": "East", "value": 1.0},
            {"label": "North", "value": 2.0},
            {"label": "South", "value": 2.0},
        ]),
        "{counted}"
    );

    // Plain drops the summary: the chart draws the block as it is.
    let plain = call(
        "sheet_chart_set",
        json!({"sheetId": sheet, "chartId": chart, "plain": true, "clientRequestId": "sums-9"}),
    )
    .await;
    assert_eq!(plain["outcome"], "ok", "{plain}");
    assert_eq!(
        plain["value"]["charts"][0]["summary"],
        Value::Null,
        "{plain}"
    );

    // A block longer than one read returns is summed whole: 6,000 rows of
    // two columns are 12,000 cells, past the 10,000 a read stops at.
    let mut rows = vec![json!(["Team", "Amount"])];
    rows.extend((0..6_000).map(|row| json!([if row % 2 == 0 { "Red" } else { "Blue" }, "1"])));
    let long = call(
        "sheet_create",
        json!({"spaceId": "SUMS", "name": "Long", "blocks": [{"cell": "A1", "rows": rows}],
               "clientRequestId": "sums-10"}),
    )
    .await;
    assert_eq!(long["outcome"], "ok", "{long}");
    let long = long["value"]["id"].as_str().expect("id").to_owned();
    let charted = call(
        "sheet_chart_set",
        json!({"sheetId": long, "title": "By team", "style": "table", "source": "A1:B6001",
               "summary": {"by": "Team", "value": "Amount"}, "clientRequestId": "sums-11"}),
    )
    .await;
    assert_eq!(charted["outcome"], "ok", "{charted}");
    let chart = charted["value"]["chartId"]
        .as_str()
        .expect("chart")
        .to_owned();
    let whole = call(
        "sheet_chart_get",
        json!({"sheetId": long, "chartId": chart}),
    )
    .await;
    assert_eq!(whole["outcome"], "ok", "{whole}");
    assert_eq!(
        whole["value"]["rows"],
        json!([["Blue", 3000.0], ["Red", 3000.0], ["Total", 6000.0]]),
        "{whole}"
    );
    assert_eq!(whole["value"]["truncated"], false, "{whole}");
}
