//! OpenID Connect sign-in (H1.18, AWD-336): any number of issuers the
//! operator configures (`config::SignInConfig`), each found by discovery,
//! with PKCE and a nonce, its ID token checked against the issuer's
//! published keys.
//!
//! What the issuer vouched for goes to `auth::identity`, which decides the
//! account as for every provider: an identity is the issuer's `sub`, linked
//! to one account here (`sign_in_identities`).
//!
//! A sign-in's state lives in the database (`oidc_login_attempts`), bound
//! to the browser by a cookie, names the provider it is for, and is taken
//! once; the PKCE verifier and the nonce are derived from it under the
//! client secret, so neither is stored. Nothing is cached in the process:
//! every start and callback reads the issuer's discovery document and keys
//! again.
//!
//! Signing out here can sign out at the issuer too (RP-initiated logout,
//! `end_session_endpoint`), and an issuer that signs someone out tells this
//! server at `/auth/oidc/backchannel-logout`, which ends the sessions it
//! started.

use agent_workspace_kernel::sign_in::Refused;
use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, jwk::JwkSet};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    append_cookie, cookie_value, hash_secret, identity, random_token,
    respond_with_established_session,
};
use crate::{
    AppState,
    config::{Environment, OidcSettings, Provider, ProviderKind},
    error::{ApiQuery, AppError},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/oidc/start", get(start))
        .route("/auth/oidc/callback", get(callback))
        .route("/auth/oidc/backchannel-logout", post(backchannel_logout))
}

/// The OpenID Connect provider with this id; with none named, the only one
/// there is.
fn provider<'a>(
    state: &'a AppState,
    id: Option<&str>,
) -> Result<(&'a Provider, &'a OidcSettings), AppError> {
    let mut oidc = state
        .config
        .sign_in
        .providers
        .iter()
        .filter_map(|provider| match &provider.kind {
            ProviderKind::Oidc(settings) => Some((provider, settings)),
            ProviderKind::WorkOs => None,
        });
    let found = match id {
        Some(id) => oidc.find(|(provider, _)| provider.id == id),
        None => match (oidc.next(), oidc.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        },
    };
    found.ok_or(AppError::NotFound("OpenID Connect sign-in"))
}

fn public_origin(state: &AppState) -> String {
    state
        .config
        .public_origin
        .clone()
        .unwrap_or_else(|| format!("http://{}", state.config.server_addr))
}

fn redirect_uri(state: &AppState) -> String {
    format!("{}/auth/oidc/callback", public_origin(state))
}

fn cookie_name(state: &AppState) -> &'static str {
    if state.config.environment == Environment::Development {
        "aw_oidc_login"
    } else {
        "__Host-aw_oidc_login"
    }
}

fn browser_cookie(state: &AppState, value: &str, expire: bool) -> String {
    let secure = if state.config.environment == Environment::Development {
        ""
    } else {
        "; Secure"
    };
    format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        cookie_name(state),
        if expire { 0 } else { 600 },
    )
}

