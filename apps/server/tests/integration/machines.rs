//! The Machine view of an agent's home: an agent reports the machine it runs
//! on (machine_report), and only the agent and the people who manage it read
//! it back (machine_list). A report is replaced, not piled up.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use axum::body::to_bytes;

use super::support::{
    app::{mcp, send, tool},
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
    assert_eq!(unformatted["outcome"], "invalid_request", "{unformatted}");
    let refused = |body: &Value, said: &str| {
        assert_eq!(body["outcome"], "invalid_request", "{body}");
        assert!(body.to_string().contains(said), "{body}");
    };
    let huge = tool(&world.app, &rook.token, &rook.session, "machine_report", json!({ "machine": "x", "report": { "format": "machine-report/1", "recent": ["a".repeat(300_000)] } })).await;
    refused(&huge, "too large");
    // Small as text but larger as stored: measured the way the table keeps it.
    let ports = (0..4_000)
        .map(|port| json!({ "port": port, "address": "127.0.0.1", "pid": port }))
        .collect::<Vec<_>>();
    let text_size = json!(ports).to_string().len();
    assert!(text_size < 256 * 1024, "{text_size}");
    let wide = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "machine_report",
        json!({ "machine": "x", "report": { "format": "machine-report/1", "ports": ports } }),
    )
    .await;
    refused(&wide, "too large");
    let nul = tool(&world.app, &rook.token, &rook.session, "machine_report", json!({ "machine": "x", "report": { "format": "machine-report/1", "problems": ["a\u{0}b"] } })).await;
    refused(&nul, "NUL");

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
    assert_eq!(other["outcome"], "not_found", "{other}");
    assert!(!other.to_string().contains("Studio"), "{other}");
    // Nor can they forget it.
    let (status, _) = person_op(
        &world,
        "lena",
        "machine_delete",
        json!({ "account": rook.actor, "machine": "studio" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Held to its requester and acting for Lena, who doesn't manage it, rook
    // doesn't show her its machine either.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(world.project("WORK"))
    .bind(rook.actor)
    .execute(world.pool())
    .await
    .expect("rook's role is held to its requester");
    let run = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "run_create",
        json!({"spaceId": world.project("WORK"), "title": "For Lena", "cause": {"kind": "manual"}}),
    )
    .await;
    let run_id = run["value"]["run"]["runId"]
        .as_str()
        .unwrap_or_else(|| panic!("{run}"))
        .to_owned();
    for (asker, sees) in [
        (world.people["lena"].actor, false),
        (world.owner.actor, true),
    ] {
        sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
            .bind(&run_id)
            .bind(asker)
            .execute(world.pool())
            .await
            .expect("who asked for it");
        let shown = tool(
            &world.app,
            &rook.token,
            &rook.session,
            "machine_list",
            json!({"context": {"runId": run_id}}),
        )
        .await;
        assert_eq!(shown["outcome"] == "ok", sees, "{shown}");
        assert_eq!(shown.to_string().contains("Studio"), sees, "{shown}");
        if !sees {
            assert_eq!(shown["outcome"], "not_found", "{shown}");
            // Nor does it forget the machine for her.
            let forgot = tool(
                &world.app,
                &rook.token,
                &rook.session,
                "machine_delete",
                json!({"machine": "studio", "context": {"runId": run_id}}),
            )
            .await;
            assert_eq!(forgot["outcome"], "not_found", "{forgot}");
        }
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines")
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 1, "the machine is still there");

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

#[tokio::test]
async fn machines_stay_in_their_workspace_and_follow_agent_homes() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("agent_machines_scope")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let report_once = || {
        tool(
            &world.app,
            &rook.token,
            &rook.session,
            "machine_report",
            json!({ "machine": "studio", "report": report(0.5) }),
        )
    };
    let sent = report_once().await;
    assert_eq!(sent["outcome"], "ok", "{sent}");

    // With Agent homes off, the machine tools are off too.
    sqlx::query(
        "INSERT INTO module_installs (id, workspace_id, module_key, state) \
         VALUES (gen_random_uuid(), $1, 'agent_home', 'off')",
    )
    .bind(world.organization)
    .execute(world.pool())
    .await
    .expect("agent homes off");
    let off = report_once().await;
    assert_ne!(off["outcome"], "ok", "{off}");
    for (name, input) in [
        ("machine_list", json!({ "account": rook.actor })),
        (
            "machine_delete",
            json!({ "account": rook.actor, "machine": "studio" }),
        ),
    ] {
        let (status, body) = person_op(&world, "owner", name, input).await;
        assert_ne!(status, StatusCode::OK, "{name}: {body}");
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines WHERE account_id = $1")
        .bind(rook.actor)
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 1, "nothing was forgotten while it was off");
    sqlx::query(
        "DELETE FROM module_installs WHERE workspace_id = $1 AND module_key = 'agent_home'",
    )
    .bind(world.organization)
    .execute(world.pool())
    .await
    .expect("agent homes on");

    // Removed from the workspace, its reports go, and it can't send another.
    let version: i64 = sqlx::query_scalar(
        "SELECT version FROM organization_memberships WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(rook.actor)
    .fetch_one(world.pool())
    .await
    .expect("rook's membership");
    let (status, removed) = send(
        &world.app,
        world.owner.browser.request(
            "PATCH",
            &format!(
                "/api/v1/organizations/{}/members/{}",
                world.organization, rook.actor
            ),
            Some("remove-rook"),
            json!({ "expectedVersion": version, "enabled": false }),
        ),
    )
    .await;
    assert!(status.is_success(), "{removed}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines WHERE account_id = $1")
        .bind(rook.actor)
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 0, "its reports went with it");
    // Its token went with it: nothing it sends is kept.
    let after = mcp(
        &world.app,
        &rook.token,
        Some(&rook.session),
        json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": { "name": "machine_report", "arguments": { "machine": "studio", "report": report(0.5) } }
        }),
    )
    .await;
    let body = to_bytes(after.into_body(), 1_000_000).await.expect("body");
    assert!(!String::from_utf8_lossy(&body).contains("\"outcome\":\"ok\""));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_machines WHERE account_id = $1")
        .bind(rook.actor)
        .fetch_one(world.pool())
        .await
        .expect("count");
    assert_eq!(rows, 0, "a removed agent stores nothing here");

    // Someone who isn't in a workspace can't store a report there, even
    // knowing its id.
    let elsewhere = Uuid::now_v7();
    sqlx::query("INSERT INTO organizations (id, name, slug) VALUES ($1, 'Elsewhere', $2)")
        .bind(elsewhere)
        .bind(format!("elsewhere-{}", elsewhere.simple()))
        .execute(world.pool())
        .await
        .expect("another workspace");
    let (status, refused) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v2/w/{elsewhere}/ops/machine_report"),
            Some(&Uuid::now_v7().to_string()),
            json!({ "machine": "studio", "report": report(0.5) }),
        ),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{refused}");
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM agent_machines WHERE workspace_id = $1")
            .bind(elsewhere)
            .fetch_one(world.pool())
            .await
            .expect("count");
    assert_eq!(rows, 0, "an outsider stores nothing there");
    world.finish().await;
}
