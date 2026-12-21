//! An artifact's manifest and its files, checked before anything is kept.
//!
//! The manifest is what a bundle declares it needs from the host: which
//! file opens first, which data it may read (bindings), which channels it
//! sends responses on and which polls it holds. Anything a bundle asks the
//! host for at run time is checked against the manifest of the revision on
//! screen, so a bundle can never read or write something its saved design
//! didn't name.
//!
//! [`check`] returns every problem it finds, each naming the file or the
//! manifest field it is about, so whoever (or whatever) wrote the bundle
//! can fix them in one pass.

use std::collections::{BTreeMap, BTreeSet};

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The host interface this server speaks.
pub const INTERFACE: u32 = 1;
/// The file a bundle opens with when its manifest names none.
pub const DEFAULT_ENTRY: &str = "index.html";
/// The most files in one revision.
pub const MAX_FILES: usize = 200;
/// The largest file of a bundle.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes one revision's files hold together.
pub const MAX_REVISION_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_BINDINGS: usize = 20;
pub const MAX_CHANNELS: usize = 10;
pub const MAX_POLLS: usize = 20;
pub const MAX_POLL_CHOICES: usize = 20;
/// The most fields of a response channel that are given a label.
pub const MAX_FIELD_LABELS: usize = 50;
/// The longest label of a poll's choice or a response's field.
pub const MAX_LABEL: usize = 200;

/// A manifest as it is kept and read back.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactManifest")]
pub struct Manifest {
    /// The host interface the bundle was written for. Left out, the current
    /// one.
    #[serde(default = "current_interface")]
    pub interface: u32,
    /// The file that opens first. Left out, `index.html`.
    #[serde(default = "default_entry")]
    pub entry: String,
    /// Data the bundle may read, each under a name the bundle asks by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<Binding>,
    /// Channels the bundle may send responses on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<ResponseChannel>,
    /// Polls the bundle holds: one vote per account each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polls: Vec<Poll>,
    /// Whether the bundle keeps settings or progress for each viewer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub state: bool,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            interface: current_interface(),
            entry: default_entry(),
            bindings: Vec::new(),
            responses: Vec::new(),
            polls: Vec::new(),
            state: false,
        }
    }
}

fn current_interface() -> u32 {
    INTERFACE
}

fn default_entry() -> String {
    DEFAULT_ENTRY.to_owned()
}

/// One source of data, under the name the bundle asks for it by.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactBinding")]
pub struct Binding {
    /// The name the bundle asks by: lowercase letters, digits, `_` or `-`.
    pub name: String,
    pub source: BindingSource,
}

/// What a binding reads. Every viewer reads it with their own access: a
/// viewer who can't open the source gets no values.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[schemars(rename = "ArtifactBindingSource")]
pub enum BindingSource {
    /// A range of a sheet's tab, as values (never formulas).
    SheetRange {
        #[schemars(with = "String")]
        sheet_id: Uuid,
        /// The tab's name. Left out, the first tab.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        /// The range, such as A1:D20.
        range: String,
    },
    /// A named range of a sheet, as values.
    SheetNamedRange {
        #[schemars(with = "String")]
        sheet_id: Uuid,
        name: String,
    },
}

impl BindingSource {
    /// The module that must be on for the binding to read.
    pub fn module(&self) -> &'static str {
        match self {
            Self::SheetRange { .. } | Self::SheetNamedRange { .. } => "sheets",
        }
    }

    /// The thing it reads, for the link store and for "what depends on".
    pub fn thing(&self) -> (&'static str, Uuid) {
        match self {
            Self::SheetRange { sheet_id, .. } | Self::SheetNamedRange { sheet_id, .. } => {
                ("sheet", *sheet_id)
            }
        }
    }
}

/// A channel responses are sent on.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactResponseChannel")]
pub struct ResponseChannel {
    /// Its name: lowercase letters, digits, `_` or `-`.
    pub channel: String,
    /// What it collects, for whoever reads the responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What each field of a response is called, for whoever reads them: a
    /// field's key to its label. A field with none is shown by its key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

/// Who sees a poll's tally.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactPollResults")]
pub enum PollResults {
    /// Anyone who can open the artifact.
    Everyone,
    /// Only after voting.
    #[default]
    Voters,
    /// Only those who may read responses.
    Managers,
}

/// A poll: one vote per account.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactPoll")]
pub struct Poll {
    /// Its name: lowercase letters, digits, `_` or `-`.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What can be picked: 2 to 20 choices of letters, digits, `.`, `_` or
    /// `-`.
    pub choices: Vec<String>,
    /// What each choice is called, for whoever reads the tally: a choice to
    /// its label. A choice with none is shown as it is written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Whether a vote can be changed afterwards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changeable: bool,
    /// Who sees the tally. Left out, those who voted.
    #[serde(default)]
    pub results: PollResults,
}

/// One thing wrong with a bundle, and where.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactProblem")]
pub struct Problem {
    /// The file's path, or the manifest field, it is about.
    pub at: String,
    /// What is wrong and how to fix it.
    pub message: String,
}

impl Problem {
    fn new(at: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            message: message.into(),
        }
    }
}

