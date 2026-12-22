//! What an agent pays to work here (AWD-234): the bytes, rough tokens and
//! calls of the journeys agents make most, measured on a seeded workspace
//! through the MCP edge exactly as a client sees it.
//!
//! The model reads a tool's answer as the compact JSON text the server puts
//! in its `content` (the same JSON as `structuredContent`), so that text is
//! what is counted. Tokens are estimated as bytes ÷ 3.5, a fair average for
//! JSON with ids in it; no model's own tokenizer runs here, so read them as
//! comparable between runs, not exact.
//!
//! `AWD234_REPORT=<file>` writes the table as Markdown and `AWD234_DUMP=<folder>`
//! keeps each answer; the test also holds a ceiling on each journey so a
//! change that makes one much dearer fails.

use std::fmt::Write as _;

use axum::body::to_bytes;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{EVERY_TOOL, mcp_at, next_request_id},
    callers::Agent,
    world::WorldBuilder,
};

const MCP: &str = "/api/v1/mcp";

/// One call's cost.
struct Line {
    journey: &'static str,
    call: String,
    sent: usize,
    answer: usize,
}

#[derive(Default)]
struct Meter {
    lines: Vec<Line>,
}

fn tokens(bytes: usize) -> usize {
    (bytes * 10).div_ceil(35)
}

