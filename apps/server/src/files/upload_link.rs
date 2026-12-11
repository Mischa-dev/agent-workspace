//! This server's own upload link (AWD-274): where `file_upload_start`
//! sends a client when files are kept on the server's disk, which signs
//! nothing itself. The upload is the same as one to a bucket: start, `PUT`
//! the bytes to the link, finish.
//!
//! The token (`/api/v1/file-uploads/{token}`) names the upload and the
//! account that started it, signed under a key derived from the secrets
//! keyring ("file-uploads"), so nothing more is stored. It is the only
//! credential the `PUT` carries, so a client with a shell can send a file
//! without holding its bytes in a tool call. What it lets its holder do is
//! narrow:
//!
//! - only for [`upload::LINK_TTL`] after the start, by the database's clock;
//! - only bytes of the declared size and SHA-256: anything else keeps
//!   nothing and the link can be tried again;
//! - only once, and from one request at a time: bytes already kept, an
//!   upload already finished, or bytes arriving from another request refuse
//!   it;
//! - nothing is a file, or served to anyone, until the account that started
//!   the upload calls `file_upload_finish`, which checks again that it may
//!   still put a file in that conversation or task.

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::put,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;
use uuid::Uuid;

use super::{
    FileStore,
    object::PutLink,
    store::{LOCAL, NotKept},
    upload,
};
use crate::{
    AppState,
    error::{ApiPath, AppError},
    secrets,
};

const PURPOSE: &str = "file-uploads";
const VERSION: u8 = 1;
const MAC_BYTES: usize = 32;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/file-uploads/{token}",
        // The size is the upload's own declared one, checked as it arrives.
        put(receive).layer(DefaultBodyLimit::disable()),
    )
}

/// What a token says, once its signature checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Claims {
    upload: Uuid,
    uploader: Uuid,
}

/// The link that takes `upload`'s bytes, started by `uploader`.
pub(crate) fn link(state: &AppState, upload: Uuid, uploader: Uuid) -> Result<PutLink, AppError> {
    let keys = secrets::keyring(&state.config)?;
    let (key_id, key) = keys.derived(None, PURPOSE)?;
    let token = sign(&key_id, &key[..], &Claims { upload, uploader });
    let origin = crate::events::public_origin(state);
    let url = format!(
        "{}/api/v1/file-uploads/{token}",
        origin.trim_end_matches('/')
    );
    Ok(PutLink {
        url: url::Url::parse(&url).map_err(|_| AppError::Internal("the server's own address"))?,
        headers: Vec::new(),
    })
}

fn sign(key_id: &str, key: &[u8], claims: &Claims) -> String {
    let mut payload = vec![VERSION];
    payload.extend_from_slice(claims.upload.as_bytes());
    payload.extend_from_slice(claims.uploader.as_bytes());
    payload.extend_from_slice(key_id.as_bytes());
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(&payload);
    payload.extend_from_slice(&mac.finalize().into_bytes());
    URL_SAFE_NO_PAD.encode(payload)
}

/// Reads a token; None for anything malformed or forged.
fn open(token: &str, key: impl Fn(&str) -> Option<Vec<u8>>) -> Option<Claims> {
    if token.len() > 512 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
    let (payload, signature) = bytes.split_at_checked(bytes.len().checked_sub(MAC_BYTES)?)?;
    let (version, rest) = payload.split_first()?;
    if *version != VERSION {
        return None;
    }
    let (upload, rest) = rest.split_at_checked(16)?;
    let (uploader, key_id) = rest.split_at_checked(16)?;
    let key = key(std::str::from_utf8(key_id).ok()?)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).ok()?;
    mac.update(payload);
    mac.verify_slice(signature).ok()?;
    Some(Claims {
        upload: Uuid::from_slice(upload).ok()?,
        uploader: Uuid::from_slice(uploader).ok()?,
    })
}