/// A value derived from the sign-in's state under the client secret: the
/// PKCE verifier and the nonce, so neither needs storing.
fn derived(settings: &OidcSettings, purpose: &str, login_state: &str) -> Result<String, AppError> {
    let mut mac = Hmac::<Sha256>::new_from_slice(settings.client_secret.expose().as_bytes())
        .map_err(|_| AppError::Internal("sign-in key"))?;
    mac.update(b"agent-workspace/oidc/");
    mac.update(purpose.as_bytes());
    mac.update(b"/v1:");
    mac.update(login_state.as_bytes());
    Ok(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

/// What the issuer publishes about itself.
#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    end_session_endpoint: Option<String>,
}

async fn fetch_json<T: serde::de::DeserializeOwned>(
    state: &AppState,
    address: &str,
    form: Option<&[(&str, &str)]>,
) -> Result<T, AppError> {
    let url = url::Url::parse(address).map_err(|_| AppError::Internal("issuer address"))?;
    let local = state.config.environment == Environment::Development
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    if url.scheme() != "https" && !local {
        return Err(AppError::Internal("issuer address must be https"));
    }
    let client = crate::outbound::client_for(
        &url,
        state.config.allow_private_addresses || local,
        crate::outbound::Timeouts {
            connect: std::time::Duration::from_secs(5),
            total: Some(std::time::Duration::from_secs(10)),
        },
        None,
    )
    .await
    .map_err(|_| AppError::Internal("issuer unreachable"))?;
    let request = match form {
        Some(form) => client.post(url).form(form),
        None => client.get(url),
    };
    let response = request
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| AppError::Internal("issuer unreachable"))?;
    if !response.status().is_success() {
        return Err(AppError::InvalidCredentials);
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| AppError::Internal("issuer unreachable"))?;
    if bytes.len() > 256 * 1024 {
        return Err(AppError::Internal("issuer answer too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| AppError::InvalidCredentials)
}

async fn discover(state: &AppState, provider: &Provider) -> Result<Discovery, AppError> {
    let found: Discovery = fetch_json(
        state,
        &format!("{}/.well-known/openid-configuration", provider.issuer),
        None,
    )
    .await?;
    if found.issuer.trim_end_matches('/') != provider.issuer {
        return Err(AppError::Internal("issuer names another issuer"));
    }
    Ok(found)
}

#[derive(Deserialize)]
struct StartQuery {
    provider: Option<String>,
    #[serde(rename = "returnTo")]
    return_to: Option<String>,
}

/// Where the web app goes after signing in: a path on this site only.
fn safe_return(value: Option<&str>) -> Option<String> {
    value
        .filter(|path| {
            path.len() <= super::MAX_SIGN_IN_RETURN
                && path.starts_with('/')
                && !path.starts_with("//")
                && !path.starts_with("/\\")
                && path.bytes().all(|byte| byte.is_ascii_graphic())
        })
        .map(str::to_owned)
}

/// `GET /auth/oidc/start?provider=<id>`: off to the issuer to sign in.
async fn start(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<StartQuery>,
) -> Result<Response, AppError> {
    let address = crate::rate_limit::client_address(&state.config, &headers);
    state.rate_limits.check_oidc_ceremony(address).await?;
    let (provider, settings) = provider(&state, query.provider.as_deref())?;
    let (location, cookie) = begin(
        &state,
        provider,
        settings,
        None,
        safe_return(query.return_to.as_deref()),
    )
    .await?;
    let mut response = Redirect::to(&location).into_response();
    append_cookie(response.headers_mut(), cookie)?;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Linking the issuer's identity to the account signed in with
/// `session_id`: where to send the browser, and its cookie.
pub(super) async fn begin_link(
    state: &AppState,
    provider: &Provider,
    session_id: Uuid,
) -> Result<(String, String), AppError> {
    let ProviderKind::Oidc(settings) = &provider.kind else {
        return Err(AppError::NotFound("OpenID Connect sign-in"));
    };
    begin(state, provider, settings, Some(session_id), None).await
}

/// Stores a sign-in's state and returns the issuer's address for it and
/// the browser's cookie.
async fn begin(
    state: &AppState,
    provider: &Provider,
    settings: &OidcSettings,
    link_session: Option<Uuid>,
    return_to: Option<String>,
) -> Result<(String, String), AppError> {
    let discovery = discover(state, provider).await?;
    let login_state = random_token();
    let browser = random_token();
    let verifier = Zeroizing::new(derived(settings, "pkce", &login_state)?);
    let nonce = derived(settings, "nonce", &login_state)?;
    let mut url = url::Url::parse(&discovery.authorization_endpoint)
        .map_err(|_| AppError::Internal("issuer authorization address"))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", settings.client_id.as_str()),
        ("response_type", "code"),
        ("scope", settings.scopes.as_str()),
        ("redirect_uri", &redirect_uri(state)),
        ("state", &login_state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        (
            "code_challenge",
            &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        ),
    ]);
    if link_session.is_some() {
        url.query_pairs_mut().append_pair("prompt", "login");
    }
    crate::tenancy::system("auth.oidc", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        sqlx::query("DELETE FROM oidc_login_attempts WHERE expires_at < now()")
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO oidc_login_attempts \
             (state_hash, browser_hash, link_session_id, return_to, provider_id, expires_at) \
             VALUES ($1, $2, $3, $4, $5, now() + interval '10 minutes')",
        )
        .bind(hash_secret(&login_state).to_vec())
        .bind(hash_secret(&browser).to_vec())
        .bind(link_session)
        .bind(return_to)
        .bind(&provider.id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok::<_, AppError>(())
    })
    .await?;
    Ok((url.to_string(), browser_cookie(state, &browser, false)))
}

#[derive(Deserialize)]
struct Callback {
    code: Option<String>,
    state: Option<String>,
    /// RFC 9207: the issuer that answered, when it says.
    iss: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Attempt {
    link_session_id: Option<Uuid>,
    return_to: Option<String>,
    provider_id: String,
}

#[derive(Deserialize)]
struct Tokens {
    id_token: String,
    access_token: Option<String>,
}

/// Why a sign-in didn't finish, as the sign-in page says it.
enum Failure {
    Refused(Refused),
    Other,
}

async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<Callback>,
) -> Response {
    let address = crate::rate_limit::client_address(&state.config, &headers);
    if let Err(error) = state.rate_limits.check_oidc_ceremony(address).await {
        return error.into_response();
    }
    let mut linking = false;
    match finish(&state, &headers, query, &mut linking).await {
        Ok(response) => response,
        Err(failure) => {
            let reason = match failure {
                Failure::Refused(Refused::Unlinked) => "unlinked",
                Failure::Refused(Refused::LinkedElsewhere) => "linked_elsewhere",
                Failure::Refused(Refused::NotAllowed) => "not_allowed",
                Failure::Other => "1",
            };
            let page = if linking {
                "/settings/account/profile"
            } else {
                "/sign-in"
            };
            let mut response = Redirect::to(&format!("{page}?oidcError={reason}")).into_response();
            let _ = append_cookie(response.headers_mut(), browser_cookie(&state, "", true));
            response
        }
    }
}

/// A sign-in that failed for a reason the person can't act on: logged for
/// the operator (the error names what failed, never a token), shown as a
/// plain failure.
fn other(error: impl std::fmt::Display) -> Failure {
    tracing::warn!(%error, "single sign-on didn't finish");
    Failure::Other
}

async fn finish(
    state: &AppState,
    headers: &HeaderMap,
    query: Callback,
    linking: &mut bool,
) -> Result<Response, Failure> {
    let login_state = Zeroizing::new(
        query
            .state
            .filter(|value| value.len() <= 256)
            .ok_or(Failure::Other)?,
    );
    let browser = cookie_value(headers, cookie_name(state))
        .filter(|value| value.len() <= 256)
        .ok_or(Failure::Other)?;
    // Taken once: a second callback with the same state finds nothing.
    let attempt = crate::tenancy::system("auth.oidc", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let attempt = sqlx::query_as::<_, Attempt>(
            "DELETE FROM oidc_login_attempts \
             WHERE state_hash = $1 AND browser_hash = $2 AND expires_at > now() \
             RETURNING link_session_id, return_to, provider_id",
        )
        .bind(hash_secret(&login_state).to_vec())
        .bind(hash_secret(&browser).to_vec())
        .fetch_optional(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok::<_, AppError>(attempt)
    })
    .await
    .map_err(other)?
    .ok_or(Failure::Other)?;
    *linking = attempt.link_session_id.is_some();
    // The provider the sign-in began with, if it is still configured.
    let (provider, settings) = provider(state, Some(&attempt.provider_id)).map_err(other)?;
    // An issuer that says who answered must be the one asked (mix-up).
    if query
        .iss
        .as_deref()
        .is_some_and(|iss| iss.trim_end_matches('/') != provider.issuer)
    {
        return Err(other("the callback came from another issuer"));
    }
    let code = Zeroizing::new(
        query
            .code
            .filter(|value| value.len() <= 4096)
            .ok_or(Failure::Other)?,
    );
    let discovery = discover(state, provider).await.map_err(other)?;
    let verifier = Zeroizing::new(derived(settings, "pkce", &login_state).map_err(other)?);
    let redirect = redirect_uri(state);
    let tokens: Tokens = fetch_json(
        state,
        &discovery.token_endpoint,
        Some(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("client_id", settings.client_id.as_str()),
            ("client_secret", settings.client_secret.expose()),
            ("code_verifier", verifier.as_str()),
        ]),
    )
    .await
    .map_err(other)?;
    let keys: JwkSet = fetch_json(state, &discovery.jwks_uri, None)
        .await
        .map_err(other)?;
    let mut claims = verify(
        provider,
        &discovery,
        &keys,
        &tokens.id_token,
        Some(&settings.client_id),
    )
    .map_err(other)?;
    let expected_nonce = derived(settings, "nonce", &login_state).map_err(other)?;
    if claims.get("nonce").and_then(Value::as_str) != Some(expected_nonce.as_str()) {
        return Err(Failure::Other);
    }
    let subject = claims
        .get("sub")
        .and_then(Value::as_str)
        .filter(|sub| !sub.is_empty() && sub.len() <= 255)
        .ok_or(Failure::Other)?
        .to_owned();
    // Claims the issuer put only in the access token, such as a client's
    // roles: read when it is a token the issuer signed, never over the ID
    // token's own.
    if let Some(access) = tokens.access_token.as_deref()
        && access.split('.').count() == 3
        && let Ok(Value::Object(extra)) = verify(provider, &discovery, &keys, access, None)
        && let Value::Object(own) = &mut claims
    {
        for (key, value) in extra {
            own.entry(key).or_insert(value);
        }
    }
    let (email, email_verified) = identity::email_of(provider, &claims);
    let verified = identity::Verified {
        provider_session_id: claims.get("sid").and_then(Value::as_str).map(str::to_owned),
        subject,
        claims,
        email,
        email_verified,
    };
    if let Some(session) = attempt.link_session_id
        && !identity::link_session_usable(state, session)
            .await
            .map_err(other)?
    {
        // The session the link began from can't vouch for it any more.
        return Err(other("the linking session ended"));
    }
    let (established, fresh) = crate::tenancy::system("auth.oidc", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let (user_id, fresh) = match identity::resolve(
            &mut transaction,
            provider,
            &verified,
            attempt.link_session_id,
            identity::SignUp::FromClaims,
        )
        .await?
        {
            Ok(found) => found,
            Err(refused) => return Ok(Err(Failure::Refused(refused))),
        };
        let Some(established) = identity::establish(
            state,
            headers,
            &mut transaction,
            provider,
            &verified,
            user_id,
        )
        .await?
        else {
            return Ok(Err(Failure::Other));
        };
        transaction.commit().await?;
        Ok::<_, AppError>(Ok((established, fresh.then_some(user_id))))
    })
    .await
    .map_err(other)??;
    if let Some(user_id) = fresh {
        identity::take_picture(state, provider, &verified.claims, user_id).await;
    }
    let location = if attempt.link_session_id.is_some() {
        "/settings/account/profile".to_owned()
    } else {
        // Through the sign-in page: the session cookie is SameSite=Strict, so
        // it isn't sent on a redirect chain that began at the issuer.
        let back = attempt
            .return_to
            .unwrap_or_else(|| crate::addresses::Target::Home.href());
        format!(
            "/sign-in?returnTo={}",
            url::form_urlencoded::byte_serialize(back.as_bytes()).collect::<String>()
        )
    };
    let mut response = respond_with_established_session(state, established)
        .await
        .map_err(other)?;
    *response.status_mut() = StatusCode::SEE_OTHER;
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(|_| Failure::Other)?,
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    append_cookie(response.headers_mut(), browser_cookie(state, "", true)).map_err(other)?;
    Ok(response)
}

