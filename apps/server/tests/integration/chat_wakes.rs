//! AWD-316/317. Real send, event sequencing, local start call, pickup
//! and reply. No service outside the test server and its loopback receiver.
use super::{
    start_calls::{
        Received, channel, id_of, mention, owner_op, point_at, post, push, receiver, start_call_for,
    },
    support::{
        app::{send, tool},
        world::{Workspace, WorldBuilder},
    },
};
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

fn text(words: &str) -> Value {
    json!({"version":1,"nodes":[{"type":"text","text":words}]})
}

fn events(received: &Received) -> Vec<Value> {
    received
        .lock()
        .expect("lock")
        .iter()
        .flat_map(|(_, body)| {
            let body: Value = serde_json::from_str(body).expect("post");
            let data: Value =
                serde_json::from_str(body["text"].as_str().expect("text")).expect("events");
            data["events"].as_array().expect("array").clone()
        })
        .collect()
}

async fn agent(world: &Workspace, op: &str, args: Value) -> Value {
    let rook = &world.agents["rook"];
    tool(&world.app, &rook.token, &rook.session, op, args).await
}

async fn settings(world: &Workspace, id: Uuid) -> Value {
    let (status, view) = owner_op(
        world,
        "agent_wake_get",
        json!({"connectionId":id,"space":world.project("WORK")}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view["value"].clone()
}

async fn save(world: &Workspace, id: Uuid, project: Value, ceiling: Value) -> Value {
    let old = settings(world, id).await;
    let input = json!({"connectionId":id,"space":world.project("WORK"),"expectedVersion":old["version"],
        "accountVersion":old["accountVersion"],"project":project,"ceiling":ceiling});
    let (status, result) = owner_op(world, "agent_wake_set", input.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_ne!(
        owner_op(world, "agent_wake_set", input).await.0,
        StatusCode::OK,
        "stale version"
    );
    result["value"].clone()
}

fn rules(room: &str, observe: bool) -> Value {
    json!({"futureMentions":true,"mentions":[],"allMessages":[room],"guidance":"Answer build questions.",
        "followUps":true,"observeOnly":observe})
}

async fn pickup(world: &Workspace, id: Uuid, event: &Value) -> Value {
    agent(
        world,
        "agent_wake_claim",
        json!({"connectionId":id,"space":world.project("WORK"),"eventId":event["id"],
        "clientRequestId":Uuid::now_v7().to_string()}),
    )
    .await
}

#[tokio::test]
async fn chat_wakes_observe_pass_reply_and_group_a_correction() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .person("lena", "member")
        .build("chat_wakes")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let id = id_of(&start_call_for(&world, rook).await);
    let state = point_at(&world, id, &origin).await;
    let room = channel(&world, "test-chat").await;
    assert_eq!(settings(&world, id).await["managed"], false);
    let saved = save(
        &world,
        id,
        rules(&room, true),
        json!({"mode":"owner","senders":[],"guidance":"Keep it brief."}),
    )
    .await;
    assert_eq!(saved["managed"], true);
    assert_eq!(saved["observeOnly"], true);
    post(&world, &room, "observe", text("Lunch at noon.")).await;
    push(&state, &world, id).await;
    assert!(events(&received).is_empty());
    assert_eq!(
        settings(&world, id).await["recent"][0]["delivery"],
        "observed"
    );
    // The account cap applies even to a later channel and to both events for a tag.
    let future = channel(&world, "new-room").await;
    let lena = &world.people["lena"].browser;
    let (status, sent) = send(
        &world.app,
        lena.request(
            "POST",
            &format!("/api/v1/conversations/{future}/messages"),
            Some("not-allowed"),
            json!({"content":mention("Hey ",rook)}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let (status, _) = send(
        &world.app,
        lena.request(
            "POST",
            &format!("/api/v2/w/{}/ops/agent_wake_get", world.organization),
            None,
            json!({"connectionId":id,"space":world.project("WORK")}),
        ),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    push(&state, &world, id).await;
    assert!(events(&received).is_empty());
    post(&world, &future, "direct", mention("Can you check? ", rook)).await;
    push(&state, &world, id).await;
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0]["chatWake"]["replyRequired"], true);
    assert_eq!(calls[0]["chatWake"]["space"], world.project("WORK"));
    let work = pickup(&world, id, &calls[0]).await;
    assert_eq!(work["outcome"], "ok", "{work}");
    assert_eq!(work["value"]["ownerGuidance"], "Keep it brief.");
    assert_ne!(pickup(&world, id, &calls[0]).await["outcome"], "ok");
    let request = &work["value"]["replyRequestId"];
    let claim = agent(&world, "reply_claim", json!({"requestId":request})).await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let thread = claim["value"]["request"]["threadId"]
        .as_str()
        .expect("answer thread");
    let sent = agent(
        &world,
        "reply_send",
        json!({"requestId":request,"generation":claim["value"]["request"]["generation"],
        "text":"The check is green.","final":true,"clientRequestId":"chat-answer"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let answer = sqlx::query_scalar::<_, Uuid>(
        "SELECT reply_message_id FROM reply_requests WHERE id=$1::uuid",
    )
    .bind(request.as_str().expect("request"))
    .fetch_one(world.pool())
    .await
    .expect("answer");
    // AWD-317: exact reply to one agent, then the same author's continuation five seconds later.
    let (status, sent) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/conversations/{thread}/messages"),
            Some("correction"),
            json!({"replyToMessageId":answer,"content":text("I meant the other build")}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 1);
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    post(&world, thread, "fragment", text("the one from yesterday")).await;
    push(&state, &world, id).await;
    sqlx::query(
        "UPDATE deliveries SET next_attempt_at=now() WHERE connection_id=$1 AND state='pending'",
    )
    .bind(id)
    .execute(world.pool())
    .await
    .expect("advance queue");
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[1]["chatWake"]["attention"], "followup");
    let work = pickup(&world, id, &calls[1]).await;
    assert_eq!(work["value"]["replyRequired"], false, "{work}");
    let pass = agent(
        &world,
        "reply_pass",
        json!({"requestId":work["value"]["replyRequestId"]}),
    )
    .await;
    assert_eq!(pass["outcome"], "ok", "{pass}");
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 2);
    let count =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM messages WHERE author_actor_id=$1")
            .bind(rook)
            .fetch_one(world.pool())
            .await
            .expect("messages");
    assert_eq!(count, 1, "the pass is silent");
    // An explicit different addressee wins, even in the same active
    // thread immediately after the two fragments.
    let (status,other) = send(&world.app,world.owner.browser.request(
        "POST",&format!("/api/v1/conversations/{thread}/messages"),
        Some("address-another-agent"),
        json!({"replyToMessageId":answer,"content":mention("Over to ",world.agents["pawn"].actor)}),
    )).await;
    assert_eq!(status, StatusCode::CREATED, "{other}");
    push(&state, &world, id).await;
    let pending = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM deliveries WHERE connection_id=$1 AND state='pending'",
    )
    .bind(id)
    .fetch_one(world.pool())
    .await
    .expect("no invitation");
    assert_eq!(pending, 0);
    assert_eq!(events(&received).len(), 2);
    // A post written during a dry run must never become a paid call,
    // even if the worker only scans it after the setting changes.
    post(&world, &room, "still-observing", text("An old update")).await;
    // Everyone with access still excludes self and automated ambient messages.
    save(
        &world,
        id,
        rules(&room, false),
        json!({"mode":"everyone","senders":[],"guidance":""}),
    )
    .await;
    let self_post = agent(
        &world,
        "message_send",
        json!({"conversationId":room,"text":"A status"}),
    )
    .await;
    assert_eq!(self_post["outcome"], "ok", "{self_post}");
    let pawn = &world.agents["pawn"];
    let other = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "message_send",
        json!({"conversationId":room,"text":"Hello"}),
    )
    .await;
    assert_eq!(other["outcome"], "ok", "{other}");
    post(&world, &room, "optional", text("A regular post")).await;
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(calls[2]["chatWake"]["attention"], "optional");
    let mut off = rules(&room, false);
    off["allMessages"] = json!([]);
    save(&world, id, off, Value::Null).await;
    assert_ne!(
        pickup(&world, id, &calls[2]).await["outcome"],
        "ok",
        "revoked after delivery"
    );
    post(&world, &room, "off", text("No more")).await;
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 3);
    check_followup_bursts(&world, &state, &received, id, thread, answer).await;
    // Both sides need current access. Losing the sender's project
    // membership after delivery invalidates even a known receipt.
    save(&world, id, rules(&room, false), Value::Null).await;
    let (status, sent) = send(
        &world.app,
        lena.request(
            "POST",
            &format!("/api/v1/conversations/{room}/messages"),
            Some("lose-access"),
            json!({"content":text("Can you look?")}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 5);
    sqlx::query(
        "UPDATE project_memberships SET enabled=false WHERE project_id=$1::uuid AND actor_id=$2",
    )
    .bind(world.project("WORK"))
    .bind(world.people["lena"].actor)
    .execute(world.pool())
    .await
    .expect("withdraw membership");
    assert_ne!(pickup(&world, id, &calls[4]).await["outcome"], "ok");
    world.finish().await;
}

// Exercise the real supersession and delayed delivery path. Both people are
// eligible here, so the sender control depends on adjacency, not the ceiling.
async fn check_followup_bursts(
    world: &Workspace,
    state: &agent_workspace_server::AppState,
    received: &Received,
    id: Uuid,
    thread: &str,
    answer: Uuid,
) {
    let before = events(received).len();
    let url = format!("/api/v1/conversations/{thread}/messages");
    for case in ["three", "other-author", "other-recipient", "timeout"] {
        let (status, sent) = send(
            &world.app,
            world.owner.browser.request(
                "POST",
                &url,
                Some(case),
                json!({"replyToMessageId":answer, "content":text("About the build")}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{sent}");
        push(state, world, id).await;
        // No receiver is running between push calls in this fixture.
        match case {
            "three" => {
                post(world, thread, "second-piece", text("from yesterday")).await;
                push(state, world, id).await;
                post(world, thread, "third-piece", text("in the desktop app")).await;
            }
            "other-author" => {
                let (status, sent) = send(
                    &world.app,
                    world.people["lena"].browser.request(
                        "POST",
                        &url,
                        Some("another-person"),
                        json!({"content":text("New topic")}),
                    ),
                )
                .await;
                assert_eq!(status, StatusCode::CREATED, "{sent}");
            }
            "other-recipient" => {
                post(
                    world,
                    thread,
                    "different-tag",
                    mention("Please check ", world.agents["pawn"].actor),
                )
                .await;
                post(world, thread, "after-tag", text("the docs")).await;
            }
            "timeout" => {
                tokio::time::sleep(std::time::Duration::from_secs(9)).await;
                post(world, thread, "after-window", text("Something else")).await;
            }
            _ => unreachable!(),
        }
        push(state, world, id).await;
        sqlx::query("UPDATE deliveries SET next_attempt_at=now() WHERE connection_id=$1 AND state='pending'")
            .bind(id).execute(world.pool()).await.expect("advance delay");
        push(state, world, id).await;
        let calls = events(received);
        assert_eq!(calls.len(), before + 1, "{case}: {calls:?}");
        if case == "three" {
            let wake = &calls[before];
            assert_eq!(wake["chatWake"]["attention"], "followup");
            let work = pickup(world, id, wake).await;
            assert_eq!(work["outcome"], "ok", "{work}");
            assert_eq!(work["value"]["replyRequired"], false);
            let pass = agent(
                world,
                "reply_pass",
                json!({"requestId":work["value"]["replyRequestId"]}),
            )
            .await;
            assert_eq!(pass["outcome"], "ok", "{pass}");
            assert_eq!(pickup(world, id, wake).await["outcome"], "not_found");
        }
    }
}

#[tokio::test]
async fn chat_wakes_bound_space_selection_and_recheck_queued_work() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .person("lena", "member")
        .build("chat_wakes_bound")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let (origin, received) = receiver(StatusCode::SERVICE_UNAVAILABLE, None).await;
    let id = id_of(&start_call_for(&world, rook).await);
    let state = point_at(&world, id, &origin).await;
    let room = channel(&world, "chosen").await;
    let quiet = channel(&world, "silent").await;
    let space = world.project("WORK");
    let (status, made) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{}/channels", world.project("MORE")),
            Some("channel-other"),
            json!({"name":"other-room"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let other = made["conversation"]["id"]
        .as_str()
        .or_else(|| made["id"].as_str())
        .expect("other");
    let (status,updated)=owner_op(&world,"connection_update",json!({"connectionId":id,"subscriptions":[{
        "kinds":["message.mentioned"],"reasons":["mentioned"],"conversationIds":[room],"spaceIds":[space],"includesDms":false
    }]})).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let view = settings(&world, id).await;
    let preview = view["channels"].as_array().expect("preview");
    assert!(
        preview
            .iter()
            .any(|c| c["id"] == room && c["manualMentions"] == true)
    );
    assert!(
        preview
            .iter()
            .any(|c| c["id"] == quiet && c["manualMentions"] == false)
    );
    assert!(preview.iter().all(|c| c["id"] != other));
    let (status,_)=owner_op(&world,"agent_wake_set",json!({"connectionId":id,"space":space,
        "accountVersion":view["accountVersion"],"expectedVersion":view["version"],"project":rules(other,false)})).await;
    assert_ne!(status, StatusCode::OK);
    let mut project = rules(&room, false);
    project["futureMentions"] = json!(false);
    project["senders"] = json!([world.owner.actor, world.people["lena"].actor]);
    save(
        &world,
        id,
        project.clone(),
        json!({"mode":"selected","senders":[world.owner.actor],"guidance":""}),
    )
    .await;
    post(&world, &quiet, "quiet", mention("Off ", rook)).await;
    post(&world, other, "other", mention("Other space ", rook)).await;
    let (status, sent) = send(
        &world.app,
        world.people["lena"].browser.request(
            "POST",
            &format!("/api/v1/conversations/{room}/messages"),
            Some("cap"),
            json!({"content":text("Local list cannot broaden the cap")}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    push(&state, &world, id).await;
    assert!(events(&received).is_empty());
    post(&world, &room, "allowed", mention("On ", rook)).await;
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 1);
    // A 503 also leaves a pending receipt. It cannot release work while
    // waiting, and ceases to be retryable as soon as policy is narrowed.
    let waiting = events(&received).remove(0);
    let early = pickup(&world, id, &waiting).await;
    assert_eq!(early["outcome"], "temporarily_unavailable", "{early}");
    assert_eq!(early["code"], "delivery_pending");
    assert_eq!(early["retryCategory"], "retry");
    assert!(early.get("value").is_none());
    project["senders"] = json!([world.people["lena"].actor]);
    save(&world, id, project, Value::Null).await;
    assert_eq!(pickup(&world, id, &waiting).await["outcome"], "not_found");
    let due = sqlx::query(
        "UPDATE deliveries SET next_attempt_at=now() WHERE connection_id=$1 AND state='pending'",
    )
    .bind(id)
    .execute(world.pool())
    .await
    .expect("advance failed post");
    assert_eq!(due.rows_affected(), 1);
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 1, "no retry after narrowing");
    let view = save(&world, id, Value::Null, Value::Null).await;
    assert_eq!(view["managed"], false);
    post(&world, &quiet, "manual", mention("Still off ", rook)).await;
    push(&state, &world, id).await;
    assert_eq!(events(&received).len(), 1);
    world.finish().await;
}

#[tokio::test]
async fn chat_wakes_preserve_global_selections_and_uneditable_channels() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("MORE")
        .agent("rook", "member")
        .person("lena", "member")
        .build("wake_retained")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let outside = world.people["lena"].actor;
    let space = world.project("WORK");
    let id = id_of(&start_call_for(&world, rook).await);
    let visible = channel(&world, "open").await;
    let hidden = channel(&world, "private").await;
    let blocked = channel(&world, "no-agent").await;
    let mut project = rules(&visible, true);
    project["futureMentions"] = json!(false);
    project["mentions"] = json!([hidden]);
    project["allMessages"] = json!([visible, blocked]);
    let selected = |ids: Vec<Uuid>, guidance: &str| json!({"mode":"selected","senders":ids,"guidance":guidance});
    let initial = save(
        &world,
        id,
        project.clone(),
        selected(vec![world.owner.actor, outside], ""),
    )
    .await;
    assert_eq!(initial["retainsOtherSenders"], false);
    let (status, rejected) = owner_op(&world,"agent_wake_set", json!({
        "connectionId":id,"space":space,"expectedVersion":initial["version"],"accountVersion":initial["accountVersion"],
        "ceiling":selected(vec![],"reject"),"project":null
    })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
    assert_eq!(rejected["field"], "senders");
    assert_eq!(settings(&world, id).await, initial);
    // Lena remains in MORE but leaves WORK. One channel becomes private
    // to the manager and the other is hidden even from that manager.
    sqlx::query(
        "UPDATE project_memberships SET enabled=false WHERE project_id=$1::uuid AND actor_id=$2",
    )
    .bind(space)
    .bind(outside)
    .execute(world.pool())
    .await
    .expect("left this project");
    sqlx::query("UPDATE conversations SET visibility='members' WHERE id IN ($1::uuid,$2::uuid)")
        .bind(&hidden)
        .bind(&blocked)
        .execute(world.pool())
        .await
        .expect("private");
    sqlx::query("DELETE FROM conversation_members WHERE conversation_id IN ($1::uuid,$2::uuid)")
        .bind(&hidden)
        .bind(&blocked)
        .execute(world.pool())
        .await
        .expect("clear membership");
    sqlx::query("INSERT INTO conversation_members (project_id,conversation_id,actor_id,added_by_actor_id,workspace_id) VALUES ($1::uuid,$2::uuid,$3,$3,$4)")
        .bind(space).bind(&blocked).bind(world.owner.actor).bind(world.organization).execute(world.pool()).await.expect("only owner");
    project["mentions"] = json!([]);
    project["allMessages"] = json!([visible]);
    let saved = save(&world, id, project.clone(), selected(vec![], "")).await;
    assert_eq!(saved["retainsOtherSenders"], true);
    assert!(!saved.to_string().contains(&outside.to_string()));
    assert!(!saved.to_string().contains(&hidden));
    assert!(
        saved["channels"]
            .as_array()
            .expect("channels")
            .iter()
            .any(|ch| ch["id"] == blocked && ch["accessible"] == false)
    );
    let guided = save(&world, id, project, selected(vec![], "Stay concise.")).await;
    assert_eq!(guided["ownerGuidance"], "Stay concise.");
    let ids = sqlx::query_scalar::<_, Vec<Uuid>>("SELECT wake_senders FROM actors WHERE id=$1")
        .bind(rook)
        .fetch_one(world.pool())
        .await
        .expect("global list");
    assert_eq!(ids, vec![outside]);
    let preserved = sqlx::query_scalar::<_,bool>("SELECT $2::uuid=ANY(mentions) AND $3::uuid=ANY(all_messages) FROM agent_chat_wakes WHERE connection_id=$1")
        .bind(id).bind(&hidden).bind(&blocked).fetch_one(world.pool()).await.expect("private rules");
    assert!(preserved);
    let cleared = save(&world, id, Value::Null, Value::Null).await;
    assert_eq!(cleared["managed"], false);
    world.finish().await;
}

#[tokio::test]
async fn chat_wakes_distinguish_direct_tags_from_optional_sources() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .agent("pawn", "member")
        .person("lee", "viewer")
        .connected_app("studio")
        .build("wake_origin")
        .await
    else {
        return;
    };
    let rook = world.agents["rook"].actor;
    let pawn = &world.agents["pawn"];
    let space = world.project("WORK");
    let (origin, received) = receiver(StatusCode::OK, None).await;
    let id = id_of(&start_call_for(&world, rook).await);
    let state = point_at(&world, id, &origin).await;
    let room = channel(&world, "studio").await;
    let other = channel(&world, "other").await;
    save(&world, id, rules(&room, false), Value::Null).await;
    for (account, expected) in [
        (world.owner.actor, true),
        (pawn.actor, false),
        (world.people["lee"].actor, false),
    ] {
        let (status, access) = owner_op(
            &world,
            "permissions_get",
            json!({"account":account,"spaceId":space}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{access}");
        assert_eq!(access["value"]["optionalChatWakes"], expected, "{access}");
    }
    let (status, rule) = owner_op(
        &world,
        "automation_create",
        json!({
            "projectId":space,"name":"Announce tasks","trigger":{"kind":"task_created"},
            "actions":[{"kind":"post_message","conversationId":room,"text":"New: {{task.title}}"}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rule}");
    super::start_calls::assign(&world, "WORK", world.owner.actor, "Desk check").await;
    super::w14_automations_and_api::pump(&state).await;
    let automatic=sqlx::query_scalar::<_,bool>("SELECT automated FROM messages WHERE conversation_id=$1::uuid AND author_actor_id=$2 AND plain_text LIKE '%Desk check%'")
        .bind(&room).bind(world.owner.actor).fetch_one(world.pool()).await.expect("rule posted as owner");
    assert!(automatic);
    let app = &world.apps["studio"];
    let via_app = tool(
        &world.app,
        &app.token,
        &app.session,
        "message_send",
        json!({"conversationId":room,"text":"App update"}),
    )
    .await;
    assert_eq!(via_app["outcome"], "ok", "{via_app}");
    push(&state, &world, id).await;
    assert!(events(&received).is_empty());
    // An authorized agent may still address a working note. It reuses
    // exactly the request created by the note and can pass silently.
    let note = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "message_send",
        json!({"conversationId":room,"content":mention("FYI ",rook),"note":true}),
    )
    .await;
    assert_eq!(note["outcome"], "ok", "{note}");
    let note_id = note["value"]["messageId"].as_str().expect("message");
    let request=sqlx::query_scalar::<_,Uuid>("SELECT id FROM reply_requests WHERE message_id=$1::uuid AND agent_actor_id=$2 AND NOT required")
        .bind(note_id).bind(rook).fetch_one(world.pool()).await.expect("note request");
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0]["chatWake"]["replyRequired"], false);
    let work = pickup(&world, id, &calls[0]).await;
    assert_eq!(
        work["value"]["replyRequestId"],
        request.to_string(),
        "{work}"
    );
    assert_eq!(work["value"]["replyRequired"], false);
    assert_eq!(
        agent(&world, "reply_pass", json!({"requestId":request})).await["outcome"],
        "ok"
    );
    assert_eq!(pickup(&world, id, &calls[0]).await["outcome"], "not_found");
    let direct = tool(
        &world.app,
        &pawn.token,
        &pawn.session,
        "message_send",
        json!({"conversationId":room,"content":mention("Please check ",rook)}),
    )
    .await;
    assert_eq!(direct["outcome"], "ok", "{direct}");
    push(&state, &world, id).await;
    let calls = events(&received);
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[1]["chatWake"]["replyRequired"], true);
    check_channel_time(&world, &state, &received, id, &room, &other).await;
    world.finish().await;
}

async fn check_channel_time(
    world: &Workspace,
    state: &agent_workspace_server::AppState,
    received: &Received,
    id: Uuid,
    room: &str,
    other: &str,
) {
    post(world, room, "before-edit", text("Still eligible")).await;
    push(state, world, id).await;
    let calls = events(received);
    assert_eq!(calls.len(), 3);
    post(world, other, "before-opt-in", text("Not yet included")).await;
    let mut both = rules(room, false);
    both["allMessages"] = json!([room, other]);
    save(world, id, both.clone(), Value::Null).await;
    let work = pickup(world, id, &calls[2]).await;
    assert_eq!(work["outcome"], "ok", "{work}");
    post(world, other, "after-opt-in", text("New question")).await;
    push(state, world, id).await;
    let calls = events(received);
    assert_eq!(calls.len(), 4, "{calls:?}");
    save(world, id, rules(room, false), Value::Null).await;
    assert_eq!(pickup(world, id, &calls[3]).await["outcome"], "not_found");
    save(world, id, both, Value::Null).await;
    assert_eq!(pickup(world, id, &calls[3]).await["outcome"], "not_found");
}
