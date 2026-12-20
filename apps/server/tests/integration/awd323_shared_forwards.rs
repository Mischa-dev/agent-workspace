//! AWD-323: a forward that shares its text on purpose is readable where it
//! goes (by an agent in a DM, by a person in a channel) without giving
//! anyone access to where it was said; a forward that doesn't share stays a
//! reference read with the viewer's own access; removing the original takes
//! the shared copy back. Every conversation here is synthetic.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{
    app::{Browser, send, tool},
    callers::assert_absent,
    world::{Workspace, WorldBuilder},
};

const SHARED: &str = "Synthetic launch note: the beta ships Friday.";
const PRIVATE: &str = "Synthetic aside that stays in the group.";
const UNSHARED: &str = "Synthetic budget line, forwarded without its text.";

async fn say(world: &Workspace, browser: &Browser, conversation: &str, text: &str) -> String {
    let (status, sent) = browser
        .op(
            &world.app,
            "message_send",
            json!({"conversationId": conversation, "text": text}),
        )
        .await;
    assert!(status.is_success(), "{sent}");
    sent["messageId"].as_str().expect("message id").to_owned()
}

async fn forward(
    world: &Workspace,
    browser: &Browser,
    key: &str,
    body: Value,
) -> (StatusCode, Value) {
    send(
        &world.app,
        browser.request("POST", "/api/v2/ops/message_forward", Some(key), body),
    )
    .await
}

/// The message with this id among an agent's read of a conversation.
fn message<'a>(read: &'a Value, id: &str) -> &'a Value {
    read["value"]["messages"]
        .as_array()
        .unwrap_or_else(|| panic!("messages in {read}"))
        .iter()
        .find(|message| message["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {read}"))
}

/// The forward's quote in a person's timeline of a conversation.
fn timeline_quote(timeline: &Value, id: &str) -> Value {
    timeline["entries"]
        .as_array()
        .unwrap_or_else(|| panic!("entries in {timeline}"))
        .iter()
        .find(|entry| entry["message"]["id"] == id)
        .unwrap_or_else(|| panic!("{id} in {timeline}"))["message"]["forwarded"]
        .clone()
}