/// A file of a bundle as the checks see it: its path and how big it is.
#[derive(Clone, Copy, Debug)]
pub struct FileFacts<'a> {
    pub path: &'a str,
    pub byte_size: usize,
}

/// The content type a path is served with, by its extension. The list is
/// what a static bundle is made of; anything else is refused, so a bundle
/// can never be served as something a browser treats differently.
pub fn content_type(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

/// Whether a path's bytes are text someone may read as source.
pub fn is_text(path: &str) -> bool {
    content_type(path).is_some_and(|kind| {
        kind.starts_with("text/") || kind == "application/json" || kind == "image/svg+xml"
    })
}

/// Whether a path is one a bundle may hold: forward-slash segments of
/// letters, digits, `.`, `_` and `-`, none starting with a dot, at most 200
/// characters.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 200
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with('.')
                && !segment.starts_with('-')
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
}

pub(crate) fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && name.len() <= 40
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

fn valid_choice(choice: &str) -> bool {
    !choice.is_empty()
        && choice.len() <= 60
        && choice
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn one_line(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most && !text.chars().any(char::is_control)
}

/// Every problem with a manifest and the files it comes with. An empty
/// answer means the bundle can be kept.
pub fn check(manifest: &Manifest, files: &[FileFacts<'_>]) -> Vec<Problem> {
    let mut problems = Vec::new();
    if manifest.interface == 0 || manifest.interface > INTERFACE {
        problems.push(Problem::new(
            "manifest.interface",
            format!(
                "This server speaks host interface {INTERFACE}. Leave interface out, or set it \
                 to {INTERFACE}."
            ),
        ));
    }
    if files.is_empty() {
        problems.push(Problem::new(
            "files",
            "A bundle needs at least one file: the page it opens with (index.html).",
        ));
    }
    if files.len() > MAX_FILES {
        problems.push(Problem::new(
            "files",
            format!(
                "A bundle holds at most {MAX_FILES} files; this one has {}.",
                files.len()
            ),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut total = 0usize;
    for file in files {
        if !valid_path(file.path) {
            problems.push(Problem::new(
                file.path,
                "A path is segments of letters, digits, '.', '_' and '-' joined by '/', none \
                 starting with a dot, at most 200 characters.",
            ));
            continue;
        }
        if !seen.insert(file.path.to_ascii_lowercase()) {
            problems.push(Problem::new(
                file.path,
                "Two files have this path (paths differing only in case count as one).",
            ));
        }
        if file.path.to_ascii_lowercase().starts_with("_aw/") {
            problems.push(Problem::new(
                file.path,
                "Paths under _aw/ are the host interface's own (a bundle loads _aw/host.js \
                 from there). Put this file somewhere else.",
            ));
        }
        if content_type(file.path).is_none() {
            problems.push(Problem::new(
                file.path,
                "This kind of file can't be part of a bundle. Use html, css, js, json, txt, md, \
                 csv, svg, png, jpg, gif, webp, avif, ico, woff, woff2, mp3, m4a, ogg, wav, mp4, \
                 webm or wasm.",
            ));
        }
        if file.byte_size > MAX_FILE_BYTES {
            problems.push(Problem::new(
                file.path,
                format!(
                    "This file is {} bytes; a bundle's file is at most {MAX_FILE_BYTES}. Make \
                     it smaller, or keep large media as a file in the space and link to it \
                     beside the artifact.",
                    file.byte_size
                ),
            ));
        }
        total = total.saturating_add(file.byte_size);
    }
    if total > MAX_REVISION_BYTES {
        problems.push(Problem::new(
            "files",
            format!(
                "The bundle's files hold {total} bytes together; the most is \
                 {MAX_REVISION_BYTES}."
            ),
        ));
    }
    if !valid_path(&manifest.entry) || !manifest.entry.to_ascii_lowercase().ends_with(".html") {
        problems.push(Problem::new(
            "manifest.entry",
            "The entry is the path of the HTML file that opens first, such as index.html.",
        ));
    } else if !files.iter().any(|file| file.path == manifest.entry) {
        problems.push(Problem::new(
            "manifest.entry",
            format!(
                "The bundle has no file at {}. Add it, or set entry to the page that opens first.",
                manifest.entry
            ),
        ));
    }
    if manifest.bindings.len() > MAX_BINDINGS {
        problems.push(Problem::new(
            "manifest.bindings",
            format!("A bundle declares at most {MAX_BINDINGS} bindings."),
        ));
    }
    let mut names = BTreeSet::new();
    for (index, binding) in manifest.bindings.iter().enumerate() {
        let at = format!("manifest.bindings[{index}]");
        if !valid_name(&binding.name) {
            problems.push(Problem::new(
                format!("{at}.name"),
                "A binding's name starts with a lowercase letter and holds lowercase letters, \
                 digits, '_' or '-', at most 40.",
            ));
        } else if !names.insert(binding.name.as_str()) {
            problems.push(Problem::new(
                format!("{at}.name"),
                "Two bindings have this name.",
            ));
        }
        match &binding.source {
            BindingSource::SheetRange { tab, range, .. } => {
                if !one_line(range, 60) {
                    problems.push(Problem::new(
                        format!("{at}.source.range"),
                        "The range is written as A1:D20.",
                    ));
                }
                if tab.as_deref().is_some_and(|tab| !one_line(tab, 100)) {
                    problems.push(Problem::new(
                        format!("{at}.source.tab"),
                        "The tab is named as the sheet shows it.",
                    ));
                }
            }
            BindingSource::SheetNamedRange { name, .. } => {
                if !one_line(name, 100) {
                    problems.push(Problem::new(
                        format!("{at}.source.name"),
                        "Name the range as the sheet lists it.",
                    ));
                }
            }
        }
    }
    if manifest.responses.len() > MAX_CHANNELS {
        problems.push(Problem::new(
            "manifest.responses",
            format!("A bundle declares at most {MAX_CHANNELS} response channels."),
        ));
    }
    let mut channels = BTreeSet::new();
    for (index, channel) in manifest.responses.iter().enumerate() {
        let at = format!("manifest.responses[{index}]");
        if !valid_name(&channel.channel) {
            problems.push(Problem::new(
                format!("{at}.channel"),
                "A channel's name starts with a lowercase letter and holds lowercase letters, \
                 digits, '_' or '-', at most 40.",
            ));
        } else if !channels.insert(channel.channel.as_str()) {
            problems.push(Problem::new(
                format!("{at}.channel"),
                "Two channels have this name.",
            ));
        }
        if channel
            .title
            .as_deref()
            .is_some_and(|title| !one_line(title, 120))
        {
            problems.push(Problem::new(
                format!("{at}.title"),
                "A title is one line of at most 120 characters.",
            ));
        }
        if channel.labels.len() > MAX_FIELD_LABELS
            || channel.labels.iter().any(|(key, label)| {
                key.is_empty() || key.chars().count() > 60 || !one_line(label, MAX_LABEL)
            })
        {
            problems.push(Problem::new(
                format!("{at}.labels"),
                format!(
                    "Labels name at most {MAX_FIELD_LABELS} fields, each by a key of at most 60 \
                     characters, with one line of at most {MAX_LABEL} characters."
                ),
            ));
        }
    }
    if manifest.polls.len() > MAX_POLLS {
        problems.push(Problem::new(
            "manifest.polls",
            format!("A bundle declares at most {MAX_POLLS} polls."),
        ));
    }
    let mut polls = BTreeSet::new();
    for (index, poll) in manifest.polls.iter().enumerate() {
        let at = format!("manifest.polls[{index}]");
        if !valid_name(&poll.id) {
            problems.push(Problem::new(
                format!("{at}.id"),
                "A poll's id starts with a lowercase letter and holds lowercase letters, digits, \
                 '_' or '-', at most 40.",
            ));
        } else if !polls.insert(poll.id.as_str()) {
            problems.push(Problem::new(format!("{at}.id"), "Two polls have this id."));
        }
        if poll.choices.len() < 2 || poll.choices.len() > MAX_POLL_CHOICES {
            problems.push(Problem::new(
                format!("{at}.choices"),
                format!("A poll has 2 to {MAX_POLL_CHOICES} choices."),
            ));
        }
        let mut choices = BTreeSet::new();
        for choice in &poll.choices {
            if !valid_choice(choice) {
                problems.push(Problem::new(
                    format!("{at}.choices"),
                    "A choice holds letters, digits, '.', '_' or '-', at most 60. Give what \
                     it is called in the poll's labels.",
                ));
                break;
            }
            if !choices.insert(choice.as_str()) {
                problems.push(Problem::new(
                    format!("{at}.choices"),
                    "A poll lists each choice once.",
                ));
                break;
            }
        }
        if poll
            .title
            .as_deref()
            .is_some_and(|title| !one_line(title, 120))
        {
            problems.push(Problem::new(
                format!("{at}.title"),
                "A title is one line of at most 120 characters.",
            ));
        }
        if poll.labels.iter().any(|(choice, label)| {
            !choices.contains(choice.as_str()) || !one_line(label, MAX_LABEL)
        }) {
            problems.push(Problem::new(
                format!("{at}.labels"),
                format!(
                    "A label is one line of at most {MAX_LABEL} characters, for a choice the \
                     poll lists."
                ),
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileFacts<'_> {
        FileFacts {
            path,
            byte_size: 10,
        }
    }

    #[test]
    fn a_plain_bundle_passes() {
        let manifest = Manifest {
            interface: INTERFACE,
            entry: DEFAULT_ENTRY.to_owned(),
            ..Manifest::default()
        };
        assert_eq!(
            check(&manifest, &[file("index.html"), file("app/main.js")]),
            vec![]
        );
    }

    #[test]
    fn an_empty_manifest_reads_with_its_defaults() {
        let manifest: Manifest = serde_json::from_str("{}").expect("an empty manifest");
        assert_eq!(manifest.interface, INTERFACE);
        assert_eq!(manifest.entry, "index.html");
    }

    #[test]
    fn paths_that_climb_or_hide_are_refused() {
        for path in [
            "../secret.html",
            "/index.html",
            "a//b.html",
            ".env",
            "a/.git/x.js",
            "a b.html",
            "a\\b.html",
            "-rf.html",
            "",
        ] {
            assert!(!valid_path(path), "{path}");
        }
        assert!(valid_path("assets/img/logo-2x.png"));
    }

    #[test]
    fn only_static_kinds_are_served() {
        for path in ["run.sh", "page.php", "app.exe", "data.xml", "noextension"] {
            assert!(content_type(path).is_none(), "{path}");
        }
        assert_eq!(content_type("A.HTML"), Some("text/html; charset=utf-8"));
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let manifest = Manifest {
            interface: INTERFACE,
            entry: "start.html".to_owned(),
            bindings: vec![
                Binding {
                    name: "Budget".to_owned(),
                    source: BindingSource::SheetRange {
                        sheet_id: Uuid::nil(),
                        tab: None,
                        range: String::new(),
                    },
                },
                Binding {
                    name: "rows".to_owned(),
                    source: BindingSource::SheetNamedRange {
                        sheet_id: Uuid::nil(),
                        name: "Rows".to_owned(),
                    },
                },
                Binding {
                    name: "rows".to_owned(),
                    source: BindingSource::SheetNamedRange {
                        sheet_id: Uuid::nil(),
                        name: "Rows".to_owned(),
                    },
                },
            ],
            polls: vec![Poll {
                id: "pick".to_owned(),
                title: None,
                choices: vec!["a".to_owned()],
                // A label for a choice the poll doesn't list.
                labels: [("b".to_owned(), "Second".to_owned())].into(),
                changeable: false,
                results: PollResults::Voters,
            }],
            responses: vec![ResponseChannel {
                channel: "notes".to_owned(),
                title: None,
                labels: [("note".to_owned(), "two\nlines".to_owned())].into(),
            }],
            ..Manifest::default()
        };
        let problems = check(
            &manifest,
            &[file("index.html"), file("Index.HTML"), file("x.sh")],
        );
        let at = problems
            .iter()
            .map(|problem| problem.at.as_str())
            .collect::<Vec<_>>();
        assert!(at.contains(&"Index.HTML"), "{at:?}");
        assert!(at.contains(&"x.sh"), "{at:?}");
        assert!(at.contains(&"manifest.entry"), "{at:?}");
        assert!(at.contains(&"manifest.bindings[0].name"), "{at:?}");
        assert!(at.contains(&"manifest.bindings[0].source.range"), "{at:?}");
        assert!(at.contains(&"manifest.bindings[2].name"), "{at:?}");
        assert!(at.contains(&"manifest.polls[0].choices"), "{at:?}");
        assert!(at.contains(&"manifest.polls[0].labels"), "{at:?}");
        assert!(at.contains(&"manifest.responses[0].labels"), "{at:?}");
    }

    #[test]
    fn a_file_too_large_is_refused_by_name() {
        let big = FileFacts {
            path: "song.mp3",
            byte_size: MAX_FILE_BYTES + 1,
        };
        let manifest: Manifest = serde_json::from_str("{}").expect("manifest");
        let problems = check(&manifest, &[file("index.html"), big]);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].at, "song.mp3");
    }

    #[test]
    fn unknown_manifest_fields_are_refused() {
        assert!(serde_json::from_str::<Manifest>(r#"{"network":["https://x"]}"#).is_err());
    }
}
