#![forbid(unsafe_code)]

pub mod access;
pub mod account;
pub mod account_security;
pub mod accounts;
pub mod addresses;
pub mod agent_docs;
pub mod agent_home;
pub mod agent_parity;
pub mod agent_plugin;
pub mod agent_profiles;
pub mod agent_sessions;
pub mod agent_setup_links;
pub mod ai;
pub mod api;
pub mod artifacts;
pub mod audit_log;
pub mod auth;
pub mod automations;
pub mod backup;
pub mod billing;
pub mod bootstrap;
pub mod brief;
pub mod budgets;
pub mod bug_reports;
pub mod change_sets;
pub mod cli;
pub mod client_config;
pub mod cluster;
pub mod code_host;
pub mod collection_forms;
pub mod collections;
pub mod computer_link;
pub mod config;
pub mod connected_apps;
pub mod conversations;
pub mod custom_emoji;
pub mod dashboards;
pub mod db;
pub mod delivery;
pub mod direct;
pub mod direct_rules;
pub mod discussion;
pub mod docs;
pub mod domain;
pub mod drafts;
pub mod environments;
pub mod error;
pub mod events;
pub mod execution;
pub mod execution_setup;
pub mod export;
pub mod external_agents;
pub mod external_execution;
pub mod fields;
pub mod files;
pub mod follows;
pub mod forms;
pub mod forwarding;
pub mod github;
pub mod groups;
pub mod guards;
/// How hosts describe the harnesses they run (manifests, run
/// configuration): shared with every host.
pub use agent_workspace_host_protocol::harness;
pub mod harness_catalog;
pub mod harnesses;
pub mod health;
pub mod history;
pub mod home;
pub mod hosts;
pub mod idempotency;
pub mod incoming_hooks;
pub mod invitations;
pub mod jobs;
pub mod keywords;
pub mod knowledge;
pub mod later;
pub mod launch;
pub mod layouts;
pub mod limits;
pub mod link_attachments;
pub mod link_previews;
pub mod links;
pub mod machines;
pub mod mail;
pub mod maintenance_lease;
pub mod mcp;
pub mod memberships;
pub mod memory;
pub mod message_content;
pub mod message_edits;
pub mod metering;
pub mod metrics;
pub mod migration_preflight;
pub mod model_catalog;
pub mod modules;
pub mod notification_email;
pub mod notification_settings;
pub mod notifications;
pub mod onboarding;
pub mod open_files;
pub mod opportunities;
pub mod ops;
pub mod outbound;
pub mod outside_data;
pub mod packages;
pub mod page_blocks;
pub mod page_docs;
pub mod password_reset;
pub mod policy;
pub mod policy_inventory;
pub mod preflight;
pub use agent_workspace_builtin_host::profile as profile_runtime;
pub mod profiles;
pub mod projects;
pub mod proposals;
pub mod provider;
pub mod public_api;
pub mod push;
pub mod rate_limit;
pub mod reactions;
pub mod read_state;
pub mod realtime;
/// Recovery of the built-in host's runs, which lives with the host
/// (`hosts::builtin::recovery`).
pub mod recovery {
    pub use crate::hosts::builtin::recovery::*;
}
pub mod releases;
pub mod replies;
pub mod repositories;
pub mod requests;
pub mod retention;
pub mod roles;
pub mod run_log;
pub mod runs;
pub mod scheduled_messages;
pub mod schedules;
pub mod search;
pub mod secrets;
pub mod seed;
pub mod server;
pub mod server_problems;
pub mod server_status;
pub mod settings;
pub mod setup;
pub mod shared;
pub mod sheets;
pub mod sign_ins;
pub mod signing;
pub mod spaces;
pub mod start;
pub mod startup;
pub mod statuses;
pub mod storage_admission;
#[cfg(test)]
mod structure_guards;
pub mod task_records;
pub(crate) mod team;
pub mod telemetry;
pub mod template_library;
pub mod tenancy;
pub mod test_support;
pub mod themes;
pub mod things;
pub mod usage;
pub mod views;
#[cfg(test)]
mod views_guard;
pub mod webhooks;
pub mod whiteboards;
pub mod work_item_commands;
pub mod work_item_fields;
pub mod work_item_history;
pub mod work_item_labels;
pub mod work_item_move;
pub mod work_item_planning;
pub mod work_item_workflow;
pub mod work_items;
pub mod workspace;
pub mod workspace_templates;

