//! The content site (AWD-340): where an artifact's own files are served.
//!
//! A bundle is code someone made, so it is treated as untrusted. It never
//! runs on a host the app is served from:
//!
//! - The files are served only from the content origin
//!   (`AGENT_WORKSPACE_CONTENT_ORIGIN`), a host of its own. A request that
//!   came to that host reaches nothing but this module's one route, and a
//!   request to any other host never reaches it. With no content origin set
//!   nothing is served and `artifact_view_start` says so: it fails closed.
//! - Nobody is signed in there. A request is let in by a view ticket in its
//!   path: random, kept only as a digest, good for two hours, for one
//!   revision of one artifact, made by `artifact_view_start` for a viewer
//!   who can open the artifact. Archiving or moving the artifact ends its
//!   tickets.
//! - Every response says how it may be used ([`policy`]): only inside a
//!   frame of the app, sandboxed to scripts alone (an origin of its own, no
//!   forms, pop-ups or navigation of the page around it), loading nothing
//!   but the bundle's own files and connecting nowhere else. The app's own
//!   policy lets an artifact's frame show the content origin only
//!   (`client_config::content_security_policy`), so a bundle can't carry
//!   what it was shown out by sending its frame somewhere.
//!
//! What a bundle reads and writes in the workspace goes through the viewer
//! page's message channel and then ordinary operations as the viewer
//! ([`super::host`]); this module hands out bytes and nothing else.

use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use uuid::Uuid;

use super::manifest;
use crate::{AppState, config::AppConfig, error::AppError};

/// How long a view ticket lasts.
pub const TICKET_MINUTES: i32 = 120;
/// The path the host interface's script is served at, in every bundle.
/// A bundle can hold no file under `_aw/`.
pub const SDK_PATH: &str = "_aw/host.js";

const SDK: &str = include_str!("host_sdk.js");

/// The content site this server has, if it has one.
#[derive(Clone, Debug)]
pub struct Site {
    /// Its origin, such as `https://content.example.com`.
    pub origin: String,
    /// The origin's authority, lower case, without a default port.
    authority: String,
}

impl Site {
    pub fn of(config: &AppConfig) -> Option<Self> {
        let origin = config.content_origin.clone()?;
        let authority = authority_of(&origin)?;
        Some(Self { origin, authority })
    }

    /// Whether a request came to the content site, by the host it named.
    pub fn serves(&self, headers: &HeaderMap, uri: &Uri) -> bool {
        let named = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .or_else(|| uri.authority().map(http::uri::Authority::as_str));
        named.is_some_and(|named| without_default_port(named) == self.authority)
    }
}

fn authority_of(origin: &str) -> Option<String> {
    let uri = origin.parse::<Uri>().ok()?;
    Some(without_default_port(uri.authority()?.as_str()))
}

/// A host as it compares: lower case, and without `:80` or `:443`, which a
/// browser leaves out of the Host it sends.
fn without_default_port(authority: &str) -> String {
    let authority = authority.trim().to_ascii_lowercase();
    authority
        .strip_suffix(":443")
        .or_else(|| authority.strip_suffix(":80"))
        .map_or(authority.clone(), str::to_owned)
}

/// The policy on everything the content site serves. `frames` are the
/// origins whose pages may frame it: the app's own.
pub fn policy(site: &Site, frames: &[String]) -> String {
    let own = &site.origin;
    let ancestors = if frames.is_empty() {
        "'none'".to_owned()
    } else {
        frames.join(" ")
    };
    // The bundle's own origin is written out rather than 'self': inside a
    // sandbox the document has an origin of its own, which 'self' may not
    // match in every browser.
    format!(
        "default-src 'none'; script-src {own} 'unsafe-inline' 'wasm-unsafe-eval'; \
         style-src {own} 'unsafe-inline'; img-src {own} data: blob:; font-src {own} data:; \
         media-src {own} data: blob:; connect-src {own}; worker-src blob:; frame-src 'none'; \
         object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors {ancestors}; \
         sandbox allow-scripts; webrtc 'block'"
    )
}

/// The origins whose pages may frame an artifact: the public origin and
/// every origin the web app is served from.
fn app_origins(config: &AppConfig) -> Vec<String> {
    let mut origins = config
        .public_origin
        .iter()
        .chain(config.allowed_origins.iter())
        .cloned()
        .collect::<Vec<_>>();
    origins.sort();
    origins.dedup();
    origins
}

