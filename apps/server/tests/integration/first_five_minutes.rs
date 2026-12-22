//! The first five minutes (AWD-349): setup's three steps, each read from
//! what happened between this person and an agent; ready-made teammates,
//! whose job reaches them; and a project planned with an agent from its
//! first message. The silent failures: a step ticked for somebody else's
//! chat, a job the agent never reads, and a retry that asks twice.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    callers::{Agent, Person},
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, person: &Person, op: &str, key: &str, input: Value) -> Value {
    let (_, body) = send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{op}", world.organization),
            Some(key),
            input,
        ),
    )
    .await;
    body
}

async fn done(world: &Workspace, person: &Person, name: &str, key: &str, input: Value) -> Value {
    let body = op(world, person, name, key, input).await;
    assert_eq!(body["outcome"], "ok", "{name}: {body}");
    body["value"].clone()
}

async fn setup(world: &Workspace, person: &Person, change: Option<Value>) -> Value {
    let (status, body) = send(
        &world.app,
        person.browser.request(
            if change.is_some() { "PUT" } else { "GET" },
            &format!("/api/v1/organizations/{}/onboarding", world.organization),
            None,
            change.unwrap_or(Value::Null),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// Each step as "name:done", "agent:later" or "hello:todo".
fn steps(setup: &Value) -> Vec<String> {
    setup["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|step| {
            let state = if step["done"] == true {
                "done"
            } else if step["skipped"] == true {
                "later"
            } else {
                "todo"
            };
            format!("{}:{state}", step["id"].as_str().expect("id"))
        })
        .collect()
}

async fn call(world: &Workspace, agent: &Agent, name: &str, arguments: Value) -> Value {
    let answer = tool(&world.app, &agent.token, &agent.session, name, arguments).await;
    assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
    answer["value"].clone()
}

/// The agent takes the one thing it is asked, as its app would: its inbox,
/// then a claim. The request's id, and what the claim answers.
async fn claim(world: &Workspace, agent: &Agent) -> (Value, Value) {
    let inbox = call(world, agent, "inbox_list", json!({})).await;
    let request = inbox["requests"][0]["requestId"].clone();
    assert!(request.is_string(), "{inbox}");
    let claimed = call(world, agent, "reply_claim", json!({"requestId": request})).await;
    (request, claimed)
}

/// The person's DM with the agent, and what they say in it.
async fn say(world: &Workspace, person: &Person, agent: Uuid, words: &str) -> String {
    let (status, dm) = send(
        &world.app,
        person.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({ "actorId": agent }),
        ),
    )
    .await;
    assert!(status.is_success(), "{dm}");
    let conversation = dm["conversation"]["id"].as_str().expect("DM").to_owned();
    let (status, sent) = send(
        &world.app,
        person.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": words}]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{sent}");
    conversation
}

#[tokio::test]
async fn setup_is_three_steps_read_from_what_happened() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("first_five_setup")
        .await
    else {
        return;
    };
    let owner = &world.owner;
    let lena = &world.people["lena"];
    let rook = &world.agents["rook"];

    // An agent that was added but never got in touch isn't in yet.
    sqlx::query("UPDATE external_agent_connections SET last_used_at = NULL WHERE actor_id = $1")
        .bind(rook.actor)
        .execute(world.pool())
        .await
        .expect("never used");
    sqlx::query("UPDATE agent_connections SET last_seen_at = NULL WHERE account_id = $1")
        .bind(rook.actor)
        .execute(world.pool())
        .await
        .expect("never seen");
    let fresh = setup(&world, owner, None).await;
    assert_eq!(
        steps(&fresh),
        ["name:done", "agent:todo", "hello:todo"],
        "{fresh}"
    );
    assert_eq!(fresh["nextStep"], "agent", "{fresh}");
    assert_eq!(fresh["agent"]["connected"], false, "{fresh}");
    assert_eq!(fresh["canAddAgents"], true, "{fresh}");

    // Leaving the agent for later leaves saying hi with it, and that's all
    // of setup; taking it back up brings both back.
    let later = setup(&world, owner, Some(json!({"skip": "agent"}))).await;
    assert_eq!(
        steps(&later),
        ["name:done", "agent:later", "hello:later"],
        "{later}"
    );
    assert_eq!(later["complete"], true, "{later}");
    let back = setup(&world, owner, Some(json!({"unskip": "agent"}))).await;
    assert_eq!(back["nextStep"], "agent", "{back}");
    for change in [
        json!({"skip": "name"}),
        json!({"skip": "github"}),
        json!({"confirm": "roles"}),
    ] {
        let (status, refused) = send(
            &world.app,
            owner.browser.request(
                "PUT",
                &format!("/api/v1/organizations/{}/onboarding", world.organization),
                None,
                change,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    }

    // More newer agents than setup reads, none of them ever in touch: they
    // come before rook, until rook is the one that is connected.
    for number in 0..25 {
        let agent = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO actors (id, kind, owner_workspace_id) VALUES ($1, 'external_agent', $2)",
        )
        .bind(agent)
        .bind(world.organization)
        .execute(world.pool())
        .await
        .expect("an agent never set up");
        sqlx::query(
            "INSERT INTO organization_actor_profiles \
                 (organization_id, actor_id, display_name, handle) VALUES ($1, $2, $3, $4)",
        )
        .bind(world.organization)
        .bind(agent)
        .bind(format!("Spare {number}"))
        .bind(format!("spare-{number}"))
        .execute(world.pool())
        .await
        .expect("its name");
        sqlx::query(
            "INSERT INTO organization_memberships (organization_id, actor_id, role) \
             VALUES ($1, $2, 'member')",
        )
        .bind(world.organization)
        .bind(agent)
        .execute(world.pool())
        .await
        .expect("its membership");
    }
    let crowded = setup(&world, owner, None).await;
    assert_eq!(crowded["nextStep"], "agent", "{crowded}");
    assert!(
        crowded["agent"]["handle"]
            .as_str()
            .is_some_and(|handle| handle.starts_with("spare-")),
        "{crowded}"
    );

    // It gets in touch: the second step ticks, for everyone.
    call(&world, rook, "briefing_get", json!({})).await;
    let connected = setup(&world, owner, None).await;
    assert_eq!(connected["nextStep"], "hello", "{connected}");
    assert_eq!(
        connected["agent"]["accountId"],
        rook.actor.to_string(),
        "{connected}"
    );

    // Saying hi isn't done until it answers.
    let conversation = say(&world, owner, rook.actor, "Hi! What can you help with?").await;
    let asked = setup(&world, owner, None).await;
    assert_eq!(asked["nextStep"], "hello", "{asked}");
    assert_eq!(asked["agent"]["conversationId"], conversation, "{asked}");

    // Nor is a working note, or what it says on the way to an answer: the
    // chat in setup shows neither.
    call(
        &world,
        rook,
        "message_send",
        json!({"conversationId": conversation, "text": "Reading the guide.", "note": true}),
    )
    .await;
    let (request, _) = claim(&world, rook).await;
    call(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "One moment.", "final": false}),
    )
    .await;
    let waiting = setup(&world, owner, None).await;
    assert_eq!(waiting["nextStep"], "hello", "{waiting}");
    call(
        &world,
        rook,
        "reply_send",
        json!({"requestId": request, "text": "Hi! Give me a task."}),
    )
    .await;
    let answered = setup(&world, owner, None).await;
    assert_eq!(
        steps(&answered),
        ["name:done", "agent:done", "hello:done"],
        "{answered}"
    );
    assert_eq!(answered["complete"], true, "{answered}");

    // The owner's chat is theirs: for lena, saying hi is still to do, and
    // nothing says there is a conversation.
    let hers = setup(&world, lena, None).await;
    assert_eq!(hers["nextStep"], "hello", "{hers}");
    assert_eq!(hers["agent"]["conversationId"], Value::Null, "{hers}");
    assert_eq!(hers["canAddAgents"], false, "{hers}");
    world.finish().await;
}

