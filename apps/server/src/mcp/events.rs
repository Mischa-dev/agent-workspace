//! The MCP events extension at the MCP endpoint: what the three methods
//! (`events/list`, `events/subscribe`, `events/unsubscribe`) read and
//! answer, and the `events` capability in the handshake. What they do is in
//! `delivery::mcp_events`.
//!
//! They are protocol methods, not tools: a subscribe carries a signing
//! secret the app made for itself, which no model should be handed, so
//! none of this is in the tool list. Like a tool call, each runs as the
//! account the request's credential signed in, in that account's own
//! scope. Where its sign-in can act as more than one account (ruling R59),
//! a subscribe or unsubscribe says which with `actAs` among its arguments,
//! as a tool call does; the edge reads it before this does.

use axum::{
    body::{Body, Bytes},
    response::Response,
};
use futures_util::StreamExt as _;
use rmcp::{
    ErrorData, RoleServer,
    model::{CustomRequest, CustomResult, ErrorCode},
    service::RequestContext,
};
use serde_json::Value;

use crate::{
    AppState,
    delivery::mcp_events::{self, Refusal, Subscriber},
};

const LIST: &str = "events/list";
const SUBSCRIBE: &str = "events/subscribe";
const UNSUBSCRIBE: &str = "events/unsubscribe";

/// Answers one of the extension's methods; any other custom method is not
/// found, as before.
pub(super) async fn answer(
    state: &AppState,
    request: CustomRequest,
    context: RequestContext<RoleServer>,
) -> Result<CustomResult, ErrorData> {
    let CustomRequest { method, params, .. } = request;
    if ![LIST, SUBSCRIBE, UNSUBSCRIBE].contains(&method.as_str()) {
        return Err(ErrorData::new(ErrorCode::METHOD_NOT_FOUND, method, None));
    }
    // The endpoint admits no call without a credential; a call that has
    // none here was made some other way and holds no subscription.
    let principal = super::context_principal(&context).ok_or_else(|| {
        ErrorData::new(
            ErrorCode(mcp_events::code::FORBIDDEN),
            "Sign in to subscribe to events.",
            None,
        )
    })?;
    // R59: a subscription is one account's. The call named one its sign-in
    // can't act as, or none where it must.
    if method != LIST
        && let Some(refused) = super::context_refused(&context)
    {
        return Err(ErrorData::new(
            ErrorCode(mcp_events::code::INVALID_PARAMS),
            refused.0,
            None,
        ));
    }
    let accounts = super::context_choices(&context).schema();
    let scope = super::tool_scope(state, &context).await?;
    let answered = crate::tenancy::scoped(
        scope,
        Box::pin(async {
            if method == LIST {
                return mcp_events::list(params.as_ref(), accounts);
            }
            let caller = crate::ops::mcp::caller_of(state, &principal)
                .await
                .map_err(|_| Refusal::from(crate::error::AppError::Internal("read the caller")))?;
            // What signed in, beside who it acts as: the app's grant, or
            // the long-lived secret (an agent's own, or the one behind an
            // agent's grant). A short-lived token names neither.
            let who = Subscriber {
                caller,
                grant_id: principal.oauth_grant_id,
                credential_id: principal.mcp_credential_id,
                client_name: principal.client_name.clone(),
            };
            if method == SUBSCRIBE {
                mcp_events::subscribe(state, &who, params.as_ref()).await
            } else {
                mcp_events::unsubscribe(state, &who, params.as_ref()).await
            }
        }),
    )
    .await;
    answered
        .map(CustomResult::new)
        .map_err(|refusal| ErrorData::new(ErrorCode(refusal.code), refusal.message, refusal.data))
}

/// Whether the answer to `method` carries the server's capabilities: the
/// handshake of the revisions with sessions, and discovery on the one
/// without.
pub(super) fn carries_capabilities(method: &str) -> bool {
    matches!(method, "initialize" | "server/discover")
}

/// The most of a handshake answer held while looking for its capabilities;
/// one is a few kilobytes.
const MAX_HELD_BYTES: usize = 1024 * 1024;