/// The content site's whole router: one route, and nothing else answers.
pub fn router(state: AppState, site: &Site) -> Router {
    let policy = HeaderValue::from_str(&policy(site, &app_origins(&state.config)))
        // Both parts are validated, serialized origins (config.rs).
        .unwrap_or(HeaderValue::from_static("default-src 'none'; sandbox"));
    let fixed = |name: &'static str, value: &'static str| {
        tower_http::set_header::SetResponseHeaderLayer::overriding(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        )
    };
    Router::new()
        .route("/a/{ticket}/{*path}", get(serve))
        .fallback(not_found)
        .with_state(state)
        .layer(axum::middleware::from_fn(crate::tenancy::scope_requests))
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            policy,
        ))
        .layer(fixed("x-content-type-options", "nosniff"))
        .layer(fixed("referrer-policy", "no-referrer"))
        .layer(fixed("strict-transport-security", "max-age=31536000"))
        // The frame's document has an origin of its own, so its own files
        // are another origin's to it: they must say any origin may load
        // them. Nothing here is served to a signed-in request, and a ticket
        // is needed for every byte.
        .layer(fixed("cross-origin-resource-policy", "cross-origin"))
        .layer(fixed("access-control-allow-origin", "*"))
        .layer(fixed(
            "permissions-policy",
            "accelerometer=(), autoplay=(), camera=(), clipboard-read=(), clipboard-write=(), \
             display-capture=(), geolocation=(), gyroscope=(), hid=(), magnetometer=(), \
             microphone=(), midi=(), payment=(), serial=(), usb=(), xr-spatial-tracking=()",
        ))
}

