pub mod app;
pub mod identity;
pub mod linked;
pub mod oidc;
pub mod password;
pub mod workos;

use std::future::Future;

use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{COOKIE, SET_COOKIE},
        request::Parts,
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Postgres, Transaction};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroize;

use crate::{
    AppState,
    config::{AppConfig, Environment},
    error::{ApiJson, AppError},
    policy::RoleGrant,
};

const SESSION_COOKIE_DEV: &str = "agent_workspace_session";
const CSRF_COOKIE_DEV: &str = "agent_workspace_csrf";
const SESSION_COOKIE_SECURE: &str = "__Host-agent_workspace_session";
const CSRF_COOKIE_SECURE: &str = "__Host-agent_workspace_csrf";
const SESSION_TOKEN_BYTES: usize = 32;
const MAX_COOKIE_VALUE_BYTES: usize = 256;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(workos::router())
        .merge(oidc::router())
        .merge(linked::router())
        .merge(app::router())
        .route("/api/v1/auth/session", get(read_session))
        .route("/api/v1/auth/csrf", get(read_csrf))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/login", get(login_page))
}

/// `/login`: the web app's sign-in page, under the name people type. With
/// an automatic provider, that page goes straight on to it (AWD-336).
async fn login_page(uri: axum::http::Uri) -> axum::response::Redirect {
    match uri.query() {
        Some(query) if !query.is_empty() => {
            axum::response::Redirect::temporary(&format!("/sign-in?{query}"))
        }
        _ => axum::response::Redirect::temporary("/sign-in"),
    }
}

#[derive(Clone, Debug)]
pub struct AuthenticatedActor {
    pub session_id: Uuid,
    pub user_id: Uuid,
    pub actor_id: Uuid,
    pub actor_kind: String,
    pub login_name: String,
    pub display_name: String,
    csrf_token_hash: Vec<u8>,
}

impl AuthenticatedActor {
    /// The caller `access` decides for: this account in the browser, with
    /// everything its roles give it.
    pub fn caller(&self) -> Result<crate::access::Caller, AppError> {
        let kind = crate::ops::context::actor_kind_of(&self.actor_kind)
            .ok_or(AppError::AuthenticationRequired)?;
        Ok(crate::access::Caller::person(self.actor_id, kind))
    }
}

pub(crate) struct SessionIdentity {
    pub user_id: Uuid,
    pub actor_id: Uuid,
    pub actor_kind: String,
    pub login_name: String,
    pub display_name: String,
    pub authentication_epoch: i64,
}

pub(crate) struct EstablishedSession {
    pub principal: AuthenticatedActor,
    session_token: String,
    csrf_token: String,
    rotated_from_session_id: Option<Uuid>,
}

impl FromRequestParts<AppState> for AuthenticatedActor {
    type Rejection = AppError;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let headers = parts.headers.clone();
        let state = state.clone();
        async move {
            load_authenticated_actor(&state, &headers)
                .await?
                .ok_or(AppError::AuthenticationRequired)
        }
    }
}

#[derive(Debug, FromRow)]
struct SessionRow {
    session_id: Uuid,
    /// The provider's issuer the session began with, if one did.
    identity_issuer: Option<String>,
    sign_in_method: Option<String>,
    user_id: Uuid,
    actor_id: Uuid,
    actor_kind: String,
    login_name: String,
    display_name: String,
    csrf_token_hash: Vec<u8>,
}

#[derive(Debug, FromRow)]
struct CredentialRow {
    user_id: Uuid,
    actor_id: Uuid,
    actor_kind: String,
    login_name: String,
    display_name: String,
    authentication_epoch: i64,
    password_phc: String,
}

