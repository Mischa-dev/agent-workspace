//! What a person sends an agent reaches it with the request (AWD-332): the
//! claim's messages list their files and the message each one quotes, and
//! file_get gives a download link for any of them. Silent when wrong: the
//! agent answers a picture or a voice note it never saw.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::json;
use uuid::Uuid;

use crate::support::{
    app::{mcp, send, tool},
    callers::drain_events,
    world::WorldBuilder,
};

#[tokio::test]
async fn an_agent_sees_the_files_and_quote_a_person_sends() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("agent_sees_attachments")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"].browser;
    let rook = &world.agents["rook"];
    let dm = world.conversations["lena+rook"].clone();

    let (status, first) = lena
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({"conversationId": dm, "text": "Here's the plan."}),
        )
        .await;
    assert!(status.is_success(), "{first}");
    let first = first["messageId"].as_str().expect("message").to_owned();

    let upload = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/conversations/{dm}/files?name=notes.txt"))
        .header("origin", "http://127.0.0.1:3100")
        .header("cookie", &lena.cookie)
        .header("x-csrf-token", &lena.csrf)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("bring snacks"))
        .expect("upload");
    let (status, file) = send(&world.app, upload).await;
    assert_eq!(status, StatusCode::CREATED, "{file}");
    let file_id = file["id"].as_str().expect("file").to_owned();

    // A file, quoting the first message.
    let (status, second) = lena
        .op_in(
            &world.app,
            world.organization,
            "message_send",
            json!({
                "conversationId": dm,
                "text": "this one",
                "attachmentIds": [file_id],
                "replyToMessageId": first,
            }),
        )
        .await;
    assert!(status.is_success(), "{second}");
    let second = second["messageId"].as_str().expect("message").to_owned();
    drain_events(&world.state).await;

    let request = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM reply_requests WHERE agent_actor_id = $1 AND message_id = $2::uuid",
    )
    .bind(rook.actor)
    .bind(&second)
    .fetch_one(world.pool())
    .await
    .expect("the message asks the agent");
    let claim = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "reply_claim",
        json!({"requestId": request}),
    )
    .await;
    assert_eq!(claim["outcome"], "ok", "{claim}");
    let messages = claim["value"]["recentMessages"]
        .as_array()
        .expect("recent messages");
    let asked = messages
        .iter()
        .find(|message| message["id"] == second.as_str())
        .expect("the message asked about");
    assert_eq!(asked["replyToMessageId"], first.as_str(), "{asked}");
    let files = asked["attachments"].as_array().expect("attachments");
    assert_eq!(files.len(), 1, "{asked}");
    assert_eq!(files[0]["fileId"], file_id.as_str());
    assert_eq!(files[0]["name"], "notes.txt");
    // A message without files says nothing about them.
    let plain = messages
        .iter()
        .find(|message| message["id"] == first.as_str())
        .expect("the first message");
    assert!(plain.get("attachments").is_none(), "{plain}");

    // A link to the bytes, whatever the file is.
    let linked = tool(
        &world.app,
        &rook.token,
        &rook.session,
        "file_get",
        json!({"fileId": file_id, "link": true}),
    )
    .await;
    assert_eq!(linked["outcome"], "ok", "{linked}");
    assert!(
        linked["value"]["downloadUrl"]
            .as_str()
            .is_some_and(|url| !url.is_empty()),
        "{linked}"
    );
    assert!(linked["value"].get("text").is_none(), "{linked}");

    world.finish().await;
}

/// A picture comes with the claim itself (AWD-369), to be looked at: an
/// agent that is only told of a file answers about one it never opened.
#[tokio::test]
async fn a_picture_comes_with_the_request_about_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("agent_sees_pictures")
        .await
    else {
        return;
    };
    let lena = &world.people["lena"].browser;
    let rook = &world.agents["rook"];
    let dm = world.conversations["lena+rook"].clone();
    let mut asked = Vec::new();
    for name in ["before.png", "after.png"] {
        let upload = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/conversations/{dm}/files?name={name}"))
            .header("origin", "http://127.0.0.1:3100")
            .header("cookie", &lena.cookie)
            .header("x-csrf-token", &lena.csrf)
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(PNG))
            .expect("upload");
        let (status, file) = send(&world.app, upload).await;
        assert_eq!(status, StatusCode::CREATED, "{file}");
        // A picture alone, with no words.
        let (status, sent) = lena
            .op_in(
                &world.app,
                world.organization,
                "message_send",
                json!({"conversationId": dm, "attachmentIds": [file["id"]]}),
            )
            .await;
        assert!(status.is_success(), "{sent}");
        asked.push(sent["messageId"].as_str().expect("message").to_owned());
    }
    let request = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM reply_requests WHERE agent_actor_id = $1 AND message_id = $2::uuid",
    )
    .bind(rook.actor)
    .bind(&asked[1])
    .fetch_one(world.pool())
    .await
    .expect("the picture asks the agent");
    let claim = async |arguments: serde_json::Value| {
        let response = mcp(
            &world.app,
            &rook.token,
            Some(&rook.session),
            json!({"jsonrpc": "2.0", "id": 77, "method": "tools/call",
                   "params": {"name": "reply_claim", "arguments": arguments}}),
        )
        .await;
        let bytes = to_bytes(response.into_body(), 4_000_000)
            .await
            .expect("body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf-8");
        let line = text
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .find(|line| !line.trim().is_empty())
            .unwrap_or(&text);
        let answer: serde_json::Value = serde_json::from_str(line).expect("json");
        answer["result"]["content"]
            .as_array()
            .unwrap_or_else(|| panic!("{answer}"))
            .iter()
            .map(|part| part["type"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    // The words first, then the one picture it was asked about.
    assert_eq!(
        claim(json!({"requestId": request})).await,
        ["text", "image"]
    );
    assert_eq!(
        claim(json!({"requestId": request, "pictures": false})).await,
        ["text"]
    );
    world.finish().await;
}

/// One pixel.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4,
    133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