impl Meter {
    async fn rpc(
        &mut self,
        app: &axum::Router,
        agent: &Agent,
        journey: &'static str,
        label: &str,
        address: &str,
        payload: Value,
    ) -> Value {
        let sent = payload.to_string().len();
        let response = mcp_at(app, address, &agent.token, Some(&agent.session), payload).await;
        let bytes = to_bytes(response.into_body(), 8_000_000)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("UTF-8");
        let json = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|line| !line.trim().is_empty())
            .unwrap_or(&text);
        let value: Value = serde_json::from_str(json).unwrap_or_else(|_| panic!("JSON: {text}"));
        let result = value.get("result").cloned().unwrap_or(Value::Null);
        // What a model reads: a tool's text content, or the whole result
        // of any other method.
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .map_or_else(|| result.to_string(), str::to_owned);
        let answer = text.len();
        // `AWD234_DUMP=<folder>` keeps each answer, for reading what it holds.
        if let Ok(folder) = std::env::var("AWD234_DUMP") {
            let name = format!(
                "{:02}-{}.json",
                self.lines.len() + 1,
                label.replace(['/', ' ', '?', '='], "_")
            );
            std::fs::write(std::path::Path::new(&folder).join(name), &text).expect("dump");
        }
        self.lines.push(Line {
            journey,
            call: label.to_owned(),
            sent,
            answer,
        });
        result
    }

    /// A tool call; its structured answer.
    async fn call(
        &mut self,
        app: &axum::Router,
        agent: &Agent,
        journey: &'static str,
        name: &str,
        arguments: Value,
    ) -> Value {
        let result = self
            .rpc(
                app,
                agent,
                journey,
                name,
                MCP,
                json!({
                    "jsonrpc": "2.0", "id": next_request_id(), "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                }),
            )
            .await;
        let content = result
            .get("structuredContent")
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {result}"));
        assert_eq!(content["outcome"], "ok", "{name}: {content}");
        content["value"].clone()
    }

    /// A call the server refuses; what it says back.
    async fn refused(
        &mut self,
        app: &axum::Router,
        agent: &Agent,
        journey: &'static str,
        name: &str,
        arguments: Value,
    ) -> Value {
        let result = self
            .rpc(
                app,
                agent,
                journey,
                name,
                MCP,
                json!({
                    "jsonrpc": "2.0", "id": next_request_id(), "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                }),
            )
            .await;
        assert_ne!(
            result.pointer("/structuredContent/outcome"),
            Some(&json!("ok")),
            "{name} should be refused: {result}"
        );
        result
    }

    fn journey(&self, journey: &str) -> (usize, usize, usize) {
        self.lines
            .iter()
            .filter(|line| line.journey == journey)
            .fold((0, 0, 0), |(calls, sent, answer), line| {
                (calls + 1, sent + line.sent, answer + line.answer)
            })
    }

    fn report(&self) -> String {
        let mut out = String::from(
            "| Journey | Call | Sent (bytes) | Answer (bytes) | ≈ tokens |\n|---|---|---:|---:|---:|\n",
        );
        let mut journeys: Vec<&str> = Vec::new();
        for line in &self.lines {
            if !journeys.contains(&line.journey) {
                journeys.push(line.journey);
            }
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                line.journey,
                line.call,
                line.sent,
                line.answer,
                tokens(line.sent + line.answer)
            );
        }
        out.push_str("\n| Journey | Calls | Bytes | ≈ tokens |\n|---|---:|---:|---:|\n");
        for journey in journeys {
            let (calls, sent, answer) = self.journey(journey);
            let _ = writeln!(
                out,
                "| {journey} | {calls} | {} | {} |",
                sent + answer,
                tokens(sent + answer)
            );
        }
        out
    }
}

fn id_of(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| value.pointer(key).and_then(Value::as_str))
        .unwrap_or_else(|| panic!("an id at {keys:?} in {value}"))
        .to_owned()
}

#[tokio::test]
async fn what_an_agent_pays_for_its_everyday_work() {
    let Some(world) = WorldBuilder::default()
        .project("AX")
        .person("mara", "member")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("awd234_cost")
        .await
    else {
        return;
    };
    let app = &world.app;
    let project = world.project("AX").to_owned();
    let rook = &world.agents["rook"];
    let wren = &world.agents["wren"];
    let mara = &world.people["mara"];
    let mut meter = Meter::default();

    // A project with some history: tasks, a busy channel, a page, and a
    // person who asks the agent something.
    for number in 0..12 {
        let (status, made) = world
            .owner
            .browser
            .op_in(
                app,
                world.organization,
                "task_create",
                json!({
                    "projectId": project,
                    "title": format!("Importer step {number}"),
                    "description": "Read the export, map each column, and write the rows. ".repeat(4),
                }),
            )
            .await;
        assert!(status.is_success(), "{made}");
    }
    let (status, made) = world
        .owner
        .browser
        .op_in(
            app,
            world.organization,
            "channel_create",
            json!({"projectId": project, "name": "importer"}),
        )
        .await;
    assert!(status.is_success(), "{made}");
    let channel = id_of(&made, &["/id", "/conversationId", "/channel/id"]);
    for number in 0..25 {
        let (status, sent) = super::support::app::send(
            app,
            mara.browser.request(
                "POST",
                &format!("/api/v1/channels/{channel}/messages"),
                None,
                json!({"content": {"version": 1, "nodes": [{"type": "text",
                    "text": format!("Update {number}: the importer handles another file shape now, and the next one is CSV with quoted newlines.")}]}}),
            ),
        )
        .await;
        assert!(status.is_success(), "{sent}");
    }
    let (status, asked) = super::support::app::send(
        app,
        mara.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/messages"),
            None,
            json!({"content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": rook.actor.to_string()},
                {"type": "text", "text": " can you check whether the importer keeps empty rows?"}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{asked}");
    let page_body = "## Importer\n\nWhat the importer reads, and how.\n\n".to_owned()
        + &"- A column maps to a field by its header; unknown headers are kept as text.\n"
            .repeat(30);
    let (status, page) = world
        .owner
        .browser
        .op_in(
            app,
            world.organization,
            "page_create",
            json!({"projectId": project, "title": "Importer notes", "body": page_body}),
        )
        .await;
    let page_id = if status.is_success() {
        id_of(&page, &["/id", "/pageId", "/page/id"])
    } else {
        // Not an operation: the agent writes it.
        String::new()
    };

    // 1. Connecting: what a client loads before the first call.
    let init = meter
        .rpc(
            app,
            rook,
            "connect",
            "initialize",
            MCP,
            json!({"jsonrpc": "2.0", "id": next_request_id(), "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "meter", "version": "1"}}}),
        )
        .await;
    assert!(init.get("serverInfo").is_some(), "{init}");
    meter
        .rpc(
            app,
            rook,
            "connect",
            "tools/list",
            MCP,
            json!({"jsonrpc": "2.0", "id": next_request_id(), "method": "tools/list"}),
        )
        .await;
    meter
        .rpc(
            app,
            rook,
            "connect (every tool)",
            "tools/list ?tools=all",
            EVERY_TOOL,
            json!({"jsonrpc": "2.0", "id": next_request_id(), "method": "tools/list"}),
        )
        .await;

    // 2. Getting oriented.
    let briefing = meter
        .call(app, rook, "orient", "briefing_get", json!({}))
        .await;
    meter
        .call(
            app,
            rook,
            "orient",
            "space_overview_get",
            json!({"spaceId": "AX"}),
        )
        .await;

    // 3. Answering the person who asked.
    let request = briefing
        .pointer("/requests/0/requestId")
        .or_else(|| briefing.pointer("/replyRequests/0/requestId"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            panic!("a reply request in the briefing: {briefing}");
        });
    meter
        .call(
            app,
            rook,
            "answer a request",
            "reply_claim",
            json!({"requestId": request}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "answer a request",
            "reply_send",
            json!({"requestId": request, "text": "Yes: empty rows are kept, with every field blank."}),
        )
        .await;

    // 4. Finding work, doing it, finishing it.
    let ready = meter
        .call(
            app,
            rook,
            "take a task",
            "task_ready_list",
            json!({"spaceId": "AX"}),
        )
        .await;
    let task = id_of(&ready, &["/tasks/0/id", "/tasks/0/taskId"]);
    meter
        .call(
            app,
            rook,
            "take a task",
            "task_claim",
            json!({"taskId": task}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "take a task",
            "task_get",
            json!({"taskId": task}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "take a task",
            "task_comment_create",
            json!({"taskId": task, "text": "Mapped the columns; writing rows next.",
                "clientRequestId": Uuid::now_v7().to_string()}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "take a task",
            "task_finish",
            json!({"taskId": task, "result": "Rows are written; empty rows are kept.",
                "clientRequestId": Uuid::now_v7().to_string()}),
        )
        .await;

    // 5. Catching up on a conversation and saying something.
    meter
        .call(app, rook, "catch up", "conversation_list", json!({}))
        .await;
    meter
        .call(
            app,
            rook,
            "catch up",
            "conversation_get",
            json!({"conversationId": channel}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "catch up",
            "message_send",
            json!({"conversationId": channel, "text": "The importer task is done.",
                "clientRequestId": Uuid::now_v7().to_string()}),
        )
        .await;

    // 6. Reading and writing a page.
    if !page_id.is_empty() {
        meter
            .call(app, rook, "pages", "page_get", json!({"pageId": page_id}))
            .await;
    }
    let made = meter
        .call(
            app,
            rook,
            "pages",
            "page_create",
            json!({"spaceId": project, "title": "Importer runbook",
                "body": "## Running it\n\n".to_owned() + &"Run the importer on a copy first, then compare the counts.\n".repeat(30),
                "clientRequestId": Uuid::now_v7().to_string()}),
        )
        .await;
    let made_id = id_of(&made, &["/id", "/pageId", "/page/id"]);
    let version = made
        .pointer("/version")
        .or_else(|| made.pointer("/page/version"))
        .cloned()
        .unwrap_or(json!(1));
    meter
        .call(
            app,
            rook,
            "pages",
            "page_update",
            json!({"pageId": made_id, "expectedVersion": version,
                "body": "## Running it\n\n".to_owned() + &"Run the importer on a copy first, then compare the counts and the totals.\n".repeat(30)}),
        )
        .await;

    // 7. Reaching a tool outside the list.
    meter
        .call(
            app,
            rook,
            "find a tool",
            "tool_search",
            json!({"query": "labels"}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "find a tool",
            "tool_run",
            json!({"name": "label_list", "arguments": {"spaceId": "AX"}}),
        )
        .await;

    // 8. Searching for an older discussion.
    meter
        .call(
            app,
            rook,
            "search",
            "workspace_search",
            json!({"query": "CSV quoted newlines"}),
        )
        .await;

    // 9. A mistake: a stale version, then an argument the tool doesn't take.
    meter
        .refused(
            app,
            rook,
            "a mistake",
            "page_update",
            json!({"pageId": made_id, "expectedVersion": 1, "body": "Stale."}),
        )
        .await;
    meter
        .refused(
            app,
            rook,
            "a mistake",
            "task_get",
            json!({"taskId": task, "projectId": project}),
        )
        .await;

    // 10. Handing work to another agent.
    let other = id_of(&ready, &["/tasks/1/id", "/tasks/1/taskId"]);
    meter
        .call(
            app,
            rook,
            "hand off",
            "task_claim",
            json!({"taskId": other}),
        )
        .await;
    meter
        .call(
            app,
            rook,
            "hand off",
            "task_release",
            json!({"taskId": other, "handoff": "Columns mapped; rows not written yet. Start at the CSV quoting."}),
        )
        .await;
    meter
        .call(
            app,
            wren,
            "hand off",
            "task_claim",
            json!({"taskId": other}),
        )
        .await;

    // 11. A returning agent: the briefing again, after all of that.
    meter
        .call(app, rook, "return", "briefing_get", json!({}))
        .await;

    let report = meter.report();
    println!("{report}");
    if let Ok(path) = std::env::var("AWD234_REPORT") {
        std::fs::write(path, &report).expect("report");
    }
    // About half again what each journey costs now (bytes sent and read,
    // and calls), so ordinary growth passes and a much dearer answer
    // fails. The list of every tool grows with each tool added, so only
    // the core list is held.
    for (journey, calls, bytes) in [
        ("connect", 2, 170_000),
        ("orient", 2, 4_000),
        // The claim brings what was said in the channel before the tag.
        ("answer a request", 2, 10_000),
        ("take a task", 5, 12_500),
        ("catch up", 3, 15_500),
        ("pages", 3, 12_500),
        ("find a tool", 2, 13_000),
        ("search", 1, 16_000),
        ("a mistake", 2, 1_000),
        ("hand off", 3, 2_000),
        ("return", 1, 1_000),
    ] {
        let (made, sent, answer) = meter.journey(journey);
        assert!(
            made <= calls && sent + answer <= bytes,
            "{journey} costs {made} calls and {} bytes, over its ceiling of {calls} and {bytes}:\n{report}",
            sent + answer
        );
    }
    world.finish().await;
}