#[derive(Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct OrganizationSummary {
    id: Uuid,
    name: String,
    slug: String,
    role: String,
    /// The custom role's name, when they hold one.
    role_name: Option<String>,
    #[serde(skip)]
    role_permissions: Option<Vec<String>>,
    /// What they may do in the workspace (K1.26): the web asks this, never
    /// the role's name.
    #[sqlx(skip)]
    permissions: Vec<&'static str>,
    /// `active`, `importing`, `suspended` or `deleting` (H1.24): the web
    /// says why a workspace that isn't active refuses changes.
    lifecycle: String,
    /// When a deleting workspace goes for good.
    delete_after: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionResponse {
    authenticated: bool,
    user: Option<SessionUser>,
    organizations: Vec<OrganizationSummary>,
    /// Where the event log stood before anything else was read, so a page
    /// that loads after this hears what changed since, and doesn't have to
    /// read everything again once its live connection is up.
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionUser {
    id: Uuid,
    actor_id: Uuid,
    actor_kind: String,
    login_name: String,
    display_name: String,
    /// The workspace the person works in by default.
    default_organization_id: Option<Uuid>,
    capabilities: SessionCapabilities,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionCapabilities {
    create_project: bool,
    /// Runs this server, so sees Settings › Workspace › Server.
    server_status: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LoginRequest {
    login_name: String,
    password: String,
}

async fn read_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<SessionResponse>, AppError> {
    let principal = load_authenticated_actor(&state, &headers).await?;
    Ok(Json(session_response(&state, principal.as_ref()).await?))
}

/// `GET /api/v1/auth/csrf`: the request token for a web app served from
/// another origin of the same site (H1.41), which can't read the API's
/// cookie itself. It is the request's own cookie handed back, only to an
/// allowed origin; CORS keeps any other page from reading the answer, and
/// the cookie is never sent cross-site.
async fn read_csrf(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    require_allowed_origin(&state.config, &headers)?;
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("cross-site"))
    {
        return Err(AppError::OriginRejected);
    }
    let token = cookie_value(&headers, csrf_cookie_name(&state.config))
        .filter(|value| !value.is_empty() && value.len() <= MAX_COOKIE_VALUE_BYTES);
    let mut response = Json(serde_json::json!({ "csrfToken": token })).into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    Ok(response)
}

async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(mut request): ApiJson<LoginRequest>,
) -> Result<Response, AppError> {
    if let Err(error) = require_allowed_origin(&state.config, &headers) {
        request.password.zeroize();
        return Err(error);
    }
    if !state.config.sign_in.password {
        request.password.zeroize();
        return Err(AppError::Refused {
            field: "password",
            message: "Passwords aren't used to sign in on this server.",
        });
    }
    let login_name = match normalize_login_name(&request.login_name) {
        Ok(login_name) => login_name,
        Err(error) => {
            request.password.zeroize();
            return Err(error);
        }
    };
    let allowed = match state
        .rate_limits
        .check_login_sender(crate::rate_limit::client_address(&state.config, &headers))
        .await
    {
        Ok(()) => state.rate_limits.check_login(&login_name).await,
        Err(error) => Err(error),
    };
    if let Err(error) = allowed {
        request.password.zeroize();
        return Err(error);
    }
    if !(12..=1024).contains(&request.password.len()) {
        request.password.zeroize();
        return Err(AppError::InvalidCredentials);
    }

    let credential = match crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_as::<_, CredentialRow>(
            r#"
        SELECT
            u.id AS user_id,
            u.actor_id,
            a.kind AS actor_kind,
            u.login_name,
            u.display_name,
            u.authentication_epoch,
            c.password_phc
        FROM users u
        JOIN actors a ON a.id = u.actor_id
        JOIN user_password_credentials c ON c.user_id = u.id
        WHERE lower(u.login_name) = $1
          AND u.status = 'active'
          AND a.status = 'active'
          AND a.kind = 'human' -- // kind-check: mechanical (a password signs in a person)
        "#,
        )
        .bind(&login_name)
        .fetch_optional(connection)
        .await
    })
    .await
    {
        Ok(credential) => credential,
        Err(error) => {
            request.password.zeroize();
            return Err(error.into());
        }
    };
    let _password_kdf_permit = match state.rate_limits.try_acquire_password_kdf() {
        Ok(permit) => permit,
        Err(error) => {
            request.password.zeroize();
            return Err(error);
        }
    };

    let Some(credential) = credential else {
        password::verify_unknown_login(request.password).await?;
        state.rate_limits.note_login_failure().await;
        return Err(AppError::InvalidCredentials);
    };
    let verified =
        password::verify_password(request.password, credential.password_phc.clone()).await?;
    if !verified {
        state.rate_limits.note_login_failure().await;
        return Err(AppError::InvalidCredentials);
    }
    // A right password lets the name through while junk sign-ins flood in,
    // even when a second factor is still to come.
    state.rate_limits.note_login_success(&login_name).await;

    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    if crate::account_security::two_factor_enabled(&mut transaction, credential.user_id).await? {
        // A correct password is half of it: answer with a challenge for the
        // code, and no session until the code is right.
        let response = crate::account_security::start_challenge(
            &mut transaction,
            credential.user_id,
            credential.authentication_epoch,
        )
        .await?;
        transaction.commit().await?;
        return Ok(response);
    }
    let established = establish_session_in_transaction(
        &state.config,
        &headers,
        &mut transaction,
        SessionIdentity {
            user_id: credential.user_id,
            actor_id: credential.actor_id,
            actor_kind: credential.actor_kind,
            login_name: credential.login_name,
            display_name: credential.display_name,
            authentication_epoch: credential.authentication_epoch,
        },
    )
    .await?;
    sqlx::query(
        r#"
        INSERT INTO audit_events (
            id, actor_id, session_id, authentication_class, action,
            target_kind, target_id, outcome, metadata
        )
        VALUES (
            $1, $2, $3, 'password_session', 'authentication.login',
            'session', $3, 'succeeded', '{}'::jsonb
        )
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(established.principal.actor_id)
    .bind(established.principal.session_id)
    .execute(&mut *transaction)
    .await?;
    crate::account_security::record_sign_in_method(
        &mut transaction,
        established.principal.session_id,
        "password",
    )
    .await?;
    transaction.commit().await?;
    respond_with_established_session(&state, established).await
}

