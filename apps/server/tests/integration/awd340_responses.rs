//! AWD-340 part three: reviewing a response to an artifact, and the rules
//! that wait for it. The silent, costly failures: a review by someone who
//! may not read responses, a review that changes what was sent, a rule
//! that acts on a response nobody approved, a rule firing for a maker who
//! can't read responses, the same approval firing twice, and what someone
//! sent travelling in an event or a firing's record.

use agent_workspace_server::{
    AppState,
    jobs::{self, WorkerOptions},
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{connect_app, initialize, send, tool},
    callers::assert_absent,
    world::{Workspace, WorldBuilder},
};

async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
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
    let route = format!("/api/v2/w/{}/ops/{name}", world.organization);
    send(
        &world.app,
        browser.request("POST", &route, Some(&key), input),
    )
    .await
    .1
}

fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["outcome"], "ok", "{answer}");
    &answer["value"]
}

/// Sequences the log and runs due jobs until both are quiet.
async fn pump(state: &AppState) {
    let registry = jobs::default_registry();
    let options = WorkerOptions {
        concurrency: 1,
        poll_interval: std::time::Duration::from_millis(20),
        lease: std::time::Duration::from_secs(30),
        worker_id: "awd340-responses".to_owned(),
    };
    for _ in 0..10 {
        let handled = agent_workspace_server::events::catch_up(&state.pool)
            .await
            .expect("catch up");
        let ran = jobs::run_due(state, &registry, &options)
            .await
            .expect("run jobs");
        if handled == 0 && ran == 0 {
            return;
        }
    }
}

/// What rules told people, as text.
async fn told(world: &Workspace) -> Vec<String> {
    sqlx::query_scalar::<_, Value>(
        "SELECT detail FROM notifications WHERE kind = 'automation' ORDER BY created_at",
    )
    .fetch_all(world.pool())
    .await
    .expect("notifications")
    .iter()
    .map(Value::to_string)
    .collect()
}