#[tokio::test]
async fn a_ready_made_teammate_reads_its_job_when_it_is_asked() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("first_five_teammates")
        .await
    else {
        return;
    };
    let owner = &world.owner;
    let listed = done(&world, owner, "teammate_list", "list", json!({})).await;
    let teammates = listed["teammates"].as_array().expect("teammates").clone();
    assert_eq!(teammates.len(), 3, "{listed}");
    let reviewer = teammates
        .iter()
        .find(|one| one["id"] == "reviewer")
        .expect("reviewer");

    let role = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM workspace_roles WHERE organization_id = $1 AND key = 'member'",
    )
    .bind(world.organization)
    .fetch_one(world.pool())
    .await
    .expect("member role");
    let made = done(
        &world,
        owner,
        "agent_create",
        "make-reviewer",
        json!({
            "displayName": reviewer["name"], "handle": reviewer["handle"],
            "roleId": role, "teammate": "reviewer",
        }),
    )
    .await;
    let account: Uuid = made["accountId"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .parse()
        .expect("uuid");
    let (guidance, title) = sqlx::query_as::<_, (Option<String>, Option<String>)>(
        "SELECT actor.wake_guidance, profile.title FROM actors actor \
         LEFT JOIN account_profiles profile ON profile.account_id = actor.id WHERE actor.id = $1",
    )
    .bind(account)
    .fetch_one(world.pool())
    .await
    .expect("the account");
    assert_eq!(guidance.as_deref(), reviewer["instructions"].as_str());
    assert_eq!(title.as_deref(), reviewer["title"].as_str());

    // It hasn't connected, and its maker is told so and what to do; anyone
    // else isn't told how it signs in.
    let check = done(
        &world,
        owner,
        "agent_connection_get",
        "check-reviewer",
        json!({"agent": account}),
    )
    .await;
    assert_eq!(check["state"], "waiting", "{check}");
    let last = check["checks"]
        .as_array()
        .and_then(|checks| checks.last())
        .expect("a check");
    assert_eq!(last["id"], "contact", "{check}");
    assert_eq!(last["remedy"], "new_setup_message", "{check}");
    let refused = op(
        &world,
        &world.people["lena"],
        "agent_connection_get",
        "check-lena",
        json!({"agent": account}),
    )
    .await;
    assert_ne!(refused["outcome"], "ok", "{refused}");

    // The next one offered goes by a handle nobody has.
    let again = done(&world, owner, "teammate_list", "list-again", json!({})).await;
    let offered = again["teammates"]
        .as_array()
        .expect("teammates")
        .iter()
        .find(|one| one["id"] == "reviewer")
        .expect("reviewer");
    assert_ne!(offered["handle"], reviewer["handle"], "{again}");

    // One that isn't on the list makes nobody.
    let refused = op(
        &world,
        owner,
        "agent_create",
        "make-nobody",
        json!({"displayName": "X", "handle": "xx", "roleId": role, "teammate": "wizard"}),
    )
    .await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");

    // Its job comes with what it is asked, whichever agent it is.
    let rook = &world.agents["rook"];
    let settings = done(
        &world,
        owner,
        "agent_settings_get",
        "rook-now",
        json!({"agent": rook.actor}),
    )
    .await;
    done(
        &world,
        owner,
        "agent_settings_set",
        "rooks-job",
        json!({
            "agent": rook.actor,
            "expectedVersion": settings["version"],
            "instructions": reviewer["instructions"],
        }),
    )
    .await;
    say(&world, owner, rook.actor, "Could you look at this?").await;
    // The agent itself can ask what stands between it and an answer.
    let own = call(&world, rook, "agent_connection_get", json!({})).await;
    assert_eq!(own["handle"], "rook", "{own}");
    let steps = own["checks"].as_array().expect("checks");
    assert!(
        steps
            .iter()
            .any(|step| step["id"] == "answer" && step["state"] == "waiting"),
        "{own}"
    );
    let (_, claimed) = claim(&world, rook).await;
    assert!(
        claimed
            .to_string()
            .contains(&reviewer["instructions"].as_str().expect("job")[..40]),
        "{claimed}"
    );
    world.finish().await;
}