pub(crate) async fn establish_session_in_transaction(
    config: &AppConfig,
    headers: &HeaderMap,
    transaction: &mut Transaction<'_, Postgres>,
    identity: SessionIdentity,
) -> Result<EstablishedSession, AppError> {
    let session_token = random_token();
    let csrf_token = random_token();
    let session_id = Uuid::now_v7();
    let mut rotated_from_session_id = None;
    if let Some(existing_token) = cookie_value(headers, session_cookie_name(config))
        && !existing_token.is_empty()
        && existing_token.len() <= MAX_COOKIE_VALUE_BYTES
    {
        // A sign-in arrives anonymous, where the revoke's trigger could
        // find no workspace of the cookie's account to stage its
        // `session.revoked` signal in; server-wide for this one statement,
        // keyed by the cookie's own digest, it does.
        let connection: &mut sqlx::PgConnection = transaction;
        let own_scope = crate::tenancy::widen_to_system(&mut *connection, "auth.rotate").await?;
        rotated_from_session_id = sqlx::query_scalar::<_, Uuid>(
            r#"
            UPDATE sessions
            SET revoked_at = now(), updated_at = now()
            WHERE token_hash = $1 AND revoked_at IS NULL
            RETURNING id
            "#,
        )
        .bind(hash_secret(&existing_token).to_vec())
        .fetch_optional(&mut *connection)
        .await?;
        crate::tenancy::restore(&mut *connection, &own_scope).await?;
    }
    sqlx::query(
        r#"
        INSERT INTO sessions (
            id, user_id, token_hash, csrf_token_hash, authentication_epoch,
            rotated_from_session_id, created_at, last_seen_at,
            idle_expires_at, absolute_expires_at, user_agent, sign_in_method
        )
        VALUES (
            $1, $2, $3, $4, $5, $6,
            now(), now(), now() + interval '7 days', now() + interval '30 days', $7,
            (SELECT sign_in_method FROM sessions WHERE id = $6)
        )
        "#,
    )
    .bind(session_id)
    .bind(identity.user_id)
    .bind(hash_secret(&session_token).to_vec())
    .bind(hash_secret(&csrf_token).to_vec())
    .bind(identity.authentication_epoch)
    .bind(rotated_from_session_id)
    .bind(crate::account_security::user_agent(headers))
    .execute(&mut **transaction)
    .await?;
    Ok(EstablishedSession {
        principal: AuthenticatedActor {
            session_id,
            user_id: identity.user_id,
            actor_id: identity.actor_id,
            actor_kind: identity.actor_kind,
            login_name: identity.login_name,
            display_name: identity.display_name,
            csrf_token_hash: hash_secret(&csrf_token).to_vec(),
        },
        session_token,
        csrf_token,
        rotated_from_session_id,
    })
}

