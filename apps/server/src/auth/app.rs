//! Signing in the iPhone and iPad app (AWD-362, `apps/ios`).
//!
//! The app never sees how someone signs in. It opens `/oauth/app` in the
//! system browser, where every way in this server offers already works. The
//! person approves there, the browser goes back to the app's own address
//! with a code, and the app trades the code for a session.
//!
//! That session is an ordinary one: the same cookies a browser gets, listed
//! and ended with the others in Account settings, ending with the way in it
//! began with. So the app needs no token kind, scope or permission of its
//! own, and the web pages it shows are signed in by the same session.
//!
//! Any app can claim another's address on a phone, so the code alone is
//! worth nothing: it is bound to a verifier that only the app that asked
//! holds (PKCE), lasts a minute and is taken once, right or wrong.

use axum::{
    Form, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use super::{
    AuthenticatedActor, SessionIdentity, append_cookie, cookie_value, csrf_cookie_name,
    establish_session_in_transaction, hash_secret, random_token, require_csrf,
    respond_with_established_session, sign_in_return_cookie,
};
use crate::{
    AppState,
    error::{ApiJson, ApiQuery, AppError},
};

/// The app's own address. Only the app that is installed answers it.
const APP_ADDRESS: &str = "agent-workspace://signed-in";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/oauth/app", get(ask).post(approve))
        .route("/api/v1/auth/app", post(exchange))
}

/// What the app asks with.
#[derive(Deserialize)]
struct Asked {
    /// base64url(SHA-256(verifier)).
    challenge: String,
    /// The app's own value, handed back so it knows the answer is to its question.
    state: String,
}

impl Asked {
    /// The challenge's bytes, once both values are the shape the app sends.
    fn checked(&self) -> Result<Vec<u8>, AppError> {
        let plain = |value: &str| {
            value.len() == 43
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        };
        if !plain(&self.challenge) || !plain(&self.state) {
            return Err(AppError::Invalid("the app's sign-in request is malformed"));
        }
        URL_SAFE_NO_PAD
            .decode(&self.challenge)
            .ok()
            .filter(|digest| digest.len() == 32)
            .ok_or(AppError::Invalid("the app's sign-in request is malformed"))
    }
}

/// `GET /oauth/app`: asks the person signed in here whether to sign in the
/// app too. Signed out, they sign in first and come back.
async fn ask(
    State(state): State<AppState>,
    principal: Result<AuthenticatedActor, AppError>,
    headers: HeaderMap,
    ApiQuery(asked): ApiQuery<Asked>,
) -> Result<Response, AppError> {
    asked.checked()?;
    limit(&state, &headers, &asked.challenge).await?;
    let principal = match principal {
        Ok(principal) => principal,
        Err(AppError::AuthenticationRequired) => return sign_in_first(&state, &asked),
        Err(error) => return Err(error),
    };
    let csrf = cookie_value(&headers, csrf_cookie_name(&state.config))
        .ok_or(AppError::AuthenticationRequired)?;
    let mut response = Html(page(&principal.display_name, &asked, &csrf)).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    append_cookie(
        response.headers_mut(),
        sign_in_return_cookie(&state.config, None),
    )?;
    Ok(response)
}

fn sign_in_first(state: &AppState, asked: &Asked) -> Result<Response, AppError> {
    // Both values are base64url, so they need no escaping in a query.
    let back = format!(
        "/oauth/app?challenge={}&state={}",
        asked.challenge, asked.state
    );
    let to = format!(
        "/sign-in?returnTo={}",
        url::form_urlencoded::byte_serialize(back.as_bytes()).collect::<String>()
    );
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&to).map_err(|_| AppError::Internal("app sign-in return"))?,
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    append_cookie(headers, sign_in_return_cookie(&state.config, Some(&back)))?;
    Ok(response)
}

/// A name someone chose, safe to put in the page.
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The page shares the connect screen's styles. `same-origin` is there for
/// the same reason as on that screen: without it a form post has no origin
/// for the check to read.
fn page(person: &str, asked: &Asked, csrf: &str) -> String {
    format!(
        r#"<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content="width=device-width, initial-scale=1"><meta name=referrer content=same-origin><title>Sign in to the app</title><link rel=stylesheet href=/oauth/consent.css></head><body><main class=card><p class=brand>Agent Workspace</p><h1>Sign in to the app on this device?</h1><p>You’ll be signed in as {person}. Only continue if you just asked for this in the Agent Workspace app.</p><form method=post action=/oauth/app><input type=hidden name=challenge value="{challenge}"><input type=hidden name=state value="{state}"><input type=hidden name=csrf_token value="{csrf}"><div class=actions><button class=primary type=submit>Continue</button></div></form><p class=note>You can sign it out any time in Account settings, where your signed-in devices are listed.</p></main></body></html>"#,
        person = escape(person),
        challenge = escape(&asked.challenge),
        state = escape(&asked.state),
        csrf = escape(csrf),
    )
}

#[derive(Deserialize)]
struct Approval {
    #[serde(flatten)]
    asked: Asked,
    csrf_token: String,
}