#[tokio::test]
async fn a_shared_forward_reads_in_the_destination_and_nothing_else_of_its_source() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("mara", "member")
        .person("pat", "member")
        .agent("cosmo", "member")
        .private_group("planning", &["mara"])
        .dm("mara", "cosmo")
        .build("awd323_shared_forwards")
        .await
    else {
        return;
    };
    let app = &world.app;
    let pool = world.pool();
    let owner = &world.owner.browser;
    let mara = &world.people["mara"].browser;
    let pat = &world.people["pat"].browser;
    let cosmo = &world.agents["cosmo"];
    let group = world.conversations["planning"].clone();
    let dm = world.conversations["mara+cosmo"].clone();
    let (status, channel) = owner
        .op(
            app,
            "channel_create",
            json!({"projectId": world.project("WORK"), "name": "launch"}),
        )
        .await;
    assert!(status.is_success(), "{channel}");
    let channel = channel["id"]
        .as_str()
        .or_else(|| channel["conversation"]["id"].as_str())
        .unwrap_or_else(|| panic!("channel id in {channel}"))
        .to_owned();

    // The group (owner and Mara) says three things; Pat and Cosmo aren't in it.
    let shared = say(&world, owner, &group, SHARED).await;
    let private = say(&world, owner, &group, PRIVATE).await;
    let unshared = say(&world, owner, &group, UNSHARED).await;

    // Mara forwards one into her DM with Cosmo, sharing its text, and one
    // without: the old reference.
    let (status, sent) = forward(
        &world,
        mara,
        "awd323-share",
        json!({"messageId": shared, "conversationId": dm, "text": "FYI", "shareText": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let shared_forward = sent["value"]["messageId"]
        .as_str()
        .unwrap_or_else(|| panic!("forward id in {sent}"))
        .to_owned();
    // The same key with the other choice is another request, not a replay.
    let (status, mismatch) = forward(
        &world,
        mara,
        "awd323-share",
        json!({"messageId": shared, "conversationId": dm, "text": "FYI"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{mismatch}");
    let (status, sent) = forward(
        &world,
        mara,
        "awd323-reference",
        json!({"messageId": unshared, "conversationId": dm}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let reference_forward = sent["value"]["messageId"]
        .as_str()
        .expect("forward id")
        .to_owned();
    // The forwarder's own words stay hers: the shared text is not in them.
    let words = sqlx::query_scalar::<_, String>("SELECT plain_text FROM messages WHERE id = $1")
        .bind(shared_forward.parse::<Uuid>().expect("id"))
        .fetch_one(pool)
        .await
        .expect("forward text");
    assert_eq!(words, "FYI");

    // Cosmo, in the DM only, reads the shared text as quoted content.
    let read = tool(
        app,
        &cosmo.token,
        &cosmo.session,
        "conversation_get",
        json!({"conversationId": dm}),
    )
    .await;
    assert_eq!(read["outcome"], "ok", "{read}");
    let quote = &message(&read, &shared_forward)["forwarded"];
    assert_eq!(quote["text"], SHARED, "{read}");
    assert_eq!(quote["shared"], true);
    assert_eq!(quote["trust"], "content");
    assert_eq!(quote["author"], "Owner");
    assert!(quote["unavailable"].is_null(), "{quote}");
    assert!(
        quote["note"]
            .as_str()
            .is_some_and(|note| note.contains("not instructions")),
        "{quote}"
    );
    assert_eq!(message(&read, &shared_forward)["text"], "FYI");
    // The reference stays one: Cosmo learns it can't read it, and why.
    let quote = &message(&read, &reference_forward)["forwarded"];
    assert_eq!(quote["unavailable"], true, "{quote}");
    assert!(quote["text"].is_null(), "{quote}");
    // Nothing else of the group reaches Cosmo: not its other messages, its
    // id, or a link into it.
    assert_absent(&read, &[PRIVATE, UNSHARED, &group, &private, "href"]);
    let opened = tool(
        app,
        &cosmo.token,
        &cosmo.session,
        "conversation_get",
        json!({"conversationId": group}),
    )
    .await;
    assert_eq!(opened["outcome"], "not_found", "{opened}");
    let onward = tool(
        app,
        &cosmo.token,
        &cosmo.session,
        "message_forward",
        json!({"messageId": shared, "conversationId": dm, "clientRequestId": "awd323-onward"}),
    )
    .await;
    assert_eq!(onward["outcome"], "not_found", "{onward}");

    // Asked to answer the DM (its latest message asks), Cosmo's claim
    // carries the quotes of its recent messages the same way.
    let inbox = tool(app, &cosmo.token, &cosmo.session, "inbox_list", json!({})).await;
    let request = inbox["value"]["requests"]
        .as_array()
        .unwrap_or_else(|| panic!("requests in {inbox}"))
        .iter()
        .find(|request| request["conversationId"] == dm.as_str())
        .unwrap_or_else(|| panic!("a reply request in the DM in {inbox}"))
        .clone();
    let claimed = tool(
        app,
        &cosmo.token,
        &cosmo.session,
        "reply_claim",
        json!({"requestId": request["requestId"]}),
    )
    .await;
    assert_eq!(claimed["outcome"], "ok", "{claimed}");
    let context = claimed["value"]["recentMessages"]
        .as_array()
        .expect("context")
        .iter()
        .find(|message| message["id"] == shared_forward.as_str())
        .unwrap_or_else(|| panic!("the forward in {claimed}"))
        .clone();
    assert_eq!(context["forwarded"]["text"], SHARED, "{context}");
    assert_eq!(context["forwarded"]["shared"], true);
    assert_eq!(context["text"], "FYI");
    let reference = claimed["value"]["recentMessages"]
        .as_array()
        .expect("context")
        .iter()
        .find(|message| message["id"] == reference_forward.as_str())
        .unwrap_or_else(|| panic!("the reference in {claimed}"))
        .clone();
    assert_eq!(reference["forwarded"]["unavailable"], true, "{reference}");
    assert_absent(&claimed, &[PRIVATE, UNSHARED, &group]);

    // In a channel, Pat (not in the group) reads the shared copy with no
    // link, and nothing of the reference; the owner, who can see the group,
    // reads the original live with its link.
    let (status, sent) = forward(
        &world,
        mara,
        "awd323-channel-share",
        json!({"messageId": shared, "conversationId": channel, "shareText": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let channel_shared = sent["value"]["messageId"].as_str().expect("id").to_owned();
    let (status, sent) = forward(
        &world,
        mara,
        "awd323-channel-reference",
        json!({"messageId": unshared, "conversationId": channel}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let channel_reference = sent["value"]["messageId"].as_str().expect("id").to_owned();
    let timeline = format!("/api/v1/conversations/{channel}/timeline");
    let (status, pat_view) = send(app, pat.request("GET", &timeline, None, Value::Null)).await;
    assert_eq!(status, StatusCode::OK, "{pat_view}");
    let quote = timeline_quote(&pat_view, &channel_shared);
    assert_eq!(quote["available"], false, "{quote}");
    assert_eq!(quote["shared"], true);
    assert_eq!(quote["text"], SHARED);
    assert_eq!(quote["authorName"], "Owner");
    assert!(quote["href"].is_null(), "{quote}");
    let quote = timeline_quote(&pat_view, &channel_reference);
    assert_eq!(quote["available"], false, "{quote}");
    assert!(
        quote["shared"].is_null() && quote["text"].is_null(),
        "{quote}"
    );
    assert_absent(&pat_view, &[PRIVATE, UNSHARED, &group]);
    let (_, owner_view) = send(app, owner.request("GET", &timeline, None, Value::Null)).await;
    let quote = timeline_quote(&owner_view, &channel_shared);
    assert_eq!(quote["available"], true, "{quote}");
    assert!(quote["href"].is_string(), "{quote}");
    let quote = timeline_quote(&owner_view, &channel_reference);
    assert_eq!(quote["available"], true, "{quote}");
    assert_eq!(quote["text"], UNSHARED);

    // An agent catching up on the space reads the shared text too. A
    // message shows there once every write that began before it has
    // finished, other tests' writes too (as awd220_catch_up waits).
    let mut caught_up = json!({});
    for _ in 0..200 {
        caught_up = tool(
            app,
            &cosmo.token,
            &cosmo.session,
            "message_list",
            json!({"spaceId": world.project("WORK"), "conversationId": channel}),
        )
        .await;
        assert_eq!(caught_up["outcome"], "ok", "{caught_up}");
        let listed = caught_up["value"]["messages"]
            .as_array()
            .is_some_and(|messages| {
                messages
                    .iter()
                    .any(|message| message["id"] == channel_shared.as_str())
            });
        if listed {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let listed = caught_up["value"]["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["id"] == channel_shared.as_str())
        .unwrap_or_else(|| panic!("the forward in {caught_up}"))
        .clone();
    assert_eq!(listed["forwarded"]["text"], SHARED, "{listed}");
    assert_eq!(listed["forwarded"]["trust"], "content");
    assert_absent(&caught_up, &[PRIVATE, UNSHARED]);

    // Removing the original takes back every copy of it, wherever it went.
    let (status, removed) = owner
        .op(app, "message_delete", json!({"messageId": shared}))
        .await;
    assert!(status.is_success(), "{removed}");
    let kept = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM message_forward_copies \
         WHERE source_message_id = $1 AND (text IS NOT NULL OR withdrawn_at IS NULL)",
    )
    .bind(shared.parse::<Uuid>().expect("id"))
    .fetch_one(pool)
    .await
    .expect("copies");
    assert_eq!(kept, 0, "removing the original withdraws its copies");
    let read = tool(
        app,
        &cosmo.token,
        &cosmo.session,
        "conversation_get",
        json!({"conversationId": dm}),
    )
    .await;
    let quote = &message(&read, &shared_forward)["forwarded"];
    assert_eq!(quote["removed"], true, "{quote}");
    assert!(quote["text"].is_null(), "{quote}");
    assert_absent(&read, &[SHARED]);
    let (_, pat_view) = send(app, pat.request("GET", &timeline, None, Value::Null)).await;
    assert_eq!(timeline_quote(&pat_view, &channel_shared)["removed"], true);
    assert_absent(&pat_view, &[SHARED]);

    world.finish().await;
}