pub(crate) async fn respond_with_established_session(
    state: &AppState,
    established: EstablishedSession,
) -> Result<Response, AppError> {
    if let Some(rotated_session_id) = established.rotated_from_session_id {
        crate::realtime::ephemeral::revoke_session(state, rotated_session_id).await;
    }
    // The new session's own account, looked up afresh: a sign-in arrives
    // anonymous, and an invitation or a new workspace may have just added
    // a membership the request's scope hasn't seen.
    let response = crate::tenancy::scoped(
        crate::tenancy::Tenancy::Member {
            account: established.principal.actor_id,
            workspaces: None,
        },
        session_response(state, Some(&established.principal)),
    )
    .await?;
    let mut response_headers = HeaderMap::new();
    append_cookie(
        &mut response_headers,
        session_cookie(&state.config, &established.session_token, false),
    )?;
    append_cookie(
        &mut response_headers,
        csrf_cookie(&state.config, &established.csrf_token, false),
    )?;
    Ok((StatusCode::OK, response_headers, Json(response)).into_response())
}

/// What signing out answers: where to go to sign out at the provider too,
/// when the session began with one that does that.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LogoutResponse {
    redirect: Option<String>,
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, AppError> {
    require_allowed_origin(&state.config, &headers)?;
    let mut redirect = None;
    if let Some(principal) = load_authenticated_actor(&state, &headers).await? {
        // Logout remains available even when this session has exhausted its
        // ordinary mutation budget. Origin and CSRF checks still apply.
        require_csrf(&state.config, &headers, &principal)?;
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let issuer = sqlx::query_scalar::<_, Option<String>>(
            "UPDATE sessions SET revoked_at = COALESCE(revoked_at, now()), updated_at = now() \
             WHERE id = $1 RETURNING identity_issuer",
        )
        .bind(principal.session_id)
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query(
            r#"
            INSERT INTO audit_events (
                id, actor_id, session_id, authentication_class, action,
                target_kind, target_id, outcome, metadata
            )
            VALUES (
                $1, $2, $3, 'password_session', 'authentication.logout',
                'session', $3, 'succeeded', '{}'::jsonb
            )
            "#,
        )
        .bind(Uuid::now_v7())
        .bind(principal.actor_id)
        .bind(principal.session_id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        crate::realtime::ephemeral::revoke_session(&state, principal.session_id).await;
        workos::revoke_provider_session(&state, principal.session_id).await;
        if let Some(provider) = issuer
            .as_deref()
            .and_then(|issuer| state.config.sign_in.by_issuer(issuer))
        {
            redirect = oidc::logout_address(&state, provider).await;
        }
    }

    let mut response_headers = HeaderMap::new();
    append_cookie(
        &mut response_headers,
        session_cookie(&state.config, "", true),
    )?;
    append_cookie(&mut response_headers, csrf_cookie(&state.config, "", true))?;
    response_headers.insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    Ok((
        StatusCode::OK,
        response_headers,
        Json(LogoutResponse { redirect }),
    )
        .into_response())
}

pub async fn require_authenticated_write(
    state: &AppState,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
) -> Result<(), AppError> {
    require_csrf(&state.config, headers, principal)?;
    state
        .rate_limits
        .check_authenticated_write(principal.session_id)
        .await
}

pub fn require_csrf(
    config: &AppConfig,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
) -> Result<(), AppError> {
    require_allowed_origin(config, headers)?;
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("cross-site"))
    {
        return Err(AppError::OriginRejected);
    }
    let header_token = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty() && value.len() <= MAX_COOKIE_VALUE_BYTES)
        .ok_or(AppError::CsrfInvalid)?;
    let cookie_token = cookie_value(headers, csrf_cookie_name(config))
        .filter(|value| !value.is_empty() && value.len() <= MAX_COOKIE_VALUE_BYTES)
        .ok_or(AppError::CsrfInvalid)?;
    if !bool::from(header_token.as_bytes().ct_eq(cookie_token.as_bytes())) {
        return Err(AppError::CsrfInvalid);
    }
    let digest = hash_secret(header_token);
    if !bool::from(digest.as_slice().ct_eq(&principal.csrf_token_hash)) {
        return Err(AppError::CsrfInvalid);
    }
    Ok(())
}