#[tokio::test]
async fn a_reviewed_response_fires_a_rule_once_and_only_for_a_maker_who_reads_responses() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("OTHER")
        .person("mara", "admin")
        .person("lena", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build("awd340_responses")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let other = world.project("OTHER").to_owned();
    let form = |space: &str| {
        json!({
            "spaceId": space, "title": "Desk requests", "retention": "kept",
            "template": {"key": "form", "inputs": {
                "heading": "Desk requests",
                "fields": [{"id": "what", "label": "What do you need?"}],
            }},
        })
    };
    let made = op(&world, "rook", "artifact_create", form(&work)).await;
    let id = ok(&made)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned();
    let elsewhere = op(&world, "owner", "artifact_create", form(&other)).await;
    let elsewhere = ok(&elsewhere)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned();
    let send_one = |text: &'static str| json!({"artifactId": id, "channel": "responses", "payload": {"what": text}});
    let sent = op(
        &world,
        "lena",
        "artifact_response_send",
        send_one("wombatword desk"),
    )
    .await;
    let first = ok(&sent)["responseId"]
        .as_str()
        .expect("response")
        .to_owned();

    // Heard before any rule exists, so no rule made later fires for it.
    pump(&world.state).await;

    // It waits for a decision until someone makes one.
    let list = |review: Option<&'static str>| {
        let mut input = json!({"artifactId": id});
        if let Some(review) = review {
            input["review"] = json!(review);
        }
        input
    };
    let waiting = op(&world, "owner", "artifact_response_list", list(None)).await;
    assert_eq!(ok(&waiting)["waiting"], 1, "{waiting}");
    assert!(
        ok(&waiting)["responses"][0].get("review").is_none(),
        "{waiting}"
    );
    let none = op(
        &world,
        "owner",
        "artifact_response_list",
        list(Some("approved")),
    )
    .await;
    assert_eq!(
        ok(&none)["responses"].as_array().map(Vec::len),
        Some(0),
        "{none}"
    );
    let unknown = op(
        &world,
        "owner",
        "artifact_response_list",
        list(Some("maybe")),
    )
    .await;
    assert_eq!(unknown["outcome"], "invalid_request", "{unknown}");

    // Rules. One of the owner's waits for an approval, one hears every
    // response; lena makes one too, though her role doesn't read responses.
    let rule = |name: &str, trigger: Value, message: &str| {
        json!({"projectId": work, "name": name, "trigger": trigger,
               "actions": [{"kind": "notify", "recipients": "owner", "message": message}]})
    };
    let approved =
        json!({"kind": "response_reviewed", "artifactId": id, "decisions": ["approved"]});
    ok(&op(
        &world,
        "owner",
        "automation_create",
        rule(
            "Approved",
            approved.clone(),
            "Approved from {{response.sender}} on {{artifact.title}}: {{response.text}}",
        ),
    )
    .await);
    ok(&op(
        &world,
        "owner",
        "automation_create",
        rule(
            "Heard",
            json!({"kind": "response_received", "channel": "responses"}),
            "Came in on {{response.channel}}, {{response.decision}}",
        ),
    )
    .await);
    ok(&op(
        &world,
        "lena",
        "automation_create",
        rule("Mine", approved.clone(), "Leak {{response.text}}"),
    )
    .await);
    // A response rule takes no task conditions, names an artifact of its
    // own space, and knows two decisions.
    let mut conditioned = rule("No", approved.clone(), "x");
    conditioned["conditions"] = json!({"filters": {"priority": "high"}});
    let refused = op(&world, "owner", "automation_create", conditioned).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let foreign = op(
        &world,
        "owner",
        "automation_create",
        rule(
            "No",
            json!({"kind": "response_reviewed", "artifactId": elsewhere}),
            "x",
        ),
    )
    .await;
    assert_eq!(foreign["outcome"], "not_found", "{foreign}");
    let undecided = op(
        &world,
        "owner",
        "automation_create",
        rule(
            "No",
            json!({"kind": "response_reviewed", "decisions": ["waiting"]}),
            "x",
        ),
    )
    .await;
    assert_eq!(undecided["outcome"], "invalid_request", "{undecided}");

    // Only someone who reads responses decides about one.
    let review = |response: &str, decision: &str| json!({"artifactId": id, "responseId": response, "decision": decision});
    for who in ["lena", "rook", "vera"] {
        let denied = op(
            &world,
            who,
            "artifact_response_review",
            review(&first, "approved"),
        )
        .await;
        assert_eq!(denied["outcome"], "permission_denied", "{who}: {denied}");
        assert_absent(&denied, &["wombatword"]);
    }
    let missing = op(
        &world,
        "mara",
        "artifact_response_review",
        review(&Uuid::now_v7().to_string(), "approved"),
    )
    .await;
    assert_eq!(missing["outcome"], "not_found", "{missing}");
    let wrong = op(
        &world,
        "mara",
        "artifact_response_review",
        review(&first, "fine"),
    )
    .await;
    assert_eq!(wrong["outcome"], "invalid_request", "{wrong}");
    pump(&world.state).await;
    assert_eq!(told(&world).await, Vec::<String>::new());

    // An approval says who and when, and leaves what was sent as it was.
    let done = op(
        &world,
        "mara",
        "artifact_response_review",
        review(&first, "approved"),
    )
    .await;
    let done = ok(&done);
    assert_eq!(done["changed"], true, "{done}");
    assert_eq!(done["waiting"], 0, "{done}");
    assert_eq!(done["response"]["review"], "approved", "{done}");
    assert_eq!(
        done["response"]["reviewedBy"],
        world.people["mara"].actor.to_string(),
        "{done}"
    );
    assert!(done["response"]["reviewedAt"].is_string(), "{done}");
    assert_eq!(
        done["response"]["payload"],
        json!({"what": "wombatword desk"}),
        "{done}"
    );
    let again = op(
        &world,
        "mara",
        "artifact_response_review",
        review(&first, "approved"),
    )
    .await;
    assert_eq!(ok(&again)["changed"], false, "{again}");
    pump(&world.state).await;
    let after_approval = told(&world).await;
    assert_eq!(after_approval.len(), 1, "{after_approval:#?}");
    assert!(
        after_approval[0].contains("Approved from")
            && after_approval[0].contains("on Desk requests")
            && after_approval[0].contains("wombatword desk"),
        "{after_approval:#?}"
    );

    // Taking the decision back and approving again fires nothing new: a
    // response is acted on once for one decision.
    ok(&op(
        &world,
        "mara",
        "artifact_response_review",
        review(&first, "waiting"),
    )
    .await);
    ok(&op(
        &world,
        "owner",
        "artifact_response_review",
        review(&first, "approved"),
    )
    .await);
    pump(&world.state).await;
    assert_eq!(told(&world).await.len(), 1);

    // A second response is heard as it comes in, and a declined one never
    // reaches the rule that waits for an approval.
    let sent = op(
        &world,
        "rook",
        "artifact_response_send",
        send_one("numbatword chair"),
    )
    .await;
    let second = ok(&sent)["responseId"]
        .as_str()
        .expect("response")
        .to_owned();
    ok(&op(
        &world,
        "mara",
        "artifact_response_review",
        review(&second, "declined"),
    )
    .await);
    pump(&world.state).await;
    let all = told(&world).await;
    assert_eq!(all.len(), 2, "{all:#?}");
    assert!(
        all.iter()
            .any(|text| text.contains("Came in on responses, ")),
        "{all:#?}"
    );
    assert!(!all.iter().any(|text| text.contains("Leak")), "{all:#?}");
    assert!(
        !all.iter().any(|text| text.contains("numbatword")),
        "{all:#?}"
    );
    let declined = op(
        &world,
        "owner",
        "artifact_response_list",
        list(Some("declined")),
    )
    .await;
    assert_eq!(
        ok(&declined)["responses"][0]["id"],
        second.as_str(),
        "{declined}"
    );

    // Nothing that was sent is in an event or in a firing's own record.
    let events =
        sqlx::query_scalar::<_, Value>("SELECT payload FROM events WHERE thing_id = $1::uuid")
            .bind(&id)
            .fetch_all(world.pool())
            .await
            .expect("events");
    assert!(
        events
            .iter()
            .any(|event| event["decision"] == "approved" && event["responseId"] == first.as_str()),
        "{events:?}"
    );
    assert_absent(&json!(events), &["wombatword", "numbatword"]);
    let runs = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('subject', subject, 'summary', trigger_summary, \
                'key', dedupe_key) FROM automation_runs",
    )
    .fetch_all(world.pool())
    .await
    .expect("firings");
    assert!(!runs.is_empty());
    assert_absent(&json!(runs), &["wombatword", "numbatword"]);
    world.finish().await;
}

