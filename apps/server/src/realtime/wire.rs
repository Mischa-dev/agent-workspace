//! The frames a connection is sent (protocol 2, K5.9; the live contract
//! carries them, `docs/contracts/live.md`): every frame is an object with
//! a `type`; an event carries its position (as a string, since positions
//! can pass JavaScript's safe integers) around the notice's frame
//! (`realtime::frame`).
//!
//! `tests/fixtures/realtime_wire_v2.json` holds an example of every frame,
//! which the server's tests and the web's parse alike.

use serde_json::{Value, json};
use uuid::Uuid;

use super::documents::DocumentRef;

/// How far back a connection may resume from; further back, it refetches.
pub(crate) const RESUME_LIMIT: i64 = 5_000;
/// The most documents one connection watches at once.
pub(crate) const MAX_WATCHED: usize = 20;
/// The largest awareness state (a cursor, a selection) a client may send.
pub(crate) const MAX_AWARENESS_BYTES: usize = 1_024;
/// How long someone shows as typing after they last said so.
pub(crate) const TYPING_SHOWS_FOR: chrono::TimeDelta = chrono::TimeDelta::seconds(6);
pub(crate) fn presence(workspace: Uuid, account: Uuid, online: bool) -> String {
    json!({
        "type": "ephemeral",
        "kind": "presence",
        "workspaceId": workspace,
        "accountId": account,
        "online": online,
    })
    .to_string()
}

pub(crate) fn typing(conversation: Uuid, account: Uuid, until: &str) -> String {
    json!({
        "type": "ephemeral",
        "kind": "typing",
        "conversationId": conversation,
        "accountId": account,
        "until": until,
    })
    .to_string()
}

pub(crate) fn awareness(
    document: DocumentRef,
    connection: Uuid,
    account: Uuid,
    state: &Value,
) -> String {
    json!({
        "type": "ephemeral",
        "kind": "awareness",
        "document": document,
        "connection": connection,
        "accountId": account,
        "state": state,
    })
    .to_string()
}

pub(crate) fn document_update(
    document: DocumentRef,
    generation: Uuid,
    version: i64,
    update: &str,
) -> String {
    json!({
        "type": "ephemeral",
        "kind": "document.update",
        "document": document,
        "generation": generation,
        "version": version,
        "update": update,
    })
    .to_string()
}

/// A connection is in: where it is in the log, and what it is called in
/// the cursors it sends.
pub(crate) fn ready(position: i64, connection: Uuid) -> String {
    json!({
        "type": "ready",
        "contract": "live.1",
        "position": position.to_string(),
        "connection": connection,
    })
    .to_string()
}

/// An event: its position and its frame (`realtime::frame`).
pub(crate) fn event(position: i64, envelope: &str) -> String {
    format!("{{\"type\":\"event\",\"position\":\"{position}\",\"event\":{envelope}}}")
}

pub(crate) fn resync(reason: &str, position: i64) -> String {
    json!({ "type": "resync", "reason": reason, "position": position.to_string() }).to_string()
}

pub(crate) fn reconnect(after_ms: u64, reason: &str) -> String {
    json!({ "type": "reconnect", "afterMs": after_ms, "reason": reason }).to_string()
}

/// A streamed reply's next words.
pub(crate) fn stream_delta(conversation: Option<Uuid>, payload: &Value) -> String {
    let field = |snake: &str, camel: &str| {
        payload
            .get(camel)
            .or_else(|| payload.get(snake))
            .cloned()
            .unwrap_or(Value::Null)
    };
    json!({
        "type": "ephemeral",
        "kind": "stream.delta",
        "conversationId": conversation,
        "messageId": field("message_id", "messageId"),
        // Provider and ephemeral payloads name the run `agent_run_id`.
        "runId": match field("agent_run_id", "agentRunId") {
            Value::Null => field("run_id", "runId"),
            id => id,
        },
        "delta": field("delta", "delta"),
    })
    .to_string()
}

/// What changed in an agent's work on a reply request: the frame
/// `replies::live` made, with its kind.
pub(crate) fn reply_live(payload: &Value) -> String {
    let mut frame = json!({ "type": "ephemeral", "kind": "reply.live" });
    if let (Some(frame), Some(payload)) = (frame.as_object_mut(), payload.as_object()) {
        for (key, value) in payload {
            frame.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    frame.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streamed_delta_names_its_run() {
        let run = Uuid::now_v7();
        let frame: Value = serde_json::from_str(&stream_delta(
            None,
            &json!({"agent_run_id": run, "message_id": Uuid::now_v7(), "delta": "next"}),
        ))
        .expect("frame");
        assert_eq!(frame["runId"], json!(run));
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/realtime_wire_v2.json"))
            .expect("fixture")
    }

    /// Every server frame this module writes has the shape the shared
    /// fixture shows, key for key.
    #[test]
    fn server_frames_match_the_shared_fixture() {
        let fixture = fixture();
        let keys = |value: &Value| {
            let mut keys = value
                .as_object()
                .expect("object")
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            keys.sort();
            keys
        };
        let example = |kind: &str| {
            fixture["server"]
                .as_array()
                .expect("server frames")
                .iter()
                .find(|frame| {
                    let ty = frame["type"].as_str().unwrap_or_default();
                    ty == kind || frame["kind"].as_str() == Some(kind)
                })
                .unwrap_or_else(|| panic!("no {kind} frame in the fixture"))
                .clone()
        };
        let parse = |text: String| serde_json::from_str::<Value>(&text).expect("frame");
        let envelope = example("event")["event"].to_string();
        let written = [
            ("ready", parse(ready(18_350, Uuid::now_v7()))),
            ("event", parse(event(18_343, &envelope))),
            ("resync", parse(resync("too_far_behind", 40_112))),
            ("reconnect", parse(reconnect(1_800, "server_draining"))),
            (
                "stream.delta",
                parse(stream_delta(
                    Some(Uuid::now_v7()),
                    &json!({"message_id": Uuid::now_v7(), "delta": "next"}),
                )),
            ),
        ];
        let live = reply_live(&json!({
            "conversationId": Uuid::now_v7(), "requestId": Uuid::now_v7(),
            "agentId": Uuid::now_v7(), "generation": 1, "text": {"at": 0, "words": "Hi"},
        }));
        let page = DocumentRef {
            kind: super::super::documents::DocumentKind::Page,
            id: Uuid::now_v7(),
        };
        let written = written.into_iter().chain([
            ("reply.live", parse(live)),
            (
                "presence",
                parse(presence(Uuid::now_v7(), Uuid::now_v7(), true)),
            ),
            (
                "typing",
                parse(typing(
                    Uuid::now_v7(),
                    Uuid::now_v7(),
                    "2026-11-14T10:02:09Z",
                )),
            ),
            (
                "awareness",
                parse(awareness(
                    page,
                    Uuid::now_v7(),
                    Uuid::now_v7(),
                    &json!({"anchor": 1}),
                )),
            ),
            (
                "document.update",
                parse(document_update(page, Uuid::now_v7(), 42, "AQLy")),
            ),
        ]);
        for (kind, frame) in written {
            assert_eq!(keys(&frame), keys(&example(kind)), "{kind}");
        }
        // Positions are strings.
        assert!(parse(ready(1, Uuid::now_v7()))["position"].is_string());
    }
}