pub fn require_allowed_origin(config: &AppConfig, headers: &HeaderMap) -> Result<(), AppError> {
    let origin = headers
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .ok_or(AppError::OriginRejected)?;
    if config
        .allowed_origins
        .iter()
        .any(|allowed| allowed == origin)
    {
        Ok(())
    } else {
        Err(AppError::OriginRejected)
    }
}

pub fn origin_is_allowed(config: &AppConfig, headers: &HeaderMap) -> bool {
    require_allowed_origin(config, headers).is_ok()
}

/// Whether the request carries a session cookie at all, valid or not: the
/// operation route refuses a request that brings both a cookie and a bearer.
pub(crate) fn has_session_cookie(config: &AppConfig, headers: &HeaderMap) -> bool {
    cookie_value(headers, session_cookie_name(config)).is_some()
}

tokio::task_local! {
    /// Who the request in hand was found to be signed in as.
    static SIGNED_IN: AuthenticatedActor;
}

/// Runs `reads`, several of the app's own reads made for one request
/// (`crate::start`), as the person that request's cookies were just checked
/// to be, so each doesn't check the same cookies again. The reads must carry
/// that request's cookies and no others.
pub(crate) async fn signed_in_as<F: std::future::Future>(
    principal: AuthenticatedActor,
    reads: F,
) -> F::Output {
    SIGNED_IN.scope(principal, reads).await
}

pub async fn load_authenticated_actor(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<AuthenticatedActor>, AppError> {
    if let Ok(principal) = SIGNED_IN.try_with(Clone::clone) {
        crate::tenancy::signed_in(principal.actor_id);
        return Ok(Some(principal));
    }
    let Some(token) = cookie_value(headers, session_cookie_name(&state.config)) else {
        return Ok(None);
    };
    if token.is_empty() || token.len() > MAX_COOKIE_VALUE_BYTES {
        return Ok(None);
    }
    let token_hash = hash_secret(&token);
    let row = crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_as::<_, SessionRow>(
            r#"
        SELECT
            s.id AS session_id,
            s.identity_issuer,
            s.sign_in_method,
            u.id AS user_id,
            u.actor_id,
            a.kind AS actor_kind,
            u.login_name,
            u.display_name,
            s.csrf_token_hash
        FROM sessions s
        JOIN users u ON u.id = s.user_id
        JOIN actors a ON a.id = u.actor_id
        WHERE s.token_hash = $1
          AND s.revoked_at IS NULL
          AND s.idle_expires_at > now()
          AND s.absolute_expires_at > now()
          AND s.authentication_epoch = u.authentication_epoch
          AND u.status = 'active'
          AND a.status = 'active'
          AND a.kind = 'human' -- // kind-check: mechanical (a browser session signs in a person)
        "#,
        )
        .bind(token_hash.to_vec())
        .fetch_optional(connection)
        .await
    })
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    // A session ends with the way in it began with: a provider no longer
    // configured, or passwords turned off (K1.30, AWD-336). Only the
    // provider it began with is asked about it.
    if row.sign_in_method.as_deref() == Some("password") && !state.config.sign_in.password {
        return Ok(None);
    }
    if !identity::session_valid(state, row.session_id, row.identity_issuer.as_deref()).await? {
        return Ok(None);
    }
    crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query(
            r#"
        UPDATE sessions
        SET last_seen_at = now(),
            idle_expires_at = LEAST(now() + interval '7 days', absolute_expires_at)
        WHERE id = $1 AND last_seen_at < now() - interval '5 minutes'
        "#,
        )
        .bind(row.session_id)
        .execute(connection)
        .await
    })
    .await?;
    crate::tenancy::signed_in(row.actor_id);
    Ok(Some(AuthenticatedActor {
        session_id: row.session_id,
        user_id: row.user_id,
        actor_id: row.actor_id,
        actor_kind: row.actor_kind,
        login_name: row.login_name,
        display_name: row.display_name,
        csrf_token_hash: row.csrf_token_hash,
    }))
}