/// Checks a token's signature against the issuer's published keys, its
/// issuer and expiry, and its audience when one is given (an access token
/// is often meant for another audience, and came straight from the token
/// endpoint). Its claims, as sent.
fn verify(
    provider: &Provider,
    discovery: &Discovery,
    keys: &JwkSet,
    token: &str,
    audience: Option<&str>,
) -> Result<Value, AppError> {
    let header = jsonwebtoken::decode_header(token).map_err(|_| AppError::InvalidCredentials)?;
    let algorithm = header.alg;
    if !matches!(
        algorithm,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::PS256
            | Algorithm::PS384
            | Algorithm::PS512
            | Algorithm::ES256
            | Algorithm::ES384
    ) {
        return Err(AppError::InvalidCredentials);
    }
    let key = match header.kid.as_deref() {
        Some(kid) => keys.find(kid),
        None if keys.keys.len() == 1 => keys.keys.first(),
        None => None,
    }
    .ok_or(AppError::InvalidCredentials)?;
    let key = DecodingKey::from_jwk(key).map_err(|_| AppError::InvalidCredentials)?;
    let mut validation = Validation::new(algorithm);
    validation.set_issuer(&[provider.issuer.as_str(), discovery.issuer.as_str()]);
    match audience {
        Some(audience) => {
            validation.set_audience(&[audience]);
            validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        }
        None => {
            validation.validate_aud = false;
            validation.set_required_spec_claims(&["exp", "iss"]);
        }
    }
    validation.leeway = 60;
    let claims = jsonwebtoken::decode::<Value>(token, &key, &validation)
        .map(|data| data.claims)
        .map_err(|_| AppError::InvalidCredentials)?;
    if !claims.is_object() {
        return Err(AppError::InvalidCredentials);
    }
    Ok(claims)
}

