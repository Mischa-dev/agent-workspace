//! The Machine view of an agent's home: an agent reports the machine it runs
//! on (machine_report), and only the agent and the people who manage it read
//! it back (machine_list). A report is replaced, not piled up.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    world::{Workspace, WorldBuilder},
};

fn report(load: f64) -> Value {
    json!({
        "format": "machine-report/1",
        "machine": { "name": "studio", "os": "linux 6.8", "cpus": 8, "load": [load, 0.1, 0.1] },
        "processes": [{ "name": "dev", "state": "running", "command": "npm run dev" }],
        "changes": [{ "id": 3, "kind": "service", "what": "Installed the service blog", "undo": ["run: systemctl --user disable --now blog"] }],
        "problems": []
    })
}

async fn person_op(world: &Workspace, who: &str, name: &str, input: Value) -> (StatusCode, Value) {
    let browser = if who == "owner" {
        &world.owner.browser
    } else {
        &world.people[who].browser
    };
    send(
        &world.app,
        browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{name}", world.organization),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

#[tokio::test]
async fn an_agent_reports_its_machine_and_only_it_and_its_managers_read_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("agent_machines")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];

    let sent = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "machine_report",
        json!({ "machine": "studio", "report": report(0.5) }),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    // The answer says which row was kept, never the report back.
    assert!(sent["value"]["id"].is_string(), "{sent}");
    assert_eq!(sent["value"]["name"], "studio");
    assert!(sent["value"].get("report").is_none(), "{sent}");
    // A second report replaces the first: one row per machine name, case aside.
    let again = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "machine_report",
        json!({ "machine": "Studio", "report": report(2.0) }),
    )
    .await;
    assert_eq!(again["outcome"], "ok", "{again}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines")
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 1);

    // A report must say its format, and stay small.
    let unformatted = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "machine_report",
        json!({ "machine": "x", "report": { "machine": {} } }),
    )
    .await;
    assert_ne!(unformatted["outcome"], "ok", "{unformatted}");
    let huge = tool(&world.app, &rook.token, &rook.session, "machine_report", json!({ "machine": "x", "report": { "format": "machine-report/1", "recent": ["a".repeat(250_000)] } })).await;
    assert_ne!(huge["outcome"], "ok", "{huge}");

    // The agent reads its own.
    let own = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "machine_list",
        json!({}),
    )
    .await;
    assert_eq!(
        own["value"]["machines"][0]["report"]["machine"]["load"][0], 2.0,
        "{own}"
    );

    // The workspace's owner manages its agents, and sees it.
    let (status, listed) = person_op(
        &world,
        "owner",
        "machine_list",
        json!({ "account": rook.actor }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let machines = &listed["value"]["machines"];
    assert_eq!(machines.as_array().map(Vec::len), Some(1), "{listed}");
    assert_eq!(machines[0]["name"], "Studio");
    assert_eq!(
        machines[0]["report"]["changes"][0]["what"],
        "Installed the service blog"
    );

    // A member who doesn't manage rook, and another agent, learn nothing.
    let (status, hidden) = person_op(
        &world,
        "lena",
        "machine_list",
        json!({ "account": rook.actor }),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{hidden}");
    assert!(
        !hidden.to_string().contains("studio") && !hidden.to_string().contains("Studio"),
        "{hidden}"
    );
    let other = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "machine_list",
        json!({ "account": rook.actor }),
    )
    .await;
    assert_ne!(other["outcome"], "ok", "{other}");
    assert!(!other.to_string().contains("Studio"), "{other}");
    // Nor can they forget it.
    let (status, _) = person_op(
        &world,
        "lena",
        "machine_delete",
        json!({ "account": rook.actor, "machine": "studio" }),
    )
    .await;
    assert_ne!(status, StatusCode::OK);

    // A manager forgets it; the next report brings it back.
    let (status, forgot) = person_op(
        &world,
        "owner",
        "machine_delete",
        json!({ "account": rook.actor, "machine": "studio" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{forgot}");
    assert_eq!(forgot["value"]["forgotten"], true, "{forgot}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines")
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 0);
    world.finish().await;
}