async fn session_response(
    state: &AppState,
    principal: Option<&AuthenticatedActor>,
) -> Result<SessionResponse, AppError> {
    let Some(principal) = principal else {
        return Ok(SessionResponse {
            authenticated: false,
            user: None,
            organizations: Vec::new(),
            position: None,
        });
    };
    let position = crate::db::scoped_one(&state.pool, async |connection| {
        crate::events::head(connection).await
    })
    .await?;
    let mut organizations = crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_as::<_, OrganizationSummary>(
            r#"
        SELECT o.id, o.name, o.slug, om.role, custom.name AS role_name,
               workspace_role_permissions(om.role_id) AS role_permissions,
               o.lifecycle, o.delete_after
        FROM organization_memberships om
        JOIN organizations o ON o.id = om.organization_id
        LEFT JOIN workspace_roles custom ON custom.id = om.role_id
        WHERE om.actor_id = $1 AND om.enabled
        ORDER BY lower(o.name), o.id
        "#,
        )
        .bind(principal.actor_id)
        .fetch_all(connection)
        .await
    })
    .await?;
    let mut create_project = false;
    for organization in &mut organizations {
        let grant =
            RoleGrant::stored(&organization.role, organization.role_permissions.as_deref())?;
        organization.permissions = grant.permissions().keys();
        create_project |= crate::access::workspace_membership_allows(
            principal.actor_id,
            organization.id,
            grant,
            true,
            crate::policy::Permission::ProjectsCreate,
        );
    }
    let default_organization_id =
        crate::workspace::default_workspace(&state.pool, principal.actor_id)
            .await?
            .map(|(organization_id, _)| organization_id);
    Ok(SessionResponse {
        authenticated: true,
        user: Some(SessionUser {
            id: principal.user_id,
            actor_id: principal.actor_id,
            actor_kind: principal.actor_kind.clone(),
            login_name: principal.login_name.clone(),
            display_name: principal.display_name.clone(),
            default_organization_id,
            capabilities: SessionCapabilities {
                create_project,
                server_status: crate::server_status::is_operator(state, principal).await?,
            },
        }),
        organizations,
        position: Some(position.to_string()),
    })
}

pub(crate) fn normalize_login_name(value: &str) -> Result<String, AppError> {
    let value = value.trim();
    let bytes = value.as_bytes();
    if !(3..=64).contains(&value.len())
        || !bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        || !bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
    {
        return Err(AppError::InvalidCredentials);
    }
    Ok(value.to_ascii_lowercase())
}

pub(crate) fn random_token() -> String {
    let mut bytes = [0_u8; SESSION_TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn hash_secret(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

pub(crate) fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(COOKIE).iter().find_map(|header| {
        header.to_str().ok().and_then(|cookies| {
            cookies.split(';').find_map(|cookie| {
                let (candidate, value) = cookie.trim().split_once('=')?;
                (candidate == name).then(|| value.to_owned())
            })
        })
    })
}

fn session_cookie_name(config: &AppConfig) -> &'static str {
    if config.environment == Environment::Development {
        SESSION_COOKIE_DEV
    } else {
        SESSION_COOKIE_SECURE
    }
}

pub(crate) fn csrf_cookie_name(config: &AppConfig) -> &'static str {
    if config.environment == Environment::Development {
        CSRF_COOKIE_DEV
    } else {
        CSRF_COOKIE_SECURE
    }
}

fn sign_in_return_cookie_name(config: &AppConfig) -> &'static str {
    if config.environment == Environment::Development {
        "aw_sign_in_return"
    } else {
        "__Host-aw_sign_in_return"
    }
}

/// The longest path a sign-in leads back to. An app's connect screen carries
/// its whole authorize request, and Devin and Gemini send long OAuth states
/// (AWD-248), so this is well above the 2 KiB a state may be.
pub(crate) const MAX_SIGN_IN_RETURN: usize = 8192;

/// Browsers refuse a cookie whose name and value pass 4096 bytes, without a
/// word, and keep whatever they had under that name. Room for the name.
const MAX_SIGN_IN_RETURN_COOKIE: usize = 3800;

