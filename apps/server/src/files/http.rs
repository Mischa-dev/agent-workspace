//! The browser's file routes: upload into a conversation, a task or another
//! thing (a page, C1.33), list a task's files, read a file, what it is or
//! its preview, and remove one.
//!
//! Uploads are the raw bytes as the request body, with the file's name in
//! `?name=` and its type in `Content-Type`, so a large file is never
//! base64-encoded or held twice.

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    Destination, FileRow, FileStore, FileView, MAX_UPLOAD_BYTES, Reader, ThingKind, readable_file,
    served_content_type, store_body, task_files, thing_destination, upload_limit,
};
use crate::{
    AppState,
    auth::{AuthenticatedActor, require_authenticated_write},
    conversations::{MessageCommandActor, lock_message_conversation, require_active_conversation},
    error::{ApiPath, ApiQuery, AppError},
    policy::Action,
    work_items::{authorize_task_change, authorize_task_comment, authorize_task_view},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/conversations/{id}/files",
            post(upload_to_conversation).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route(
            "/api/v1/projects/{project_id}/work-items/{work_item_id}/files",
            get(list_task_files)
                .post(upload_to_task)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route(
            "/api/v1/things/{kind}/{id}/files",
            post(upload_to_thing).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
        .route("/api/v1/files/{id}", get(describe))
        .route("/api/v1/files/{id}/content", get(content))
        .route("/api/v1/files/{id}/thumbnail", get(thumbnail))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UploadQuery {
    name: String,
    /// `comment`: for a comment on the task, attached when it is posted.
    #[serde(default, rename = "for")]
    purpose: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ContentQuery {
    download: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskFilesResponse {
    files: Vec<FileView>,
}

async fn upload_to_conversation(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(conversation_id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<UploadQuery>,
    body: Body,
) -> Result<Response, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    if query.purpose.is_some() {
        return Err(AppError::Validation("for"));
    }
    let actor = MessageCommandActor {
        automated: false,
        actor_id: principal.actor_id,
        actor_kind: principal.actor_kind.clone(),
        mcp_credential: None,
        via_grant_id: None,
        run_id: None,
        spoken_for: false,
    };
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let conversation = lock_message_conversation(
        &mut transaction,
        &actor,
        conversation_id,
        Action::MessageSend,
    )
    .await?;
    require_active_conversation(&conversation)?;
    let limit = upload_limit(&mut transaction, conversation.place()).await?;
    // Nothing stays locked while the bytes arrive.
    transaction.commit().await?;
    let row = store_body(
        &state,
        principal.actor_id,
        Destination::conversation(&conversation),
        query.name,
        declared_type(&headers),
        body,
        limit,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(row.view())).into_response())
}

async fn upload_to_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, work_item_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(query): ApiQuery<UploadQuery>,
    body: Body,
) -> Result<Response, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    let for_comment = match query.purpose.as_deref() {
        None => false,
        Some("comment") => true,
        Some(_) => return Err(AppError::Validation("for")),
    };
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    // A comment's files need what writing the comment needs; the task's
    // own files need editing it.
    if for_comment {
        authorize_task_comment(&mut transaction, &principal, project_id, work_item_id).await?;
    } else {
        authorize_task_change(&mut transaction, &principal, project_id, work_item_id).await?;
    }
    let limit = upload_limit(&mut transaction, project_id).await?;
    transaction.commit().await?;
    let row = store_body(
        &state,
        principal.actor_id,
        Destination::Task {
            project_id,
            work_item_id,
            for_comment,
        },
        query.name,
        declared_type(&headers),
        body,
        limit,
    )
    .await?;
    if !for_comment {
        crate::work_items::notify_files_changed(&state.pool, project_id, work_item_id).await?;
    }
    Ok((StatusCode::CREATED, Json(row.view())).into_response())
}

/// A file of a thing the uploader may edit, such as a picture pasted into a
/// page: attached at once, and read by whoever can see the thing.
async fn upload_to_thing(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((kind, thing_id)): ApiPath<(String, Uuid)>,
    ApiQuery(query): ApiQuery<UploadQuery>,
    body: Body,
) -> Result<Response, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    if query.purpose.is_some() {
        return Err(AppError::Validation("for"));
    }
    let thing = ThingKind::parse(&kind).ok_or(AppError::NotFound("thing"))?;
    let destination = thing_destination(&state.pool, principal.actor_id, thing, thing_id).await?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let limit = upload_limit(&mut transaction, destination.project_id()).await?;
    transaction.commit().await?;
    let row = store_body(
        &state,
        principal.actor_id,
        destination,
        query.name,
        declared_type(&headers),
        body,
        limit,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(row.view())).into_response())
}

/// What a file is (its name, type, size and preview), for the reader who
/// may see it.
async fn describe(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(file_id): ApiPath<Uuid>,
) -> Result<Json<FileView>, AppError> {
    let row = readable_file(
        &state.pool,
        Reader::Browser {
            actor_id: principal.actor_id,
        },
        file_id,
    )
    .await?;
    Ok(Json(row.view()))
}