/// `PUT /api/v1/file-uploads/{token}`: no session or credential; the token
/// is the credential, for this one upload's declared bytes.
async fn receive(
    State(state): State<AppState>,
    ApiPath(token): ApiPath<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let keys = secrets::keyring(&state.config)?;
    let claims = open(&token, |key_id| {
        keys.derived(Some(key_id), PURPOSE)
            .ok()
            .map(|(_, key)| key.to_vec())
    })
    .ok_or(AppError::NotFound("upload"))?;
    // The link writes as the account it was made for.
    crate::tenancy::signed_in(claims.uploader);
    let awaited = upload::awaited(&state, claims.uploader, claims.upload)
        .await?
        // Never started, expired, or swept.
        .ok_or(AppError::NotFound("upload"))?;
    if awaited.finished {
        return Ok(used());
    }
    if awaited.store_id != LOCAL {
        // A bucket's uploads go to the bucket's own link.
        return Err(AppError::NotFound("upload"));
    }
    // A body that says it is another size is refused before it is read.
    let announced = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let size = u64::try_from(awaited.size).unwrap_or(0);
    if announced.is_some_and(|length| length != size) {
        return Err(mismatch("size"));
    }
    let store = FileStore::resolve(&state, &awaited.store_id).await?;
    // A repeat of a request that kept its bytes asks for no room.
    if store.head(&awaited.storage_key).await?.is_some() {
        return Ok(used());
    }
    // The start held room under the watermark; whether the disk has it is
    // asked now, when the bytes are here to be written.
    crate::files::require_free_space(&state, size)?;
    match store
        .put_declared(
            &awaited.storage_key,
            body.into_data_stream(),
            size,
            &awaited.sha256,
        )
        .await
    {
        Ok(()) => {}
        Err(NotKept::Taken) => return Ok(used()),
        Err(NotKept::Arriving) => return Ok(arriving()),
        Err(NotKept::Mismatch(field)) => return Err(mismatch(field)),
        Err(NotKept::Failed(error)) => return Err(error),
    }
    // A finish (of bytes an earlier request sent) may have ended while
    // these arrived, and moved or removed what it found under the key:
    // then nothing will ever name these, so they go.
    if !upload::still_awaits(&state, claims.upload).await? {
        let _ = store.delete(&awaited.storage_key).await;
        return Ok(used());
    }
    Ok(Json(json!({
        "uploadId": claims.upload,
        "size": size,
        "next": "file_upload_finish",
    }))
    .into_response())
}

/// The link already took its bytes: it works once.
fn used() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": {
            "code": "upload_link_used",
            "message": "This upload link already took its bytes. Call file_upload_finish \
                        with its uploadId, or start another upload.",
        }})),
    )
        .into_response()
}

/// Another request is sending this upload's bytes now.
fn arriving() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": {
            "code": "upload_arriving",
            "message": "Another request is sending this upload's bytes. Wait for it to end, \
                        then call file_upload_finish or send them again.",
        }})),
    )
        .into_response()
}

/// What arrived isn't what the upload declared. The link still works.
fn mismatch(field: &'static str) -> AppError {
    AppError::Refused {
        field,
        message: match field {
            "size" => {
                "What arrived isn't the size the upload declared, so nothing was kept. Send \
                 the file's exact bytes as the whole body."
            }
            _ => {
                "What arrived doesn't have the SHA-256 the upload declared, so nothing was \
                 kept. Send the file's exact bytes as the whole body."
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_opens_only_whole_and_under_its_key() {
        let claims = Claims {
            upload: Uuid::now_v7(),
            uploader: Uuid::now_v7(),
        };
        let key = |id: &str| (id == "k1").then(|| b"one key".to_vec());
        let token = sign("k1", b"one key", &claims);
        assert_eq!(open(&token, key), Some(claims));
        // Another key, an unknown key id, another upload, a cut token.
        assert_eq!(open(&sign("k1", b"other", &claims), key), None);
        assert_eq!(open(&sign("k2", b"one key", &claims), key), None);
        let mut bytes = URL_SAFE_NO_PAD.decode(&token).expect("token");
        bytes[1] ^= 1;
        assert_eq!(open(&URL_SAFE_NO_PAD.encode(&bytes), key), None);
        assert_eq!(open(&token[..token.len() - 2], key), None);
        assert_eq!(open("", key), None);
        // A file link's token is signed under another purpose's key, so it
        // can't be an upload's even with the same bytes.
        assert_ne!(PURPOSE, "file-links");
    }
}
