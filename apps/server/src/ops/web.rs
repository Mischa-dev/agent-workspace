//! The HTTP edge (ruling R4): one generated route for the web app and for
//! scripts.
//!
//! - `POST /api/v2/w/{workspace}/ops/{name}`: an operation in a workspace,
//!   named by its id or slug. A target in another workspace is `not_found`.
//! - `POST /api/v2/ops/{name}`: an operation whose target says where it acts
//!   (or, for a caller in one workspace, one that needs none named). The web
//!   app sends the workspace on screen as `x-current-workspace`, which is
//!   where such a call acts for someone who reaches several.
//! - `GET /api/v2/openapi.json`: the document for them (`codegen::openapi`).
//!
//! The body is the operation's input. A session cookie (with the CSRF
//! header) makes the web edge, a bearer token the public API edge; a request
//! carrying both is refused, so a script's token never rides on a browser's
//! session or the other way round. A write's request id is the
//! `Idempotency-Key` header, which every write on this route must carry
//! (ruling R52); `?preview=true` runs an operation that has a
//! preview and rolls it back. The answer is the envelope, with the status
//! its outcome maps to. Failing to sign in or the CSRF check answers as
//! every other route does.

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};

use base64::Engine as _;

use super::{
    Caller, DispatchRequest, Edge, OpError, Unkeyed,
    dispatch::{Answer, dispatch},
    registry, target,
};
use crate::{AppState, auth, error::AppError, mcp};

/// The workspace the web app has on screen, by id or slug, sent with every
/// call (`DispatchRequest::on_screen`).
pub(crate) const CURRENT_WORKSPACE_HEADER: &str = "x-current-workspace";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/openapi.json", get(openapi_document))
        .route(
            "/api/v2/w/{workspace}/ops/{name}",
            post(workspace_operation),
        )
        .route("/api/v2/ops/{name}", post(operation))
}

/// The v2 OpenAPI document, generated from the registry.
async fn openapi_document() -> Response {
    match super::codegen::openapi::document(&registry()) {
        Ok(document) => {
            let mut response = Json(document).into_response();
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            );
            response
        }
        Err(error) => {
            tracing::error!(%error, "the v2 OpenAPI document didn't generate");
            refused(&OpError::Unavailable)
        }
    }
}

async fn workspace_operation(
    State(state): State<AppState>,
    Path((workspace, name)): Path<(String, String)>,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    call(&state, Some(&workspace), &name, &uri, &headers, body).await
}

async fn operation(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    call(&state, None, &name, &uri, &headers, body).await
}

/// A v1 route kept as a wrapper over its operation (K2.5): the signed-in
/// person through the web edge, the `Idempotency-Key` header as the request
/// id. The operation's value on success; its envelope, with the status its
/// outcome maps to, on a refusal. The route checks CSRF itself, as before
/// (a read over `GET` has none to check).
pub(crate) async fn run_for_session(
    state: &AppState,
    headers: &HeaderMap,
    principal: &auth::AuthenticatedActor,
    name: &str,
    input: serde_json::Value,
) -> Result<serde_json::Value, Response> {
    let kind = super::context::actor_kind_of(&principal.actor_kind)
        .ok_or_else(|| AppError::AuthenticationRequired.into_response())?;
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let request = DispatchRequest {
        caller: Caller::person(principal.actor_id, kind),
        edge: Edge::Web {
            session_id: principal.session_id,
        },
        trace_id: text(crate::REQUEST_ID_HEADER.as_str()),
        workspace: None,
        on_screen: None,
        // v1 never asked for a request id: a write without one runs once.
        request_id: text("idempotency-key"),
        unkeyed: Unkeyed::RunOnce,
        preview: false,
        defer_long: false,
    };
    let mut outcome = dispatch(state, request, name, input).await;
    if outcome.status == StatusCode::OK && outcome.body["outcome"] == "ok" {
        return Ok(outcome.body["value"].take());
    }
    Err(answer(outcome))
}

