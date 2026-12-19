//! H1.18: OpenID Connect sign-in against a stub issuer on loopback. The
//! silent, costly failures: an email the issuer didn't verify taking over
//! someone's account, a sign-in's state or nonce working twice, and a
//! token not signed by the issuer accepted.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use axum::{
    Form, Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use crate::support::{app::app, db::db};

/// What the stub issuer will say about the next code it is given.
#[derive(Clone)]
struct Grant {
    challenge: String,
    claims: Value,
}

#[derive(Clone)]
pub(crate) struct Issuer {
    pub(crate) base: String,
    key: Arc<EncodingKey>,
    jwk: Value,
    grants: Arc<Mutex<HashMap<String, Grant>>>,
}

impl Issuer {
    /// A token signed with the issuer's key, such as a logout token.
    pub(crate) fn sign(&self, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some("stub-key".to_owned());
        jsonwebtoken::encode(&header, claims, &self.key).expect("signed")
    }
}

async fn discovery(State(issuer): State<Issuer>) -> Json<Value> {
    Json(json!({
        "issuer": issuer.base,
        "authorization_endpoint": format!("{}/authorize", issuer.base),
        "token_endpoint": format!("{}/token", issuer.base),
        "jwks_uri": format!("{}/jwks", issuer.base),
        "end_session_endpoint": format!("{}/logout", issuer.base),
    }))
}

async fn keys(State(issuer): State<Issuer>) -> Json<Value> {
    Json(json!({ "keys": [issuer.jwk] }))
}

async fn token(
    State(issuer): State<Issuer>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    let grant = issuer
        .grants
        .lock()
        .expect("grants")
        .remove(form.get("code").ok_or(StatusCode::BAD_REQUEST)?)
        .ok_or(StatusCode::BAD_REQUEST)?;
    // PKCE: the verifier must be the one the challenge was made from.
    let verifier = form.get("code_verifier").ok_or(StatusCode::BAD_REQUEST)?;
    if URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != grant.challenge
        || form.get("client_secret").map(String::as_str) != Some("stub-client-secret")
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let id_token = issuer.sign(&grant.claims);
    Ok(Json(
        json!({ "id_token": id_token, "token_type": "Bearer", "access_token": "unused" }),
    ))
}

pub(crate) async fn stub_issuer() -> Issuer {
    let random = SystemRandom::new();
    let pkcs8 =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).expect("key");
    let pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref()).expect("pair");
    let point = pair.public_key().as_ref();
    let jwk = json!({
        "kty": "EC", "crv": "P-256", "kid": "stub-key", "alg": "ES256", "use": "sig",
        "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
        "y": URL_SAFE_NO_PAD.encode(&point[33..65]),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("issuer");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let issuer = Issuer {
        base,
        key: Arc::new(EncodingKey::from_ec_der(pkcs8.as_ref())),
        jwk,
        grants: Arc::default(),
    };
    let routes = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(keys))
        .route("/token", post(token))
        .with_state(issuer.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, routes).await;
    });
    issuer
}

/// One sign-in, as a browser would go through it: start, the issuer's
/// page (here: the grant the test sets up, with whatever claims the issuer
/// would sign), the callback. The callback's status, where it sends the
/// browser, and whether it set a session.
pub(crate) struct Signed {
    pub(crate) location: String,
    pub(crate) session: bool,
    /// The cookies the callback set, as a browser would send them back.
    pub(crate) cookies: String,
    /// The callback, to try again.
    pub(crate) callback: Request<Body>,
}

async fn sign_in(router: &Router, issuer: &Issuer, claims: impl FnOnce(&str) -> Value) -> Signed {
    sign_in_back_to(router, issuer, "/home", claims).await
}

/// A sign-in the web app started from `/sign-in?returnTo=<return_to>`.
async fn sign_in_back_to(
    router: &Router,
    issuer: &Issuer,
    return_to: &str,
    claims: impl FnOnce(&str) -> Value,
) -> Signed {
    let start = Request::builder()
        .uri(format!(
            "/auth/oidc/start?returnTo={}",
            url::form_urlencoded::byte_serialize(return_to.as_bytes()).collect::<String>()
        ))
        .body(Body::empty())
        .expect("start");
    ceremony(router, issuer, start, claims).await
}