use std::sync::Arc;

use axum::{Router, extract::DefaultBodyLimit, routing::any};
use http::{HeaderName, HeaderValue, Request, StatusCode, header::CACHE_CONTROL};
use sqlx::PgPool;
use tower_http::{
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};
use tracing::Span;

use crate::rate_limit::RateLimiters;
use crate::realtime::RealtimeHub;
use crate::{config::AppConfig, health::HealthState};

pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");
pub const MAX_APPLICATION_BODY_BYTES: usize = 256 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub pool: PgPool,
    pub rate_limits: RateLimiters,
    pub realtime: RealtimeHub,
    pub supervisors: hosts::builtin::SupervisorRegistry,
}

/// The web app's built files. Each name holds a hash of what is in it, so a
/// browser keeps one for good and never asks about it again. A name that
/// isn't there is one a newer build replaced: that says so, instead of
/// answering with the app's page as an unknown address does.
fn built_files<S: Clone + Send + Sync + 'static>(web_root: &std::path::Path) -> Router<S> {
    Router::new()
        .nest_service("/assets", ServeDir::new(web_root.join("assets")))
        .layer(axum::middleware::map_response(
            async |mut response: axum::response::Response| {
                let there =
                    response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
                response.headers_mut().insert(
                    CACHE_CONTROL,
                    HeaderValue::from_static(if there {
                        "public, max-age=31536000, immutable"
                    } else {
                        "no-store"
                    }),
                );
                response
            },
        ))
}