#[tokio::test]
async fn a_project_is_planned_with_an_agent_from_its_first_message() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .agent("wren", "member")
        .build("first_five_plan")
        .await
    else {
        return;
    };
    let owner = &world.owner;
    let lena = &world.people["lena"];
    let rook = &world.agents["rook"];
    // A project starts with a chat.
    let made = done(
        &world,
        owner,
        "space_create",
        "garden",
        json!({"key": "GARDEN", "name": "Garden"}),
    )
    .await;
    let garden = made["id"].as_str().expect("space").to_owned();
    let channels = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM conversations WHERE project_id = $1::uuid AND kind = 'channel'",
    )
    .bind(&garden)
    .fetch_all(world.pool())
    .await
    .expect("channels");
    assert_eq!(channels.len(), 1, "{channels:?}");
    assert_eq!(channels[0].1, "general");

    let ask = json!({"spaceId": garden, "account": "@rook", "about": "Six raised beds by May."});
    let asked = done(&world, owner, "space_plan_ask", "plan-garden", ask.clone()).await;
    assert_eq!(asked["conversationId"], channels[0].0.to_string());
    assert_eq!(asked["added"], true, "{asked}");
    // A retry finds the first message, even when the project's first
    // channel was archived in between.
    for archived in [false, true, false] {
        sqlx::query(
            "UPDATE conversations SET archived_at = CASE WHEN $2 THEN now() END,
                    archived_by_actor_id = CASE WHEN $2 THEN $3::uuid END
             WHERE id = $1",
        )
        .bind(channels[0].0)
        .bind(archived)
        .bind(owner.actor)
        .execute(world.pool())
        .await
        .expect("archive");
        let again = done(&world, owner, "space_plan_ask", "plan-garden", ask.clone()).await;
        assert_eq!(again, asked, "archived: {archived}");
    }
    let said = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT message.author_actor_id, message.plain_text FROM messages message
         JOIN conversations channel ON channel.id = message.conversation_id
         WHERE channel.project_id = $1::uuid",
    )
    .bind(&garden)
    .fetch_all(world.pool())
    .await
    .expect("messages");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, owner.actor, "it is the person who asks");
    assert!(said[0].1.contains("Six raised beds by May."), "{said:?}");
    // The agent is asked to answer, as anyone mentioned there is.
    let (_, claimed) = claim(&world, rook).await;
    assert!(claimed.to_string().contains("Six raised beds"), "{claimed}");

    // Someone who can't add people can ask who is there, and nobody else;
    // a project they aren't in isn't theirs to ask in.
    let work = world.project("WORK");
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(work)
        .bind(world.agents["wren"].actor)
        .execute(world.pool())
        .await
        .expect("wren isn't in it");
    let theirs = done(
        &world,
        lena,
        "space_plan_ask",
        "lena-rook",
        json!({"spaceId": work, "account": rook.actor}),
    )
    .await;
    assert_eq!(theirs["added"], false, "{theirs}");
    let refused = op(
        &world,
        lena,
        "space_plan_ask",
        "lena-wren",
        json!({"spaceId": work, "account": "wren"}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let hidden = op(
        &world,
        lena,
        "space_plan_ask",
        "lena-garden",
        json!({"spaceId": garden, "account": "rook"}),
    )
    .await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2",
    )
    .bind(work)
    .bind(world.agents["wren"].actor)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(count, 0);
    world.finish().await;
}