async fn list_task_files(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath((project_id, work_item_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<TaskFilesResponse>, AppError> {
    authorize_task_view(&state.pool, &principal, project_id, work_item_id).await?;
    let rows = task_files(
        &state.pool,
        Reader::Browser {
            actor_id: principal.actor_id,
        },
        project_id,
        work_item_id,
    )
    .await?;
    Ok(Json(TaskFilesResponse {
        files: rows.iter().map(FileRow::view).collect(),
    }))
}

async fn content(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(file_id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<ContentQuery>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let row = readable_file(
        &state.pool,
        Reader::Browser {
            actor_id: principal.actor_id,
        },
        file_id,
    )
    .await?;
    // Pictures and media that play in place open inline; anything else,
    // or anything asked for with ?download, is saved.
    let download = query.download.is_some() || !(row.is_inline_image() || row.plays_inline());
    if !download && row.plays_inline() {
        return play(&state, &row, &headers).await;
    }
    // A download can come straight from the store when the workspace says
    // so; pictures shown inline stay on our own origin, which the content
    // security policy allows.
    if download && redirects_downloads(&state, &row).await? {
        let store = FileStore::resolve(&state, &row.store_id).await?;
        if let Some(url) = store.presign_get(
            &row.storage_key,
            super::link::DEFAULT_TTL,
            served_content_type(&row),
            &content_disposition(&row.name, true),
        )? {
            let mut response = axum::response::Redirect::to(url.as_str()).into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return Ok(response);
        }
    }
    serve(
        &state,
        &row.store_id,
        &row.storage_key,
        served_content_type(&row),
        &row.name,
        download,
    )
    .await
}

/// Video or audio played in place, from this origin so the content
/// security policy's `default-src 'self'` covers it. A player asks for byte
/// ranges to start quickly and to seek (Safari plays nothing without them),
/// so one `Range` of bytes is answered with just those bytes. Every request
/// is a whole read: the access check above runs for each part.
async fn play(state: &AppState, row: &FileRow, headers: &HeaderMap) -> Result<Response, AppError> {
    let size = u64::try_from(row.byte_size).unwrap_or(0);
    let asked = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let mut response = match wanted_range(asked, size) {
        Wanted::Whole => {
            serve(
                state,
                &row.store_id,
                &row.storage_key,
                served_content_type(row),
                &row.name,
                false,
            )
            .await?
        }
        Wanted::Part { start, length } => {
            let stored = FileStore::resolve(state, &row.store_id)
                .await?
                .get_range(&row.storage_key, start, length)
                .await?;
            let mut response = Response::new(stored.body);
            *response.status_mut() = StatusCode::PARTIAL_CONTENT;
            let headers = response.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(served_content_type(row))
                    .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
            );
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
            headers.insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes {start}-{}/{size}", start + length - 1))
                    .map_err(|_| AppError::Internal("content range"))?,
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&content_disposition(&row.name, false))
                    .unwrap_or_else(|_| HeaderValue::from_static("inline")),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            );
            response
        }
        Wanted::Unsatisfiable => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            response.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{size}"))
                    .map_err(|_| AppError::Internal("content range"))?,
            );
            response
        }
    };
    response
        .headers_mut()
        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    Ok(response)
}

/// What a `Range` header asks of a file of `size` bytes.
#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    Whole,
    /// At least one byte, all inside the file.
    Part {
        start: u64,
        length: u64,
    },
    Unsatisfiable,
}

/// Reads one `bytes=` range (`a-b`, `a-` or `-n`). A header that isn't one
/// well-formed byte range, including several ranges at once, is ignored and
/// the whole file is sent, as RFC 9110 allows.
fn wanted_range(header: Option<&str>, size: u64) -> Wanted {
    let Some(spec) = header.and_then(|value| value.trim().strip_prefix("bytes=")) else {
        return Wanted::Whole;
    };
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Wanted::Whole;
    };
    let number = |text: &str| {
        let text = text.trim();
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<u64>().ok())
            .flatten()
    };
    if first.trim().is_empty() {
        // The last n bytes.
        let Some(count) = number(last) else {
            return Wanted::Whole;
        };
        if count == 0 || size == 0 {
            return Wanted::Unsatisfiable;
        }
        let length = count.min(size);
        return Wanted::Part {
            start: size - length,
            length,
        };
    }
    let Some(start) = number(first) else {
        return Wanted::Whole;
    };
    let end = if last.trim().is_empty() {
        None
    } else {
        match number(last) {
            Some(end) if end >= start => Some(end),
            _ => return Wanted::Whole,
        }
    };
    if start >= size {
        return Wanted::Unsatisfiable;
    }
    let end = end.map_or(size - 1, |end| end.min(size - 1));
    Wanted::Part {
        start,
        length: end - start + 1,
    }
}