/// Where the browser goes to sign out at the issuer too, after signing out
/// here, when the provider is set to and the issuer offers it. Back here
/// afterwards, to the sign-in page, which then doesn't start a sign-in by
/// itself.
pub(super) async fn logout_address(state: &AppState, provider: &Provider) -> Option<String> {
    let ProviderKind::Oidc(settings) = &provider.kind else {
        return None;
    };
    if !settings.logout_at_provider {
        return None;
    }
    let discovery = match discover(state, provider).await {
        Ok(discovery) => discovery,
        Err(error) => {
            tracing::warn!(%error, provider = %provider.id, "the issuer's sign-out address wasn't found");
            return None;
        }
    };
    let mut url = url::Url::parse(discovery.end_session_endpoint.as_deref()?).ok()?;
    let local = state.config.environment == Environment::Development
        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    if url.scheme() != "https" && !local {
        return None;
    }
    url.query_pairs_mut().extend_pairs([
        ("client_id", settings.client_id.as_str()),
        (
            "post_logout_redirect_uri",
            &format!("{}/sign-in?signedOut=1", public_origin(state)),
        ),
    ]);
    Some(url.to_string())
}

#[derive(Deserialize)]
struct LogoutForm {
    logout_token: Option<String>,
}

const BACKCHANNEL_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// `POST /auth/oidc/backchannel-logout`: an issuer telling this server that
/// someone signed out there (OpenID Connect Back-Channel Logout 1.0). The
/// logout token is checked like an ID token, against the configured
/// provider whose issuer it names; then the sessions it started for that
/// identity, or that one session (`sid`), end.
async fn backchannel_logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LogoutForm>,
) -> Response {
    let address = crate::rate_limit::client_address(&state.config, &headers);
    if let Err(error) = state.rate_limits.check_oidc_ceremony(address).await {
        return error.into_response();
    }
    let answer = |status: StatusCode| {
        let mut response = status.into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    };
    match end_by_logout_token(&state, form.logout_token.as_deref()).await {
        Ok(()) => answer(StatusCode::OK),
        Err(error) => {
            tracing::info!(%error, "a back-channel logout was refused");
            answer(StatusCode::BAD_REQUEST)
        }
    }
}

