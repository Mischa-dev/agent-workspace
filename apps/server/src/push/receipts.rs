//! C2.34: whether pushes arrive and get tapped. Each device's push carries a
//! random receipt (only its sha256 is kept); the service worker sends it
//! back when the notification shows and when it is tapped. A receipt names
//! one push to one device and says nothing else, so it needs no session:
//! knowing it is the permission, and all it can do is set those two times.
//! Each device's list in settings shows how many of its recent pushes showed
//! and were opened.
//!
//! The receipt also fetches what the push says (`content`): a push carries
//! no words (see `push::payload_for`), so the service worker asks for them
//! here, over the app's own connection. They are read live as the device's
//! owner, so a notification they can no longer see says nothing, and only
//! while the push service could still be delivering it.

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use super::DeviceRow;
use crate::{
    AppState,
    auth::{random_token, require_allowed_origin},
    error::AppError,
};

fn receipt_hash(receipt: &str) -> Vec<u8> {
    Sha256::digest(receipt.as_bytes()).to_vec()
}

/// A receipt for one push to one device, kept before the push is sent.
pub(crate) async fn mint(
    pool: &PgPool,
    device: &DeviceRow,
    notification_id: Uuid,
) -> Result<String, AppError> {
    let receipt = random_token();
    sqlx::query(
        r#"
        INSERT INTO push_receipts (receipt_hash, workspace_id, subscription_id, notification_id)
        VALUES ($1, $2, $3, $4)
        "#,
    )
    .bind(receipt_hash(&receipt))
    .bind(device.organization_id)
    .bind(device.id)
    .bind(notification_id)
    .execute(crate::db::scoped(pool))
    .await?;
    Ok(receipt)
}

/// Receipts are kept for 30 days: long enough to see how a device is doing.
pub async fn prune(pool: &PgPool) -> Result<u64, AppError> {
    Ok(crate::db::scoped_one(pool, async |connection| {
        sqlx::query("DELETE FROM push_receipts WHERE created_at < now() - interval '30 days'")
            .execute(connection)
            .await
    })
    .await?
    .rows_affected())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReceiptRequest {
    receipt: String,
    /// shown or opened; content asks for what the push says.
    event: String,
}

/// What the service worker says about a push, or asks of it. 204 unless it
/// asked for a push's words and may have them: an unknown receipt tells the
/// sender nothing.
pub(crate) async fn receipt_http(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<ReceiptRequest>,
) -> Result<Response, AppError> {
    // The receipt itself names the push it is for; the service worker has no session.
    crate::tenancy::system(
        "auth.link",
        Box::pin(receipt_http_here(State(state), headers, Json(request))),
    )
    .await
}

async fn receipt_http_here(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<ReceiptRequest>,
) -> Result<Response, AppError> {
    require_allowed_origin(&state.config, &headers)?;
    let opened = match request.event.as_str() {
        "shown" => Some(false),
        "opened" => Some(true),
        "content" => None,
        _ => return Err(AppError::Validation("event")),
    };
    if request.receipt.is_empty()
        || request.receipt.len() > 128
        || URL_SAFE_NO_PAD.decode(&request.receipt).is_err()
    {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let hash = receipt_hash(&request.receipt);
    let Some(opened) = opened else {
        return Ok(match words(&state, &hash).await? {
            Some(words) => Json(words).into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        });
    };
    crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query(
            r#"
            UPDATE push_receipts
            SET shown_at = COALESCE(shown_at, now()),
                opened_at = CASE WHEN $2 THEN COALESCE(opened_at, now()) ELSE opened_at END
            WHERE receipt_hash = $1
            "#,
        )
        .bind(&hash)
        .bind(opened)
        .execute(connection)
        .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What the push `hash` names says, read as its device's owner, while the
/// push service could still be delivering it.
async fn words(state: &AppState, hash: &[u8]) -> Result<Option<serde_json::Value>, AppError> {
    let Some((notification_id, owner)) = sqlx::query_as::<_, (Uuid, Uuid)>(
        r#"
        SELECT receipt.notification_id, device.actor_id
        FROM push_receipts receipt
        JOIN push_subscriptions device ON device.id = receipt.subscription_id
        WHERE receipt.receipt_hash = $1
          AND receipt.created_at > now() - make_interval(secs => $2)
        "#,
    )
    .bind(hash)
    .bind(f64::from(super::TTL_SECONDS))
    .fetch_optional(crate::db::scoped(&state.pool))
    .await?
    else {
        return Ok(None);
    };
    // Read as the owner: a notification they can no longer see says nothing.
    let notification = crate::notifications::get_many(
        &state.pool,
        crate::addresses::Addresses::of(state),
        owner,
        &[notification_id],
    )
    .await?
    .into_iter()
    .next();
    Ok(notification.as_ref().map(super::words_for))
}
