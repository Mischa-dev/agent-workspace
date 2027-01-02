//! WorkOS owns authentication; local actors and memberships remain authoritative.
//! Provider credentials never leave this module or enter persisted application data.
pub mod agents;

use super::{
    AuthenticatedActor, append_cookie, cookie_value, hash_secret, identity, is_sign_in_return,
    normalize_login_name, random_token, require_allowed_origin, require_authenticated_write,
    respond_with_established_session, sign_in_return,
};
use crate::{
    AppState,
    config::{Environment, Provider, WorkOsConfig, workos_issuer},
    error::{ApiJson, ApiQuery, AppError},
};
use agent_workspace_kernel::sign_in::Refused;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;
use zeroize::Zeroizing;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(agents::router())
        .route("/api/v1/auth/workos/start", post(start))
        .route("/auth/workos/callback", get(callback))
        .route(
            "/api/v1/account/profile",
            get(profile).patch(update_profile),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartRequest {
    provider: Option<String>,
    username: Option<String>,
    /// The app connect screen someone left to sign in, from the web app's
    /// sign-in page. It rides in the login attempt, which has room for a long
    /// authorize request where a cookie has none (AWD-248).
    return_to: Option<String>,
}
#[derive(Serialize)]
struct StartResponse {
    url: String,
}
fn config(state: &AppState) -> Result<&WorkOsConfig, AppError> {
    state
        .config
        .workos
        .as_ref()
        .ok_or(AppError::NotFound("WorkOS sign-in"))
}
/// WorkOS as a way people sign in: configured, and listed for people.
fn provider(state: &AppState) -> Result<(&WorkOsConfig, &Provider), AppError> {
    Ok((
        config(state)?,
        state
            .config
            .sign_in
            .workos()
            .ok_or(AppError::NotFound("WorkOS sign-in"))?,
    ))
}
fn public_origin(state: &AppState) -> String {
    state
        .config
        .public_origin
        .clone()
        .unwrap_or_else(|| format!("http://{}", state.config.server_addr))
}
fn browser_cookie(state: &AppState, value: &str, expire: bool) -> String {
    let secure = if state.config.environment == Environment::Development {
        ""
    } else {
        "; Secure"
    };
    format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{}",
        cookie_name(state),
        if expire { 0 } else { 600 },
        secure
    )
}
fn cookie_name(state: &AppState) -> &'static str {
    if state.config.environment == Environment::Development {
        "aw_workos_login"
    } else {
        "__Host-aw_workos_login"
    }
}
fn verifier(config: &WorkOsConfig, state: &str) -> Result<String, AppError> {
    let mut mac = Hmac::<Sha256>::new_from_slice(config.api_key.expose().as_bytes())
        .map_err(|_| AppError::Internal("PKCE key"))?;
    mac.update(b"agent-workspace/workos/pkce/v1:");
    mac.update(state.as_bytes());
    Ok(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}
/// Rate-limit key for a sign-in ceremony: the linking session when there is
/// one, otherwise the client address the configured header reports. Callers
/// with neither are bounded by the limiter's global ceiling only.
fn workos_start_key(
    config: &crate::config::AppConfig,
    headers: &HeaderMap,
    link_session_id: Option<Uuid>,
) -> Option<String> {
    if let Some(session_id) = link_session_id {
        return Some(format!("session:{session_id}"));
    }
    crate::rate_limit::client_address(config, headers).map(|address| format!("address:{address}"))
}
async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<StartRequest>,
) -> Result<Response, AppError> {
    require_allowed_origin(&state.config, &headers)?;
    let (url, cookie) = begin(
        &state,
        &headers,
        None,
        request.username.as_deref(),
        request.provider.as_deref(),
        request.return_to,
    )
    .await?;
    respond_with_start(url, cookie)
}
fn respond_with_start(url: String, cookie: String) -> Result<Response, AppError> {
    let mut response_headers = HeaderMap::new();
    append_cookie(&mut response_headers, cookie)?;
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((response_headers, Json(StartResponse { url })).into_response())
}
/// Linking a WorkOS identity to the account signed in with `session_id`:
/// where to send the browser, and its cookie.
pub(super) async fn begin_link(
    state: &AppState,
    headers: &HeaderMap,
    session_id: Uuid,
    method: Option<&str>,
) -> Result<(String, String), AppError> {
    begin(state, headers, Some(session_id), None, method, None).await
}
async fn begin(
    state: &AppState,
    headers: &HeaderMap,
    link_session_id: Option<Uuid>,
    username: Option<&str>,
    sub_provider: Option<&str>,
    return_to: Option<String>,
) -> Result<(String, String), AppError> {
    let (config, provider) = provider(state)?;
    state
        .rate_limits
        .check_workos_start(workos_start_key(&state.config, headers, link_session_id).as_deref())
        .await?;
    let username = username.map(normalize_login_name).transpose()?;
    if username.is_some() && (!provider.allow_signup || link_session_id.is_some()) {
        return Err(AppError::Forbidden);
    }
    // Only an app's connect screen, as with the cookie; a link goes back to
    // Account settings whatever it says.
    let return_to = return_to.filter(|path| link_session_id.is_none() && is_sign_in_return(path));
    let sub_provider = match sub_provider {
        None | Some("authkit") => "authkit",
        Some("GoogleOAuth") if config.google_enabled => "GoogleOAuth",
        _ => return Err(AppError::Validation("sign-in provider")),
    };
    let nonce = random_token();
    let browser = random_token();
    let pkce = Zeroizing::new(verifier(config, &nonce)?);
    let mut url = url::Url::parse(&format!("{}/user_management/authorize", config.api_base))
        .map_err(|_| AppError::Internal("WorkOS URL"))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", config.client_id.as_str()),
        ("provider", sub_provider),
        ("response_type", "code"),
        (
            "redirect_uri",
            &format!("{}/auth/workos/callback", public_origin(state)),
        ),
        ("state", &nonce),
        ("code_challenge_method", "S256"),
        (
            "code_challenge",
            &URL_SAFE_NO_PAD.encode(Sha256::digest(pkce.as_bytes())),
        ),
        (
            "screen_hint",
            if username.is_some() {
                "sign-up"
            } else {
                "sign-in"
            },
        ),
    ]);
    if link_session_id.is_some() {
        url.query_pairs_mut().append_pair("prompt", "login");
    }
    crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query("DELETE FROM workos_login_attempts WHERE expires_at < now()")
            .execute(connection)
            .await
    })
    .await?;
    crate::db::scoped_one(&state.pool, async |connection| { sqlx::query("INSERT INTO workos_login_attempts (state_hash,browser_hash,link_session_id,signup_username,return_to,expires_at) VALUES ($1,$2,$3,$4,$5,now()+interval '10 minutes')")
        .bind(hash_secret(&nonce).to_vec()).bind(hash_secret(&browser).to_vec()).bind(link_session_id).bind(username).bind(return_to).execute(connection).await }).await?;
    Ok((url.to_string(), browser_cookie(state, &browser, false)))
}
#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
}
#[derive(FromRow)]
struct LoginAttempt {
    link_session_id: Option<Uuid>,
    signup_username: Option<String>,
    return_to: Option<String>,
}
#[derive(Deserialize)]
struct ProviderUser {
    id: String,
    email: String,
    email_verified: bool,
    first_name: Option<String>,
    last_name: Option<String>,
}
#[derive(Deserialize)]
struct Authentication {
    user: ProviderUser,
    access_token: String,
}
#[derive(Deserialize)]
struct SessionClaims {
    sid: String,
}
fn client() -> Result<reqwest::Client, AppError> {
    agent_workspace_tls::http_client_builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::Internal("identity client"))
}
async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<Callback>,
) -> Response {
    let mut step = "start";
    let mut linking = false;
    match finish_callback(&state, &headers, query, &mut step, &mut linking).await {
        Ok(response) => response,
        Err(error) => {
            // Log only which step failed, so a failed sign-in can be traced;
            // never provider errors, authorization codes, or response bodies.
            if worth_logging(step, &error) {
                tracing::warn!(step, "WorkOS sign-in did not finish");
            }
            let mut response =
                Redirect::to(&failure_location(step, &error, linking)).into_response();
            let _ = append_cookie(response.headers_mut(), browser_cookie(&state, "", true));
            response
        }
    }
}
/// Steps a callback passes before it matches a login attempt. Anyone can fail
/// these, and the callback isn't rate limited the way starting one is, so
/// such failures aren't logged; a database error still is.
const UNMATCHED_STEPS: [&str; 4] = ["start", "callback", "browser cookie", "login attempt"];
fn worth_logging(step: &str, error: &AppError) -> bool {
    matches!(error, AppError::Database(_)) || !UNMATCHED_STEPS.contains(&step)
}
/// Someone whose sign-in worked at WorkOS but who has no account here is told
/// how to link one, and someone linking an identity another account here
/// already has is told so; everything else is a retry.
fn failure_reason(step: &str, error: &AppError) -> &'static str {
    match (step, error) {
        ("account", AppError::Forbidden) => "unlinked",
        ("account", AppError::Conflict(..)) => "linked_elsewhere",
        (
            "account",
            AppError::Refused {
                field: "provider", ..
            },
        ) => "not_allowed",
        _ => "1",
    }
}
/// A failed link goes back to Account settings, where it was started: the
/// browser is still signed in there, and the sign-in page would send it on
/// to the home page before the reason could be read.
fn failure_location(step: &str, error: &AppError, linking: bool) -> String {
    let page = if linking {
        "/settings/account/profile"
    } else {
        "/sign-in"
    };
    format!("{page}?workosError={}", failure_reason(step, error))
}
async fn finish_callback(
    state: &AppState,
    headers: &HeaderMap,
    query: Callback,
    step: &mut &'static str,
    linking: &mut bool,
) -> Result<Response, AppError> {
    let (config, provider) = provider(state)?;
    *step = "callback";
    let nonce = Zeroizing::new(
        query
            .state
            .filter(|v| v.len() <= 256)
            .ok_or(AppError::InvalidCredentials)?,
    );
    *step = "browser cookie";
    let browser = cookie_value(headers, cookie_name(state))
        .filter(|v| v.len() <= 256)
        .ok_or(AppError::InvalidCredentials)?;
    *step = "login attempt";
    let attempt=crate::db::scoped_one(&state.pool, async |connection| { sqlx::query_as::<_,LoginAttempt>("DELETE FROM workos_login_attempts WHERE state_hash=$1 AND browser_hash=$2 AND expires_at>now() RETURNING link_session_id,signup_username,return_to")
        .bind(hash_secret(&nonce).to_vec()).bind(hash_secret(&browser).to_vec()).fetch_optional(connection).await }).await?.ok_or(AppError::InvalidCredentials)?;
    *linking = attempt.link_session_id.is_some();
    // Only now: a callback that brings an error instead of a code (someone
    // cancelled at WorkOS) still has to find its way back to a link.
    *step = "authorization code";
    let code = Zeroizing::new(
        query
            .code
            .filter(|v| v.len() <= 2048)
            .ok_or(AppError::InvalidCredentials)?,
    );
    *step = "code exchange";
    let pkce = Zeroizing::new(verifier(config, &nonce)?);
    let response=client()?.post(format!("{}/user_management/authenticate", config.api_base))
        .json(&serde_json::json!({"client_id":config.client_id,"client_secret":config.api_key.expose(),"grant_type":"authorization_code","code":code.as_str(),"code_verifier":pkce.as_str()}))
        .send().await.map_err(|_|AppError::Internal("identity service unavailable"))?;
    if !response.status().is_success() {
        *step = "code exchange rejected";
        return Err(AppError::InvalidCredentials);
    }
    let raw = Zeroizing::new(
        response
            .text()
            .await
            .map_err(|_| AppError::InvalidCredentials)?,
    );
    *step = "provider user";
    let auth: Authentication =
        serde_json::from_str(&raw).map_err(|_| AppError::InvalidCredentials)?;
    if !auth.user.email_verified
        || !auth.user.id.starts_with("user_")
        || auth.user.id.len() > 100
        || auth.user.email.len() > 320
    {
        return Err(AppError::InvalidCredentials);
    }
    *step = "provider session";
    // This token came directly from the authenticated HTTPS code exchange. Only
    // extract its session reference; never accept caller-supplied JWT claims.
    let token = Zeroizing::new(auth.access_token);
    let claims: SessionClaims = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(
                token
                    .split('.')
                    .nth(1)
                    .ok_or(AppError::InvalidCredentials)?,
            )
            .map_err(|_| AppError::InvalidCredentials)?,
    )
    .map_err(|_| AppError::InvalidCredentials)?;
    if !claims.sid.starts_with("session_") || claims.sid.len() > 100 {
        return Err(AppError::InvalidCredentials);
    }
    *step = "account";
    let verified = verified(&auth.user, claims.sid);
    if let Some(session) = attempt.link_session_id
        && !identity::link_session_usable(state, session).await?
    {
        return Err(AppError::AuthenticationRequired);
    }
    // Accounts are server-wide, and a first link can join the workspaces
    // the provider's rules name: the same scope an OpenID Connect sign-in
    // has.
    let established = crate::tenancy::system("auth.workos", async {
        let mut tx = crate::db::scoped_tx(&state.pool).await?;
        let user_id = resolve_identity(&mut tx, provider, &verified, &attempt).await?;
        let established =
            identity::establish(state, headers, &mut tx, provider, &verified, user_id)
                .await?
                .ok_or(AppError::Forbidden)?;
        // WorkOS sessions are checked with WorkOS and last a day here.
        sqlx::query("UPDATE sessions SET absolute_expires_at=now()+interval '24 hours',idle_expires_at=now()+interval '24 hours' WHERE id=$1")
            .bind(established.principal.session_id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok::<_, AppError>(established)
    })
    .await?;
    // Someone who left an app's connect screen to sign in goes back to it,
    // through the web app's sign-in page: the session cookie is SameSite
    // Strict, so it isn't sent on a redirect chain that began at WorkOS. The
    // login attempt holds the whole screen; the cookie, only a short one.
    let location = match attempt
        .link_session_id
        .is_none()
        .then(|| {
            attempt
                .return_to
                .clone()
                .or_else(|| sign_in_return(&state.config, headers))
        })
        .flatten()
    {
        Some(path) => format!(
            "/sign-in?returnTo={}",
            url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>()
        ),
        None => "/settings/account".to_owned(),
    };
    let mut response = respond_with_established_session(state, established).await?;
    *response.status_mut() = StatusCode::SEE_OTHER;
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(|_| AppError::Internal("sign-in return"))?,
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    append_cookie(response.headers_mut(), browser_cookie(state, "", true))?;
    Ok(response)
}
/// What WorkOS vouched for, in the shape every provider hands over.
fn verified(user: &ProviderUser, sid: String) -> identity::Verified {
    let name = format!(
        "{} {}",
        user.first_name.as_deref().unwrap_or(""),
        user.last_name.as_deref().unwrap_or("")
    );
    let email = user.email.trim().to_lowercase();
    identity::Verified {
        subject: user.id.clone(),
        claims: serde_json::json!({
            "sub": user.id,
            "email": email,
            "email_verified": user.email_verified,
            "name": name.trim(),
        }),
        email: Some(email),
        email_verified: user.email_verified,
        provider_session_id: Some(sid),
    }
}
/// The account a WorkOS identity signs in to, as `identity::resolve`
/// decides; sign-up takes the username chosen before leaving for WorkOS.
async fn resolve_identity(
    tx: &mut Transaction<'static, Postgres>,
    provider: &Provider,
    verified: &identity::Verified,
    attempt: &LoginAttempt,
) -> Result<Uuid, AppError> {
    match identity::resolve(
        tx,
        provider,
        verified,
        attempt.link_session_id,
        identity::SignUp::Chosen(attempt.signup_username.as_deref()),
    )
    .await?
    {
        Ok((user_id, _)) => Ok(user_id),
        Err(Refused::Unlinked) => Err(AppError::Forbidden),
        Err(Refused::LinkedElsewhere) => Err(AppError::Conflict(
            "single sign-on identity",
            "linked to another account",
        )),
        Err(Refused::NotAllowed) => Err(AppError::Refused {
            field: "provider",
            message: "This sign-in isn't allowed here.",
        }),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    username: String,
    display_name: String,
    /// The person's GitHub username, used only to find pull requests that
    /// ask for their review (migration 0050). Never used for authorization
    /// or attribution.
    github_login: Option<String>,
}

async fn profile(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
) -> Result<Json<Profile>, AppError> {
    let github_login = crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_scalar::<_, Option<String>>("SELECT github_login FROM users WHERE id = $1")
            .bind(principal.user_id)
            .fetch_optional(connection)
            .await
    })
    .await?
    .flatten();
    Ok(Json(Profile {
        username: principal.login_name,
        display_name: principal.display_name,
        github_login,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateProfile {
    display_name: Option<String>,
    /// "" clears it.
    github_login: Option<String>,
}

/// A GitHub username as GitHub allows it (the same rule as the column).
fn valid_github_login(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=39).contains(&bytes.len())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
}

async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiJson(request): ApiJson<UpdateProfile>,
) -> Result<Json<Profile>, AppError> {
    require_authenticated_write(&state, &headers, &principal).await?;
    if request.display_name.is_none() && request.github_login.is_none() {
        return Err(AppError::Validation("profile"));
    }
    let name = match request.display_name.as_deref().map(str::trim) {
        Some(name)
            if name.is_empty()
                || name.chars().count() > 120
                || name.chars().any(char::is_control) =>
        {
            return Err(AppError::Validation("display name"));
        }
        name => name,
    };
    let github_login = match request.github_login.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(login) if valid_github_login(login) => Some(Some(login)),
        Some(_) => return Err(AppError::Validation("GitHub username")),
    };
    let mut tx = crate::db::scoped_tx(&state.pool).await?;
    if let Some(name) = name {
        sqlx::query("UPDATE users SET display_name=$2,updated_at=now() WHERE id=$1")
            .bind(principal.user_id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE organization_actor_profiles SET display_name=$2 WHERE actor_id=$1")
            .bind(principal.actor_id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE project_memberships SET display_name=$2,version=version+1,updated_at=now() WHERE actor_id=$1").bind(principal.actor_id).bind(name).execute(&mut *tx).await?;
    }
    if let Some(login) = github_login {
        sqlx::query("UPDATE users SET github_login=$2,updated_at=now() WHERE id=$1")
            .bind(principal.user_id)
            .bind(login)
            .execute(&mut *tx)
            .await?;
    }
    let github_login =
        sqlx::query_scalar::<_, Option<String>>("SELECT github_login FROM users WHERE id = $1")
            .bind(principal.user_id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(Json(Profile {
        username: principal.login_name,
        display_name: name.map_or(principal.display_name, str::to_owned),
        github_login,
    }))
}

pub(super) async fn session_valid(state: &AppState, session_id: Uuid) -> Result<bool, AppError> {
    let config = config(state)?;
    let issuer = workos_issuer(&config.client_id);
    let remote = crate::db::scoped_one(&state.pool, async |connection| { sqlx::query_as::<_, (String, Option<String>, bool)>(
        "SELECT s.provider_session_id,i.subject,(s.provider_checked_at IS NULL OR s.provider_checked_at<now()-interval '5 minutes') FROM sessions s LEFT JOIN sign_in_identities i ON i.user_id=s.user_id AND i.issuer=$2 WHERE s.id=$1 AND s.identity_issuer=$2 AND s.provider_session_id IS NOT NULL"
    ).bind(session_id).bind(&issuer).fetch_optional(connection).await }).await?;
    let Some((sid, subject, needs_check)) = remote else {
        return Ok(true);
    };
    let Some(subject) = subject else {
        return Ok(false);
    };
    if !needs_check {
        return Ok(true);
    }
    // Claim this interval's check so concurrent requests on the same session
    // make one provider call; the others keep the session until it resolves.
    let claimed = crate::db::scoped_one(&state.pool, async |connection| { sqlx::query("UPDATE sessions SET provider_checked_at=now() WHERE id=$1 AND (provider_checked_at IS NULL OR provider_checked_at<now()-interval '5 minutes')")
        .bind(session_id)
        .execute(connection).await }).await?
        .rows_affected()
        == 1;
    if !claimed {
        return Ok(true);
    }
    let valid = match provider_session_active(config, &subject, &sid).await {
        Ok(valid) => valid,
        Err(error) => {
            // Release the claim so the next request checks again.
            crate::db::scoped_one(&state.pool, async |connection| {
                sqlx::query("UPDATE sessions SET provider_checked_at=NULL WHERE id=$1")
                    .bind(session_id)
                    .execute(connection)
                    .await
            })
            .await?;
            return Err(error);
        }
    };
    if !valid {
        crate::db::scoped_one(&state.pool, async |connection| {
            sqlx::query("UPDATE sessions SET revoked_at=COALESCE(revoked_at,now()) WHERE id=$1")
                .bind(session_id)
                .execute(connection)
                .await
        })
        .await?;
        crate::realtime::ephemeral::revoke_session(state, session_id).await;
    }
    Ok(valid)
}
async fn provider_session_active(
    config: &WorkOsConfig,
    subject: &str,
    sid: &str,
) -> Result<bool, AppError> {
    let mut after = None;
    for _ in 0..10 {
        let mut request = client()?
            .get(format!(
                "{}/user_management/users/{subject}/sessions",
                config.api_base
            ))
            .bearer_auth(config.api_key.expose())
            .query(&[("limit", "100")]);
        if let Some(ref after) = after {
            request = request.query(&[("after", after)]);
        }
        let response = request
            .send()
            .await
            .map_err(|_| AppError::Internal("identity service unavailable"))?;
        if !response.status().is_success() {
            return Err(AppError::Internal("identity service unavailable"));
        }
        let value: serde_json::Value = response
            .json()
            .await
            .map_err(|_| AppError::Internal("identity service unavailable"))?;
        if value["data"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["id"] == sid && r["status"] == "active")
        }) {
            return Ok(true);
        }
        after = value["list_metadata"]["after"].as_str().map(str::to_owned);
        if after.is_none() {
            break;
        }
    }
    Ok(false)
}
pub(crate) async fn revoke_provider_session(state: &AppState, session_id: Uuid) {
    let Some(config) = &state.config.workos else {
        return;
    };
    let issuer = workos_issuer(&config.client_id);
    let Ok(Some(Some(sid))) = crate::db::scoped_one(&state.pool, async |connection| {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT provider_session_id FROM sessions WHERE id=$1 AND identity_issuer=$2",
        )
        .bind(session_id)
        .bind(&issuer)
        .fetch_optional(connection)
        .await
    })
    .await
    else {
        return;
    };
    let Ok(client) = client() else {
        tracing::warn!("WorkOS session revoke skipped: identity client unavailable");
        return;
    };
    // Log only the outcome; never the session reference, key, or response body.
    match client
        .post(format!(
            "{}/user_management/sessions/revoke",
            config.api_base
        ))
        .bearer_auth(config.api_key.expose())
        .json(&serde_json::json!({"session_id":sid}))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => tracing::warn!(
            status = response.status().as_u16(),
            "WorkOS session revoke was rejected"
        ),
        Err(_) => tracing::warn!("WorkOS session revoke failed to reach the identity service"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Executor, postgres::PgPoolOptions};

    #[test]
    fn failed_links_return_to_account_settings() {
        let conflict = AppError::Conflict("single sign-on identity", "linked to another account");
        assert_eq!(
            failure_location("account", &conflict, true),
            "/settings/account/profile?workosError=linked_elsewhere"
        );
        assert_eq!(
            failure_location(
                "code exchange rejected",
                &AppError::InvalidCredentials,
                true
            ),
            "/settings/account/profile?workosError=1"
        );
        assert_eq!(
            failure_location("account", &AppError::Forbidden, false),
            "/sign-in?workosError=unlinked"
        );
        assert_eq!(
            failure_location("login attempt", &AppError::InvalidCredentials, false),
            "/sign-in?workosError=1"
        );
    }
    #[test]
    fn callbacks_that_match_no_login_attempt_are_not_logged() {
        // Anyone can send these to the public callback, as often as they like.
        for step in ["start", "callback", "browser cookie", "login attempt"] {
            assert!(
                !worth_logging(step, &AppError::InvalidCredentials),
                "{step}"
            );
        }
        assert!(!worth_logging(
            "start",
            &AppError::NotFound("WorkOS sign-in")
        ));
        assert!(worth_logging(
            "login attempt",
            &AppError::Database(sqlx::Error::PoolTimedOut)
        ));
        // Past this point the callback used up an attempt that a rate-limited
        // start created.
        for step in [
            "code exchange",
            "code exchange rejected",
            "account",
            "session",
        ] {
            assert!(worth_logging(step, &AppError::InvalidCredentials), "{step}");
        }
    }

    #[tokio::test]
    async fn identities_require_explicit_linking_and_signup_is_isolated() {
        let Ok(database_url) = std::env::var("AGENT_WORKSPACE_DATABASE_URL") else {
            return;
        };
        let admin = PgPoolOptions::new()
            .max_connections(2)
            .connect(&database_url)
            .await
            .expect("WorkOS test operation");
        let schema = format!("workos_{}", Uuid::now_v7().simple());
        admin
            .execute(format!("CREATE SCHEMA {schema}").as_str())
            .await
            .expect("WorkOS test operation");
        let search_path = format!("SET search_path TO {schema}, public");
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .after_connect(move |connection, _| {
                let search_path = search_path.clone();
                Box::pin(async move {
                    connection.execute(search_path.as_str()).await?;
                    Ok(())
                })
            })
            .connect(&database_url)
            .await
            .expect("WorkOS test operation");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("WorkOS test operation");
        let config = Provider {
            id: "workos".into(),
            name: "Single sign-on".into(),
            label: "Continue with single sign-on".into(),
            icon: None,
            issuer: workos_issuer("client_test"),
            allow_signup: true,
            trust_email: false,
            email_domains: Vec::new(),
            require: Vec::new(),
            claims: crate::config::ClaimMap::default(),
            joins: Vec::new(),
            kind: crate::config::ProviderKind::WorkOs,
        };
        let provider = ProviderUser {
            id: "user_test_one".into(),
            email: "same@example.test".into(),
            email_verified: true,
            first_name: Some("First".into()),
            last_name: None,
        };
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        let first = resolve_identity(
            &mut tx,
            &config,
            &verified(&provider, "session_test".into()),
            &LoginAttempt {
                link_session_id: None,
                signup_username: Some("first_user".into()),
                return_to: None,
            },
        )
        .await
        .expect("WorkOS test operation");
        tx.commit().await.expect("WorkOS test operation");
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        let repeated = resolve_identity(
            &mut tx,
            &config,
            &verified(&provider, "session_test".into()),
            &LoginAttempt {
                link_session_id: None,
                signup_username: None,
                return_to: None,
            },
        )
        .await
        .expect("WorkOS test operation");
        assert_eq!(first, repeated, "provider subject preserves the local user");
        tx.commit().await.expect("WorkOS test operation");
        // The same address: never linked by email (WorkOS isn't trusted
        // for that here), and never a second account either.
        let same_email = ProviderUser {
            id: "user_test_two".into(),
            ..provider
        };
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        assert!(
            resolve_identity(
                &mut tx,
                &config,
                &verified(&same_email, "session_test".into()),
                &LoginAttempt {
                    link_session_id: None,
                    signup_username: Some("same_email".into()),
                    return_to: None
                }
            )
            .await
            .is_err(),
            "a held address never gets a second account"
        );
        tx.rollback().await.expect("WorkOS test operation");
        let second_provider = ProviderUser {
            email: "second@example.test".into(),
            ..same_email
        };
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        assert!(
            resolve_identity(
                &mut tx,
                &config,
                &verified(&second_provider, "session_test".into()),
                &LoginAttempt {
                    link_session_id: None,
                    signup_username: None,
                    return_to: None
                }
            )
            .await
            .is_err(),
            "same email must not auto-link an existing user"
        );
        tx.rollback().await.expect("WorkOS test operation");
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        assert!(
            resolve_identity(
                &mut tx,
                &config,
                &verified(&second_provider, "session_test".into()),
                &LoginAttempt {
                    link_session_id: None,
                    signup_username: Some("first_user".into()),
                    return_to: None
                }
            )
            .await
            .is_err(),
            "usernames are unique"
        );
        tx.rollback().await.expect("WorkOS test operation");
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        let second = resolve_identity(
            &mut tx,
            &config,
            &verified(&second_provider, "session_test".into()),
            &LoginAttempt {
                link_session_id: None,
                signup_username: Some("second_user".into()),
                return_to: None,
            },
        )
        .await
        .expect("WorkOS test operation");
        assert_ne!(first, second);
        tx.commit().await.expect("WorkOS test operation");
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(DISTINCT organization_id) FROM organization_memberships"
            )
            .fetch_one(&pool)
            .await
            .expect("WorkOS test operation"),
            2,
            "new accounts own separate organizations"
        );
        let sid = Uuid::now_v7();
        sqlx::query("INSERT INTO sessions(id,user_id,token_hash,csrf_token_hash,authentication_epoch,idle_expires_at,absolute_expires_at) VALUES ($1,$2,$3,$4,1,now()+interval '1 hour',now()+interval '1 day')")
            .bind(sid).bind(second).bind(hash_secret("token").to_vec()).bind(hash_secret("csrf").to_vec()).execute(&pool).await.expect("WorkOS test operation");
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        let first_provider = ProviderUser {
            id: "user_test_one".into(),
            ..second_provider
        };
        let conflict = resolve_identity(
            &mut tx,
            &config,
            &verified(&first_provider, "session_test".into()),
            &LoginAttempt {
                link_session_id: Some(sid),
                signup_username: None,
                return_to: None,
            },
        )
        .await
        .expect_err("cannot link someone else's provider identity");
        assert_eq!(
            failure_reason("account", &conflict),
            "linked_elsewhere",
            "an identity linked to another account is not reported as unlinked"
        );
        tx.rollback().await.expect("WorkOS test operation");
        let unlinked_provider = ProviderUser {
            id: "user_test_three".into(),
            ..first_provider
        };
        sqlx::query("UPDATE sessions SET revoked_at=now() WHERE id=$1")
            .bind(sid)
            .execute(&pool)
            .await
            .expect("WorkOS test operation");
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        assert!(
            resolve_identity(
                &mut tx,
                &config,
                &verified(&unlinked_provider, "session_test".into()),
                &LoginAttempt {
                    link_session_id: Some(sid),
                    signup_username: None,
                    return_to: None
                }
            )
            .await
            .is_err(),
            "revoked sessions cannot finish a link"
        );
        tx.rollback().await.expect("WorkOS test operation");
        let closed = Provider {
            allow_signup: false,
            ..config
        };
        let mut tx = pool.begin().await.expect("WorkOS test operation");
        let unlinked = resolve_identity(
            &mut tx,
            &closed,
            &verified(&unlinked_provider, "session_test".into()),
            &LoginAttempt {
                link_session_id: None,
                signup_username: None,
                return_to: None,
            },
        )
        .await
        .expect_err("no account here and no sign-up");
        assert_eq!(failure_reason("account", &unlinked), "unlinked");
        tx.rollback().await.expect("WorkOS test operation");
        pool.close().await;
        crate::test_support::drop_schema(&admin, &schema)
            .await
            .expect("WorkOS test operation");
    }
}