async fn thumbnail(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(file_id): ApiPath<Uuid>,
) -> Result<Response, AppError> {
    let row = readable_file(
        &state.pool,
        Reader::Browser {
            actor_id: principal.actor_id,
        },
        file_id,
    )
    .await?;
    if !row.is_inline_image() {
        return Err(AppError::NotFound("file"));
    }
    match &row.thumbnail_key {
        Some(key) => {
            let content_type = if row.content_type == "image/jpeg" {
                "image/jpeg"
            } else {
                "image/png"
            };
            serve(&state, &row.store_id, key, content_type, &row.name, false).await
        }
        None => {
            serve(
                &state,
                &row.store_id,
                &row.storage_key,
                &row.content_type,
                &row.name,
                false,
            )
            .await
        }
    }
}

/// Streams stored bytes with headers that keep the browser from treating
/// them as part of the app: inline only for images, otherwise a download.
pub(crate) async fn serve(
    state: &AppState,
    store_id: &str,
    key: &str,
    content_type: &str,
    name: &str,
    download: bool,
) -> Result<Response, AppError> {
    let stored = FileStore::resolve(state, store_id).await?.get(key).await?;
    let mut response = Response::new(stored.body);
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(stored.length));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition(name, download))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    // Private: a shared cache must never keep it. Short: a removed file
    // stops opening soon even in a tab that already had it.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    Ok(response)
}

/// `inline` or `attachment`, with the name as an RFC 6266 `filename*` and
/// an ASCII fallback.
pub(crate) fn content_disposition(name: &str, download: bool) -> String {
    let fallback = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ' ') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let encoded = url::form_urlencoded::byte_serialize(name.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    format!(
        "{}; filename=\"{fallback}\"; filename*=UTF-8''{encoded}",
        if download { "attachment" } else { "inline" }
    )
}

/// Whether the file's workspace sends downloads straight from the store
/// (`files.redirect_downloads`).
async fn redirects_downloads(state: &AppState, row: &FileRow) -> Result<bool, AppError> {
    if row.store_id == super::store::LOCAL {
        return Ok(false);
    }
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    let organization_id = super::organization_of(&mut *connection, row.project_id).await?;
    let effective = crate::settings::resolve(
        &mut connection,
        crate::settings::SettingsContext {
            organization_id,
            project_id: None,
            actor_id: None,
        },
        &std::collections::BTreeMap::new(),
    )
    .await?;
    Ok(effective
        .value::<bool>("files.redirect_downloads")
        .unwrap_or(false))
}

fn declared_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

pub(crate) async fn read_body(body: Body, limit: usize) -> Result<Vec<u8>, AppError> {
    let bytes = axum::body::to_bytes(body, limit)
        .await
        .map_err(|_| AppError::PayloadTooLarge)?;
    if bytes.is_empty() {
        return Err(AppError::Validation("file"));
    }
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::{Wanted, content_disposition, wanted_range};

    #[test]
    fn one_byte_range_is_read_and_anything_else_sends_the_whole_file() {
        let part = |start, length| Wanted::Part { start, length };
        assert_eq!(wanted_range(None, 100), Wanted::Whole);
        assert_eq!(wanted_range(Some("bytes=0-"), 100), part(0, 100));
        assert_eq!(wanted_range(Some("bytes=0-1"), 100), part(0, 2));
        assert_eq!(wanted_range(Some("bytes=10-19"), 100), part(10, 10));
        assert_eq!(wanted_range(Some("bytes=90-500"), 100), part(90, 10));
        assert_eq!(wanted_range(Some("bytes=99-"), 100), part(99, 1));
        assert_eq!(wanted_range(Some("bytes=-10"), 100), part(90, 10));
        assert_eq!(wanted_range(Some("bytes=-500"), 100), part(0, 100));
        assert_eq!(wanted_range(Some("bytes=100-"), 100), Wanted::Unsatisfiable);
        assert_eq!(wanted_range(Some("bytes=-0"), 100), Wanted::Unsatisfiable);
        // Malformed, backwards or several ranges: the whole file.
        for ignored in [
            "items=0-1",
            "bytes=",
            "bytes=5",
            "bytes=a-b",
            "bytes=20-10",
            "bytes=+1-2",
            "bytes=0-1,5-6",
            "bytes=-",
        ] {
            assert_eq!(wanted_range(Some(ignored), 100), Wanted::Whole, "{ignored}");
        }
    }

    #[test]
    fn names_are_quoted_safely_in_the_disposition() {
        assert_eq!(
            content_disposition("a \"b\";c.pdf", true),
            "attachment; filename=\"a _b__c.pdf\"; filename*=UTF-8''a%20%22b%22%3Bc.pdf"
        );
        assert!(
            content_disposition("Grüße.png", false).starts_with("inline; filename=\"Gr__e.png\"")
        );
    }
}
