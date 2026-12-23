//! AWD-336: sign-in providers as a list, against stub issuers on loopback.
//! The silent, costly failures: an identity reaching an account its rules
//! don't allow (a missing role, another email domain, an untrusted email),
//! one identity on two accounts, an unlinked or turned-off provider's
//! sessions still working, a forged logout token ending sessions, and
//! agents losing their way in when people's sign-in changes.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    oidc_sign_in::{Issuer, Signed, ceremony, claims, identities, stub_issuer},
    support::{
        app::{Browser, initialize, send},
        world::{Workspace, WorldBuilder},
    },
};

/// The client secret both stub issuers expect, in an owner-only file.
fn secret_file() -> (tempfile::TempDir, String) {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let directory = tempfile::tempdir().expect("secrets");
    let path = directory.path().join("client-secret");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .expect("secret file");
    file.write_all(b"stub-client-secret\n").expect("secret");
    (directory, path.to_string_lossy().into_owned())
}

/// One OpenID Connect provider from the environment, id `home`.
fn home_env(home: &Issuer, secret: &str, trust_email: bool) -> Vec<(&'static str, String)> {
    vec![
        ("AGENT_WORKSPACE_OIDC_ID", "home".to_owned()),
        ("AGENT_WORKSPACE_OIDC_NAME", "Home".to_owned()),
        ("AGENT_WORKSPACE_OIDC_ISSUER", home.base.clone()),
        ("AGENT_WORKSPACE_OIDC_CLIENT_ID", "stub-client".to_owned()),
        ("AGENT_WORKSPACE_OIDC_CLIENT_SECRET_PATH", secret.to_owned()),
        ("AGENT_WORKSPACE_OIDC_TRUST_EMAIL", trust_email.to_string()),
    ]
}

fn start(provider: &str) -> Request<Body> {
    Request::builder()
        .uri(format!(
            "/auth/oidc/start?provider={provider}&returnTo=%2Fhome"
        ))
        .body(Body::empty())
        .expect("start")
}

/// What Home would sign: the usual claims, the client roles given, and a
/// session id.
fn home_claims(
    issuer: &Issuer,
    sub: &str,
    email: &str,
    roles: &[&str],
    sid: &str,
    nonce: &str,
) -> Value {
    let mut signed = claims(issuer, sub, email, true, nonce);
    signed["resource_access"] = json!({ "workspace": { "roles": roles } });
    signed["sid"] = json!(sid);
    signed
}

/// The browser a finished sign-in left behind.
fn browser(signed: &Signed) -> Browser {
    assert!(signed.session, "{}", signed.location);
    let csrf = signed
        .cookies
        .split("; ")
        .find_map(|cookie| cookie.strip_prefix("agent_workspace_csrf="))
        .expect("CSRF cookie")
        .to_owned();
    Browser {
        cookie: signed.cookies.clone(),
        csrf,
    }
}

/// Whether the browser's session still lets it in.
async fn signed_in(app: &axum::Router, browser: &Browser) -> bool {
    let (status, _) = send(
        app,
        browser.request("GET", "/api/v1/account/sign-in", None, Value::Null),
    )
    .await;
    match status {
        StatusCode::OK => true,
        StatusCode::UNAUTHORIZED => false,
        other => panic!("account sign-in answered {other}"),
    }
}

async fn user_of(pool: &PgPool, actor: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE actor_id = $1")
        .bind(actor)
        .fetch_one(pool)
        .await
        .expect("user")
}

async fn verified_email(pool: &PgPool, user: Uuid, address: &str) {
    sqlx::query(
        "INSERT INTO user_email_addresses (user_id, address, verified_at) VALUES ($1, $2, now())",
    )
    .bind(user)
    .bind(address)
    .execute(pool)
    .await
    .expect("verified email");
}

async fn linked_by(pool: &PgPool, issuer: &Issuer, sub: &str) -> Option<(Uuid, String, String)> {
    sqlx::query_as(
        "SELECT user_id, provider_id, linked_by FROM sign_in_identities \
         WHERE issuer = $1 AND subject = $2",
    )
    .bind(&issuer.base)
    .bind(sub)
    .fetch_optional(pool)
    .await
    .expect("identity")
}

