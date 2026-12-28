//! Artifacts (AWD-340): versioned interactive resources.
//!
//! An artifact is a small static bundle (HTML, CSS, browser JavaScript and
//! a few assets) that someone made in a space: a design alternative, a
//! calculator over a sheet's numbers, a game, a report, a poll. It runs
//! only in the browser of whoever opens it, inside an isolated frame served
//! from the content site ([`content`]), and it reaches the workspace only
//! through the host interface ([`host`]), which checks every request on
//! the server against the manifest of the design on screen and the
//! viewer's own access.
//!
//! - A **revision** is one saved design: a checked manifest and its files,
//!   never changed afterwards. Saving again makes the next revision;
//!   restoring an older one makes a new revision with the old files, so
//!   history only grows. Responses, votes and viewers' state belong to the
//!   artifact, not to a revision, so no change of design loses them.
//! - **Retention**: an artifact is `kept` until someone archives it
//!   (`pinned` shows it first), unless whoever makes it asks for a temporary
//!   one: a `scratch` artifact expires (seven days unless the space says
//!   otherwise) and is then archived. An archived one can be restored until its recovery window ends
//!   ([`cleanup`]).
//! - Who reads it is who reads its space; a private one lives in someone's
//!   personal space. Changing it takes `artifacts.edit` there.
//!
//! Nothing in this module runs a bundle, fetches anything a bundle names,
//! or starts work because an artifact exists.

pub mod brand;
pub mod cleanup;
pub mod content;
pub mod host;
pub mod manifest;
pub mod ops;
pub mod pull_requests;
pub mod shared;
pub(crate) mod single_file;
pub mod templates;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use self::manifest::{BindingSource, FileFacts, Manifest, Problem};
use crate::error::AppError;

/// The setting for how many days a scratch artifact lasts.
pub const SCRATCH_DAYS_SETTING: &str = "artifacts.scratch_days";
/// The setting for how many days an archived artifact can be restored.
pub const RECOVERY_DAYS_SETTING: &str = "artifacts.recovery_days";
/// The most revisions one artifact keeps.
pub const MAX_REVISIONS: i32 = 500;
/// The most artifacts a space holds that aren't archived.
pub const MAX_ACTIVE_PER_SPACE: i64 = 5000;
pub const MAX_TITLE_CHARACTERS: usize = 200;
pub const MAX_SUMMARY_CHARACTERS: usize = 500;
pub const MAX_NOTE_CHARACTERS: usize = 500;

/// How long an artifact lasts.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactRetention")]
pub enum Retention {
    /// Temporary: archived when it expires.
    Scratch,
    /// Stays until someone archives it.
    #[default]
    Kept,
    /// Kept, and shown first in its space.
    Pinned,
}

impl Retention {
    pub const fn stored(self) -> &'static str {
        match self {
            Self::Scratch => "scratch",
            Self::Kept => "kept",
            Self::Pinned => "pinned",
        }
    }

    fn from_stored(value: &str) -> Self {
        match value {
            "kept" => Self::Kept,
            "pinned" => Self::Pinned,
            _ => Self::Scratch,
        }
    }
}

/// What a preview of code shows: the repository and the exact commit.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactSourceRevision")]
pub struct SourceRevision {
    /// The repository connected to the space, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub repository_id: Option<Uuid>,
    /// The commit the preview was made from: 7 to 64 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// A few words on what it shows, such as a branch or a pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl SourceRevision {
    fn is_empty(&self) -> bool {
        self.repository_id.is_none() && self.commit.is_none() && self.label.is_none()
    }
}

/// One file of a bundle, as a caller sends it: its bytes as text or
/// base64.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactFileInput")]
pub struct FileInput {
    /// Where it sits in the bundle, such as index.html or assets/logo.svg.
    pub path: String,
    /// The file's text (HTML, CSS, JavaScript, JSON, SVG and so on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The file's bytes in standard base64, for an image, a font or a
    /// sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base64: Option<String>,
}

/// A bundle file ready to keep.
#[derive(Clone, Debug)]
pub(crate) struct BundleFile {
    pub(crate) path: String,
    pub(crate) bytes: Vec<u8>,
}

impl BundleFile {
    pub(crate) fn text(path: &str, text: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            bytes: text.into().into_bytes(),
        }
    }

    fn facts(&self) -> FileFacts<'_> {
        FileFacts {
            path: &self.path,
            byte_size: self.bytes.len(),
        }
    }
}

/// Reads the files a caller sent into their bytes. A file gives exactly one
/// of text and base64; anything else is a problem at its path.
pub(crate) fn decode_files(inputs: Vec<FileInput>) -> (Vec<BundleFile>, Vec<Problem>) {
    use base64::Engine as _;
    let mut files = Vec::with_capacity(inputs.len());
    let mut problems = Vec::new();
    for input in inputs {
        let bytes = match (input.text, input.base64) {
            (Some(text), None) => text.into_bytes(),
            (None, Some(encoded)) => {
                match base64::engine::general_purpose::STANDARD.decode(encoded.trim()) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        problems.push(Problem {
                            at: input.path.clone(),
                            message: "base64 isn't valid standard base64 (with padding).".into(),
                        });
                        continue;
                    }
                }
            }
            _ => {
                problems.push(Problem {
                    at: input.path.clone(),
                    message: "Give a file exactly one of text or base64.".into(),
                });
                continue;
            }
        };
        files.push(BundleFile {
            path: input.path,
            bytes,
        });
    }
    (files, problems)
}