/// The ceremony from any start: a sign-in (`/auth/oidc/start`, answered
/// with a redirect) or a link from account settings (answered with the
/// issuer's address in JSON).
pub(crate) async fn ceremony(
    router: &Router,
    issuer: &Issuer,
    start: Request<Body>,
    claims: impl FnOnce(&str) -> Value,
) -> Signed {
    let started = router.clone().oneshot(start).await.expect("start");
    let cookie = started
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_else(|| panic!("browser cookie ({})", started.status()))
        .to_owned();
    let address = if started.status() == StatusCode::SEE_OTHER {
        started
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .expect("to the issuer")
            .to_owned()
    } else {
        assert_eq!(started.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(
            &to_bytes(started.into_body(), 100_000)
                .await
                .expect("start body"),
        )
        .expect("start JSON");
        body["url"]
            .as_str()
            .expect("the issuer's address")
            .to_owned()
    };
    let to = url::Url::parse(&address).expect("issuer address");
    assert!(
        to.as_str()
            .starts_with(&format!("{}/authorize", issuer.base)),
        "{to}"
    );
    let query = to.query_pairs().into_owned().collect::<HashMap<_, _>>();
    assert_eq!(query["code_challenge_method"], "S256");
    let code = Uuid::now_v7().to_string();
    issuer.grants.lock().expect("grants").insert(
        code.clone(),
        Grant {
            challenge: query["code_challenge"].clone(),
            claims: claims(&query["nonce"]),
        },
    );
    let callback = || {
        Request::builder()
            .uri(format!(
                "/auth/oidc/callback?code={code}&state={}",
                query["state"]
            ))
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .expect("callback")
    };
    let finished = router.clone().oneshot(callback()).await.expect("callback");
    let location = finished
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let set = finished
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter(|value| !value.contains("Max-Age=0"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let session = set
        .iter()
        .any(|value| value.starts_with("agent_workspace_session="));
    let cookies = set
        .iter()
        .filter_map(|value| value.split(';').next())
        .collect::<Vec<_>>()
        .join("; ");
    let _ = to_bytes(finished.into_body(), 1_000_000).await;
    Signed {
        location,
        session,
        cookies,
        callback: callback(),
    }
}

pub(crate) fn claims(
    issuer: &Issuer,
    sub: &str,
    email: &str,
    verified: bool,
    nonce: &str,
) -> Value {
    json!({
        "iss": issuer.base,
        "aud": "stub-client",
        "sub": sub,
        "exp": chrono::Utc::now().timestamp() + 300,
        "iat": chrono::Utc::now().timestamp(),
        "nonce": nonce,
        "email": email,
        "email_verified": verified,
        "name": "Signed In",
    })
}

pub(crate) async fn identities(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sign_in_identities")
        .fetch_one(pool)
        .await
        .expect("identities")
}

#[tokio::test]
async fn a_verified_email_links_once_and_nothing_else_gets_in() {
    let Some(test) = db("h1_18_oidc").await else {
        return;
    };
    let pool = &test.pool;
    let issuer = stub_issuer().await;
    let secrets = tempfile::tempdir().expect("secrets");
    let secret = secrets.path().join("oidc-client-secret");
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&secret)
            .expect("secret file");
        file.write_all(b"stub-client-secret\n").expect("secret");
    }

    // A person with a verified email, and a workspace people in the
    // issuer's domain join.
    let mut transaction = pool.begin().await.expect("begin");
    let ada = agent_workspace_server::accounts::create_person(
        &mut transaction,
        agent_workspace_server::accounts::NewPerson {
            login_name: "ada",
            display_name: "Ada",
            default_workspace: None,
            created_by: None,
            claimed: true,
        },
    )
    .await
    .expect("ada");
    sqlx::query("INSERT INTO user_email_addresses (user_id, address, verified_at) VALUES ($1, 'ada@example.com', now())")
        .bind(ada.user_id)
        .execute(&mut *transaction)
        .await
        .expect("ada's email");
    let workspace = agent_workspace_server::workspace::lifecycle::create(
        &mut transaction,
        ada.account_id,
        agent_workspace_server::workspace::lifecycle::NewWorkspace {
            name: "Example".to_owned(),
            slug: Some("example".to_owned()),
            id: None,
        },
    )
    .await
    .expect("workspace");
    transaction.commit().await.expect("commit");

    let (router, _) = app(&test)
        .with("AGENT_WORKSPACE_OIDC_ISSUER", issuer.base.clone())
        .with("AGENT_WORKSPACE_OIDC_CLIENT_ID", "stub-client")
        .with(
            "AGENT_WORKSPACE_OIDC_CLIENT_SECRET_PATH",
            secret.to_string_lossy().into_owned(),
        )
        .with("AGENT_WORKSPACE_OIDC_NAME", "Example sign-in")
        .with("AGENT_WORKSPACE_OIDC_ALLOW_SIGNUP", "true")
        .with("AGENT_WORKSPACE_OIDC_TRUST_EMAIL", "true")
        .with("AGENT_WORKSPACE_OIDC_JOIN", "example.com=example")
        .build();

    // The client config names it.
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/client-config")
                .body(Body::empty())
                .expect("config"),
        )
        .await
        .expect("config");
    let config: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.expect("body"))
            .expect("json");
    assert!(
        config["signIn"]["methods"]
            .as_array()
            .is_some_and(|methods| methods.contains(&json!("oidc"))),
        "{config}"
    );
    assert_eq!(config["signIn"]["providers"][0]["name"], "Example sign-in");
    assert_eq!(config["signIn"]["providers"][0]["kind"], "oidc");

    // An unverified email that is Ada's never links, and never makes an
    // account either.
    let refused = sign_in(&router, &issuer, |nonce| {
        claims(&issuer, "mallory", "ada@example.com", false, nonce)
    })
    .await;
    assert!(!refused.session);
    assert_eq!(refused.location, "/sign-in?oidcError=unlinked");
    assert_eq!(identities(pool).await, 0);

    // A token with another sign-in's nonce is refused.
    let replayed = sign_in(&router, &issuer, |_| {
        claims(&issuer, "ada-sub", "ada@example.com", true, "not-this-one")
    })
    .await;
    assert!(!replayed.session);
    assert_eq!(identities(pool).await, 0);

    // Verified: it links to Ada and signs them in.
    let ada_in = sign_in(&router, &issuer, |nonce| {
        claims(&issuer, "ada-sub", "ada@example.com", true, nonce)
    })
    .await;
    assert!(ada_in.session, "{}", ada_in.location);
    assert_eq!(ada_in.location, "/sign-in?returnTo=%2Fhome");
    let linked = sqlx::query_scalar::<_, Uuid>(
        "SELECT user_id FROM sign_in_identities WHERE subject = 'ada-sub'",
    )
    .fetch_one(pool)
    .await
    .expect("linked");
    assert_eq!(linked, ada.user_id);
    // The same callback again: its state was taken.
    let again = router
        .clone()
        .oneshot(ada_in.callback)
        .await
        .expect("again");
    assert_eq!(
        again
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some("/sign-in?oidcError=1")
    );

    // Someone new with a verified address in the domain gets an account
    // and joins the workspace.
    let grace = sign_in(&router, &issuer, |nonce| {
        claims(&issuer, "grace-sub", "grace@example.com", true, nonce)
    })
    .await;
    assert!(grace.session, "{}", grace.location);
    let joined = sqlx::query_scalar::<_, String>(
        "SELECT membership.role FROM organization_memberships membership \
         JOIN users person ON person.actor_id = membership.actor_id \
         JOIN sign_in_identities identity ON identity.user_id = person.id \
         WHERE identity.subject = 'grace-sub' AND membership.organization_id = $1",
    )
    .bind(workspace)
    .fetch_one(pool)
    .await
    .expect("joined");
    assert_eq!(joined, "member");
    assert_eq!(identities(pool).await, 2);

    test.finish().await;
}