fn answer(mut answer: Answer) -> Response {
    // Operations already select and bound these bytes under the caller's
    // access. Keep their value intact and carry the pictures beside it,
    // just as MCP carries them beside the structured result.
    if answer.is_ok() && !answer.pictures.is_empty() {
        let images = answer
            .pictures
            .into_iter()
            .map(|picture| {
                serde_json::json!({
                    "mimeType": picture.content_type,
                    "dataBase64": base64::engine::general_purpose::STANDARD.encode(picture.bytes),
                })
            })
            .collect::<Vec<_>>();
        answer.body["images"] = serde_json::Value::Array(images);
    }
    let retry_after = answer.body["details"]["retryAfterSeconds"]
        .as_u64()
        .filter(|_| {
            matches!(
                answer.status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
            )
        });
    let mut response = (answer.status, Json(answer.body)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(seconds) = retry_after
        && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
    {
        headers.insert(header::RETRY_AFTER, value);
    }
    response
}

fn refused(error: &OpError) -> Response {
    answer(Answer::error(error))
}

/// Who is calling, and through which edge.
pub(crate) async fn caller(
    state: &AppState,
    headers: &HeaderMap,
    writes: bool,
) -> Result<(Caller, Edge), Response> {
    let bearer = headers.contains_key(header::AUTHORIZATION);
    if bearer && auth::has_session_cookie(&state.config, headers) {
        return Err(refused(&OpError::invalid(
            "authorization",
            "Send a session or a bearer token, not both.",
        )));
    }
    if bearer {
        let key = mcp::exact_bearer_token(headers).unwrap_or("invalid");
        state
            .rate_limits
            .check_mcp_auth(key)
            .await
            .map_err(IntoResponse::into_response)?;
        let principal = match mcp::resolve_bearer_principal(state, headers).await {
            Ok(Some(principal)) => principal,
            Ok(None) => return Err(AppError::AuthenticationRequired.into_response()),
            Err(error) => return Err(refused(&OpError::logged("authenticate", &error))),
        };
        state
            .rate_limits
            .check_mcp_request(principal.credential_id)
            .await
            .map_err(IntoResponse::into_response)?;
        let caller = super::mcp::caller_of(state, &principal)
            .await
            .map_err(|error| refused(&error))?;
        return Ok((caller, Edge::of_public_api(&principal)));
    }
    let principal = match auth::load_authenticated_actor(state, headers).await {
        Ok(Some(principal)) => principal,
        Ok(None) => return Err(AppError::AuthenticationRequired.into_response()),
        Err(error) => return Err(error.into_response()),
    };
    if writes {
        auth::require_authenticated_write(state, headers, &principal).await
    } else {
        auth::require_csrf(&state.config, headers, &principal)
    }
    .map_err(IntoResponse::into_response)?;
    let kind = super::context::actor_kind_of(&principal.actor_kind)
        .ok_or_else(|| AppError::AuthenticationRequired.into_response())?;
    Ok((
        Caller::person(principal.actor_id, kind),
        Edge::Web {
            session_id: principal.session_id,
        },
    ))
}

async fn call(
    state: &AppState,
    workspace: Option<&str>,
    name: &str,
    uri: &Uri,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    let Some(meta) = registry().get(name).map(|entry| entry.meta.clone()) else {
        return refused(&OpError::not_found("That operation"));
    };
    let (caller, edge) = match caller(state, headers, meta.kind.writes()).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let Ok(bytes) = to_bytes(body, meta.max_body_bytes).await else {
        return refused(&OpError::TooLarge {
            limit_bytes: meta.max_body_bytes,
        });
    };
    let input = if bytes.iter().all(u8::is_ascii_whitespace) {
        serde_json::json!({})
    } else {
        match serde_json::from_slice(&bytes) {
            Ok(input) => input,
            Err(_) => {
                return refused(&OpError::invalid("body", "The body must be a JSON object."));
            }
        }
    };
    let workspace = match workspace {
        Some(named) => {
            let mut connection = match crate::db::scoped_tx(&state.pool).await {
                Ok(connection) => connection,
                Err(error) => return refused(&OpError::logged(meta.name, &error.into())),
            };
            match target::workspace_named(&mut connection, named).await {
                Ok(id) => Some(id),
                Err(error) => return refused(&error),
            }
        }
        None => None,
    };
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let preview = uri.query().is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair == "preview=true" || pair == "preview=1")
    });
    let request = DispatchRequest {
        caller,
        edge,
        trace_id: text(crate::REQUEST_ID_HEADER.as_str()),
        workspace,
        on_screen: text(CURRENT_WORKSPACE_HEADER),
        request_id: text("idempotency-key"),
        // The web app and scripts on v2 always send one (R52).
        unkeyed: Unkeyed::Refuse("Idempotency-Key"),
        preview,
        defer_long: false,
    };
    answer(dispatch(state, request, name, input).await)
}