/// `POST /oauth/app`: the person said yes. Back to the app with a code.
async fn approve(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    mut headers: HeaderMap,
    Form(form): Form<Approval>,
) -> Result<Response, AppError> {
    let challenge = form.asked.checked()?;
    limit(&state, &headers, &form.asked.challenge).await?;
    // A plain form can't send the header, so its field stands in for it.
    headers.insert(
        "x-csrf-token",
        HeaderValue::from_str(&form.csrf_token).map_err(|_| AppError::CsrfInvalid)?,
    );
    require_csrf(&state.config, &headers, &principal)?;
    let code = random_token();
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    sqlx::query("DELETE FROM app_sign_ins WHERE expires_at < now()")
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO app_sign_ins (code_hash, session_id, challenge, expires_at) \
         VALUES ($1, $2, $3, now() + interval '1 minute')",
    )
    .bind(hash_secret(&code).to_vec())
    .bind(principal.session_id)
    .bind(challenge)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    // A page that forwards itself: the site's `form-action 'self'` policy
    // would block a redirect out of the form.
    let back = format!(
        "{APP_ADDRESS}?code={code}&amp;state={}",
        escape(&form.asked.state)
    );
    let mut response = Html(format!(
        "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\"><meta http-equiv=refresh content=\"0; url={back}\"><title>Returning to the app</title><link rel=stylesheet href=/oauth/consent.css></head><body><main class=card><p>Returning to the app… <a href=\"{back}\">Continue</a></p></main></body></html>"
    ))
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Exchange {
    code: String,
    verifier: String,
}

#[derive(sqlx::FromRow)]
struct Approved {
    session_id: Uuid,
    challenge: Vec<u8>,
    current: bool,
}

#[derive(sqlx::FromRow)]
struct Person {
    user_id: Uuid,
    actor_id: Uuid,
    actor_kind: String,
    login_name: String,
    display_name: String,
    authentication_epoch: i64,
}

/// `POST /api/v1/auth/app`: the app trades its code for a session. The
/// answer is the one signing in with a password gives, cookies and all.
async fn exchange(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(request): ApiJson<Exchange>,
) -> Result<Response, AppError> {
    limit(&state, &headers, &request.code).await?;
    if request.code.len() > 256 || !(43..=128).contains(&request.verifier.len()) {
        return Err(AppError::InvalidCredentials);
    }
    // Taken before it is checked, and for good: a wrong verifier spends it.
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let approved = sqlx::query_as::<_, Approved>(
        "DELETE FROM app_sign_ins WHERE code_hash = $1 \
         RETURNING session_id, challenge, expires_at > now() AS current",
    )
    .bind(hash_secret(&request.code).to_vec())
    .fetch_optional(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let approved = approved
        .filter(|approved| {
            approved.current
                && bool::from(
                    Sha256::digest(request.verifier.as_bytes())
                        .as_slice()
                        .ct_eq(&approved.challenge),
                )
        })
        .ok_or(AppError::InvalidCredentials)?;

    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    // Only while the browser session that approved it still holds.
    let person = sqlx::query_as::<_, Person>(
        "SELECT person.id AS user_id, person.actor_id, account.kind AS actor_kind, \
             person.login_name, person.display_name, person.authentication_epoch \
         FROM sessions session \
         JOIN users person ON person.id = session.user_id \
         JOIN actors account ON account.id = person.actor_id \
         WHERE session.id = $1 AND session.revoked_at IS NULL \
           AND session.idle_expires_at > now() AND session.absolute_expires_at > now() \
           AND session.authentication_epoch = person.authentication_epoch \
           AND person.status = 'active' AND account.status = 'active' \
         FOR SHARE OF session",
    )
    .bind(approved.session_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AppError::InvalidCredentials)?;
    let established = establish_session_in_transaction(
        &state.config,
        &headers,
        &mut transaction,
        SessionIdentity {
            user_id: person.user_id,
            actor_id: person.actor_id,
            actor_kind: person.actor_kind,
            login_name: person.login_name,
            display_name: person.display_name,
            authentication_epoch: person.authentication_epoch,
        },
    )
    .await?;
    let session_id = established.principal.session_id;
    // It began the way the browser's did, so what ends that way in (a
    // provider signing someone out, passwords turned off) ends this too.
    sqlx::query(
        "UPDATE sessions app SET sign_in_method = browser.sign_in_method, \
             identity_issuer = browser.identity_issuer, \
             provider_session_id = browser.provider_session_id, \
             provider_checked_at = browser.provider_checked_at \
         FROM sessions browser WHERE app.id = $1 AND browser.id = $2",
    )
    .bind(session_id)
    .bind(approved.session_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO audit_events \
             (id, actor_id, session_id, authentication_class, action, target_kind, target_id, \
              outcome, metadata) \
         VALUES ($1, $2, $3, 'password_session', 'authentication.app', 'session', $3, \
                 'succeeded', '{}'::jsonb)",
    )
    .bind(Uuid::now_v7())
    .bind(person.actor_id)
    .bind(session_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    respond_with_established_session(&state, established).await
}

async fn limit(state: &AppState, headers: &HeaderMap, key: &str) -> Result<(), AppError> {
    state
        .rate_limits
        .check_oauth_ceremony(
            crate::rate_limit::client_address(&state.config, headers),
            key,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(challenge: &str, state: &str) -> Asked {
        Asked {
            challenge: challenge.to_owned(),
            state: state.to_owned(),
        }
    }

    #[test]
    fn only_the_shape_the_app_sends_is_taken() {
        let fine = "a".repeat(42) + "A";
        assert_eq!(
            asked(&fine, &fine).checked().map(|d| d.len()).ok(),
            Some(32)
        );
        for wrong in ["", "short", &"a".repeat(44), &("a".repeat(42) + "\"")] {
            assert!(asked(wrong, &fine).checked().is_err(), "{wrong}");
            assert!(asked(&fine, wrong).checked().is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_name_cannot_write_into_the_page() {
        let fine = "a".repeat(43);
        let html = page("<script>alert(1)</script>", &asked(&fine, &fine), "token");
        assert!(!html.contains("<script>"));
    }
}
