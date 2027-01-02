//! AWD-362: the iPhone and iPad app signs in through the browser. What the
//! person approves there reaches only the app that asked, once, and the
//! session it gets is an ordinary one that ends like any other.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use super::support::{
    app::{Browser, app, login, send},
    world::WorldBuilder,
};

const ORIGIN: &str = "http://127.0.0.1:3100";

fn verifier() -> String {
    "v".repeat(43)
}

fn challenge() -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier().as_bytes()))
}

fn app_state() -> String {
    "s".repeat(43)
}

async fn text(app: &axum::Router, request: Request<Body>) -> (StatusCode, Option<String>, String) {
    let response = app.clone().oneshot(request).await.expect("response");
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1_000_000)
        .await
        .expect("body");
    (
        status,
        location,
        String::from_utf8(bytes.to_vec()).expect("utf-8"),
    )
}

fn ask(cookie: Option<&str>) -> Request<Body> {
    let mut request = Request::builder().uri(format!(
        "/oauth/app?challenge={}&state={}",
        challenge(),
        app_state()
    ));
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    request.body(Body::empty()).expect("request")
}

fn approval(browser: &Browser, csrf: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/oauth/app")
        .header(header::COOKIE, &browser.cookie)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(
            serde_urlencoded::to_string([
                ("challenge", challenge().as_str()),
                ("state", app_state().as_str()),
                ("csrf_token", csrf),
            ])
            .expect("form"),
        ))
        .expect("request")
}

/// Approves in the browser and answers the code the app is sent.
async fn code(app: &axum::Router, browser: &Browser) -> String {
    let (status, _, page) = text(app, approval(browser, &browser.csrf)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let address = page
        .split("url=")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the app's address")
        .replace("&amp;", "&");
    let address = url::Url::parse(&address).expect("address");
    assert_eq!(address.scheme(), "agent-workspace");
    let value = |wanted: &str| {
        address
            .query_pairs()
            .find(|(name, _)| name == wanted)
            .map(|(_, value)| value.into_owned())
            .expect("value")
    };
    assert_eq!(value("state"), app_state());
    value("code")
}

fn exchange(code: &str, verifier: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/api/v1/auth/app")
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "code": code, "verifier": verifier }).to_string(),
        ))
        .expect("request")
}

/// Trades a code for the app's session.
async fn signed_in(app: &axum::Router, code: &str) -> Browser {
    let response = app
        .clone()
        .oneshot(exchange(code, &verifier()))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next().map(str::to_owned))
        .collect::<Vec<_>>();
    let csrf = cookies
        .iter()
        .find_map(|cookie| cookie.strip_prefix("agent_workspace_csrf="))
        .expect("CSRF cookie")
        .to_owned();
    Browser {
        cookie: cookies.join("; "),
        csrf,
    }
}

async fn session(app: &axum::Router, browser: &Browser) -> Value {
    send(
        app,
        browser.request("GET", "/api/v1/auth/session", None, Value::Null),
    )
    .await
    .1
}

#[tokio::test]
async fn the_app_signs_in_through_the_browser() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .build("awd362_app_sign_in")
        .await
    else {
        return;
    };
    let app = &world.app;

    // Signed out, the person signs in first and comes back to the question.
    let (status, location, _) = text(app, ask(None)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let location = location.expect("sign-in address");
    assert!(
        location.starts_with("/sign-in?returnTo=%2Foauth%2Fapp%3Fchallenge%3D"),
        "{location}"
    );

    let browser = login(app).await;
    let (status, _, page) = text(app, ask(Some(&browser.cookie))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Sign in to the app on this device?"));

    // Another site can't approve for them.
    let (status, _, _) = text(app, approval(&browser, "not-the-token")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The app's session works, writes included, and is its own.
    let first = code(app, &browser).await;
    let phone = signed_in(app, &first).await;
    assert_ne!(phone.cookie, browser.cookie);
    assert_eq!(
        session(app, &phone).await["user"]["id"],
        session(app, &browser).await["user"]["id"]
    );
    let (status, made) = phone
        .op(
            app,
            "task_create",
            json!({ "projectId": world.project("WORK"), "title": "From the phone" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");

    // A code works once.
    let (status, _) = send(app, exchange(&first, &verifier())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Another app that caught the code can't use it, and spends it trying.
    let caught = code(app, &browser).await;
    let (status, _) = send(app, exchange(&caught, &"w".repeat(43))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(app, exchange(&caught, &verifier())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A late code is refused.
    let late = code(app, &browser).await;
    sqlx::query("UPDATE app_sign_ins SET expires_at = now() - interval '1 second'")
        .execute(world.pool())
        .await
        .expect("expire");
    let (status, _) = send(app, exchange(&late, &verifier())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Signing out of the browser takes back an approval not yet used, and
    // leaves the app signed in: each device is signed out on its own.
    let unused = code(app, &browser).await;
    let (status, _) = send(
        app,
        browser.request("POST", "/api/v1/auth/logout", None, json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(app, exchange(&unused, &verifier())).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(session(app, &phone).await["user"]["id"].is_string());

    // And the app's own sign-out ends its session.
    let (status, _) = send(
        app,
        phone.request("POST", "/api/v1/auth/logout", None, json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!session(app, &phone).await["user"]["id"].is_string());
}

/// What ends a browser session that began at a provider (signing out there,
/// passwords being turned off) has to find the app's session too.
#[tokio::test]
async fn the_apps_session_began_the_way_the_browsers_did() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .build("awd362_app_sign_in_method")
        .await
    else {
        return;
    };
    let browser = login(&world.app).await;
    sqlx::query(
        "UPDATE sessions SET provider_session_id = 'provider-session', provider_checked_at = now()",
    )
    .execute(world.pool())
    .await
    .expect("as a provider's");
    let code = code(&world.app, &browser).await;
    signed_in(&world.app, &code).await;
    let same: bool = sqlx::query_scalar(
        "SELECT count(DISTINCT (sign_in_method, identity_issuer, provider_session_id, \
             provider_checked_at)) = 1 FROM sessions",
    )
    .fetch_one(world.pool())
    .await
    .expect("sessions");
    assert!(same);
}
