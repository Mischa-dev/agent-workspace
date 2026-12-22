//! AWD-351: the program a linked computer runs (`packages/computer-link`),
//! embedded at build time with the runner SDK and the plugin it installs.
//! Linking a computer is one line pasted into its terminal:
//!
//! ```sh
//! curl -fsSL https://<workspace>/link.sh | sh -s -- AWH-XXXX-XXXX-XXXX-XXXX
//! ```
//!
//! `/link.sh` finds a Python, fetches `/link.pyz` (one file: a zip Python
//! runs) and hands it the one-time code, which enrols the computer as a host
//! (`hosts::protocol::enrol`). The code is an argument, never part of an
//! address, so no proxy or log keeps it. Neither file holds a secret.

use std::sync::OnceLock;

use axum::{
    Router,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use sha2::{Digest, Sha256};

use crate::AppState;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/computer_link.rs"));
}

/// The script's path in the package; the rest goes in the program.
const SCRIPT: &str = "link.sh";
/// Where the program reads which version it is.
const VERSION_FILE: &str = "agent_workspace_link/version.txt";

/// The version served: a digest of every file in the program, so any change
/// to one is a new version and a rebuilt server with the same files isn't.
pub fn version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let mut digest = Sha256::new();
        for (path, text) in program_files() {
            digest.update(path.len().to_le_bytes());
            digest.update(path);
            digest.update(text.len().to_le_bytes());
            digest.update(text);
        }
        digest.finalize()[..6]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    })
}

/// The files Python runs or the program installs.
fn program_files() -> impl Iterator<Item = (&'static str, &'static str)> {
    embedded::FILES.iter().copied().filter(|(path, _)| {
        *path != VERSION_FILE
            && (path.ends_with(".py") || path.ends_with(".yaml") || path.ends_with(".json"))
    })
}

/// The one line that links a computer to `origin` with `code`.
pub fn command(origin: &str, code: &str) -> String {
    format!(
        "curl -fsSL {}/link.sh | sh -s -- {code}",
        origin.trim_end_matches('/')
    )
}

/// The script, for `origin`.
fn script(origin: &str) -> String {
    embedded::FILES
        .iter()
        .find(|(path, _)| *path == SCRIPT)
        .map_or("", |(_, text)| *text)
        .replace("{origin}", origin.trim_end_matches('/'))
}

/// The program as one file Python runs.
fn program() -> Vec<u8> {
    let mut parts: Vec<(&str, Vec<u8>)> = program_files()
        .map(|(path, text)| (path, text.as_bytes().to_vec()))
        .collect();
    parts.push((VERSION_FILE, version().as_bytes().to_vec()));
    crate::page_docs::zip::write(&parts)
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/link.sh", get(script_route))
        .route("/link.pyz", get(program_route))
}

async fn script_route(State(state): State<AppState>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        script(&crate::events::public_origin(&state)),
    )
        .into_response()
}

async fn program_route() -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/zip"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        program(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_holds_everything_it_runs() {
        let paths: Vec<_> = program_files().map(|(path, _)| path).collect();
        for needed in [
            "__main__.py",
            "agent_workspace_link/__init__.py",
            "agent_workspace_runner/__init__.py",
            "agent_workspace_runner/channel.py",
            "hermes_plugin/adapter.py",
            "hermes_plugin/plugin.yaml",
        ] {
            assert!(paths.contains(&needed), "{needed} is missing");
        }
        assert!(
            paths
                .iter()
                .all(|path| !path.contains("tests/") && !path.contains("__pycache__")),
            "{paths:?}"
        );
        assert_eq!(version().len(), 12);
        assert_eq!(&program()[..2], b"PK");
    }

    #[test]
    fn the_script_names_this_workspace_and_the_code_stays_out_of_addresses() {
        let script = script("https://w.test/");
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("https://w.test"));
        assert!(!script.contains("{origin}"));
        assert_eq!(
            command("https://w.test/", "AWH-1111-2222-3333-4444"),
            "curl -fsSL https://w.test/link.sh | sh -s -- AWH-1111-2222-3333-4444"
        );
    }
}