pub fn router(state: AppState) -> Router {
    // Request budgets are counted in the database every instance shares
    // (K5.6).
    state.rate_limits.attach(&state.pool);
    state
        .supervisors
        .set_host(Arc::new(hosts::builtin::harness_host::ServerHost::new(
            state.pool.clone(),
            Arc::clone(&state.config),
        )));
    let request_id = REQUEST_ID_HEADER.clone();
    let web_root = state.config.web_root.clone();
    let index = web_root.join("index.html");
    let web_origins = client_config::WebOrigins(state.config.allowed_origins.clone().into());
    // A web app served from another origin of the same site loads the API's
    // files (H1.41); otherwise only the server's own pages may.
    let content_security_policy = client_config::content_security_policy(&state.config);
    let resource_policy = if client_config::split_origins(&state.config) {
        "same-site"
    } else {
        "same-origin"
    };

    // The content site (AWD-340), when this server has one: a request that
    // named its host reaches artifacts' files and nothing else, and no
    // other request reaches them.
    let content = artifacts::content::Site::of(&state.config)
        .map(|site| (artifacts::content::router(state.clone(), &site), site));

    let api = Router::new()
        .merge(health::router(HealthState {
            pool: state.pool.clone(),
        }))
        .merge(client_config::router())
        .merge(api::router())
        // Each module's routes, from its registration (M1.3).
        .merge(modules::registry::Registry::global().router())
        .merge(ops::web::router())
        .merge(account_security::router())
        .merge(password_reset::router())
        .merge(files::http::router())
        .merge(link_previews::router())
        .merge(home::router())
        .merge(push::router())
        .merge(notification_settings::router())
        .merge(mail::http::router())
        .merge(workspace::router())
        .merge(workspace::slug::router())
        .merge(addresses::resolve::router())
        .merge(roles::router())
        .merge(server_status::router())
        .merge(onboarding::router())
        .merge(audit_log::router())
        .merge(search::router())
        .merge(connected_apps::router())
        .merge(agent_docs::router())
        .merge(settings::router())
        .merge(layouts::router())
        .merge(modules::router())
        .merge(secrets::router())
        .merge(metrics::router())
        .merge(mcp::oauth_router())
        .merge(mcp::router(state.clone()))
        .merge(public_api::router())
        .route("/api/v1", any(api_not_found))
        .route("/api/v1/{*path}", any(api_not_found))
        .route("/api/v2/{*path}", any(api_not_found))
        // A module's routes answer "turned off" where it's off (AWD-97).
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            modules::gate::refuse_off_modules,
        ))
        // A suspended or deleting workspace refuses v1 writes (H1.24).
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            workspace::lifecycle::refuse_writes_when_closed,
        ));
    // A page's first reads in one answer, each through the routes above.
    let start = start::router(api.clone().with_state(state.clone()));
    let app = api
        .merge(start)
        .merge(built_files(&web_root))
        .fallback_service(
            ServeDir::new(web_root)
                .append_index_html_on_directories(true)
                .fallback(ServeFile::new(index)),
        )
        .with_state(state)
        .layer(DefaultBodyLimit::max(MAX_APPLICATION_BODY_BYTES))
        // CORS for the configured web origins (H1.41).
        .layer(axum::middleware::from_fn_with_state(
            web_origins,
            client_config::cors,
        ))
        .layer(axum::middleware::from_fn(metrics::track_requests))
        // Each request's tenancy scope (H1.20), inside its span.
        .layer(axum::middleware::from_fn(tenancy::scope_requests))
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &Request<_>| {
                let request_id = request
                    .headers()
                    .get(&REQUEST_ID_HEADER)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("missing");

                tracing::info_span!(
                    "http.request",
                    method = %request.method(),
                    path = %logged_path(request),
                    request_id = request_id,
                    tenancy = tracing::field::Empty,
                    account_id = tracing::field::Empty,
                )
            }),
        )
        .layer(PropagateRequestIdLayer::new(request_id.clone()))
        .layer(SetRequestIdLayer::new(request_id, MakeRequestUuid))
        // What each source may load: client_config::content_security_policy.
        // A response that sets its own keeps it: an avatar's or emoji's
        // stricter one, and a framed panel's host page (M1.15), which may
        // frame its app's one origin and be framed by the app's own pages.
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("content-security-policy"),
            content_security_policy,
        ))
        // Browsers only honor this over HTTPS, so it is harmless on loopback.
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("strict-transport-security"),
            HeaderValue::from_static("max-age=31536000"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("x-frame-options"),
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("referrer-policy"),
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static(
                "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
            ),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("cross-origin-opener-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static(resource_policy),
        ));

    let Some((content, site)) = content else {
        return app;
    };
    Router::new().fallback(move |request: Request<axum::body::Body>| {
        let serving = if site.serves(request.headers(), request.uri()) {
            content.clone()
        } else {
            app.clone()
        };
        async move {
            use tower::ServiceExt as _;
            match serving.oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
    })
}

/// The path a request's log lines carry: the route's pattern, such as
/// `/api/v1/bug-reports/{token}`, so a secret in a path (a bug report link's
/// token) never reaches the logs. Static files have no route and no secrets,
/// so they log their own path.
fn logged_path<B>(request: &Request<B>) -> &str {
    request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or_else(|| request.uri().path(), axum::extract::MatchedPath::as_str)
}

async fn api_not_found() -> crate::error::AppError {
    crate::error::AppError::NotFound("api_route")
}