/// An artifact as readers see it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Where it opens in the web app.
    pub url: String,
    /// The current design. Pass it as expectedRevision when you change the
    /// design.
    pub revision: i32,
    /// How many designs were ever saved.
    pub revision_count: i32,
    pub retention: Retention,
    /// When a scratch artifact is archived unless someone keeps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Who made it.
    #[schemars(with = "String")]
    pub created_by: Uuid,
    pub created_by_name: String,
    /// Who answers for it: whoever made it, until someone else keeps it
    /// while it is scratch, who owns it from then on.
    #[schemars(with = "String")]
    pub owner: Uuid,
    pub owner_name: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<String>,
    /// Why it is archived: it expired, or someone archived it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_reason: Option<String>,
    /// Until when an archived one can be restored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restorable_until: Option<String>,
    /// The current design's manifest.
    pub manifest: Manifest,
    /// The template the current design was made from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateUse>,
    /// The commit the current design shows, for a preview of code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceRevision>,
    pub file_count: i32,
    pub byte_size: i64,
    /// The row's version, which counts every change.
    pub version: i64,
    /// A template (thing_template_list): new artifacts start from a copy of it,
    /// and it is in no list of artifacts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_template: bool,
}

/// Which template a design came from, and what filled it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactTemplateUse")]
pub struct TemplateUse {
    pub key: String,
    pub version: i32,
    pub inputs: serde_json::Value,
}

#[derive(Debug, FromRow)]
struct ArtifactRow {
    id: Uuid,
    space_id: Uuid,
    title: String,
    summary: Option<String>,
    revision: i32,
    revision_count: i32,
    retention: String,
    expires_at: Option<String>,
    created_by_actor_id: Uuid,
    created_by_name: String,
    owner_actor_id: Uuid,
    owner_name: String,
    created_at: String,
    updated_at: String,
    archived_at: Option<String>,
    archived_reason: Option<String>,
    purge_after: Option<String>,
    manifest: sqlx::types::Json<Manifest>,
    template_key: Option<String>,
    template_version: Option<i32>,
    template_inputs: Option<serde_json::Value>,
    source_repository_id: Option<Uuid>,
    source_commit: Option<String>,
    source_label: Option<String>,
    file_count: i32,
    byte_size: i64,
    version: i64,
    is_template: bool,
}

const TIMESTAMP: &str = r#"'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'"#;

/// SQL for an account's name as its workspace shows it.
pub(crate) fn name_sql(workspace: &str, account: &str) -> String {
    format!(
        "COALESCE((SELECT profile.display_name FROM organization_actor_profiles profile \
                   WHERE profile.organization_id = {workspace} AND profile.actor_id = {account}), \
                  (SELECT person.display_name FROM users person \
                   WHERE person.actor_id = {account}), 'Someone')"
    )
}

fn select() -> String {
    let creator = name_sql("artifact.workspace_id", "artifact.created_by_actor_id");
    let owner = name_sql("artifact.workspace_id", "artifact.owner_actor_id");
    format!(
        "SELECT artifact.id, artifact.space_id, artifact.title, artifact.summary, \
                artifact.revision, artifact.revision_count, artifact.retention, \
                to_char(artifact.expires_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS expires_at, \
                artifact.created_by_actor_id, \
                {creator} AS created_by_name, \
                artifact.owner_actor_id, {owner} AS owner_name, \
                to_char(artifact.created_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS created_at, \
                to_char(artifact.updated_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS updated_at, \
                to_char(artifact.archived_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS archived_at, \
                artifact.archived_reason, \
                to_char(artifact.purge_after AT TIME ZONE 'UTC', {TIMESTAMP}) AS purge_after, \
                design.manifest, design.template_key, design.template_version, \
                design.template_inputs, design.source_repository_id, design.source_commit, \
                design.source_label, design.file_count, design.byte_size, artifact.version, \
                artifact.is_template \
         FROM artifacts artifact \
         JOIN artifact_revisions design \
           ON design.artifact_id = artifact.id AND design.revision = artifact.revision"
    )
}

impl ArtifactRow {
    fn view(self, url: String) -> ArtifactView {
        let source = SourceRevision {
            repository_id: self.source_repository_id,
            commit: self.source_commit,
            label: self.source_label,
        };
        ArtifactView {
            id: self.id,
            space_id: self.space_id,
            title: self.title,
            summary: self.summary,
            url,
            revision: self.revision,
            revision_count: self.revision_count,
            retention: Retention::from_stored(&self.retention),
            expires_at: self.expires_at,
            created_by: self.created_by_actor_id,
            created_by_name: self.created_by_name,
            owner: self.owner_actor_id,
            owner_name: self.owner_name,
            created_at: self.created_at,
            updated_at: self.updated_at,
            archived_at: self.archived_at,
            archived_reason: self.archived_reason,
            restorable_until: self.purge_after,
            manifest: self.manifest.0,
            template: match (self.template_key, self.template_version) {
                (Some(key), Some(version)) => Some(TemplateUse {
                    key,
                    version,
                    inputs: self.template_inputs.unwrap_or(serde_json::Value::Null),
                }),
                _ => None,
            },
            source: (!source.is_empty()).then_some(source),
            file_count: self.file_count,
            byte_size: self.byte_size,
            version: self.version,
            is_template: self.is_template,
        }
    }
}

/// Where an artifact opens, as this server writes links.
pub(crate) async fn url_of(
    state: &crate::AppState,
    connection: &mut PgConnection,
    space_id: Uuid,
    artifact_id: Uuid,
) -> Result<String, AppError> {
    use crate::addresses::{Linker, Place, Target};
    Linker::of(state)
        .path(
            connection,
            &Target::space(space_id, Place::Artifact(artifact_id)),
        )
        .await
}

