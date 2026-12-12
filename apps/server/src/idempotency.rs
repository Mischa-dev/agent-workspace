use std::fmt;

use axum::http::{HeaderMap, StatusCode};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::error::AppError;

pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 200;
pub const MAX_IDEMPOTENCY_SCOPE_BYTES: usize = 120;

#[derive(Clone, Eq, PartialEq)]
pub struct IdempotencyKey(String);

impl fmt::Debug for IdempotencyKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("IdempotencyKey([redacted])")
    }
}

impl IdempotencyKey {
    pub fn from_headers(headers: &HeaderMap) -> Result<Self, AppError> {
        let value = headers
            .get("idempotency-key")
            .and_then(|header| header.to_str().ok())
            .map(str::trim)
            .filter(|value| valid_idempotency_key(value))
            .ok_or(AppError::Validation("Idempotency-Key"))?;
        Ok(Self(value.to_owned()))
    }

    pub fn parse(value: &str) -> Result<Self, AppError> {
        let value = value.trim();
        valid_idempotency_key(value)
            .then(|| Self(value.to_owned()))
            .ok_or(AppError::Validation("Idempotency-Key"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestHash([u8; 32]);

impl RequestHash {
    pub fn for_value<T: Serialize>(value: &T) -> Result<Self, AppError> {
        let encoded = serde_json::to_vec(value)
            .map_err(|_| AppError::Internal("serialize idempotent command"))?;
        Ok(Self(Sha256::digest(encoded).into()))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[derive(Clone)]
pub struct IdempotencyReservation {
    actor_id: Uuid,
    scope: String,
    key: IdempotencyKey,
    request_hash: RequestHash,
}

impl IdempotencyReservation {
    pub fn actor_id(&self) -> Uuid {
        self.actor_id
    }

    pub fn scope(&self) -> &str {
        &self.scope
    }

    pub fn key(&self) -> &IdempotencyKey {
        &self.key
    }

    pub fn request_hash(&self) -> RequestHash {
        self.request_hash
    }
}

#[derive(Clone)]
pub struct IdempotencyReplay {
    status: StatusCode,
    response_body: serde_json::Value,
}

impl IdempotencyReplay {
    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub fn response_body(&self) -> &serde_json::Value {
        &self.response_body
    }

    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, AppError> {
        serde_json::from_value(self.response_body.clone())
            .map_err(|_| AppError::Internal("decode stored idempotent response"))
    }
}

/// Where a call acted: its workspace and, inside one, its space. Kept with
/// the call's request id, so a retry whose target is gone can be admitted
/// to that place before it is given the kept answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    pub workspace_id: Uuid,
    pub space_id: Option<Uuid>,
}

#[derive(Clone)]
pub enum IdempotencyOutcome {
    Reserved(IdempotencyReservation),
    Replay(IdempotencyReplay),
}

#[derive(Debug, FromRow)]
struct IdempotencyRow {
    request_hash: Vec<u8>,
    response_status: Option<i32>,
    response_body: Option<serde_json::Value>,
    stalled: bool,
    lapsed: bool,
    workspace_id: Option<Uuid>,
    space_id: Option<Uuid>,
}

impl IdempotencyRow {
    fn kept(self, request_hash: RequestHash) -> Kept<IdempotencyReplay> {
        let status = self
            .response_status
            .and_then(|value| u16::try_from(value).ok())
            .and_then(|value| StatusCode::from_u16(value).ok());
        Kept {
            same_request: self.request_hash.as_slice() == request_hash.as_bytes(),
            answer: status
                .zip(self.response_body)
                .map(|(status, response_body)| IdempotencyReplay {
                    status,
                    response_body,
                }),
            stalled: self.stalled,
            lapsed: self.lapsed,
        }
    }
}

/// How long a reserved call may take before a retry stops waiting for it.
const STALLED_AFTER: &str = "30 minutes";

macro_rules! row_for_key {
    () => {
        "SELECT request_hash, response_status, response_body, \
                created_at < now() - $4::interval AS stalled, \
                expires_at <= now() AS lapsed, workspace_id, space_id \
         FROM idempotency_keys \
         WHERE actor_id = $1 AND scope = $2 AND key = $3"
    };
}

/// The one rule for a retried call, which `reserve` and `finished` both
/// follow, lives in the kernel crate (`crates/kernel/src/receipts.rs`) with
/// the model that checks it in every order of steps.
pub(crate) use agent_workspace_kernel::receipts::{Kept, Standing, standing};

pub fn resource_bound_scope(
    namespace: &str,
    resource_id: Uuid,
    action: &str,
) -> Result<String, AppError> {
    let scope = format!("{namespace}.{}.{action}", resource_id.simple());
    validate_scope(&scope)?;
    Ok(scope)
}

pub async fn reserve(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    scope: &str,
    key: &IdempotencyKey,
    request_hash: RequestHash,
) -> Result<IdempotencyOutcome, AppError> {
    reserve_at(transaction, actor_id, scope, key, request_hash, None).await
}

/// As `reserve`, keeping where the call acts with its id (`finished_at`).
pub async fn reserve_at(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    scope: &str,
    key: &IdempotencyKey,
    request_hash: RequestHash,
    place: Option<Place>,
) -> Result<IdempotencyOutcome, AppError> {
    validate_scope(scope)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{actor_id}:{scope}:{}", key.as_str()))
        .execute(&mut **transaction)
        .await?;

    let row = sqlx::query_as::<_, IdempotencyRow>(concat!(row_for_key!(), " FOR UPDATE"))
        .bind(actor_id)
        .bind(scope)
        .bind(key.as_str())
        .bind(STALLED_AFTER)
        .fetch_optional(&mut **transaction)
        .await?;
    let replaces_lapsed_row = row.is_some();
    match standing(row.map(|row| row.kept(request_hash))) {
        Standing::Free => {}
        Standing::Answered(replay) => return Ok(IdempotencyOutcome::Replay(replay)),
        Standing::Running => {
            return Err(AppError::Conflict("idempotency_key", "command in progress"));
        }
        Standing::OutcomeUnknown => {
            return Err(AppError::Conflict("idempotency_key", "outcome unknown"));
        }
        Standing::Mismatch => {
            return Err(AppError::Conflict("idempotency_key", "payload mismatch"));
        }
    }
    if replaces_lapsed_row {
        sqlx::query("DELETE FROM idempotency_keys WHERE actor_id = $1 AND scope = $2 AND key = $3")
            .bind(actor_id)
            .bind(scope)
            .bind(key.as_str())
            .execute(&mut **transaction)
            .await?;
    }

    sqlx::query(
        r#"
        INSERT INTO idempotency_keys (
            id, actor_id, scope, key, request_hash, expires_at, workspace_id, space_id
        )
        VALUES ($1, $2, $3, $4, $5, now() + interval '24 hours', $6, $7)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(actor_id)
    .bind(scope)
    .bind(key.as_str())
    .bind(request_hash.as_bytes().as_slice())
    .bind(place.map(|place| place.workspace_id))
    .bind(place.and_then(|place| place.space_id))
    .execute(&mut **transaction)
    .await?;

    Ok(IdempotencyOutcome::Reserved(IdempotencyReservation {
        actor_id,
        scope: scope.to_owned(),
        key: key.clone(),
        request_hash,
    }))
}

/// As `reserve`, for a command that runs outside the reserving transaction
/// (it commits before the command starts, and `complete` keeps the answer
/// in another after it). The reservation lasts as long as any: a call that
/// stopped between its command's commit and its answer may have made its
/// write, so its retries are refused (`outcome unknown`, once it has had
/// time to finish) rather than run again; a refused or failed command gives
/// its reservation back with `release`.
pub async fn reserve_apart(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    scope: &str,
    key: &IdempotencyKey,
    request_hash: RequestHash,
    place: Option<Place>,
) -> Result<IdempotencyOutcome, AppError> {
    reserve_at(transaction, actor_id, scope, key, request_hash, place).await
}

/// Gives up a reservation whose command made nothing, so a retry runs.
pub async fn release(
    transaction: &mut Transaction<'_, Postgres>,
    reservation: &IdempotencyReservation,
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        DELETE FROM idempotency_keys
        WHERE actor_id = $1 AND scope = $2 AND key = $3
          AND request_hash = $4 AND response_status IS NULL
        "#,
    )
    .bind(reservation.actor_id)
    .bind(&reservation.scope)
    .bind(reservation.key.as_str())
    .bind(reservation.request_hash.as_bytes().as_slice())
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// A finished answer already kept for this key, read without reserving it
/// (nothing is held after it returns). For a check that has to run before
/// the call's own transaction opens; [`reserve`] still settles a race.
pub async fn finished(
    connection: &mut sqlx::PgConnection,
    actor_id: Uuid,
    scope: &str,
    key: &IdempotencyKey,
    request_hash: RequestHash,
) -> Result<Option<IdempotencyReplay>, AppError> {
    let finished = finished_at(connection, actor_id, scope, key, request_hash).await?;
    Ok(finished.map(|(replay, _)| replay))
}

/// As `finished`, with where the call that left the answer acted, when
/// that was kept with it (`reserve_at`).
pub async fn finished_at(
    connection: &mut sqlx::PgConnection,
    actor_id: Uuid,
    scope: &str,
    key: &IdempotencyKey,
    request_hash: RequestHash,
) -> Result<Option<(IdempotencyReplay, Option<Place>)>, AppError> {
    validate_scope(scope)?;
    let row = sqlx::query_as::<_, IdempotencyRow>(row_for_key!())
        .bind(actor_id)
        .bind(scope)
        .bind(key.as_str())
        .bind(STALLED_AFTER)
        .fetch_optional(&mut *connection)
        .await?;
    let place = row.as_ref().and_then(|row| {
        row.workspace_id.map(|workspace_id| Place {
            workspace_id,
            space_id: row.space_id,
        })
    });
    match standing(row.map(|row| row.kept(request_hash))) {
        Standing::Answered(replay) => Ok(Some((replay, place))),
        Standing::Mismatch => Err(AppError::Conflict("idempotency_key", "payload mismatch")),
        Standing::Free | Standing::Running | Standing::OutcomeUnknown => Ok(None),
    }
}

pub async fn complete<T: Serialize>(
    transaction: &mut Transaction<'_, Postgres>,
    reservation: &IdempotencyReservation,
    status: StatusCode,
    response_body: &T,
) -> Result<(), AppError> {
    let response_body = serde_json::to_value(response_body)
        .map_err(|_| AppError::Internal("serialize idempotent response"))?;
    let updated = sqlx::query(
        r#"
        UPDATE idempotency_keys
        SET response_status = $5, response_body = $6,
            expires_at = greatest(expires_at, now() + interval '24 hours')
        WHERE actor_id = $1 AND scope = $2 AND key = $3
          AND request_hash = $4
          AND response_status IS NULL
          AND response_body IS NULL
          AND expires_at > now()
        "#,
    )
    .bind(reservation.actor_id)
    .bind(&reservation.scope)
    .bind(reservation.key.as_str())
    .bind(reservation.request_hash.as_bytes().as_slice())
    .bind(i32::from(status.as_u16()))
    .bind(response_body)
    .execute(&mut **transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Internal("complete idempotent command"));
    }
    Ok(())
}

fn valid_idempotency_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDEMPOTENCY_KEY_BYTES
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

fn validate_scope(scope: &str) -> Result<(), AppError> {
    let mut characters = scope.chars();
    let valid = !scope.is_empty()
        && scope.len() <= MAX_IDEMPOTENCY_SCOPE_BYTES
        && characters
            .next()
            .is_some_and(|character| character.is_ascii_lowercase())
        && characters.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || matches!(character, '_' | '.')
        });
    if valid {
        Ok(())
    } else {
        Err(AppError::Internal("invalid idempotency scope"))
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use serde::{Deserialize, Serialize};
    use uuid::Uuid;

    use super::{
        IdempotencyKey, IdempotencyReplay, MAX_IDEMPOTENCY_KEY_BYTES, RequestHash,
        resource_bound_scope,
    };

    #[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
    struct Example {
        conversation_id: Uuid,
        text: String,
    }

    #[test]
    fn parses_the_existing_bounded_header_contract() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "idempotency-key",
            HeaderValue::from_static(" message.01_retry-2 "),
        );
        let key = IdempotencyKey::from_headers(&headers).expect("valid key");
        assert_eq!(key.as_str(), "message.01_retry-2");
        assert_eq!(format!("{key:?}"), "IdempotencyKey([redacted])");

        for invalid in [
            "",
            "contains a space",
            "contains/slash",
            &"x".repeat(MAX_IDEMPOTENCY_KEY_BYTES + 1),
        ] {
            assert!(IdempotencyKey::parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn resource_scopes_bind_the_same_key_to_one_conversation() {
        let first = resource_bound_scope(
            "conversations",
            Uuid::parse_str("019fb8b0-0000-7000-8000-000000000001").expect("UUID"),
            "messages.create",
        )
        .expect("first scope");
        let second = resource_bound_scope(
            "conversations",
            Uuid::parse_str("019fb8b0-0000-7000-8000-000000000002").expect("UUID"),
            "messages.create",
        )
        .expect("second scope");
        assert_eq!(
            first,
            "conversations.019fb8b0000070008000000000000001.messages.create"
        );
        assert_ne!(first, second);
        assert!(resource_bound_scope("Conversations", Uuid::now_v7(), "create").is_err());
    }

    #[test]
    fn request_hash_is_stable_and_payload_sensitive() {
        let conversation_id = Uuid::now_v7();
        let first = Example {
            conversation_id,
            text: "hello".to_owned(),
        };
        let same = Example {
            conversation_id,
            text: "hello".to_owned(),
        };
        let changed = Example {
            conversation_id,
            text: "goodbye".to_owned(),
        };
        assert_eq!(
            RequestHash::for_value(&first).expect("first hash"),
            RequestHash::for_value(&same).expect("same hash")
        );
        assert_ne!(
            RequestHash::for_value(&first).expect("first hash"),
            RequestHash::for_value(&changed).expect("changed hash")
        );
    }

    #[test]
    fn stored_replays_decode_to_the_callers_typed_response() {
        let expected = Example {
            conversation_id: Uuid::now_v7(),
            text: "canonical response".to_owned(),
        };
        let replay = IdempotencyReplay {
            status: StatusCode::CREATED,
            response_body: serde_json::to_value(&expected).expect("response JSON"),
        };
        assert_eq!(replay.status(), StatusCode::CREATED);
        assert_eq!(replay.decode::<Example>().expect("typed replay"), expected);
    }
}