async fn client_config(app: &axum::Router) -> Value {
    let (status, config) = send(
        app,
        Request::builder()
            .uri("/client-config")
            .body(Body::empty())
            .expect("config"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    config
}

async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .person("lena", "member")
        .agent("rook", "member")
        .connected_app("codex")
        .build(name)
        .await
}

#[tokio::test]
async fn a_listed_provider_signs_in_links_and_refuses_by_its_rules() {
    let Some(world) = world("awd336_providers").await else {
        return;
    };
    let pool = world.pool();
    let home = stub_issuer().await;
    let friends = stub_issuer().await;
    let (_secrets, secret) = secret_file();
    let slug: String = sqlx::query_scalar("SELECT slug FROM organizations WHERE id = $1")
        .bind(world.organization)
        .fetch_one(pool)
        .await
        .expect("slug");
    let document = format!(
        r#"
auto = "home"

[[providers]]
id = "home"
kind = "oidc"
name = "Home"
issuer = "{home}"
client_id = "stub-client"
client_secret_path = "{secret}"
require = [{{ claim = "resource_access.workspace.roles", value = "user" }}]

[[providers]]
id = "friends"
kind = "oidc"
name = "Friends"
issuer = "{friends}"
client_id = "stub-client"
client_secret_path = "{secret}"
allow_signup = true
email_domains = ["example.org"]
join = [{{ workspace = "{slug}", group = "crew", role = "admin" }}]
"#,
        home = home.base,
        friends = friends.base,
    );
    let (app, _) = world.rebuilt(&[("AGENT_WORKSPACE_SIGN_IN_PROVIDERS", document)]);

    // The sign-in page is told both, which one starts by itself, and that
    // passwords still work.
    let config = client_config(&app).await;
    let listed = config["signIn"]["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .map(|provider| provider["id"].as_str().expect("id"))
        .collect::<Vec<_>>();
    assert_eq!(listed, ["home", "friends"], "{config}");
    assert_eq!(config["signIn"]["automatic"], "home");
    assert_eq!(config["signup"], "open");
    assert_eq!(config["signIn"]["providers"][1]["signup"], true);
    assert!(
        config["signIn"]["methods"]
            .as_array()
            .is_some_and(|methods| methods.contains(&json!("password"))),
        "{config}"
    );

    // Without the client role Home requires, nobody gets in.
    let owner = user_of(pool, world.owner.actor).await;
    verified_email(pool, owner, "owner@example.com").await;
    let refused = ceremony(&app, &home, start("home"), |nonce| {
        home_claims(&home, "owner-sub", "owner@example.com", &[], "s0", nonce)
    })
    .await;
    assert!(!refused.session);
    assert_eq!(refused.location, "/sign-in?oidcError=not_allowed");

    // With it, a verified email still doesn't link: Home isn't trusted
    // with email.
    let unlinked = ceremony(&app, &home, start("home"), |nonce| {
        home_claims(
            &home,
            "owner-sub",
            "owner@example.com",
            &["user"],
            "s0",
            nonce,
        )
    })
    .await;
    assert!(!unlinked.session);
    assert_eq!(unlinked.location, "/sign-in?oidcError=unlinked");
    assert_eq!(identities(pool).await, 0);

    // The owner links it from their account settings.
    let link = world.owner.browser.request(
        "POST",
        "/api/v1/account/sign-in/link",
        None,
        json!({ "provider": "home" }),
    );
    let linked = ceremony(&app, &home, link, |nonce| {
        home_claims(
            &home,
            "owner-sub",
            "owner@example.com",
            &["user"],
            "s1",
            nonce,
        )
    })
    .await;
    assert_eq!(linked.location, "/settings/account/profile");
    assert_eq!(
        linked_by(pool, &home, "owner-sub").await,
        Some((owner, "home".to_owned(), "account_settings".to_owned()))
    );

    // Then signs in with it, and sees it among their ways in.
    let owner_home = browser(
        &ceremony(&app, &home, start("home"), |nonce| {
            home_claims(
                &home,
                "owner-sub",
                "owner@example.com",
                &["user"],
                "s2",
                nonce,
            )
        })
        .await,
    );
    let (status, mine) = send(
        &app,
        owner_home.request("GET", "/api/v1/account/sign-in", None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(mine["passwordOffered"], true);
    assert_eq!(mine["hasPassword"], true);
    assert_eq!(mine["identities"][0]["provider"], "home", "{mine}");
    assert_eq!(mine["identities"][0]["linkedBy"], "account_settings");

    // The same Home identity can't be linked to Lena's account as well.
    let lena = &world.people["lena"];
    let elsewhere = ceremony(
        &app,
        &home,
        lena.browser.request(
            "POST",
            "/api/v1/account/sign-in/link",
            None,
            json!({ "provider": "home" }),
        ),
        |nonce| {
            home_claims(
                &home,
                "owner-sub",
                "owner@example.com",
                &["user"],
                "s3",
                nonce,
            )
        },
    )
    .await;
    assert!(!elsewhere.session);
    assert_eq!(
        elsewhere.location,
        "/settings/account/profile?oidcError=linked_elsewhere"
    );

    // Friends takes only its own email domain; someone new in it gets an
    // account and joins the workspace by their group.
    let outside = ceremony(&app, &friends, start("friends"), |nonce| {
        let mut signed = claims(&friends, "grace-sub", "grace@example.com", true, nonce);
        signed["groups"] = json!(["/crew"]);
        signed
    })
    .await;
    assert_eq!(outside.location, "/sign-in?oidcError=not_allowed");
    let grace = browser(
        &ceremony(&app, &friends, start("friends"), |nonce| {
            let mut signed = claims(&friends, "grace-sub", "grace@example.org", true, nonce);
            signed["groups"] = json!(["/crew"]);
            signed["preferred_username"] = json!("grace");
            signed
        })
        .await,
    );
    let (grace_user, _, how) = linked_by(pool, &friends, "grace-sub")
        .await
        .expect("grace's identity");
    assert_eq!(how, "sign_up");
    let role: String = sqlx::query_scalar(
        "SELECT membership.role FROM organization_memberships membership \
         JOIN users person ON person.actor_id = membership.actor_id \
         WHERE person.id = $1 AND membership.organization_id = $2",
    )
    .bind(grace_user)
    .bind(world.organization)
    .fetch_one(pool)
    .await
    .expect("joined");
    assert_eq!(role, "admin");

    // Grace's only way in can't be unlinked by Grace.
    let (status, body) = send(
        &app,
        grace.request(
            "POST",
            "/api/v1/account/sign-in/unlink",
            None,
            json!({ "issuer": friends.base }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(signed_in(&app, &grace).await);

    // The owner has a password too, so they can unlink Home; the session
    // Home started ends with it, the password one doesn't.
    let (status, body) = send(
        &app,
        world.owner.browser.request(
            "POST",
            "/api/v1/account/sign-in/unlink",
            None,
            json!({ "issuer": home.base }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!signed_in(&app, &owner_home).await);
    assert!(signed_in(&app, &world.owner.browser).await);
    assert_eq!(linked_by(pool, &home, "owner-sub").await, None);

    world.finish().await;
}

#[tokio::test]
async fn an_operator_offers_a_link_by_email_and_unlinks() {
    let Some(world) = world("awd336_operator").await else {
        return;
    };
    let pool = world.pool();
    let home = stub_issuer().await;
    let (_secrets, secret) = secret_file();
    let (app, _) = world.rebuilt(&home_env(&home, &secret, false));
    let lena = &world.people["lena"];
    let lena_user = user_of(pool, lena.actor).await;
    verified_email(pool, lena_user, "lena@example.com").await;
    let server = format!(
        "/api/v1/organizations/{}/server/sign-in",
        world.organization
    );

    // Only the server's operators see everyone's ways in.
    let (status, _) = send(
        &app,
        lena.browser
            .request("GET", &format!("{server}?missing=home"), None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        lena.browser.request(
            "POST",
            &format!("{server}/offers"),
            None,
            json!({ "userId": lena_user, "provider": "home" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The operator sees that Lena has no Home identity.
    let (status, view) = send(
        &app,
        world
            .owner
            .browser
            .request("GET", &format!("{server}?missing=home"), None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["providers"][0]["id"], "home", "{view}");
    assert_eq!(view["providers"][0]["trustEmail"], false);
    let missing = view["people"]
        .as_array()
        .expect("people")
        .iter()
        .find(|person| person["loginName"] == "lena")
        .unwrap_or_else(|| panic!("lena is missing Home: {view}"));
    assert_eq!(missing["verifiedEmails"], json!(["lena@example.com"]));

    // Before an offer, Lena's verified email doesn't link.
    let before = ceremony(&app, &home, start("home"), |nonce| {
        claims(&home, "lena-sub", "lena@example.com", true, nonce)
    })
    .await;
    assert_eq!(before.location, "/sign-in?oidcError=unlinked");

    let (status, body) = send(
        &app,
        world.owner.browser.request(
            "POST",
            &format!("{server}/offers"),
            None,
            json!({ "userId": lena_user, "provider": "home" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // An address the issuer didn't verify doesn't use the offer.
    let unverified = ceremony(&app, &home, start("home"), |nonce| {
        claims(&home, "lena-sub", "lena@example.com", false, nonce)
    })
    .await;
    assert_eq!(unverified.location, "/sign-in?oidcError=unlinked");
    assert_eq!(identities(pool).await, 0);

    // A verified one does, once.
    let lena_home = browser(
        &ceremony(&app, &home, start("home"), |nonce| {
            claims(&home, "lena-sub", "lena@example.com", true, nonce)
        })
        .await,
    );
    assert_eq!(
        linked_by(pool, &home, "lena-sub").await,
        Some((lena_user, "home".to_owned(), "verified_email".to_owned()))
    );
    let offers: i64 = sqlx::query_scalar("SELECT count(*) FROM sign_in_link_offers")
        .fetch_one(pool)
        .await
        .expect("offers");
    assert_eq!(offers, 0);

    // The operator unlinks it, and the session it started ends.
    let (status, body) = send(
        &app,
        world.owner.browser.request(
            "POST",
            &format!("{server}/unlink"),
            None,
            json!({ "userId": lena_user, "issuer": home.base }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!signed_in(&app, &lena_home).await);
    assert!(signed_in(&app, &lena.browser).await);
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE action IN \
         ('authentication.link_offer', 'authentication.operator_unlink') ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .expect("audit");
    assert_eq!(
        audited,
        [
            "authentication.link_offer",
            "authentication.operator_unlink"
        ]
    );

    // Once Lena is taken out of the workspace, its page no longer shows
    // her, and its operator can't act on her sign-in (AWD-336 review).
    sqlx::query(
        "UPDATE organization_memberships SET enabled = false \
         WHERE organization_id = $1 AND actor_id = $2",
    )
    .bind(world.organization)
    .bind(lena.actor)
    .execute(pool)
    .await
    .expect("lena leaves");
    let (status, view) = send(
        &app,
        world
            .owner
            .browser
            .request("GET", &server, None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert!(
        view["people"]
            .as_array()
            .expect("people")
            .iter()
            .all(|person| person["loginName"] != "lena"),
        "{view}"
    );
    let (status, _) = send(
        &app,
        world.owner.browser.request(
            "POST",
            &format!("{server}/offers"),
            None,
            json!({ "userId": lena_user, "provider": "home" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    world.finish().await;
}

#[tokio::test]
async fn turning_a_way_in_off_ends_its_sessions_and_agents_keep_working() {
    let Some(world) = world("awd336_turned_off").await else {
        return;
    };
    let pool = world.pool();
    let home = stub_issuer().await;
    let (_secrets, secret) = secret_file();
    let owner = user_of(pool, world.owner.actor).await;
    verified_email(pool, owner, "owner@example.com").await;
    let with_home = home_env(&home, &secret, true);
    let (app, _) = world.rebuilt(&with_home);
    let owner_home = browser(
        &ceremony(&app, &home, start("home"), |nonce| {
            claims(&home, "owner-sub", "owner@example.com", true, nonce)
        })
        .await,
    );
    assert_eq!(
        linked_by(pool, &home, "owner-sub").await,
        Some((owner, "home".to_owned(), "verified_email".to_owned()))
    );
    let agent = &world.agents["rook"];
    let connected = &world.apps["codex"];

    // Home taken out of the configuration: the session it started no longer
    // works, the password session does, and so do the agent's token and
    // the connected app's.
    let (without_home, _) = world.rebuilt(&[]);
    assert!(!signed_in(&without_home, &owner_home).await);
    assert!(signed_in(&without_home, &world.owner.browser).await);
    let config = client_config(&without_home).await;
    assert_eq!(config["signIn"]["providers"], json!([]), "{config}");
    assert!(initialize(&without_home, &agent.token).await.is_some());
    assert!(initialize(&without_home, &connected.token).await.is_some());

    // Passwords turned off with Home the only way in: password sessions
    // end, signing in with one is refused, Home starts by itself, and
    // agents are still in.
    let mut home_only = with_home.clone();
    home_only.push(("AGENT_WORKSPACE_PASSWORD_SIGN_IN", "false".to_owned()));
    let (home_only, _) = world.rebuilt(&home_only);
    assert!(!signed_in(&home_only, &world.owner.browser).await);
    assert!(signed_in(&home_only, &owner_home).await);
    let (status, body) = send(
        &home_only,
        Request::builder()
            .method("POST")
            .uri("/api/v1/auth/login")
            .header("origin", "http://127.0.0.1:3100")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "loginName": "owner", "password": crate::support::app::PASSWORD })
                    .to_string(),
            ))
            .expect("login"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let config = client_config(&home_only).await;
    assert_eq!(config["signIn"]["automatic"], "home", "{config}");
    assert!(
        !config["signIn"]["methods"]
            .as_array()
            .is_some_and(|methods| methods.contains(&json!("password"))),
        "{config}"
    );
    assert!(initialize(&home_only, &agent.token).await.is_some());
    assert!(initialize(&home_only, &connected.token).await.is_some());

    world.finish().await;
}

#[tokio::test]
async fn signing_out_reaches_the_issuer_and_the_issuer_reaches_back() {
    let Some(world) = world("awd336_logout").await else {
        return;
    };
    let pool = world.pool();
    let home = stub_issuer().await;
    let (_secrets, secret) = secret_file();
    let owner = user_of(pool, world.owner.actor).await;
    verified_email(pool, owner, "owner@example.com").await;
    let (app, _) = world.rebuilt(&home_env(&home, &secret, true));
    let session = |sid: &'static str| {
        let home = home.clone();
        let app = app.clone();
        async move {
            browser(
                &ceremony(&app, &home, start("home"), |nonce| {
                    home_claims(&home, "owner-sub", "owner@example.com", &[], sid, nonce)
                })
                .await,
            )
        }
    };
    let first = session("sid-1").await;
    let second = session("sid-2").await;
    let third = session("sid-3").await;

    // Signing out here sends the browser on to the issuer's sign-out,
    // which brings it back to the sign-in page.
    let (status, out) = send(
        &app,
        first.request("POST", "/api/v1/auth/logout", None, Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    let redirect = url::Url::parse(out["redirect"].as_str().expect("redirect")).expect("URL");
    assert!(
        redirect
            .as_str()
            .starts_with(&format!("{}/logout?", home.base)),
        "{redirect}"
    );
    let query = redirect
        .query_pairs()
        .into_owned()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(query["client_id"], "stub-client");
    assert!(
        query["post_logout_redirect_uri"].ends_with("/sign-in?signedOut=1"),
        "{redirect}"
    );
    assert!(!signed_in(&app, &first).await);
    // A password session's sign-out stays here.
    let (_, out) = send(
        &app,
        world
            .owner
            .browser
            .request("POST", "/api/v1/auth/logout", None, Value::Null),
    )
    .await;
    assert_eq!(out["redirect"], Value::Null, "{out}");

    let backchannel = |token: String| {
        Request::builder()
            .method("POST")
            .uri("/auth/oidc/backchannel-logout")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("logout_token={token}")))
            .expect("logout")
    };
    let logout_token = |extra: Value| {
        let mut token = json!({
            "iss": home.base,
            "aud": "stub-client",
            "iat": chrono::Utc::now().timestamp(),
            "jti": Uuid::now_v7().to_string(),
            "events": { "http://schemas.openid.net/event/backchannel-logout": {} },
        });
        for (key, value) in extra.as_object().expect("extra") {
            token[key] = value.clone();
        }
        home.sign(&token)
    };

    // Tokens that aren't logout tokens for this client end nothing.
    for wrong in [
        json!({ "sid": "sid-2", "nonce": "an ID token's" }),
        json!({ "sid": "sid-2", "aud": "another-client" }),
        json!({ "sid": "sid-2", "events": {} }),
        json!({ "sid": "sid-2", "iat": chrono::Utc::now().timestamp() - 3600 }),
    ] {
        let (status, _) = send(&app, backchannel(logout_token(wrong.clone()))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
    }
    assert!(signed_in(&app, &second).await);

    // One session by its id; then everything the identity has, by subject.
    let (status, _) = send(&app, backchannel(logout_token(json!({ "sid": "sid-2" })))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!signed_in(&app, &second).await);
    assert!(signed_in(&app, &third).await);
    let (status, _) = send(
        &app,
        backchannel(logout_token(json!({ "sub": "owner-sub" }))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!signed_in(&app, &third).await);

    world.finish().await;
}