/// Adds `events` to the capabilities in a handshake answer on its way out.
/// The MCP library's capability list has no place for an extension's own
/// entry at the top level, where clients look for this one, so it is added
/// to the answer itself: a JSON body once it is whole, or the first event
/// of a stream that carries capabilities, with everything else passed
/// through as it comes.
pub(super) fn advertise(response: Response) -> Response {
    if !response.status().is_success() {
        return response;
    }
    let event_stream = response
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let (mut parts, body) = response.into_parts();
    // The body grows by a few bytes.
    parts.headers.remove(http::header::CONTENT_LENGTH);
    let patch = Patch {
        event_stream,
        held: Vec::new(),
        done: false,
    };
    let patched = futures_util::stream::unfold(
        (body.into_data_stream(), patch, false),
        |(mut stream, mut patch, ended)| async move {
            if ended {
                return None;
            }
            loop {
                match stream.next().await {
                    Some(Ok(bytes)) => {
                        let out = patch.take(&bytes);
                        if !out.is_empty() {
                            return Some((Ok(Bytes::from(out)), (stream, patch, false)));
                        }
                    }
                    Some(Err(error)) => return Some((Err(error), (stream, patch, true))),
                    None => {
                        let rest = patch.finish();
                        return (!rest.is_empty())
                            .then(|| (Ok(Bytes::from(rest)), (stream, patch, true)));
                    }
                }
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(patched))
}

/// A handshake answer passing through, until its capabilities have been
/// added to.
struct Patch {
    event_stream: bool,
    held: Vec<u8>,
    done: bool,
}

impl Patch {
    /// Takes the next piece of the body and gives what can go out now.
    fn take(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.done {
            return bytes.to_vec();
        }
        self.held.extend_from_slice(bytes);
        if self.held.len() > MAX_HELD_BYTES {
            // Not a handshake answer anyone expects: let it through as it is.
            self.done = true;
            return std::mem::take(&mut self.held);
        }
        if !self.event_stream {
            // A JSON body is changed once it is whole.
            return Vec::new();
        }
        let mut out = Vec::new();
        while let Some((end, separator)) = super::event_end(&self.held) {
            let event = self.held.drain(..end + separator).collect::<Vec<_>>();
            let (text, blank_line) = event.split_at(end);
            match with_events_in_event(text) {
                Some(changed) => {
                    out.extend(changed);
                    out.extend_from_slice(blank_line);
                    self.done = true;
                    out.append(&mut self.held);
                    break;
                }
                None => out.extend(event),
            }
        }
        out
    }

    /// What is left once the body has ended.
    fn finish(&mut self) -> Vec<u8> {
        let rest = std::mem::take(&mut self.held);
        if self.done {
            return rest;
        }
        self.done = true;
        let changed = if self.event_stream {
            with_events_in_event(&rest)
        } else {
            with_events(&rest)
        };
        changed.unwrap_or(rest)
    }
}

/// A JSON-RPC answer with `events` among its capabilities, or `None` when
/// it isn't an answer that carries capabilities.
fn with_events(message: &[u8]) -> Option<Vec<u8>> {
    let mut message = serde_json::from_slice::<Value>(message).ok()?;
    let capabilities = message
        .get_mut("result")?
        .get_mut("capabilities")?
        .as_object_mut()?;
    capabilities
        .entry("events")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    serde_json::to_vec(&message).ok()
}

/// One server-sent event with `events` among the capabilities its data
/// carries; its other fields (an id, a retry time) stay as they are.
fn with_events_in_event(event: &[u8]) -> Option<Vec<u8>> {
    let event = std::str::from_utf8(event).ok()?;
    let changed = with_events(super::event_data(event)?.as_bytes())?;
    let changed = String::from_utf8(changed).ok()?;
    let mut lines = Vec::new();
    let mut written = false;
    for line in event.lines() {
        if !line.starts_with("data:") {
            lines.push(line.to_owned());
        } else if !written {
            lines.push(format!("data: {changed}"));
            written = true;
        }
    }
    Some(lines.join("\n").into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn through(event_stream: bool, pieces: &[&[u8]]) -> Vec<u8> {
        let mut patch = Patch {
            event_stream,
            held: Vec::new(),
            done: false,
        };
        let mut out = Vec::new();
        for piece in pieces {
            out.extend(patch.take(piece));
        }
        out.extend(patch.finish());
        out
    }

    #[test]
    fn a_json_handshake_answer_gains_the_capability() {
        let answer = json!({
            "jsonrpc": "2.0", "id": 1,
            "result": { "capabilities": { "tools": {} }, "supportedVersions": ["2026-07-28"] },
        })
        .to_string();
        // However the body is cut into pieces.
        let (first, second) = answer.as_bytes().split_at(17);
        let out = through(false, &[first, second]);
        let out = serde_json::from_slice::<Value>(&out).expect("json");
        assert_eq!(out["result"]["capabilities"]["events"], json!({}));
        assert_eq!(out["result"]["capabilities"]["tools"], json!({}));
        assert_eq!(out["result"]["supportedVersions"], json!(["2026-07-28"]));
        assert_eq!(out["id"], json!(1));
    }

    #[test]
    fn a_streamed_handshake_answer_gains_it_and_the_rest_passes_untouched() {
        let answer = json!({
            "jsonrpc": "2.0", "id": 7,
            "result": { "protocolVersion": "2025-03-26", "capabilities": { "tools": {} } },
        });
        let body = format!(
            "id: 0\nretry: 3000\ndata:\n\nid: 1\ndata: {answer}\n\n: keep-alive\n\ndata: {{\"later\":true}}\n\n"
        );
        let (first, second) = body.as_bytes().split_at(41);
        let out = String::from_utf8(through(true, &[first, second])).expect("text");
        let events = out.split("\n\n").collect::<Vec<_>>();
        // The priming event and what follows the answer are as they were.
        assert_eq!(events[0], "id: 0\nretry: 3000\ndata:");
        assert_eq!(events[2], ": keep-alive");
        assert_eq!(events[3], "data: {\"later\":true}");
        let (id, data) = events[1].split_once('\n').expect("two lines");
        assert_eq!(id, "id: 1");
        let data = serde_json::from_str::<Value>(data.strip_prefix("data: ").expect("data"))
            .expect("json");
        assert_eq!(
            data["result"]["capabilities"],
            json!({ "tools": {}, "events": {} })
        );
        assert_eq!(data["result"]["protocolVersion"], json!("2025-03-26"));
    }

    #[test]
    fn an_answer_without_capabilities_is_left_alone() {
        for body in [
            json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32600, "message": "no" } })
                .to_string(),
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": [] } }).to_string(),
            "not json".to_owned(),
        ] {
            assert_eq!(through(false, &[body.as_bytes()]), body.as_bytes());
            let stream = format!("data: {body}\n\n");
            assert_eq!(through(true, &[stream.as_bytes()]), stream.as_bytes());
        }
    }
}