async fn not_found() -> Response {
    plain(StatusCode::NOT_FOUND, "Nothing is here.")
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    let mut response = (status, text).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The digest a ticket is kept by.
fn digest(ticket: &str) -> Vec<u8> {
    Sha256::digest(ticket.as_bytes()).to_vec()
}

/// A ticket as it is written: 32 random bytes in URL-safe base64.
fn well_formed(ticket: &str) -> bool {
    ticket.len() == 43
        && ticket
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// A view ticket and where it opens.
#[derive(Clone, Debug)]
pub(crate) struct Ticket {
    /// The address the frame shows: the design's entry file.
    pub(crate) url: String,
    pub(crate) expires_at: String,
}

/// Makes a ticket to load one design of an artifact, for `viewer` or, with
/// a link, for whoever holds it (`shared_by` is the link's row: the ticket
/// stops when the link does). The caller has checked the viewer or the
/// link may open the artifact. `None` when this server has no content site.
pub(crate) async fn mint(
    state: &AppState,
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
    entry: &str,
    viewer: Option<Uuid>,
    shared_by: Option<Uuid>,
) -> Result<Option<Ticket>, AppError> {
    let Some(site) = Site::of(&state.config) else {
        return Ok(None);
    };
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let ticket = URL_SAFE_NO_PAD.encode(bytes);
    let expires_at = sqlx::query_scalar::<_, String>(
        r#"INSERT INTO artifact_view_tickets
             (digest, workspace_id, space_id, artifact_id, revision, actor_id, shared_by,
              expires_at)
           SELECT $1, artifact.workspace_id, artifact.space_id, artifact.id, $3, $4, $6,
                  now() + make_interval(mins => $5)
           FROM artifacts artifact WHERE artifact.id = $2
           RETURNING to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')"#,
    )
    .bind(digest(&ticket))
    .bind(artifact_id)
    .bind(revision)
    .bind(viewer)
    .bind(TICKET_MINUTES)
    .bind(shared_by)
    .fetch_one(&mut *connection)
    .await?;
    Ok(Some(Ticket {
        url: format!("{}/a/{ticket}/{entry}", site.origin),
        expires_at,
    }))
}

/// One file of the design a ticket opens.
async fn file_of(
    state: &AppState,
    ticket: &str,
    path: &str,
) -> Result<Option<(String, Vec<u8>)>, AppError> {
    // A ticket names the one design it opens, before any scope is known.
    crate::tenancy::system("auth.link", async {
        let mut tx = crate::db::scoped_tx(&state.pool).await?;
        let design = sqlx::query_as::<_, (Uuid, i32)>(
            "SELECT ticket.artifact_id, ticket.revision \
             FROM artifact_view_tickets ticket \
             JOIN artifacts artifact ON artifact.id = ticket.artifact_id \
             WHERE ticket.digest = $1 AND ticket.expires_at > now() \
               AND artifact.archived_at IS NULL \
               AND (ticket.shared_by IS NULL OR EXISTS ( \
                    SELECT 1 FROM thing_grants link \
                    WHERE link.id = ticket.shared_by AND link.revoked_at IS NULL \
                      AND (link.expires_at IS NULL OR link.expires_at > now())))",
        )
        .bind(digest(ticket))
        .fetch_optional(&mut *tx)
        .await?;
        let Some((artifact_id, revision)) = design else {
            return Ok(None);
        };
        if path == SDK_PATH {
            return Ok(Some((
                "text/javascript".to_owned(),
                SDK.as_bytes().to_vec(),
            )));
        }
        let file = sqlx::query_as::<_, (String, Vec<u8>)>(
            "SELECT file.content_type, blob.bytes \
             FROM artifact_revision_files file \
             JOIN artifact_blobs blob \
               ON blob.artifact_id = file.artifact_id AND blob.sha256 = file.sha256 \
             WHERE file.artifact_id = $1 AND file.revision = $2 AND file.path = $3",
        )
        .bind(artifact_id)
        .bind(revision)
        .bind(path)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(file)
    })
    .await
}

async fn serve(
    State(state): State<AppState>,
    Path((ticket, path)): Path<(String, String)>,
    request: Request,
) -> Response {
    // A bundle is shown inside the app's viewer, never as a page of its
    // own: opened straight in a tab it would have no viewer around it to
    // say what it is.
    let destination = request
        .headers()
        .get("sec-fetch-dest")
        .and_then(|value| value.to_str().ok());
    if destination == Some("document") {
        return plain(
            StatusCode::FORBIDDEN,
            "An artifact opens inside the workspace. Open it from there.",
        );
    }
    if !well_formed(&ticket) || !(path == SDK_PATH || manifest::valid_path(&path)) {
        return not_found().await;
    }
    match file_of(&state, &ticket, &path).await {
        Ok(Some((content_type, bytes))) => {
            let mut response = (StatusCode::OK, bytes).into_response();
            let headers = response.headers_mut();
            let content_type = if manifest::is_text(&path) || path == SDK_PATH {
                format!("{content_type}; charset=utf-8")
            } else {
                content_type
            };
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&content_type)
                    .unwrap_or(HeaderValue::from_static("application/octet-stream")),
            );
            // A design never changes and a ticket is one viewer's, so their
            // browser may keep what it loaded for a while.
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=600"),
            );
            response
        }
        Ok(None) => not_found().await,
        Err(error) => {
            tracing::warn!(error = %error, "artifact content read failed");
            plain(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(origin: &str) -> Site {
        Site {
            origin: origin.to_owned(),
            authority: authority_of(origin).expect("authority"),
        }
    }

    fn named(host: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_str(host).expect("host"));
        headers
    }

    #[test]
    fn only_the_content_host_is_the_content_site() {
        let site = site("https://content.example.com");
        let uri = Uri::from_static("/a/x/index.html");
        assert!(site.serves(&named("content.example.com"), &uri));
        assert!(site.serves(&named("Content.Example.com:443"), &uri));
        assert!(!site.serves(&named("workspace.example.com"), &uri));
        assert!(!site.serves(&named("content.example.com.evil.test"), &uri));
        assert!(!site.serves(&named("content.example.com:8443"), &uri));
        assert!(!site.serves(&HeaderMap::new(), &uri));
        // HTTP/2 names the host in the address.
        assert!(site.serves(
            &HeaderMap::new(),
            &Uri::from_static("https://content.example.com/a/x/index.html")
        ));
        let local = self::site("http://127.0.0.1:3100");
        assert!(local.serves(&named("127.0.0.1:3100"), &uri));
        assert!(!local.serves(&named("localhost:3100"), &uri));
    }

    #[test]
    fn the_policy_lets_a_bundle_load_itself_and_nothing_else() {
        let policy = policy(
            &site("https://content.example.com"),
            &["https://workspace.example.com".to_owned()],
        );
        assert!(policy.contains("default-src 'none'"));
        assert!(policy.contains("connect-src https://content.example.com;"));
        assert!(policy.contains("frame-ancestors https://workspace.example.com;"));
        assert!(policy.contains("sandbox allow-scripts;"));
        assert!(policy.contains("form-action 'none'"));
        // Nothing lets it share an origin, open a window or leave its frame.
        for word in [
            "allow-same-origin",
            "allow-popups",
            "allow-top-navigation",
            "allow-forms",
            "'self'",
            "https:;",
            " *",
        ] {
            assert!(!policy.contains(word), "{word}");
        }
        // With no app origin known it can't be framed at all.
        assert!(
            super::policy(&site("https://content.example.com"), &[])
                .contains("frame-ancestors 'none'")
        );
    }

    #[test]
    fn a_ticket_is_43_url_safe_characters() {
        assert!(well_formed(&"a".repeat(43)));
        assert!(well_formed("AbC-_0123456789AbC-_0123456789AbC-_01234567"));
        assert!(!well_formed(&"a".repeat(42)));
        assert!(!well_formed(&format!("{}/", "a".repeat(42))));
        assert!(!well_formed(&format!("{}.", "a".repeat(42))));
    }
}
