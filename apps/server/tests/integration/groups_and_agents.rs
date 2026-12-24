//! Two ways of being in a space that a check can miss without anything
//! failing out loud: a role that comes from a group (AWD-267), and an agent
//! asked about with no connection named (AWD-266). And what an agent hears
//! of a reaction to its message (AWD-335).

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{Browser, connect_app, initialize, send, tool},
    callers::{Agent, drain_events},
    two_workspaces::{add_person, login_as, string_at, two_workspaces},
    world::{Setup, Workspace, WorldBuilder},
};

async fn owner_op(world: &Workspace, name: &str, input: Value) -> Value {
    let route = format!("/api/v2/w/{}/ops/{name}", world.organization);
    let key = Uuid::now_v7().to_string();
    let answer = send(
        &world.app,
        world
            .owner
            .browser
            .request("POST", &route, Some(&key), input),
    )
    .await
    .1;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

async fn as_agent(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// The kinds of what an account has been told about a task, in order.
async fn told(world: &Workspace, account: Uuid, task: &str) -> Vec<String> {
    drain_events(&world.state).await;
    sqlx::query_scalar::<_, String>(
        "SELECT kind FROM notifications \
         WHERE recipient_actor_id = $1 AND work_item_id = $2::uuid ORDER BY created_at, id",
    )
    .bind(account)
    .bind(task)
    .fetch_all(world.pool())
    .await
    .expect("notifications")
}

/// Being given a task, and a change to one it follows, reach an agent in
/// the project as they reach a person there. Out of the project, neither
/// hears more.
#[tokio::test]
async fn a_task_s_people_are_told_whatever_kind_of_account_they_are() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("groups_and_agents_told")
        .await
    else {
        return;
    };
    let lena = world.people["lena"].actor;
    let rook = world.agents["rook"].actor;
    let work = world.project("WORK").to_owned();
    for account in [lena, rook] {
        let task = string_at(
            &owner_op(
                &world,
                "task_create",
                json!({"projectId": work, "title": "Yours", "assignee": account}),
            )
            .await,
            "/workItemId",
        );
        assert_eq!(told(&world, account, &task).await, ["assigned"]);

        let followed = string_at(
            &owner_op(
                &world,
                "task_create",
                json!({"projectId": work, "title": "Followed"}),
            )
            .await,
            "/workItemId",
        );
        sqlx::query(
            "INSERT INTO follows (workspace_id, space_id, account_id, target_kind, target_id, level, \
             created_by_account_id) VALUES ($1, $2::uuid, $3, 'task', $4::uuid, 'changes', $3)",
        )
        .bind(world.organization)
        .bind(&work)
        .bind(account)
        .bind(&followed)
        .execute(world.pool())
        .await
        .expect("follow");
        let retitle = async |title: &str| {
            let version =
                sqlx::query_scalar::<_, i64>("SELECT version FROM task_rows WHERE id = $1::uuid")
                    .bind(&followed)
                    .fetch_one(world.pool())
                    .await
                    .expect("version");
            owner_op(
                &world,
                "task_update",
                json!({"workItemId": followed, "title": title, "expectedVersion": version}),
            )
            .await;
        };
        retitle("Followed, renamed").await;
        assert_eq!(told(&world, account, &followed).await, ["task_changed"]);

        sqlx::query("DELETE FROM notifications WHERE recipient_actor_id = $1")
            .bind(account)
            .execute(world.pool())
            .await
            .expect("a clear inbox");
        owner_op(
            &world,
            "space_member_remove",
            json!({"spaceId": work, "account": account}),
        )
        .await;
        retitle("Followed, renamed again").await;
        assert!(told(&world, account, &followed).await.is_empty());
    }
    world.finish().await;
}

/// Someone whose own role sees neither tasks nor code sees both in a space
/// where their group's role does, and stops when they leave the group.
#[tokio::test]
async fn a_group_s_role_opens_tasks_and_code_on_every_page() {
    let Some(two) = two_workspaces("groups_and_agents_code").await else {
        return;
    };
    let (app, a) = (&two.app, &two.a);
    let setup = Setup {
        app: app.clone(),
        browser: Browser {
            cookie: a.browser.cookie.clone(),
            csrf: a.browser.csrf.clone(),
        },
        organization_id: a.organization,
        pool: two.pool.clone(),
        cleanup: None,
    };
    let lena = add_person(
        &setup,
        &[&a.project, &a.space],
        "lena-narrow",
        "lenan",
        "Lena",
    )
    .await;
    super::privacy_inside_workspace::narrow(&setup, lena).await;
    let browser = login_as(app, "lena-narrow").await;
    let token = connect_app(app, &browser, "Lena's app", "full").await;
    let session = initialize(app, &token).await.expect("Lena's app");
    sqlx::query(
        r#"
        INSERT INTO run_changes (
            run_id, workspace_id, space_id, files, patch, truncated, reported_by_account_id
        )
        SELECT run.id, run.workspace_id, run.space_id, $2, '', false, agent_run.requesting_actor_id
        FROM runs run JOIN agent_runs agent_run ON agent_run.id = run.id
        WHERE run.id = $1
        "#,
    )
    .bind(a.run)
    .bind(json!([{"path": "src/quokka.rs", "status": "modified", "added": 1, "removed": 0}]))
    .execute(&two.pool)
    .await
    .expect("run changes");

    // What she reads: the task, a search for it, and the run's files.
    let reads = async || {
        let ask =
            async |name: &'static str, input: Value| tool(app, &token, &session, name, input).await;
        let task = ask("task_get", json!({"taskId": a.task})).await;
        let run = ask("run_detail_get", json!({"runId": a.run})).await;
        assert_eq!(run["outcome"], "ok", "the run itself stays: {run}");
        (task["outcome"] == "ok", run.to_string().contains("quokka"))
    };
    let owners = async |name: &str, input: Value| {
        let (status, answer) = setup.browser.op_in(app, a.organization, name, input).await;
        assert!(status.is_success(), "{name}: {answer}");
    };
    assert_eq!(reads().await, (false, false), "her own role");
    owners(
        "group_create",
        json!({"handle": "readers", "name": "Readers", "members": [lena]}),
    )
    .await;
    owners(
        "space_group_add",
        json!({"spaceId": a.project, "group": "@readers", "role": "member"}),
    )
    .await;
    assert_eq!(reads().await, (true, true), "her group's role");
    owners(
        "group_members_set",
        json!({"group": "readers", "remove": [lena]}),
    )
    .await;
    assert_eq!(reads().await, (false, false), "out of the group");
    two.finish().await;
}

/// A reaction to an agent's message reaches the agent as an event that says
/// who and with what, read as it is now: one taken back is not told, and
/// nobody hears of their own, or of one on somebody else's message.
#[tokio::test]
async fn an_agent_hears_a_reaction_to_its_message() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .build("groups_and_agents_reactions")
        .await
    else {
        return;
    };
    let rook = &world.agents["rook"];
    let pawn = &world.agents["pawn"];
    let events = async |agent: &Agent, cursor: &Value| {
        agent_workspace_server::events::catch_up(world.pool())
            .await
            .expect("sequence events");
        let arguments = if cursor.is_null() {
            json!({})
        } else {
            json!({"cursor": cursor})
        };
        let page = as_agent(&world, agent, "event_list", arguments).await;
        let reacted = page["events"]
            .as_array()
            .expect("events")
            .iter()
            .filter(|event| event["type"] == "message.reacted")
            .cloned()
            .collect::<Vec<_>>();
        (reacted, page["nextCursor"].clone())
    };
    let general = string_at(
        &owner_op(
            &world,
            "channel_create",
            json!({"projectId": world.project("WORK"), "name": "imports"}),
        )
        .await,
        "/id",
    );
    let sent = as_agent(
        &world,
        rook,
        "message_send",
        json!({"conversationId": general, "text": "The import is done."}),
    )
    .await;
    let message = string_at(&sent, "/messageId");
    let (_, start) = events(rook, &Value::Null).await;
    let (_, pawn_start) = events(pawn, &Value::Null).await;

    let react = async |emoji: &str, on: bool| {
        owner_op(
            &world,
            "message_react",
            json!({"messageId": message, "emoji": emoji, "reacted": on}),
        )
        .await;
    };
    react("check", true).await;
    react("eyes", true).await;
    react("eyes", false).await;
    as_agent(
        &world,
        rook,
        "message_react",
        json!({"messageId": message, "emoji": "tada"}),
    )
    .await;

    let (heard, next) = events(rook, &start).await;
    assert!(!heard.is_empty(), "rook hears the owner's reaction");
    for event in &heard {
        assert_eq!(event["reason"], "reacted", "{event}");
        assert_eq!(event["data"]["messageId"], message.as_str(), "{event}");
        assert_eq!(event["data"]["conversationId"], json!(general), "{event}");
        assert_eq!(
            event["actor"]["accountId"],
            json!(world.owner.actor),
            "{event}"
        );
        let names = event["data"]["reactions"]
            .as_array()
            .unwrap_or_else(|| panic!("reactions: {event}"))
            .iter()
            .map(|reaction| reaction["name"].clone())
            .collect::<Vec<_>>();
        assert_eq!(names, ["check"], "as they are now: {event}");
        assert!(!event.to_string().contains("import"), "ids only: {event}");
    }
    let (others, _) = events(pawn, &pawn_start).await;
    assert!(others.is_empty(), "not pawn's message: {others:?}");

    // Given and taken back before anyone looked: nothing to hear.
    react("check", false).await;
    let (quiet, _) = events(rook, &next).await;
    assert!(quiet.is_empty(), "{quiet:?}");
    world.finish().await;
}