async fn end_by_logout_token(state: &AppState, token: Option<&str>) -> Result<(), AppError> {
    let token = token
        .filter(|token| token.len() <= 16 * 1024)
        .ok_or(AppError::Validation("logout_token"))?;
    // Which issuer: read unverified, then verified against that issuer's
    // own keys below.
    let payload = token
        .split('.')
        .nth(1)
        .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .ok_or(AppError::InvalidCredentials)?;
    let issuer = payload
        .get("iss")
        .and_then(Value::as_str)
        .map(|iss| iss.trim_end_matches('/'))
        .ok_or(AppError::InvalidCredentials)?;
    let provider = state
        .config
        .sign_in
        .by_issuer(issuer)
        .ok_or(AppError::InvalidCredentials)?;
    let ProviderKind::Oidc(settings) = &provider.kind else {
        return Err(AppError::InvalidCredentials);
    };
    let discovery = discover(state, provider).await?;
    let keys: JwkSet = fetch_json(state, &discovery.jwks_uri, None).await?;
    let header = jsonwebtoken::decode_header(token).map_err(|_| AppError::InvalidCredentials)?;
    let key = match header.kid.as_deref() {
        Some(kid) => keys.find(kid),
        None if keys.keys.len() == 1 => keys.keys.first(),
        None => None,
    }
    .ok_or(AppError::InvalidCredentials)?;
    let key = DecodingKey::from_jwk(key).map_err(|_| AppError::InvalidCredentials)?;
    let mut validation = Validation::new(header.alg);
    validation.set_issuer(&[provider.issuer.as_str(), discovery.issuer.as_str()]);
    validation.set_audience(&[settings.client_id.as_str()]);
    // A logout token need not expire; it must say when it was made.
    validation.set_required_spec_claims(&["iss", "aud", "iat"]);
    validation.validate_exp = false;
    validation.leeway = 60;
    let claims = jsonwebtoken::decode::<Value>(token, &key, &validation)
        .map_err(|_| AppError::InvalidCredentials)?
        .claims;
    let iat = claims.get("iat").and_then(Value::as_i64).unwrap_or(0);
    let now = chrono::Utc::now().timestamp();
    if (now - iat).abs() > 5 * 60
        || claims.get("nonce").is_some()
        || !claims
            .get("events")
            .and_then(|events| events.get(BACKCHANNEL_EVENT))
            .is_some_and(Value::is_object)
    {
        return Err(AppError::InvalidCredentials);
    }
    let subject = claims.get("sub").and_then(Value::as_str);
    let sid = claims.get("sid").and_then(Value::as_str);
    if subject.is_none() && sid.is_none() {
        return Err(AppError::InvalidCredentials);
    }
    let ended = crate::tenancy::system("auth.oidc", async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let user_id = match subject {
            Some(subject) => {
                let linked = sqlx::query_scalar::<_, Uuid>(
                    "SELECT user_id FROM sign_in_identities WHERE issuer = $1 AND subject = $2",
                )
                .bind(&provider.issuer)
                .bind(subject)
                .fetch_optional(&mut *transaction)
                .await?;
                match linked {
                    Some(user_id) => Some(user_id),
                    // Nobody here: nothing to end.
                    None => return Ok(Vec::new()),
                }
            }
            None => None,
        };
        let ended =
            identity::end_sessions(&mut transaction, &provider.issuer, user_id, sid).await?;
        transaction.commit().await?;
        Ok::<_, AppError>(ended)
    })
    .await?;
    for session in ended {
        crate::realtime::ephemeral::revoke_session(state, session).await;
    }
    Ok(())
}