/// One artifact by id. The caller has checked it may be seen.
pub async fn get(
    state: &crate::AppState,
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<Option<ArtifactView>, AppError> {
    let row = sqlx::query_as::<_, ArtifactRow>(&format!("{} WHERE artifact.id = $1", select()))
        .bind(artifact_id)
        .fetch_optional(&mut *connection)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let url = url_of(state, connection, row.space_id, row.id).await?;
    Ok(Some(row.view(url)))
}

/// Which of a space's artifacts a list shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListFilter {
    pub archived: bool,
    pub retention: Option<Retention>,
    /// Only ones this account made or owns.
    pub mine: Option<Uuid>,
    pub limit: i64,
}

/// A space's artifacts: pinned first, then last changed first. Archived
/// ones only when asked for, last archived first.
pub async fn list(
    state: &crate::AppState,
    connection: &mut PgConnection,
    space_id: Uuid,
    filter: ListFilter,
) -> Result<Vec<ArtifactView>, AppError> {
    let rows = sqlx::query_as::<_, ArtifactRow>(&format!(
        "{} WHERE artifact.space_id = $1 AND NOT artifact.is_template \
           AND (artifact.archived_at IS NOT NULL) = $2 \
           AND ($3::text IS NULL OR artifact.retention = $3) \
           AND ($4::uuid IS NULL OR artifact.created_by_actor_id = $4 \
                OR artifact.owner_actor_id = $4) \
         ORDER BY artifact.retention = 'pinned' DESC, \
                  COALESCE(artifact.archived_at, artifact.updated_at) DESC, artifact.id \
         LIMIT $5",
        select()
    ))
    .bind(space_id)
    .bind(filter.archived)
    .bind(filter.retention.map(Retention::stored))
    .bind(filter.mine)
    .bind(filter.limit.clamp(1, 200))
    .fetch_all(&mut *connection)
    .await?;
    let mut views = Vec::with_capacity(rows.len());
    for row in rows {
        let url = url_of(state, connection, row.space_id, row.id).await?;
        views.push(row.view(url));
    }
    Ok(views)
}

/// One file of a revision, as it is listed.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactFileView")]
pub struct FileView {
    pub path: String,
    pub content_type: String,
    pub byte_size: i64,
    /// The SHA-256 of its bytes.
    pub sha256: String,
    /// The file's text, when it was asked for and is text.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[sqlx(default)]
    pub text: Option<String>,
}

/// A revision's files by path; with `with_text`, text files carry their
/// text (source someone may read).
pub async fn files(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
    with_text: bool,
) -> Result<Vec<FileView>, AppError> {
    #[derive(FromRow)]
    struct Row {
        path: String,
        content_type: String,
        byte_size: i64,
        sha256: String,
        bytes: Option<Vec<u8>>,
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT file.path, file.content_type, file.byte_size, file.sha256, \
                CASE WHEN $3 THEN blob.bytes END AS bytes \
         FROM artifact_revision_files file \
         JOIN artifact_blobs blob \
           ON blob.artifact_id = file.artifact_id AND blob.sha256 = file.sha256 \
         WHERE file.artifact_id = $1 AND file.revision = $2 ORDER BY file.path",
    )
    .bind(artifact_id)
    .bind(revision)
    .bind(with_text)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| FileView {
            text: row
                .bytes
                .filter(|_| manifest::is_text(&row.path))
                .and_then(|bytes| String::from_utf8(bytes).ok()),
            path: row.path,
            content_type: row.content_type,
            byte_size: row.byte_size,
            sha256: row.sha256,
        })
        .collect())
}

/// One saved design in an artifact's history.
#[derive(Clone, Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactRevisionView")]
pub struct RevisionView {
    pub revision: i32,
    #[schemars(with = "String")]
    pub created_by: Uuid,
    pub created_by_name: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The design this one brought back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
    pub file_count: i32,
    pub byte_size: i64,
    /// Whether it is the design the artifact shows now.
    pub current: bool,
}

/// An artifact's designs, newest first.
pub async fn revisions(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    limit: i64,
) -> Result<Vec<RevisionView>, AppError> {
    let creator = name_sql("design.workspace_id", "design.created_by_actor_id");
    Ok(sqlx::query_as::<_, RevisionView>(&format!(
        "SELECT design.revision, design.created_by_actor_id AS created_by, \
                {creator} AS created_by_name, \
                to_char(design.created_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS created_at, \
                design.note, design.restored_from, design.template_key, design.source_commit, \
                design.source_label, design.file_count, design.byte_size, \
                design.revision = artifact.revision AS current \
         FROM artifact_revisions design \
         JOIN artifacts artifact ON artifact.id = design.artifact_id \
         WHERE design.artifact_id = $1 ORDER BY design.revision DESC LIMIT $2"
    ))
    .bind(artifact_id)
    .bind(limit.clamp(1, i64::from(MAX_REVISIONS)))
    .fetch_all(&mut *connection)
    .await?)
}

/// What a write refuses with: the problems found, or a plain error.
#[derive(Debug)]
pub enum WriteError {
    /// The bundle or its details didn't pass the checks.
    Problems(Vec<Problem>),
    /// Someone saved a newer design first.
    Stale {
        current: i32,
    },
    App(AppError),
}

impl From<AppError> for WriteError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl From<sqlx::Error> for WriteError {
    fn from(error: sqlx::Error) -> Self {
        Self::App(error.into())
    }
}

/// One line of text, trimmed; `None` when it is empty.
fn clean_line(value: Option<&str>) -> Option<String> {
    value
        .map(|value| value.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|value| !value.is_empty())
}