pub async fn shutdown_signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            tracing::error!("failed to install Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "failed to install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }

    Span::current().record("shutdown", true);
    tracing::info!("shutdown signal received");
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header::CONTENT_TYPE},
    };
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::{AppState, MAX_APPLICATION_BODY_BYTES, router};
    use crate::{config::AppConfig, rate_limit::RateLimiters, realtime::RealtimeHub};

    #[tokio::test]
    async fn every_response_receives_the_restrictive_browser_headers() {
        let temporary_web_root = tempfile::tempdir().expect("temporary web root");
        let config = AppConfig::from_values(&BTreeMap::from([
            (
                "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
                "postgres://example.invalid/database".to_owned(),
            ),
            (
                "AGENT_WORKSPACE_WEB_ROOT".to_owned(),
                temporary_web_root.path().to_string_lossy().into_owned(),
            ),
        ]))
        .expect("test config");
        let pool = PgPoolOptions::new()
            .connect_lazy(config.database_url.expose())
            .expect("lazy PostgreSQL pool");
        let supervisors = crate::hosts::builtin::SupervisorRegistry::new(&config)
            .expect("test supervisor registry");
        let application = router(AppState {
            config: Arc::new(config),
            pool,
            rate_limits: RateLimiters::default(),
            realtime: RealtimeHub::new(8),
            supervisors,
        });

        let response = application
            .oneshot(
                Request::builder()
                    .uri("/health/live")
                    .body(Body::empty())
                    .expect("health request"),
            )
            .await
            .expect("health response");

        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        let csp = headers
            .get("content-security-policy")
            .and_then(|value| value.to_str().ok())
            .expect("Content-Security-Policy");
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("worker-src 'self'"));
        for (name, expected) in [
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            ("cross-origin-opener-policy", "same-origin"),
            ("cross-origin-resource-policy", "same-origin"),
        ] {
            assert_eq!(
                headers.get(name).and_then(|value| value.to_str().ok()),
                Some(expected),
                "{name}"
            );
        }
        assert_eq!(
            headers
                .get("permissions-policy")
                .and_then(|value| value.to_str().ok()),
            Some("camera=(), microphone=(), geolocation=(), payment=(), usb=()")
        );
    }

    #[tokio::test]
    async fn unknown_api_routes_and_json_rejections_use_the_error_envelope() {
        let temporary_web_root = tempfile::tempdir().expect("temporary web root");
        let config = AppConfig::from_values(&BTreeMap::from([
            (
                "AGENT_WORKSPACE_DATABASE_URL".to_owned(),
                "postgres://example.invalid/database".to_owned(),
            ),
            (
                "AGENT_WORKSPACE_WEB_ROOT".to_owned(),
                temporary_web_root.path().to_string_lossy().into_owned(),
            ),
        ]))
        .expect("test config");
        let pool = PgPoolOptions::new()
            .connect_lazy(config.database_url.expose())
            .expect("lazy PostgreSQL pool");
        let supervisors = crate::hosts::builtin::SupervisorRegistry::new(&config)
            .expect("test supervisor registry");
        let application = router(AppState {
            config: Arc::new(config),
            pool,
            rate_limits: RateLimiters::default(),
            realtime: RealtimeHub::new(8),
            supervisors,
        });

        let unknown = application
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/does-not-exist")
                    .body(Body::empty())
                    .expect("unknown API request"),
            )
            .await
            .expect("unknown API response");
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            unknown
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let unknown_body = to_bytes(unknown.into_body(), 16_384)
            .await
            .expect("unknown API body");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&unknown_body)
                .expect("JSON error envelope")["error"]["code"],
            "not_found"
        );

        let malformed = application
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))
                    .expect("malformed JSON request"),
            )
            .await
            .expect("malformed JSON response");
        assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            malformed
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let malformed_body = to_bytes(malformed.into_body(), 16_384)
            .await
            .expect("malformed JSON body");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&malformed_body)
                .expect("JSON error envelope")["error"]["code"],
            "invalid_request"
        );

        let oversized = application
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/login")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(vec![b'x'; MAX_APPLICATION_BODY_BYTES + 1]))
                    .expect("oversized request"),
            )
            .await
            .expect("oversized response");
        assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let oversized_body = to_bytes(oversized.into_body(), 16_384)
            .await
            .expect("oversized JSON body");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&oversized_body)
                .expect("JSON error envelope")["error"]["code"],
            "payload_too_large"
        );
    }
}