/// Remember an app's connect screen while someone signs in. Google and WorkOS
/// sign-in finish on the server; the web app hands them the screen when it
/// starts them (it lands in the login attempt), and the screen also rides
/// along in a short-lived cookie for a sign-in started some other way. `None`
/// forgets it, and so does a screen too long for a cookie: a browser would
/// refuse that cookie and keep an older one, which would lead back to some
/// earlier connect screen.
pub(crate) fn sign_in_return_cookie(config: &AppConfig, path: Option<&str>) -> String {
    let name = sign_in_return_cookie_name(config);
    let (value, max_age) = path
        .map(|path| URL_SAFE_NO_PAD.encode(path))
        .filter(|value| value.len() <= MAX_SIGN_IN_RETURN_COOKIE)
        .map_or((String::new(), 0), |value| (value, 900));
    let secure = if config.environment == Environment::Development {
        ""
    } else {
        "; Secure"
    };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

/// The connect screen someone left to sign in, if any. Only connect screens
/// qualify, so the cookie can't send anyone anywhere else.
pub(crate) fn sign_in_return(config: &AppConfig, headers: &HeaderMap) -> Option<String> {
    let value = cookie_value(headers, sign_in_return_cookie_name(config))?;
    let path = String::from_utf8(URL_SAFE_NO_PAD.decode(value).ok()?).ok()?;
    is_sign_in_return(&path).then_some(path)
}

/// A connect screen a sign-in may lead back to, and nothing else.
pub(crate) fn is_sign_in_return(path: &str) -> bool {
    path.len() <= MAX_SIGN_IN_RETURN
        && path.starts_with("/oauth/authorize?")
        && path.bytes().all(|byte| byte.is_ascii_graphic())
}

fn session_cookie(config: &AppConfig, value: &str, expire: bool) -> String {
    cookie(
        session_cookie_name(config),
        value,
        config.environment != Environment::Development,
        true,
        expire,
    )
}

fn csrf_cookie(config: &AppConfig, value: &str, expire: bool) -> String {
    cookie(
        csrf_cookie_name(config),
        value,
        config.environment != Environment::Development,
        false,
        expire,
    )
}

fn cookie(name: &str, value: &str, secure: bool, http_only: bool, expire: bool) -> String {
    let mut attributes = format!("{name}={value}; Path=/; SameSite=Strict");
    if http_only {
        attributes.push_str("; HttpOnly");
    }
    if secure {
        attributes.push_str("; Secure");
    }
    if expire {
        attributes.push_str("; Max-Age=0");
    } else {
        attributes.push_str("; Max-Age=2592000");
    }
    attributes
}

fn append_cookie(headers: &mut HeaderMap, value: String) -> Result<(), AppError> {
    let value = HeaderValue::from_str(&value)
        .map_err(|_| AppError::Internal("construct authentication cookie"))?;
    headers.append(SET_COOKIE, value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use axum::http::{HeaderMap, HeaderValue};

    use super::{
        AuthenticatedActor, csrf_cookie, hash_secret, normalize_login_name, require_allowed_origin,
        require_csrf, session_cookie,
    };
    use crate::config::AppConfig;
    use uuid::Uuid;

    fn config() -> AppConfig {
        AppConfig::from_values(&BTreeMap::from([(
            "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
            "postgres://example.invalid/database".to_owned(),
        )]))
        .expect("development config")
    }

    #[test]
    fn sign_in_return_only_leads_back_to_connect_screens() {
        let config = config();
        let remembered = |path: &str| {
            let cookie = super::sign_in_return_cookie(&config, Some(path));
            let pair = cookie.split(';').next().expect("cookie pair").to_owned();
            let mut headers = HeaderMap::new();
            headers.insert(
                axum::http::header::COOKIE,
                HeaderValue::from_str(&pair).expect("cookie header"),
            );
            super::sign_in_return(&config, &headers)
        };
        assert_eq!(
            remembered("/oauth/authorize?client_id=a&state=b").as_deref(),
            Some("/oauth/authorize?client_id=a&state=b")
        );
        for elsewhere in [
            "https://evil.example/oauth/authorize?x",
            "//evil.example/oauth/authorize?x",
            "/settings/account",
            "/oauth/authorize?x y",
            "/oauth/authorize?x\r\nSet-Cookie: a=b",
        ] {
            assert_eq!(remembered(elsewhere), None, "{elsewhere}");
        }
        assert!(super::sign_in_return_cookie(&config, None).contains("Max-Age=0"));
    }

    #[test]
    fn a_connect_screen_too_long_for_a_cookie_forgets_the_old_one() {
        // AWD-248: a browser refuses a cookie past 4096 bytes and keeps the
        // one it had, which would lead back to an earlier connect screen.
        let config = config();
        let short = "/oauth/authorize?client_id=a&state=b";
        assert!(super::sign_in_return_cookie(&config, Some(short)).contains("Max-Age=900"));
        let long = format!("/oauth/authorize?client_id=a&state={}", "s".repeat(3000));
        assert!(super::is_sign_in_return(&long));
        let cookie = super::sign_in_return_cookie(&config, Some(&long));
        assert!(cookie.contains("Max-Age=0"), "{cookie}");
        assert!(cookie.len() < 4096, "{}", cookie.len());
        assert!(!super::is_sign_in_return(&format!(
            "/oauth/authorize?state={}",
            "s".repeat(super::MAX_SIGN_IN_RETURN)
        )));
    }

    #[test]
    fn login_names_are_bounded_ascii_and_normalized() {
        assert_eq!(
            normalize_login_name(" Mischa.N ").expect("login"),
            "mischa.n"
        );
        assert!(normalize_login_name("no").is_err());
        assert!(normalize_login_name("mischa@example.com").is_err());
        assert!(normalize_login_name("míscha").is_err());
        assert!(normalize_login_name("mischa.").is_err());
    }

    #[test]
    fn development_and_secure_cookie_attributes_are_explicit() {
        let development = config();
        let session = session_cookie(&development, "token", false);
        assert!(session.contains("HttpOnly"));
        assert!(session.contains("SameSite=Strict"));
        assert!(!session.contains("Secure"));

        let mut production_values = BTreeMap::from([
            (
                "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
                "postgres://example.invalid/database".to_owned(),
            ),
            ("AGENT_WORKSPACE_ENV".to_owned(), "production".to_owned()),
            (
                "AGENT_WORKSPACE_ALLOWED_ORIGINS".to_owned(),
                "https://workspace.example.com".to_owned(),
            ),
        ]);
        production_values.insert(
            "AGENT_WORKSPACE_SERVER_ADDR".to_owned(),
            "0.0.0.0:3100".to_owned(),
        );
        let production = AppConfig::from_values(&production_values).expect("production config");
        assert!(session_cookie(&production, "token", false).contains("Secure"));
        assert!(!csrf_cookie(&production, "token", false).contains("HttpOnly"));
    }

    #[test]
    fn csrf_requires_exact_origin_cookie_header_and_digest() {
        let config = config();
        let csrf = "csrf-token";
        let principal = AuthenticatedActor {
            session_id: Uuid::nil(),
            user_id: Uuid::nil(),
            actor_id: Uuid::nil(),
            actor_kind: "human".to_owned(),
            login_name: "mischa".to_owned(),
            display_name: "Mischa".to_owned(),
            csrf_token_hash: hash_secret(csrf).to_vec(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:3100"));
        headers.insert("x-csrf-token", HeaderValue::from_static(csrf));
        headers.insert(
            "cookie",
            HeaderValue::from_static("agent_workspace_csrf=csrf-token"),
        );
        assert!(require_csrf(&config, &headers, &principal).is_ok());
        headers.insert(
            "origin",
            HeaderValue::from_static("http://127.0.0.1:3100.attacker.example"),
        );
        assert!(require_allowed_origin(&config, &headers).is_err());
        assert!(require_csrf(&config, &headers, &principal).is_err());
    }

    #[test]
    fn logout_needs_only_the_csrf_boundary() {
        let config = config();
        let csrf = "csrf-token";
        let principal = AuthenticatedActor {
            session_id: Uuid::now_v7(),
            user_id: Uuid::nil(),
            actor_id: Uuid::nil(),
            actor_kind: "human".to_owned(),
            login_name: "mischa".to_owned(),
            display_name: "Mischa".to_owned(),
            csrf_token_hash: hash_secret(csrf).to_vec(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:3100"));
        headers.insert("x-csrf-token", HeaderValue::from_static(csrf));
        headers.insert(
            "cookie",
            HeaderValue::from_static("agent_workspace_csrf=csrf-token"),
        );
        // The write budget is shared and counted in the database
        // (`cluster.rs::write_budget_is_never_exceeded`); logout never spends
        // it, it checks only the CSRF boundary.
        assert!(
            require_csrf(&config, &headers, &principal).is_ok(),
            "logout uses the CSRF boundary directly and remains available"
        );
    }
}