/// AWD-248: Devin and Gemini send OAuth states longer than 2 KiB. Someone
/// signed out who opens such an app's connect screen and signs in through
/// the issuer comes back to that same screen, with the state unchanged.
#[tokio::test]
async fn a_long_connect_screen_survives_signing_in_first() {
    let Some(test) = db("awd_248_oidc_long_state").await else {
        return;
    };
    let pool = &test.pool;
    let issuer = stub_issuer().await;
    let secrets = tempfile::tempdir().expect("secrets");
    let secret = secrets.path().join("oidc-client-secret");
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&secret)
            .expect("secret file");
        file.write_all(b"stub-client-secret\n").expect("secret");
    }
    let mut transaction = pool.begin().await.expect("begin");
    let ada = agent_workspace_server::accounts::create_person(
        &mut transaction,
        agent_workspace_server::accounts::NewPerson {
            login_name: "ada",
            display_name: "Ada",
            default_workspace: None,
            created_by: None,
            claimed: true,
        },
    )
    .await
    .expect("ada");
    sqlx::query("INSERT INTO user_email_addresses (user_id, address, verified_at) VALUES ($1, 'ada@example.com', now())")
        .bind(ada.user_id)
        .execute(&mut *transaction)
        .await
        .expect("ada's email");
    agent_workspace_server::workspace::lifecycle::create(
        &mut transaction,
        ada.account_id,
        agent_workspace_server::workspace::lifecycle::NewWorkspace {
            name: "Example".to_owned(),
            slug: Some("example".to_owned()),
            id: None,
        },
    )
    .await
    .expect("workspace");
    transaction.commit().await.expect("commit");
    let (router, _) = app(&test)
        .with("AGENT_WORKSPACE_OIDC_ISSUER", issuer.base.clone())
        .with("AGENT_WORKSPACE_OIDC_CLIENT_ID", "stub-client")
        .with(
            "AGENT_WORKSPACE_OIDC_CLIENT_SECRET_PATH",
            secret.to_string_lossy().into_owned(),
        )
        .with("AGENT_WORKSPACE_OIDC_NAME", "Example sign-in")
        .with("AGENT_WORKSPACE_OIDC_TRUST_EMAIL", "true")
        .build();

    let registered = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/register")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "client_name": "Long state agent",
                        "redirect_uris": ["https://agent.example/callback"],
                        "token_endpoint_auth_method": "none",
                        "grant_types": ["authorization_code", "refresh_token"],
                        "response_types": ["code"],
                        "scope": "read write"
                    }))
                    .expect("registration JSON"),
                ))
                .expect("register"),
        )
        .await
        .expect("register");
    let registration: Value = serde_json::from_slice(
        &to_bytes(registered.into_body(), 100_000)
            .await
            .expect("registration body"),
    )
    .expect("registration JSON");
    let client_id = registration["client_id"]
        .as_str()
        .unwrap_or_else(|| panic!("client: {registration}"))
        .to_owned();

    // A state at the limit, with characters that need escaping in a query,
    // so the connect screen is far past the old 2 KiB return limit.
    let state = format!("{}{}", "eyJhbGciOi.+/=", "s".repeat(2048 - 14));
    assert_eq!(state.len(), 2048);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest("v".repeat(43).as_bytes()));
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", "https://agent.example/callback")
        .append_pair("scope", "read write")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .finish();
    let connect = format!("/oauth/authorize?{query}");
    assert!(connect.len() > 2048, "{}", connect.len());

    // Signed out: off to sign in, the screen in tow.
    let signed_out = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&connect)
                .body(Body::empty())
                .expect("authorize"),
        )
        .await
        .expect("authorize");
    assert_eq!(signed_out.status(), StatusCode::SEE_OTHER);
    let sign_in_page = url::Url::parse("http://localhost")
        .and_then(|base| {
            base.join(
                signed_out.headers()[header::LOCATION]
                    .to_str()
                    .expect("location"),
            )
        })
        .expect("sign-in page");
    let back = sign_in_page
        .query_pairs()
        .find(|(key, _)| key == "returnTo")
        .map(|(_, value)| value.into_owned());
    assert_eq!(back.as_deref(), Some(connect.as_str()));

    // Through the issuer, as the web app's sign-in page starts it.
    let ada_in = sign_in_back_to(&router, &issuer, &connect, |nonce| {
        claims(&issuer, "ada-sub", "ada@example.com", true, nonce)
    })
    .await;
    assert!(ada_in.session, "{}", ada_in.location);
    let landed = url::Url::parse("http://localhost")
        .and_then(|base| base.join(&ada_in.location))
        .expect("landing");
    assert_eq!(landed.path(), "/sign-in");
    assert_eq!(
        landed
            .query_pairs()
            .find(|(key, _)| key == "returnTo")
            .map(|(_, value)| value.into_owned())
            .as_deref(),
        Some(connect.as_str()),
        "{}",
        ada_in.location
    );

    // Back on the connect screen, signed in: the consent form carries the
    // state exactly as the app sent it.
    let consent = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&connect)
                .header(header::COOKIE, &ada_in.cookies)
                .body(Body::empty())
                .expect("consent"),
        )
        .await
        .expect("consent");
    assert_eq!(consent.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(consent.into_body(), 200_000)
            .await
            .expect("consent body")
            .to_vec(),
    )
    .expect("consent UTF-8");
    assert!(html.contains("Connect Long state agent"), "{html}");
    assert!(
        html.contains(&format!(
            "<input type=hidden name=\"state\" value=\"{state}\">"
        )),
        "the state changed on the way"
    );

    test.finish().await;
}