fn check_details(
    title: Option<&str>,
    summary: Option<&str>,
    note: Option<&str>,
    source: &SourceRevision,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut too_long = |at: &str, value: Option<&str>, most: usize| {
        if value.is_some_and(|value| {
            value.chars().count() > most || value.chars().any(char::is_control)
        }) {
            problems.push(Problem {
                at: at.to_owned(),
                message: format!("At most {most} characters, on one line."),
            });
        }
    };
    too_long("title", title, MAX_TITLE_CHARACTERS);
    too_long("note", note, MAX_NOTE_CHARACTERS);
    too_long("source.label", source.label.as_deref(), 200);
    if summary.is_some_and(|summary| summary.chars().count() > MAX_SUMMARY_CHARACTERS) {
        problems.push(Problem {
            at: "summary".to_owned(),
            message: format!("At most {MAX_SUMMARY_CHARACTERS} characters."),
        });
    }
    if source.commit.as_deref().is_some_and(|commit| {
        !(7..=64).contains(&commit.len())
            || !commit
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) {
        problems.push(Problem {
            at: "source.commit".to_owned(),
            message: "A commit is 7 to 64 lowercase hex digits.".to_owned(),
        });
    }
    problems
}

/// What a new design is made of.
pub(crate) struct Design {
    pub(crate) manifest: Manifest,
    pub(crate) files: Vec<BundleFile>,
    pub(crate) template: Option<TemplateUse>,
    pub(crate) note: Option<String>,
    pub(crate) source: SourceRevision,
    pub(crate) restored_from: Option<i32>,
}

/// A new artifact.
pub(crate) struct NewArtifact {
    pub(crate) workspace_id: Uuid,
    pub(crate) space_id: Uuid,
    pub(crate) title: String,
    pub(crate) summary: Option<String>,
    pub(crate) created_by: Uuid,
    pub(crate) owner: Uuid,
    pub(crate) retention: Retention,
    /// Days a scratch one lasts; `None` uses the space's setting.
    pub(crate) scratch_days: Option<i64>,
    pub(crate) design: Design,
}

/// How many days a scratch artifact lasts in a space.
pub(crate) async fn scratch_days(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<i64, AppError> {
    crate::settings::space_integer(connection, space_id, SCRATCH_DAYS_SETTING).await
}

/// How many days an archived artifact can be restored in a space.
pub(crate) async fn recovery_days(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<i64, AppError> {
    crate::settings::space_integer(connection, space_id, RECOVERY_DAYS_SETTING).await
}

/// Every problem with a design before anything is kept, for `viewer`, who
/// is saving it.
pub(crate) async fn check_design(
    connection: &mut PgConnection,
    viewer: Uuid,
    design: &Design,
) -> Result<Vec<Problem>, AppError> {
    let facts = design
        .files
        .iter()
        .map(BundleFile::facts)
        .collect::<Vec<_>>();
    let mut problems = manifest::check(&design.manifest, &facts);
    for file in &design.files {
        if manifest::is_text(&file.path) && std::str::from_utf8(&file.bytes).is_err() {
            problems.push(Problem {
                at: file.path.clone(),
                message: "This file's type is text, but its bytes aren't UTF-8.".into(),
            });
        }
    }
    problems.extend(host::check_bindings(connection, viewer, &design.manifest).await?);
    Ok(problems)
}

/// Keeps a design as `revision` of an artifact: its row, its bytes (each
/// kept once per artifact) and its files.
async fn keep_design(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    space_id: Uuid,
    artifact_id: Uuid,
    revision: i32,
    actor: Uuid,
    design: &Design,
) -> Result<(), AppError> {
    let byte_size = design
        .files
        .iter()
        .map(|file| i64::try_from(file.bytes.len()).unwrap_or(i64::MAX))
        .fold(0i64, i64::saturating_add);
    sqlx::query(
        "INSERT INTO artifact_revisions \
           (artifact_id, revision, workspace_id, space_id, manifest, template_key, \
            template_version, template_inputs, note, restored_from, source_repository_id, \
            source_commit, source_label, file_count, byte_size, created_by_actor_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(artifact_id)
    .bind(revision)
    .bind(workspace_id)
    .bind(space_id)
    .bind(sqlx::types::Json(&design.manifest))
    .bind(design.template.as_ref().map(|template| &template.key))
    .bind(design.template.as_ref().map(|template| template.version))
    .bind(design.template.as_ref().map(|template| &template.inputs))
    .bind(&design.note)
    .bind(design.restored_from)
    .bind(design.source.repository_id)
    .bind(&design.source.commit)
    .bind(&design.source.label)
    .bind(i32::try_from(design.files.len()).unwrap_or(i32::MAX))
    .bind(byte_size)
    .bind(actor)
    .execute(&mut *connection)
    .await?;
    for file in &design.files {
        let content_type = manifest::content_type(&file.path).unwrap_or("application/octet-stream");
        let sha256 = hex::encode(Sha256::digest(&file.bytes));
        let byte_size = i32::try_from(file.bytes.len()).unwrap_or(i32::MAX);
        sqlx::query(
            "INSERT INTO artifact_blobs \
               (artifact_id, sha256, workspace_id, space_id, byte_size, bytes) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (artifact_id, sha256) DO NOTHING",
        )
        .bind(artifact_id)
        .bind(&sha256)
        .bind(workspace_id)
        .bind(space_id)
        .bind(byte_size)
        .bind(file.bytes.as_slice())
        .execute(&mut *connection)
        .await?;
        sqlx::query(
            "INSERT INTO artifact_revision_files \
               (artifact_id, revision, workspace_id, space_id, path, content_type, byte_size, \
                sha256) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(artifact_id)
        .bind(revision)
        .bind(workspace_id)
        .bind(space_id)
        .bind(&file.path)
        .bind(content_type)
        .bind(i64::from(byte_size))
        .bind(sha256)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Adds the artifact's row and its first design, once the caller's checks
/// passed. Returns its id.
async fn insert(connection: &mut PgConnection, new: &NewArtifact) -> Result<Uuid, WriteError> {
    let active = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifacts WHERE space_id = $1 AND archived_at IS NULL",
    )
    .bind(new.space_id)
    .fetch_one(&mut *connection)
    .await?;
    if active >= MAX_ACTIVE_PER_SPACE {
        return Err(AppError::Conflict(
            "artifacts_full",
            "This space holds as many artifacts as it can. Archive some first.",
        )
        .into());
    }
    let days = match (new.retention, new.scratch_days) {
        (Retention::Scratch, Some(days)) => Some(days),
        (Retention::Scratch, None) => Some(scratch_days(connection, new.space_id).await?),
        _ => None,
    };
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO artifacts \
           (id, workspace_id, space_id, title, summary, created_by_actor_id, owner_actor_id, \
            updated_by_actor_id, retention, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $6, $8, now() + make_interval(days => $9::int))",
    )
    .bind(id)
    .bind(new.workspace_id)
    .bind(new.space_id)
    .bind(&new.title)
    .bind(&new.summary)
    .bind(new.created_by)
    .bind(new.owner)
    .bind(new.retention.stored())
    .bind(days.map(|days| i32::try_from(days).unwrap_or(7)))
    .execute(&mut *connection)
    .await?;
    keep_design(
        connection,
        new.workspace_id,
        new.space_id,
        id,
        1,
        new.created_by,
        &new.design,
    )
    .await?;
    Ok(id)
}

/// Makes an artifact with its first design. Returns its id.
pub(crate) async fn create(
    connection: &mut PgConnection,
    mut new: NewArtifact,
) -> Result<Uuid, WriteError> {
    let title = clean_line(Some(&new.title));
    let summary = new
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(str::to_owned);
    new.design.note = clean_line(new.design.note.as_deref());
    new.design.source.label = clean_line(new.design.source.label.as_deref());
    let mut problems = check_details(
        title.as_deref(),
        summary.as_deref(),
        new.design.note.as_deref(),
        &new.design.source,
    );
    if title.is_none() {
        problems.push(Problem {
            at: "title".into(),
            message: "Give the artifact a title.".into(),
        });
    }
    if new
        .scratch_days
        .is_some_and(|days| !(1..=365).contains(&days))
    {
        problems.push(Problem {
            at: "expiresInDays".into(),
            message: "A scratch artifact lasts 1 to 365 days.".into(),
        });
    }
    if new.scratch_days.is_some() && new.retention != Retention::Scratch {
        problems.push(Problem {
            at: "expiresInDays".into(),
            message: "Only a scratch artifact expires. Leave expiresInDays out, or set \
                      retention to scratch."
                .into(),
        });
    }
    problems.extend(check_design(connection, new.created_by, &new.design).await?);
    if !problems.is_empty() {
        return Err(WriteError::Problems(problems));
    }
    new.title = title.unwrap_or_default();
    new.summary = summary;
    insert(connection, &new).await
}

/// The row a write locks: where the artifact is and how it stands.
#[derive(Debug, FromRow)]
pub(crate) struct Locked {
    pub(crate) workspace_id: Uuid,
    pub(crate) space_id: Uuid,
    pub(crate) revision: i32,
    pub(crate) revision_count: i32,
    pub(crate) retention: String,
    pub(crate) archived: bool,
}

/// Locks an artifact's row for a write.
pub(crate) async fn lock(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<Option<Locked>, AppError> {
    Ok(sqlx::query_as::<_, Locked>(
        "SELECT workspace_id, space_id, revision, revision_count, retention, \
                archived_at IS NOT NULL AS archived \
         FROM artifacts WHERE id = $1 FOR UPDATE",
    )
    .bind(artifact_id)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The current design's files as a bundle, to carry into the next design.
pub(crate) async fn bundle_of(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
) -> Result<Vec<BundleFile>, AppError> {
    Ok(sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT file.path, blob.bytes \
         FROM artifact_revision_files file \
         JOIN artifact_blobs blob \
           ON blob.artifact_id = file.artifact_id AND blob.sha256 = file.sha256 \
         WHERE file.artifact_id = $1 AND file.revision = $2 ORDER BY file.path",
    )
    .bind(artifact_id)
    .bind(revision)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .map(|(path, bytes)| BundleFile { path, bytes })
    .collect())
}

/// A revision's manifest, template and source, to carry into a restore.
pub(crate) async fn design_of(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    revision: i32,
) -> Result<Option<Design>, AppError> {
    #[derive(FromRow)]
    struct Row {
        manifest: sqlx::types::Json<Manifest>,
        template_key: Option<String>,
        template_version: Option<i32>,
        template_inputs: Option<serde_json::Value>,
        source_repository_id: Option<Uuid>,
        source_commit: Option<String>,
        source_label: Option<String>,
    }
    let row = sqlx::query_as::<_, Row>(
        "SELECT manifest, template_key, template_version, template_inputs, \
                source_repository_id, source_commit, source_label \
         FROM artifact_revisions WHERE artifact_id = $1 AND revision = $2",
    )
    .bind(artifact_id)
    .bind(revision)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(Design {
        manifest: row.manifest.0,
        files: bundle_of(connection, artifact_id, revision).await?,
        template: match (row.template_key, row.template_version) {
            (Some(key), Some(version)) => Some(TemplateUse {
                key,
                version,
                inputs: row.template_inputs.unwrap_or(serde_json::Value::Null),
            }),
            _ => None,
        },
        note: None,
        source: SourceRevision {
            repository_id: row.source_repository_id,
            commit: row.source_commit,
            label: row.source_label,
        },
        restored_from: Some(revision),
    }))
}

/// Saves a new design of an artifact the caller locked ([`lock`]), when
/// `expected` is still its current design. Returns the new revision.
pub(crate) async fn revise(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    locked: &Locked,
    expected: i32,
    actor: Uuid,
    mut design: Design,
) -> Result<i32, WriteError> {
    if locked.archived {
        return Err(AppError::Conflict(
            "artifact_archived",
            "This artifact is archived. Restore it to change its design.",
        )
        .into());
    }
    if expected != locked.revision {
        return Err(WriteError::Stale {
            current: locked.revision,
        });
    }
    if locked.revision_count >= MAX_REVISIONS {
        return Err(AppError::Conflict(
            "artifact_revisions_full",
            "This artifact has as many saved designs as one keeps. Duplicate it to carry on.",
        )
        .into());
    }
    design.note = clean_line(design.note.as_deref());
    design.source.label = clean_line(design.source.label.as_deref());
    let mut problems = check_details(None, None, design.note.as_deref(), &design.source);
    problems.extend(check_design(connection, actor, &design).await?);
    if !problems.is_empty() {
        return Err(WriteError::Problems(problems));
    }
    let revision = locked.revision_count + 1;
    keep_design(
        connection,
        locked.workspace_id,
        locked.space_id,
        artifact_id,
        revision,
        actor,
        &design,
    )
    .await?;
    sqlx::query(
        "UPDATE artifacts SET revision = $2, revision_count = $2, version = version + 1, \
                updated_at = now(), updated_by_actor_id = $3 WHERE id = $1",
    )
    .bind(artifact_id)
    .bind(revision)
    .bind(actor)
    .execute(&mut *connection)
    .await?;
    Ok(revision)
}

/// Changes to an artifact's details and how long it lasts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Details {
    pub(crate) title: Option<String>,
    /// `Some(None)` clears it.
    pub(crate) summary: Option<Option<String>>,
    pub(crate) retention: Option<Retention>,
    /// Days from now a scratch one lasts.
    pub(crate) scratch_days: Option<i64>,
    pub(crate) owner: Option<Uuid>,
}

impl Details {
    pub(crate) fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.summary.is_none()
            && self.retention.is_none()
            && self.scratch_days.is_none()
            && self.owner.is_none()
    }
}

/// Applies `details` to an artifact the caller locked.
pub(crate) async fn set_details(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    locked: &Locked,
    actor: Uuid,
    details: Details,
) -> Result<(), WriteError> {
    let title = details
        .title
        .as_deref()
        .map(|title| clean_line(Some(title)));
    let summary = details.summary.as_ref().map(|summary| {
        summary
            .as_deref()
            .map(str::trim)
            .filter(|summary| !summary.is_empty())
            .map(str::to_owned)
    });
    let mut problems = check_details(
        title.as_ref().and_then(|title| title.as_deref()),
        summary.as_ref().and_then(|summary| summary.as_deref()),
        None,
        &SourceRevision::default(),
    );
    if matches!(title, Some(None)) {
        problems.push(Problem {
            at: "title".into(),
            message: "An artifact keeps a title.".into(),
        });
    }
    let retention = details
        .retention
        .unwrap_or_else(|| Retention::from_stored(&locked.retention));
    if details.scratch_days.is_some() && retention != Retention::Scratch {
        problems.push(Problem {
            at: "expiresInDays".into(),
            message: "Only a scratch artifact expires. Leave expiresInDays out, or set \
                      retention to scratch."
                .into(),
        });
    }
    if details
        .scratch_days
        .is_some_and(|days| !(1..=365).contains(&days))
    {
        problems.push(Problem {
            at: "expiresInDays".into(),
            message: "A scratch artifact lasts 1 to 365 days.".into(),
        });
    }
    if !problems.is_empty() {
        return Err(WriteError::Problems(problems));
    }
    if locked.archived {
        return Err(AppError::Conflict(
            "artifact_archived",
            "This artifact is archived. Restore it first.",
        )
        .into());
    }
    // A scratch artifact's time: the days asked for, else (when it only
    // now becomes scratch) the space's setting, else left as it is.
    let days = match (retention, details.scratch_days) {
        (Retention::Scratch, Some(days)) => Some(days),
        (Retention::Scratch, None) if locked.retention != "scratch" => {
            Some(scratch_days(connection, locked.space_id).await?)
        }
        _ => None,
    };
    // Whoever keeps a scratch artifact answers for it from then on; who
    // made it stays on record beside them.
    let owner = details.owner.or_else(|| {
        (locked.retention == "scratch" && retention != Retention::Scratch).then_some(actor)
    });
    sqlx::query(
        "UPDATE artifacts SET \
           title = COALESCE($2, title), \
           summary = CASE WHEN $3 THEN $4 ELSE summary END, \
           retention = $5, \
           expires_at = CASE WHEN $5 <> 'scratch' THEN NULL \
                             WHEN $6::int IS NOT NULL THEN now() + make_interval(days => $6::int) \
                             ELSE expires_at END, \
           owner_actor_id = COALESCE($7, owner_actor_id), \
           version = version + 1, updated_at = now(), updated_by_actor_id = $8 \
         WHERE id = $1",
    )
    .bind(artifact_id)
    .bind(title.flatten())
    .bind(summary.is_some())
    .bind(summary.flatten())
    .bind(retention.stored())
    .bind(days.map(|days| i32::try_from(days).unwrap_or(7)))
    .bind(owner)
    .bind(actor)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Archives an artifact the caller locked; it can be restored until its
/// recovery window ends. Archiving one that is archived changes nothing.
pub(crate) async fn archive(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    locked: &Locked,
    actor: Option<Uuid>,
    reason: &'static str,
) -> Result<bool, AppError> {
    if locked.archived {
        return Ok(false);
    }
    let days = recovery_days(connection, locked.space_id).await?;
    sqlx::query(
        "UPDATE artifacts SET archived_at = now(), archived_by_actor_id = $2, \
                archived_reason = $3, purge_after = now() + make_interval(days => $4::int), \
                version = version + 1, updated_at = now(), \
                updated_by_actor_id = COALESCE($2, updated_by_actor_id) \
         WHERE id = $1",
    )
    .bind(artifact_id)
    .bind(actor)
    .bind(reason)
    .bind(i32::try_from(days).unwrap_or(30))
    .execute(&mut *connection)
    .await?;
    // Its open viewers stop being served.
    sqlx::query("DELETE FROM artifact_view_tickets WHERE artifact_id = $1")
        .bind(artifact_id)
        .execute(&mut *connection)
        .await?;
    Ok(true)
}

/// Brings an archived artifact back. One that had expired comes back as
/// scratch with a fresh time, unless `keep` says to keep it, which makes
/// whoever restores it its owner.
pub(crate) async fn restore(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    locked: &Locked,
    actor: Uuid,
    keep: bool,
) -> Result<bool, AppError> {
    if !locked.archived {
        return Ok(false);
    }
    let days = scratch_days(connection, locked.space_id).await?;
    sqlx::query(
        "UPDATE artifacts SET archived_at = NULL, archived_by_actor_id = NULL, \
                archived_reason = NULL, purge_after = NULL, \
                retention = CASE WHEN $3 AND retention = 'scratch' THEN 'kept' ELSE retention END, \
                owner_actor_id = CASE WHEN $3 AND retention = 'scratch' THEN $2 \
                                      ELSE owner_actor_id END, \
                expires_at = CASE WHEN retention = 'scratch' AND NOT $3 \
                                  THEN now() + make_interval(days => $4::int) END, \
                version = version + 1, updated_at = now(), updated_by_actor_id = $2 \
         WHERE id = $1",
    )
    .bind(artifact_id)
    .bind(actor)
    .bind(keep)
    .bind(i32::try_from(days).unwrap_or(7))
    .execute(&mut *connection)
    .await?;
    Ok(true)
}

/// An artifact's title, summary and current design, as a copy starts from
/// them.
async fn to_copy(
    connection: &mut PgConnection,
    source_id: Uuid,
) -> Result<(String, Option<String>, Design), AppError> {
    let (title, summary, revision) = sqlx::query_as::<_, (String, Option<String>, i32)>(
        "SELECT title, summary, revision FROM artifacts WHERE id = $1",
    )
    .bind(source_id)
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(AppError::NotFound("artifact"))?;
    let mut design = design_of(connection, source_id, revision)
        .await?
        .ok_or(AppError::NotFound("artifact"))?;
    design.restored_from = None;
    design.note = Some(format!("Copied from “{}”", truncate(&title, 80)));
    Ok((title, summary, design))
}

/// Copies an artifact's current design into a new artifact in `space_id`:
/// its files and manifest, none of its responses, votes, viewers' state or
/// history. Bindings stay as written: each viewer of the copy reads them
/// with their own access. The caller has checked the copier may open the
/// artifact, so its manifest is nothing new to them.
pub(crate) async fn duplicate(
    connection: &mut PgConnection,
    source_id: Uuid,
    workspace_id: Uuid,
    space_id: Uuid,
    actor: Uuid,
    title: Option<String>,
    retention: Retention,
) -> Result<Uuid, WriteError> {
    let (source_title, summary, design) = to_copy(connection, source_id).await?;
    // The design was checked when its source was saved, so only the copy's
    // own limits are checked here.
    insert(
        connection,
        &NewArtifact {
            workspace_id,
            space_id,
            title: clean_line(title.as_deref())
                .filter(|title| title.chars().count() <= MAX_TITLE_CHARACTERS)
                .unwrap_or_else(|| format!("{} (copy)", truncate(&source_title, 180))),
            summary,
            created_by: actor,
            owner: actor,
            retention,
            scratch_days: None,
            design,
        },
    )
    .await
}

/// Copies what a link shows of an artifact into a new, kept artifact in
/// `space_id` (`shared_thing_duplicate`), and answers its id and title. A
/// link serves the current design's files and what the design asks of its
/// viewers, with none of the workspace behind it, so the copy holds no
/// more: a binding stays only where the copier can read its source
/// themselves (the rule for anyone saving a design), and the repository,
/// commit and template the design was made from stay with the original.
pub(crate) async fn duplicate_shown(
    connection: &mut PgConnection,
    source_id: Uuid,
    workspace_id: Uuid,
    space_id: Uuid,
    actor: Uuid,
) -> Result<(Uuid, String), WriteError> {
    let (title, summary, mut design) = to_copy(connection, source_id).await?;
    design.manifest.bindings = host::readable_bindings(connection, actor, &design.manifest).await?;
    design.source = SourceRevision::default();
    design.template = None;
    let id = insert(
        connection,
        &NewArtifact {
            workspace_id,
            space_id,
            title: title.clone(),
            summary,
            created_by: actor,
            owner: actor,
            retention: Retention::Kept,
            scratch_days: None,
            design,
        },
    )
    .await?;
    Ok((id, title))
}

/// Copies an artifact as a template takes it (`crate::template_library`):
/// to save one as a template (`as_template`), or to start one from a
/// template. The copy is kept and holds the current design: its files and
/// what it asks of its viewers (polls and response channels as declared).
/// A binding stays only where its source is in the space the copy goes to;
/// the names of the others are answered, for whoever uses the copy to bind
/// sources of their own. The repository and commit the design shows stay
/// with the original, and so do responses, votes, viewers' state and
/// history, as with any copy. The caller has checked the copier may open
/// the artifact and make artifacts in `space_id`.
pub(crate) async fn duplicate_structure(
    connection: &mut PgConnection,
    source_id: Uuid,
    workspace_id: Uuid,
    space_id: Uuid,
    actor: Uuid,
    title: String,
    as_template: bool,
) -> Result<(Uuid, Vec<String>), WriteError> {
    let (_, summary, mut design) = to_copy(connection, source_id).await?;
    let mut kept = Vec::new();
    let mut unbound = Vec::new();
    for binding in std::mem::take(&mut design.manifest.bindings) {
        let (_, sheet_id) = binding.source.thing();
        let here = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM sheets WHERE id = $1 AND project_id = $2)",
        )
        .bind(sheet_id)
        .bind(space_id)
        .fetch_one(&mut *connection)
        .await?;
        if here {
            kept.push(binding);
        } else {
            unbound.push(binding.name);
        }
    }
    design.manifest.bindings = kept;
    design.source = SourceRevision::default();
    // The inputs a built-in template was filled with name the sources too.
    if !unbound.is_empty() {
        design.template = None;
    }
    let id = insert(
        connection,
        &NewArtifact {
            workspace_id,
            space_id,
            title,
            summary,
            created_by: actor,
            owner: actor,
            retention: Retention::Kept,
            scratch_days: None,
            design,
        },
    )
    .await?;
    if as_template {
        sqlx::query("UPDATE artifacts SET is_template = true WHERE id = $1")
            .bind(id)
            .execute(&mut *connection)
            .await?;
    }
    Ok((id, unbound))
}

fn truncate(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// Whether an artifact holds responses or votes.
pub(crate) async fn has_collected(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM artifact_responses WHERE artifact_id = $1) \
             OR EXISTS (SELECT 1 FROM artifact_votes WHERE artifact_id = $1)",
    )
    .bind(artifact_id)
    .fetch_one(&mut *connection)
    .await?)
}

/// Moves an artifact the caller locked to another space of its workspace.
/// Its designs, files and each viewer's own state go with it. What it
/// collected goes only when `bring_collected` says so; otherwise the
/// responses and votes are cleared, so nothing people sent to one audience
/// is shown to another without someone deciding it.
pub(crate) async fn move_to(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    locked: &Locked,
    to_space: Uuid,
    actor: Uuid,
    bring_collected: bool,
) -> Result<(), AppError> {
    if locked.archived {
        return Err(AppError::Conflict(
            "artifact_archived",
            "This artifact is archived. Restore it before moving it.",
        ));
    }
    let active = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM artifacts WHERE space_id = $1 AND archived_at IS NULL",
    )
    .bind(to_space)
    .fetch_one(&mut *connection)
    .await?;
    if active >= MAX_ACTIVE_PER_SPACE {
        return Err(AppError::Conflict(
            "artifacts_full",
            "That space holds as many artifacts as it can. Archive some there first.",
        ));
    }
    if !bring_collected {
        sqlx::query("DELETE FROM artifact_responses WHERE artifact_id = $1")
            .bind(artifact_id)
            .execute(&mut *connection)
            .await?;
        sqlx::query("DELETE FROM artifact_votes WHERE artifact_id = $1")
            .bind(artifact_id)
            .execute(&mut *connection)
            .await?;
    }
    // Open viewers were let in as readers of the old space.
    sqlx::query("DELETE FROM artifact_view_tickets WHERE artifact_id = $1")
        .bind(artifact_id)
        .execute(&mut *connection)
        .await?;
    // Every row of the artifact follows through its (space, artifact) key.
    sqlx::query(
        "UPDATE artifacts SET space_id = $2, version = version + 1, updated_at = now(), \
                updated_by_actor_id = $3 WHERE id = $1",
    )
    .bind(artifact_id)
    .bind(to_space)
    .bind(actor)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Deletes an artifact for good, with everything it holds. Only the sweep
/// calls this, for an archived artifact past its recovery window that
/// nothing needs.
pub(crate) async fn purge(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM artifacts WHERE id = $1 AND archived_at IS NOT NULL")
        .bind(artifact_id)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Keeps the link store in step with a design's bindings: the artifact is
/// "about" each sheet it reads, so the sheet shows what depends on it.
pub(crate) async fn link_sources(
    connection: &mut PgConnection,
    artifact_id: Uuid,
    manifest: &Manifest,
    actor: Uuid,
) -> Result<(), AppError> {
    let mut sources: Vec<(Uuid, Vec<String>)> = Vec::new();
    for binding in &manifest.bindings {
        let sheet = binding.source.thing().1;
        let part = match &binding.source {
            BindingSource::SheetRange { tab, range, .. } => {
                crate::links::parts::cells(tab.as_deref(), range)
            }
            BindingSource::SheetNamedRange { name, .. } => crate::links::parts::named_range(name),
        };
        match sources.iter_mut().find(|(id, _)| *id == sheet) {
            Some((_, parts)) if !parts.contains(&part) => parts.push(part),
            Some(_) => {}
            None => sources.push((sheet, vec![part])),
        }
    }
    crate::links::set_derived(connection, artifact_id, "about", &sources, Some(actor)).await
}

/// Whether anything still needs an archived artifact, so the cleanup job
/// must leave it: a link from something that isn't deleted (a page that
/// embeds it, a task it is attached to), or responses it collected.
pub(crate) async fn still_needed(
    connection: &mut PgConnection,
    artifact_id: Uuid,
) -> Result<bool, AppError> {
    if crate::links::held_by_something(connection, artifact_id).await? {
        return Ok(true);
    }
    has_collected(connection, artifact_id).await
}