/// A rule a person makes through an app of theirs keeps to that app's
/// limit as it is when the rule fires: without "read responses" there, an
/// approval reaches none of what was sent through the rule.
#[tokio::test]
async fn a_rule_made_through_an_app_follows_that_apps_limit_on_responses() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("mara", "admin")
        .build("awd340_response_limits")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let made = op(
        &world,
        "owner",
        "artifact_create",
        json!({
            "spaceId": work, "title": "Desk requests", "retention": "kept",
            "template": {"key": "form", "inputs": {
                "heading": "Desk requests",
                "fields": [{"id": "what", "label": "What do you need?"}],
            }},
        }),
    )
    .await;
    let id = ok(&made)["artifact"]["id"]
        .as_str()
        .expect("artifact")
        .to_owned();

    // Mara makes the rule through her app, while it may read responses.
    let token = connect_app(
        &world.app,
        &world.people["mara"].browser,
        "Mara's app",
        "full",
    )
    .await;
    let session = initialize(&world.app, &token).await.expect("mara's app");
    let rule = tool(
        &world.app,
        &token,
        &session,
        "automation_create",
        json!({
            "projectId": work, "name": "Through an app",
            "trigger": {"kind": "response_reviewed", "artifactId": id, "decisions": ["approved"]},
            "actions": [{"kind": "notify", "recipients": "owner", "message": "Via app: {{response.text}}"}],
            "clientRequestId": Uuid::now_v7().to_string(),
        }),
    )
    .await;
    ok(&rule);

    let approve = |text: &'static str| {
        let world = &world;
        let id = id.clone();
        async move {
            let sent = op(
                world,
                "owner",
                "artifact_response_send",
                json!({"artifactId": id, "channel": "responses", "payload": {"what": text}}),
            )
            .await;
            let response = ok(&sent)["responseId"]
                .as_str()
                .expect("response")
                .to_owned();
            pump(&world.state).await;
            ok(&op(
                world,
                "owner",
                "artifact_response_review",
                json!({"artifactId": id, "responseId": response, "decision": "approved"}),
            )
            .await);
            pump(&world.state).await;
        }
    };

    // Her apps are then kept from reading responses: an approval fires
    // nothing through the rule, and nothing of what was sent is told.
    let capped = op(
        &world,
        "owner",
        "app_limit_set",
        json!({"account": "@mara", "permissions": ["tasks.view", "artifacts.use"]}),
    )
    .await;
    ok(&capped);
    approve("wombatword chair").await;
    let quiet = told(&world).await;
    assert_eq!(quiet, Vec::<String>::new(), "{quiet:#?}");

    // With the limit lifted the same rule fires for the next approval, so
    // the silence above was the limit and not a rule that never works.
    ok(&op(
        &world,
        "owner",
        "app_limit_set",
        json!({"account": "@mara", "lift": true}),
    )
    .await);
    approve("quokkaword lamp").await;
    let heard = told(&world).await;
    assert_eq!(heard.len(), 1, "{heard:#?}");
    assert!(
        heard[0].contains("Via app") && heard[0].contains("quokkaword lamp"),
        "{heard:#?}"
    );
    assert!(!heard[0].contains("wombatword"), "{heard:#?}");
}
