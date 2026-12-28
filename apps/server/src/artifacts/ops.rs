//! Artifacts as operations (AWD-340): make one (from files or a template),
//! read it and its history, save a new design against the revision last
//! read, keep, archive, restore, copy and move it, open it in the viewer,
//! and what a bundle does through the viewer (read its bindings, keep a
//! viewer's state, send a response, vote).
//!
//! An artifact's target is the artifact, so the dispatcher finds it as the
//! caller may see it: whoever reads its space. Changing one takes
//! `artifacts.edit` there; responding and voting take `artifacts.use`;
//! reading what people sent takes `artifacts.responses`. Nothing here asks
//! what kind of account is calling.

use std::borrow::Cow;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    ArtifactView, BundleFile, Design, Details, FileInput, FileView, ListFilter, NewArtifact,
    Retention, RevisionView, SourceRevision, WriteError,
    host::{self, BindingState, BindingValue, PollView, ResponseView},
    manifest::{Manifest, Problem},
    pull_requests::{self, OnPullRequest, Placed},
    single_file,
    templates::{self, TemplateInfo},
};
use crate::{
    error::AppError,
    events::{Audience as EventAudience, EventType, NewEvent, catalog},
    ops::{
        ConflictReason, DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm,
        Registry, Target, Targeted, refs::IdRef,
    },
    spaces::moving::{Audience, audience_of},
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ArtifactCreate>()
        .add::<ArtifactGet>()
        .add::<ArtifactList>()
        .add::<ArtifactHistory>()
        .add::<ArtifactUpdate>()
        .add::<ArtifactArchive>()
        .add::<ArtifactRestore>()
        .add::<ArtifactDuplicate>()
        .add::<ArtifactMove>()
        .add::<ArtifactPublish>()
        .add::<ArtifactViewStart>()
        .add::<ArtifactDataGet>()
        .add::<ArtifactStateSet>()
        .add::<ArtifactResponseSend>()
        .add::<ArtifactResponseList>()
        .add::<ArtifactResponseReview>()
        .add::<ArtifactVoteSet>()
        .add::<ArtifactTemplateList>();
}

/// The largest request that carries a bundle: its files in base64, with
/// room for the manifest.
const BUNDLE_BODY_BYTES: usize = 12 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Shared pieces

/// One thing a design draws on, and how it stands for the caller.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactDependency")]
pub struct Dependency {
    /// The binding's name.
    pub name: String,
    /// The kind of thing it reads, such as sheet.
    pub kind: &'static str,
    #[schemars(with = "String")]
    pub thing_id: Uuid,
    pub state: BindingState,
    /// The source's title, when the caller can see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where in the source it reads, such as Budget!A1:D20.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
}

/// What the caller may do with an artifact.
#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactCan")]
pub struct Can {
    pub edit: bool,
    /// Send responses and vote.
    #[serde(rename = "use")]
    pub take_part: bool,
    /// Read what people sent.
    pub responses: bool,
    pub publish: bool,
}

/// An artifact with who can open it and what it draws on.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactDetail {
    pub artifact: ArtifactView,
    pub audience: Audience,
    /// What the current design reads, each as it stands for you.
    pub dependencies: Vec<Dependency>,
    pub can: Can,
    /// The pull requests it is on (artifact_publish), last put there first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pull_requests: Vec<OnPullRequest>,
    /// The design's files, when asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileView>>,
}

async fn holds(call: &mut OpCall<'_>, permission: Perm) -> Result<bool, OpError> {
    let caller = &call.ctx.caller;
    let at = call.ctx.lands();
    let tx = call.tx().await?;
    Ok(
        crate::access::check(tx, caller, crate::access::Need::permission(permission), at)
            .await?
            .is_ok(),
    )
}

async fn can(call: &mut OpCall<'_>) -> Result<Can, OpError> {
    Ok(Can {
        edit: holds(call, Perm::ArtifactsEdit).await?,
        take_part: holds(call, Perm::ArtifactsUse).await?,
        responses: holds(call, Perm::ArtifactsResponses).await?,
        publish: holds(call, Perm::ArtifactsPublish).await?,
    })
}

async fn dependencies(
    call: &mut OpCall<'_>,
    artifact_id: Uuid,
    revision: i32,
) -> Result<Vec<Dependency>, OpError> {
    let viewer = call.account_id();
    let tx = call.tx().await?;
    let Some((manifest, approver)) = host::design_manifest(tx, artifact_id, revision).await? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::with_capacity(manifest.bindings.len());
    for binding in &manifest.bindings {
        let (kind, thing_id) = binding.source.thing();
        let read = host::read_binding(tx, viewer, approver, binding).await?;
        found.push(Dependency {
            name: binding.name.clone(),
            kind,
            thing_id,
            state: read.state,
            title: read.source_title,
            range: read.source_range,
        });
    }
    Ok(found)
}

async fn detail(
    call: &mut OpCall<'_>,
    artifact_id: Uuid,
    with_files: Option<(i32, bool)>,
) -> Result<ArtifactDetail, OpError> {
    let state = call.state;
    let artifact = super::get(state, call.tx().await?, artifact_id)
        .await?
        .ok_or(OpError::not_found("That artifact"))?;
    let audience = audience_of(call.tx().await?, artifact.space_id).await?;
    let dependencies = dependencies(call, artifact_id, artifact.revision).await?;
    let files = match with_files {
        Some((revision, text)) => {
            Some(super::files(call.tx().await?, artifact_id, revision, text).await?)
        }
        None => None,
    };
    let viewer = call.account_id();
    let pull_requests = pull_requests::of(call.tx().await?, artifact_id, viewer).await?;
    Ok(ArtifactDetail {
        can: can(call).await?,
        pull_requests,
        artifact,
        audience,
        dependencies,
        files,
    })
}

/// What a refused write says: every problem at once, so one more try can
/// fix them all.
fn refused(error: WriteError) -> OpError {
    match error {
        WriteError::Problems(problems) => problems_error(&problems),
        WriteError::Stale { current } => OpError::Conflict {
            reason: ConflictReason::Version {
                current_version: i64::from(current),
            },
            message: format!(
                "Someone saved revision {current} since the one you read. Read it \
                 (artifact_get), carry your change over, and save again with \
                 expectedRevision {current}."
            )
            .into(),
            current: Some(json!({ "revision": current })),
        },
        WriteError::App(error) => error.into(),
    }
}

fn problems_error(problems: &[Problem]) -> OpError {
    let field = problems
        .first()
        .map_or_else(|| "files".to_owned(), |problem| problem.at.clone());
    let message = match problems {
        [only] => only.message.clone(),
        many => {
            let mut text = format!("{} problems. ", many.len());
            for problem in many.iter().take(20) {
                text.push_str(&format!("{}: {} ", problem.at, problem.message));
            }
            if many.len() > 20 {
                text.push_str("(More follow; fix these first.)");
            }
            text.trim_end().to_owned()
        }
    };
    OpError::Invalid {
        field: Cow::Owned(field),
        message: Cow::Owned(message),
    }
}

/// An event only `account` hears: something of their own changed.
async fn emit_to(
    tx: &mut sqlx::PgConnection,
    ty: &'static EventType,
    space_id: Uuid,
    artifact_id: Uuid,
    account: Uuid,
    payload: serde_json::Value,
) -> Result<(), OpError> {
    crate::events::emit(
        tx,
        NewEvent::thing(ty, space_id, "artifact", artifact_id)
            .audience(EventAudience::Account(account))
            .actor(account)
            .payload(payload),
    )
    .await?;
    Ok(())
}

async fn emit(
    call: &mut OpCall<'_>,
    ty: &'static EventType,
    space_id: Uuid,
    artifact_id: Uuid,
    payload: serde_json::Value,
) -> Result<(), OpError> {
    let actor = call.account_id();
    let tx = call.tx().await?;
    crate::events::emit(
        tx,
        NewEvent::thing(ty, space_id, "artifact", artifact_id)
            .audience(EventAudience::Space)
            .actor(actor)
            .payload(payload),
    )
    .await?;
    Ok(())
}

/// A template to make a design from.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ArtifactTemplateInput")]
pub struct TemplateInput {
    /// The template's key (artifact_template_list): poll, form, what_if,
    /// compare or blank.
    pub key: String,
    /// What fills it; the template's `inputs` schema says what it takes.
    #[serde(default)]
    pub inputs: serde_json::Value,
}

/// A source commit's repository must be one connected to the artifact's
/// space; the artifact only names it and is given no way into it.
async fn check_source(
    connection: &mut sqlx::PgConnection,
    space_id: Uuid,
    source: &SourceRevision,
) -> Result<(), OpError> {
    let Some(repository) = source.repository_id else {
        return Ok(());
    };
    let there = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM repositories WHERE id = $1 AND project_id = $2)",
    )
    .bind(repository)
    .bind(space_id)
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    if there {
        Ok(())
    } else {
        Err(OpError::invalid(
            "source.repositoryId",
            "That repository isn't connected to this space. Leave repositoryId out, or name \
             one of the space's repositories.",
        ))
    }
}

/// The design a create or an update asks for from files or a template.
fn design_from(
    title: &str,
    files: Option<Vec<FileInput>>,
    manifest: Option<Manifest>,
    template: Option<TemplateInput>,
    note: Option<String>,
    source: Option<SourceRevision>,
) -> Result<Design, OpError> {
    let (files, mut problems) = super::decode_files(files.unwrap_or_default());
    let design = match template {
        Some(template) => {
            if manifest.is_some() {
                problems.push(Problem {
                    at: "manifest".into(),
                    message: "A template makes its own manifest. Leave manifest out, or leave \
                              template out and send your own files."
                        .into(),
                });
            }
            match templates::render(&template.key, template.inputs, title, files) {
                Ok(rendered) => Some(Design {
                    manifest: rendered.manifest,
                    files: rendered.files,
                    template: Some(rendered.template),
                    note,
                    source: source.unwrap_or_default(),
                    restored_from: None,
                }),
                Err(found) => {
                    problems.extend(found);
                    None
                }
            }
        }
        None => Some(Design {
            manifest: manifest.unwrap_or_default(),
            files,
            template: None,
            note,
            source: source.unwrap_or_default(),
            restored_from: None,
        }),
    };
    match design {
        Some(design) if problems.is_empty() => Ok(design),
        _ => Err(problems_error(&problems)),
    }
}

// ---------------------------------------------------------------------------
// artifact_create

pub struct ArtifactCreate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactCreateInput {
    /// The space it lives in: only people who can read that space can open
    /// it. Pass "me" for your own space, where it is private to you.
    pub space_id: IdRef,
    pub title: String,
    /// A sentence or two on what it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The bundle's files: static HTML, CSS, browser JavaScript and assets,
    /// up to 200 files, 4 MiB each and 8 MiB together. With a template,
    /// extra files to go beside the template's own (pictures, say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileInput>>,
    /// What the bundle may read and collect. Left out: it opens index.html
    /// and reads and collects nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<Manifest>,
    /// Make it from a built-in template instead of your own files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateInput>,
    /// kept (the default) stays; pinned stays and shows first; scratch is
    /// temporary: it expires and is then archived, and can't be shared by
    /// link or collect responses and votes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    /// Makes it temporary (scratch), lasting this many days (1 to 365).
    /// Left out, a scratch one lasts as long as the space's setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<i64>,
    /// For a preview of code: the repository and the exact commit it was
    /// made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceRevision>,
    /// A line on this first design, for its history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Targeted for ArtifactCreateInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

impl Operation for ArtifactCreate {
    const NAME: &'static str = "artifact_create";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PREVIEW: bool = true;
    const MAX_BODY_BYTES: usize = BUNDLE_BODY_BYTES;
    const TITLE: &'static str = "Create an artifact";
    const DESCRIPTION: &'static str = "Make an artifact: a small interactive HTML page (a \
        demo, a design alternative, a calculator over a sheet's numbers, a poll, a form, a \
        report, a chart, a game) that opens inside the workspace, where you can share it or \
        publish it by link. Send its files (static HTML, CSS and browser \
        JavaScript; index.html opens first) or fill a built-in template \
        (artifact_template_list). It runs only in the browser of whoever opens it, in an \
        isolated frame with no network; to read workspace data or collect anything it \
        declares that in its manifest and uses the host interface (load _aw/host.js, then \
        window.workspace). The answer has its id, revision, address, who can open it, what \
        it depends on. Every problem with the bundle is reported in one \
        refusal, and preview: true checks a bundle without saving it. It is kept unless you \
        ask for a temporary one (retention scratch); put it in your own space (spaceId \"me\") to keep it \
        private, and move or copy it into a shared space when it is ready.";
    const EMITS: &'static [&'static str] = &["artifact.created"];

    type Input = ArtifactCreateInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactCreateInput,
    ) -> Result<ArtifactDetail, OpError> {
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let workspace_id = call.ctx.workspace_id;
        let actor = call.account_id();
        let design = design_from(
            &input.title,
            input.files,
            input.manifest,
            input.template,
            input.note,
            input.source,
        )?;
        check_source(call.tx().await?, space_id, &design.source).await?;
        let manifest = design.manifest.clone();
        let id = super::create(
            call.tx().await?,
            NewArtifact {
                workspace_id,
                space_id,
                title: input.title,
                summary: input.summary,
                created_by: actor,
                owner: actor,
                // Days to last and nothing else said is a temporary one.
                retention: input
                    .retention
                    .unwrap_or(if input.expires_in_days.is_some() {
                        Retention::Scratch
                    } else {
                        Retention::default()
                    }),
                scratch_days: input.expires_in_days,
                design,
            },
        )
        .await
        .map_err(refused)?;
        super::link_sources(call.tx().await?, id, &manifest, actor).await?;
        emit(
            call,
            &catalog::ARTIFACT_CREATED,
            space_id,
            id,
            json!({ "artifactId": id, "revision": 1 }),
        )
        .await?;
        call.audit_target("artifact", id, json!({ "revision": 1 }));
        detail(call, id, None).await
    }
}

// ---------------------------------------------------------------------------
// artifact_get

pub struct ArtifactGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactGetInput {
    /// The artifact: its id or a link to it.
    pub artifact_id: IdRef,
    /// List the files of this revision (left out: of the current one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
    /// Include the design's files: their paths, sizes and digests.
    #[serde(default)]
    pub include_files: bool,
    /// With the files, include the text of each text file (the source).
    #[serde(default)]
    pub include_source: bool,
}

impl Targeted for ArtifactGetInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

impl Operation for ArtifactGet {
    const NAME: &'static str = "artifact_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Open an artifact";
    const DESCRIPTION: &'static str = "Read an artifact: its title, current revision and \
        manifest, how long it lasts, who can open it, what it depends on and whether each \
        dependency reads for you, and what you may do with it. With includeFiles, the \
        design's files; with includeSource too, the text of each text file, so you can \
        check or change a design someone else made. Pass the revision you read as \
        expectedRevision to artifact_update.";

    type Input = ArtifactGetInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactGetInput,
    ) -> Result<ArtifactDetail, OpError> {
        let id = input.artifact_id.id();
        let files = if input.include_files || input.include_source {
            let revision = match input.revision {
                Some(revision) => revision,
                None => current_revision(call, id).await?,
            };
            Some((revision, input.include_source))
        } else {
            None
        };
        let found = detail(call, id, files).await?;
        if let (Some(revision), Some(files)) = (input.revision, &found.files)
            && files.is_empty()
        {
            let _ = revision;
            return Err(OpError::invalid(
                "revision",
                "This artifact has no such revision. artifact_history lists them.",
            ));
        }
        Ok(found)
    }
}

async fn current_revision(call: &mut OpCall<'_>, artifact_id: Uuid) -> Result<i32, OpError> {
    sqlx::query_scalar::<_, i32>("SELECT revision FROM artifacts WHERE id = $1")
        .bind(artifact_id)
        .fetch_optional(&mut **call.tx().await?)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))
}

// ---------------------------------------------------------------------------
// artifact_list

pub struct ArtifactList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactListInput {
    /// The space. Pass "me" for your own.
    pub space_id: IdRef,
    /// The archived ones (which can still be restored) instead.
    #[serde(default)]
    pub archived: bool,
    /// Only scratch, kept or pinned ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    /// Only the ones you made or own.
    #[serde(default)]
    pub mine: bool,
    /// At most this many (1 to 200). Left out, 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

impl Targeted for ArtifactListInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactListed {
    pub artifacts: Vec<ArtifactView>,
    /// Whether you may make and change artifacts here.
    pub can_edit: bool,
    /// Whether artifacts can be opened on this server: it needs a content
    /// site set up. They can be made and read either way.
    pub viewer_available: bool,
}

impl Operation for ArtifactList {
    const NAME: &'static str = "artifact_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List artifacts";
    const DESCRIPTION: &'static str = "List a space's artifacts: pinned first, then the most \
        recently changed. With archived, the archived ones, which can be restored until \
        their recovery time ends.";

    type Input = ArtifactListInput;
    type Output = ArtifactListed;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactListInput,
    ) -> Result<ArtifactListed, OpError> {
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let state = call.state;
        let mine = input.mine.then(|| call.account_id());
        let artifacts = super::list(
            state,
            call.tx().await?,
            space_id,
            ListFilter {
                archived: input.archived,
                retention: input.retention,
                mine,
                limit: input.limit.unwrap_or(50),
            },
        )
        .await?;
        Ok(ArtifactListed {
            artifacts,
            can_edit: holds(call, Perm::ArtifactsEdit).await?,
            viewer_available: super::content::Site::of(&state.config).is_some(),
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_history

pub struct ArtifactHistory;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactHistoryInput {
    pub artifact_id: IdRef,
    /// At most this many, newest first (1 to 500). Left out, 50.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

impl Targeted for ArtifactHistoryInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactHistoryValue {
    pub revisions: Vec<RevisionView>,
}

impl Operation for ArtifactHistory {
    const NAME: &'static str = "artifact_history";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List an artifact's designs";
    const DESCRIPTION: &'static str = "List every design saved of an artifact, newest first: \
        who saved it, when, its note and the commit it shows. A saved design never changes; \
        artifact_update with restoreRevision brings one back as a new revision, and \
        artifact_get with revision and includeSource reads one.";

    type Input = ArtifactHistoryInput;
    type Output = ArtifactHistoryValue;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactHistoryInput,
    ) -> Result<ArtifactHistoryValue, OpError> {
        Ok(ArtifactHistoryValue {
            revisions: super::revisions(
                call.tx().await?,
                input.artifact_id.id(),
                input.limit.unwrap_or(50),
            )
            .await?,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_update

pub struct ArtifactUpdate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactUpdateInput {
    pub artifact_id: IdRef,
    /// The revision you last read. Needed to save a new design: if someone
    /// saved another since, yours is refused and nothing is lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<i32>,
    /// Files to add or replace by path; the design's other files stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileInput>>,
    /// Paths to take out of the design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_files: Option<Vec<String>>,
    /// Start the new design from no files instead of the current ones.
    #[serde(default)]
    pub replace_files: bool,
    /// A new manifest. Left out, the current one stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<Manifest>,
    /// Make the new design from a template (with files, extras beside it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateInput>,
    /// Bring this earlier revision back, as a new revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_revision: Option<i32>,
    /// A line on what this design changes, for its history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The commit the new design shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceRevision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new summary; an empty one clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Keep it (kept), show it first (pinned), or make it temporary again
    /// (scratch). Keeping a scratch one makes you its owner; who made it
    /// stays on record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    /// For a scratch artifact: how many days from now it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<i64>,
}

impl ArtifactUpdateInput {
    fn changes_design(&self) -> bool {
        self.files.is_some()
            || self.remove_files.is_some()
            || self.replace_files
            || self.manifest.is_some()
            || self.template.is_some()
            || self.restore_revision.is_some()
    }
}

impl Targeted for ArtifactUpdateInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

/// The current design with files added, replaced and taken out.
async fn patched(
    call: &mut OpCall<'_>,
    artifact_id: Uuid,
    current: i32,
    input: &mut ArtifactUpdateInput,
) -> Result<Design, OpError> {
    let (sent, mut problems) = super::decode_files(input.files.take().unwrap_or_default());
    let tx = call.tx().await?;
    let mut files: Vec<BundleFile> = if input.replace_files {
        Vec::new()
    } else {
        super::bundle_of(tx, artifact_id, current).await?
    };
    for path in input.remove_files.take().unwrap_or_default() {
        let before = files.len();
        files.retain(|file| file.path != path);
        if files.len() == before {
            problems.push(Problem {
                at: path,
                message: "The design has no file with this path to remove.".into(),
            });
        }
    }
    for file in sent {
        files.retain(|kept| !kept.path.eq_ignore_ascii_case(&file.path));
        files.push(file);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = match input.manifest.take() {
        Some(manifest) => manifest,
        None => host::design_manifest(tx, artifact_id, current)
            .await?
            .map(|(manifest, _)| manifest)
            .unwrap_or_default(),
    };
    if !problems.is_empty() {
        return Err(problems_error(&problems));
    }
    Ok(Design {
        manifest,
        files,
        // Files changed by hand are no longer what the template made.
        template: None,
        note: input.note.take(),
        source: input.source.take().unwrap_or_default(),
        restored_from: None,
    })
}

impl Operation for ArtifactUpdate {
    const NAME: &'static str = "artifact_update";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PREVIEW: bool = true;
    const MAX_BODY_BYTES: usize = BUNDLE_BODY_BYTES;
    const TITLE: &'static str = "Change an artifact";
    const DESCRIPTION: &'static str = "Save a new design of an artifact, or change its title, \
        summary and how long it lasts. A design change (files, removeFiles, replaceFiles, \
        manifest, template or restoreRevision) needs expectedRevision, the revision you read \
        with artifact_get: when someone saved another design since, yours is refused with \
        the current revision, and you read that, carry your change over and save again. \
        Files are added or replaced by path and the rest stay, so send only what changed. \
        Each save is a new revision; earlier ones stay in the history, and responses, votes \
        and viewers' state carry on. A scratch artifact collects no responses or votes until \
        retention is kept. preview: true checks the change without saving it.";
    const EMITS: &'static [&'static str] = &["artifact.revised", "artifact.updated"];

    type Input = ArtifactUpdateInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        mut input: ArtifactUpdateInput,
    ) -> Result<ArtifactDetail, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        let details = Details {
            title: input.title.take(),
            summary: input
                .summary
                .take()
                .map(|summary| Some(summary).filter(|summary| !summary.trim().is_empty())),
            retention: input.retention,
            scratch_days: input.expires_in_days,
            owner: None,
        };
        let changes_design = input.changes_design();
        if !changes_design && details.is_empty() {
            return Err(OpError::invalid(
                "artifactId",
                "Nothing to change. Send files, a manifest, a template or restoreRevision for a \
                 new design, or a title, summary, retention or expiresInDays.",
            ));
        }
        let mut locked = super::lock(call.tx().await?, id)
            .await?
            .ok_or(OpError::not_found("That artifact"))?;
        let mut revised = None;
        if changes_design {
            let Some(expected) = input.expected_revision else {
                return Err(OpError::Invalid {
                    field: "expectedRevision".into(),
                    message: format!(
                        "Pass expectedRevision, the revision you last read (it is {} now), so a \
                         design someone else saved meanwhile isn't overwritten.",
                        locked.revision
                    )
                    .into(),
                });
            };
            let design = if let Some(restore) = input.restore_revision {
                if input.files.is_some()
                    || input.remove_files.is_some()
                    || input.replace_files
                    || input.manifest.is_some()
                    || input.template.is_some()
                {
                    return Err(OpError::invalid(
                        "restoreRevision",
                        "Restore a revision on its own, then change the restored design in \
                         another call.",
                    ));
                }
                let mut design = super::design_of(call.tx().await?, id, restore)
                    .await?
                    .ok_or(OpError::invalid(
                        "restoreRevision",
                        "This artifact has no such revision. artifact_history lists them.",
                    ))?;
                design.note = input.note.take();
                design
            } else if input.template.is_some() {
                let title = match &details.title {
                    Some(title) => title.clone(),
                    None => current_title(call, id).await?,
                };
                design_from(
                    &title,
                    input.files.take(),
                    input.manifest.take(),
                    input.template.take(),
                    input.note.take(),
                    input.source.take(),
                )?
            } else {
                patched(call, id, locked.revision, &mut input).await?
            };
            check_source(call.tx().await?, locked.space_id, &design.source).await?;
            let manifest = design.manifest.clone();
            let revision = super::revise(call.tx().await?, id, &locked, expected, actor, design)
                .await
                .map_err(refused)?;
            super::link_sources(call.tx().await?, id, &manifest, actor).await?;
            locked.revision = revision;
            locked.revision_count = revision;
            revised = Some(revision);
        }
        if !details.is_empty() {
            super::set_details(call.tx().await?, id, &locked, actor, details)
                .await
                .map_err(refused)?;
        }
        match revised {
            Some(revision) => {
                emit(
                    call,
                    &catalog::ARTIFACT_REVISED,
                    locked.space_id,
                    id,
                    json!({ "artifactId": id, "revision": revision }),
                )
                .await?;
            }
            None => {
                emit(
                    call,
                    &catalog::ARTIFACT_UPDATED,
                    locked.space_id,
                    id,
                    json!({ "artifactId": id, "change": "details" }),
                )
                .await?;
            }
        }
        call.audit_target("artifact", id, json!({ "revision": revised }));
        detail(call, id, None).await
    }
}

async fn current_title(call: &mut OpCall<'_>, artifact_id: Uuid) -> Result<String, OpError> {
    sqlx::query_scalar::<_, String>("SELECT title FROM artifacts WHERE id = $1")
        .bind(artifact_id)
        .fetch_optional(&mut **call.tx().await?)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))
}

// ---------------------------------------------------------------------------
// artifact_archive, artifact_restore

pub struct ArtifactArchive;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactArchiveInput {
    pub artifact_id: IdRef,
}

impl Targeted for ArtifactArchiveInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

impl Operation for ArtifactArchive {
    const NAME: &'static str = "artifact_archive";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Archive an artifact";
    const DESCRIPTION: &'static str = "Archive an artifact: it leaves the list and stops \
        opening, and artifact_restore brings it back until its recovery time ends \
        (restorableUntil). After that it is deleted, unless something still links to it or \
        it holds responses or votes.";
    const EMITS: &'static [&'static str] = &["artifact.updated"];

    type Input = ArtifactArchiveInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactArchiveInput,
    ) -> Result<ArtifactDetail, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        let locked = super::lock(call.tx().await?, id)
            .await?
            .ok_or(OpError::not_found("That artifact"))?;
        if super::archive(call.tx().await?, id, &locked, Some(actor), "archived").await? {
            emit(
                call,
                &catalog::ARTIFACT_UPDATED,
                locked.space_id,
                id,
                json!({ "artifactId": id, "change": "archived" }),
            )
            .await?;
        }
        call.audit_target("artifact", id, json!({}));
        detail(call, id, None).await
    }
}

pub struct ArtifactRestore;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactRestoreInput {
    pub artifact_id: IdRef,
    /// Keep it from now on, as its owner, instead of bringing a scratch
    /// one back as scratch with a fresh time.
    #[serde(default)]
    pub keep: bool,
}

impl Targeted for ArtifactRestoreInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

impl Operation for ArtifactRestore {
    const NAME: &'static str = "artifact_restore";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Restore an artifact";
    const DESCRIPTION: &'static str = "Bring an archived artifact back with everything it \
        had. One that expired comes back as scratch with a fresh time, or kept with keep: \
        true.";
    const EMITS: &'static [&'static str] = &["artifact.updated"];

    type Input = ArtifactRestoreInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactRestoreInput,
    ) -> Result<ArtifactDetail, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        let locked = super::lock(call.tx().await?, id)
            .await?
            .ok_or(OpError::not_found("That artifact"))?;
        if super::restore(call.tx().await?, id, &locked, actor, input.keep).await? {
            emit(
                call,
                &catalog::ARTIFACT_UPDATED,
                locked.space_id,
                id,
                json!({ "artifactId": id, "change": "restored" }),
            )
            .await?;
        }
        call.audit_target("artifact", id, json!({}));
        detail(call, id, None).await
    }
}

// ---------------------------------------------------------------------------
// artifact_duplicate, artifact_move

/// Checks the caller may make artifacts in another space of this
/// workspace, and that Artifacts is on there.
async fn may_put_in(call: &mut OpCall<'_>, space_id: Uuid, doing: &str) -> Result<(), OpError> {
    crate::spaces::moving::may_put_in(
        call,
        space_id,
        Perm::ArtifactsEdit,
        ArtifactCreate::MODULE,
        doing,
    )
    .await
}

/// Copies the artifact a link opens into `space_id` (`shared_thing_duplicate`): what
/// the link shows of its current design (`duplicate_shown`), kept, and
/// nothing it collected. The caller has checked the link opens it and that
/// the copier may make artifacts there.
pub(crate) async fn copy_shared(
    call: &mut OpCall<'_>,
    source: Uuid,
    space_id: Uuid,
) -> Result<(Uuid, String), OpError> {
    let actor = call.account_id();
    let workspace_id = call.ctx.workspace_id;
    let tx = call.tx().await?;
    let (id, title) = super::duplicate_shown(tx, source, workspace_id, space_id, actor)
        .await
        .map_err(refused)?;
    if let Some((manifest, _)) = host::design_manifest(tx, id, 1).await? {
        super::link_sources(tx, id, &manifest, actor).await?;
    }
    emit(
        call,
        &catalog::ARTIFACT_CREATED,
        space_id,
        id,
        json!({ "artifactId": id, "revision": 1, "copiedFrom": source }),
    )
    .await?;
    Ok((id, title))
}

/// Copies an artifact into `space_id` as a template takes it
/// (`crate::template_library`): to save it as a template, or to start an
/// artifact from one. Answers the copy and the names of the bindings left
/// unbound (`super::duplicate_structure`). The caller has checked the copier
/// may open the artifact and make artifacts in `space_id`.
pub(crate) async fn copy_structure(
    call: &mut OpCall<'_>,
    source: Uuid,
    space_id: Uuid,
    title: String,
    as_template: bool,
) -> Result<(Uuid, Vec<String>), OpError> {
    let actor = call.account_id();
    let workspace_id = call.ctx.workspace_id;
    let tx = call.tx().await?;
    let (id, unbound) = super::duplicate_structure(
        tx,
        source,
        workspace_id,
        space_id,
        actor,
        title,
        as_template,
    )
    .await
    .map_err(refused)?;
    if let Some((manifest, _)) = host::design_manifest(tx, id, 1).await? {
        super::link_sources(tx, id, &manifest, actor).await?;
    }
    emit(
        call,
        &catalog::ARTIFACT_CREATED,
        space_id,
        id,
        json!({ "artifactId": id, "revision": 1, "copiedFrom": source }),
    )
    .await?;
    Ok((id, unbound))
}

pub struct ArtifactDuplicate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactDuplicateInput {
    pub artifact_id: IdRef,
    /// The space the copy goes in ("me" for your own). Left out, the same
    /// space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_space_id: Option<IdRef>,
    /// The copy's title. Left out, the original's with "(copy)".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Left out, kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
}

impl Targeted for ArtifactDuplicateInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

impl Operation for ArtifactDuplicate {
    const NAME: &'static str = "artifact_duplicate";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "artifacts";
    // Reading the original; making artifacts where the copy goes is
    // checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Copy an artifact";
    const DESCRIPTION: &'static str = "Copy an artifact's current design into a new artifact, \
        in the same space or another (\"me\" for your own): its files and manifest, and none \
        of its responses, votes, viewers' state or history. The original stays where it is, \
        so this is how to put a private draft in front of a space without moving it, or to \
        take a copy of a shared one to work on alone. What the copy reads is still read \
        with each viewer's own access.";
    const EMITS: &'static [&'static str] = &["artifact.created"];

    type Input = ArtifactDuplicateInput;
    type Output = ArtifactDetail;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactDuplicateInput,
    ) -> Result<ArtifactDetail, OpError> {
        let source = input.artifact_id.id();
        let actor = call.account_id();
        let workspace_id = call.ctx.workspace_id;
        let here = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let space_id = input.to_space_id.map_or(here, IdRef::id);
        may_put_in(call, space_id, "artifact_duplicate").await?;
        let id = super::duplicate(
            call.tx().await?,
            source,
            workspace_id,
            space_id,
            actor,
            input.title,
            input.retention.unwrap_or_default(),
        )
        .await
        .map_err(refused)?;
        let tx = call.tx().await?;
        if let Some((manifest, _)) = host::design_manifest(tx, id, 1).await? {
            super::link_sources(tx, id, &manifest, actor).await?;
        }
        emit(
            call,
            &catalog::ARTIFACT_CREATED,
            space_id,
            id,
            json!({ "artifactId": id, "revision": 1, "copiedFrom": source }),
        )
        .await?;
        call.audit_target("artifact", id, json!({ "copiedFrom": source }));
        // The copy may be somewhere the call didn't land, so it is read as
        // itself rather than through the original's place.
        let state = call.state;
        let artifact = super::get(state, call.tx().await?, id)
            .await?
            .ok_or(OpError::Unavailable)?;
        let audience = audience_of(call.tx().await?, space_id).await?;
        let dependencies = dependencies(call, id, 1).await?;
        Ok(ArtifactDetail {
            artifact,
            audience,
            dependencies,
            can: Can {
                edit: true,
                take_part: false,
                responses: false,
                publish: false,
            },
            pull_requests: Vec::new(),
            files: None,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_publish

pub struct ArtifactPublish;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactPublishInput {
    pub artifact_id: IdRef,
    /// The pull request: its address on its code host, or its id here
    /// (pull_request_list). Its repository must be connected to a space of
    /// this workspace.
    pub pull_request: String,
    /// The design to put there. Left out, the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
}

impl Targeted for ArtifactPublishInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactPublished {
    /// Where the artifact opens on the pull request.
    pub url: String,
    /// The design it shows there.
    pub revision: i32,
    /// The commit it is tied to there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What won't work or show in the copy there. Empty when all of it
    /// should.
    pub warnings: Vec<String>,
}

impl Operation for ArtifactPublish {
    const NAME: &'static str = "artifact_publish";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    // Not what a public link takes: only the repository's readers see it,
    // and whoever may send code there (checked in `run`) can put anything
    // they read on a pull request already.
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // It asks the code host, with no transaction open. Made again after a
    // lost answer, it puts the same design under the same name.
    const OWN_TRANSACTION: bool = true;
    const TITLE: &'static str = "Put an artifact on a pull request";
    const DESCRIPTION: &'static str = "Put an artifact on a pull request, where reviewers open \
        it without an account here: a before and after of a visible change, a demo, a diagram, \
        a report of measurements. Everyone who can read the repository can read it. It is a \
        copy of one design, tied to the commit the design was made from (source) or else the \
        pull request's head; publish again after a change and it becomes a new version of the \
        same one. The copy can't reach the workspace, so a design that uses the host \
        interface (sheets, polls, responses, most templates) is refused. A code host may not \
        run scripts in it: make what matters readable as plain HTML and CSS. The answer has \
        its address and warnings. Not every pull request needs one: use it when seeing the \
        change says more than reading about it.";
    const EMITS: &'static [&'static str] = &["artifact.updated"];

    type Input = ArtifactPublishInput;
    type Output = ArtifactPublished;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactPublishInput,
    ) -> Result<ArtifactPublished, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        let workspace_id = call.ctx.workspace_id;
        // Read in a transaction of its own: none is held while the code
        // host is asked.
        let mut tx = crate::db::scoped_tx(&call.state.pool)
            .await
            .map_err(AppError::from)?;
        let (space_id, title, current, archived) = sqlx::query_as::<_, (Uuid, String, i32, bool)>(
            "SELECT space_id, title, revision, archived_at IS NOT NULL \
                 FROM artifacts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))?;
        if archived {
            return Err(AppError::Conflict(
                "artifact_archived",
                "This artifact is archived. Restore it first.",
            )
            .into());
        }
        let revision = input.revision.unwrap_or(current);
        let design = super::design_of(&mut tx, id, revision)
            .await?
            .ok_or(OpError::invalid(
                "revision",
                "This artifact has no such revision. artifact_history lists them.",
            ))?;
        let at = pull_requests::find(&mut tx, workspace_id, space_id, actor, &input.pull_request)
            .await?;
        // Sending it out of the workspace through the repository's space
        // takes what sending code from there takes.
        crate::ops::also_needs(
            &mut tx,
            &call.ctx.caller,
            crate::access::Target::Space(at.space_id),
            Perm::CodePublish,
            Self::NAME,
        )
        .await?;
        let name = pull_requests::name_on(&mut tx, id, &title, &at).await?;
        tx.commit().await.map_err(AppError::from)?;

        let page = single_file::write(&design.manifest.entry, &design.files).map_err(|why| {
            OpError::invalid(
                "artifactId",
                match why {
                    single_file::Refused::NeedsWorkspace => {
                        "This design uses the host interface (_aw/host.js), which only answers \
                         inside the workspace. Make one for the pull request that shows what \
                         matters as plain HTML and CSS, with the values written in."
                    }
                    single_file::Refused::TooLarge => {
                        "This design comes to more than 16 MiB as one file. A picture or a \
                         stylesheet counts each time it is used: make them smaller, or use \
                         them less often."
                    }
                    single_file::Refused::NoPage => {
                        "This design doesn't open with an HTML page, so it can't be shown there."
                    }
                },
            )
        })?;
        let source = design.source.commit.as_deref();
        let put = crate::github::put_artifact(
            call.state,
            at.space_id,
            at.repository_id,
            at.number,
            &name,
            &page.html,
            source,
        )
        .await?;

        let mut warnings = page.left_out;
        if page.scripts {
            warnings.insert(
                0,
                "It has scripts, and the code host may not run them: what only a script draws \
                 or does won't show there. Open it and look."
                    .to_owned(),
            );
        }
        if put.commit.as_deref() != Some(put.head_sha.as_str()) {
            warnings.push(format!(
                "It was made from {}, and the pull request is at {} now.",
                source.unwrap_or("another commit"),
                put.head_sha
            ));
        }
        let tx = call.tx().await?;
        pull_requests::keep(
            tx,
            Placed {
                workspace_id,
                artifact_id: id,
                at: &at,
                name: &name,
                revision,
                commit: put.commit.as_deref(),
                external_number: put.number,
                url: &put.url,
                actor,
            },
        )
        .await?;
        emit(
            call,
            &catalog::ARTIFACT_UPDATED,
            space_id,
            id,
            json!({ "artifactId": id, "change": "published" }),
        )
        .await?;
        call.audit_target(
            "artifact",
            id,
            json!({ "revision": revision, "repositoryId": at.repository_id, "pullRequest": at.number }),
        );
        Ok(ArtifactPublished {
            url: put.url,
            revision,
            commit: put.commit,
            warnings,
        })
    }
}

pub struct ArtifactMove;

/// What becomes of the responses and votes an artifact holds when it
/// moves.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ArtifactCollected")]
pub enum Collected {
    /// They move with it: those who read responses in the new space can
    /// read them.
    Bring,
    /// They are cleared, and the artifact starts collecting afresh.
    Discard,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactMoveInput {
    pub artifact_id: IdRef,
    /// The space to move it to ("me" for your own).
    pub to_space_id: IdRef,
    /// Needed when the artifact holds responses or votes: bring them, or
    /// discard them. They are never brought along without this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collected: Option<Collected>,
}

impl Targeted for ArtifactMoveInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactMoved {
    pub artifact: ArtifactView,
    /// Who could open it before.
    pub audience_before: Audience,
    /// Who can open it now.
    pub audience: Audience,
    /// How many links to it stop working with the move: a link was made
    /// for the space it leaves.
    pub links_ended: i64,
}

impl Operation for ArtifactMove {
    const NAME: &'static str = "artifact_move";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsEdit);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PREVIEW: bool = true;
    const TITLE: &'static str = "Move an artifact";
    const DESCRIPTION: &'static str = "Move an artifact to another space of the workspace, \
        which changes who can open it: the answer says who could before and who can now, \
        and preview: true shows that without moving it. Links made to share it stop working \
        (linksEnded). Its designs, history and what refers to it go \
        with it, and each viewer keeps their own state. If it holds responses or votes, say \
        what becomes of them with collected (bring or discard); to leave the original where \
        it is, use artifact_duplicate instead.";
    const EMITS: &'static [&'static str] = &["artifact.updated"];

    type Input = ArtifactMoveInput;
    type Output = ArtifactMoved;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactMoveInput,
    ) -> Result<ArtifactMoved, OpError> {
        let id = input.artifact_id.id();
        let to_space = input.to_space_id.id();
        let actor = call.account_id();
        let locked = super::lock(call.tx().await?, id)
            .await?
            .ok_or(OpError::not_found("That artifact"))?;
        if locked.space_id == to_space {
            return Err(OpError::invalid(
                "toSpaceId",
                "The artifact is already in that space.",
            ));
        }
        may_put_in(call, to_space, "artifact_move").await?;
        let collected = super::has_collected(call.tx().await?, id).await?;
        // A move brings what it collected or clears it, and into a space
        // of the mover's own it would hand them every response: either
        // is for someone who may read the responses where it is now.
        if collected && !holds(call, Perm::ArtifactsResponses).await? {
            return Err(OpError::Denied {
                reason: DenyReason::Role {
                    permission: Perm::ArtifactsResponses,
                },
                message: Cow::Borrowed(
                    "This artifact holds responses or votes, and a move either brings them \
                     or clears them: that needs a role that can read artifact responses \
                     here. artifact_duplicate copies the design alone.",
                ),
            });
        }
        let bring = match (collected, input.collected) {
            (true, None) => {
                return Err(OpError::invalid(
                    "collected",
                    "This artifact holds responses or votes from the people who can open it \
                     now. Pass collected: \"bring\" to move them with it or \"discard\" to \
                     clear them, or use artifact_duplicate, which copies the design alone.",
                ));
            }
            (_, Some(Collected::Discard)) => false,
            _ => true,
        };
        let audience_before = audience_of(call.tx().await?, locked.space_id).await?;
        super::move_to(call.tx().await?, id, &locked, to_space, actor, bring).await?;
        let (links_ended, _) =
            crate::access::sharing::end_on_move(call.tx().await?, id, to_space, false).await?;
        // Both spaces hear of it: one loses it from its list, one gains it.
        for space in [locked.space_id, to_space] {
            emit(
                call,
                &catalog::ARTIFACT_UPDATED,
                space,
                id,
                json!({ "artifactId": id, "change": "moved" }),
            )
            .await?;
        }
        call.audit_target(
            "artifact",
            id,
            json!({ "fromSpaceId": locked.space_id, "toSpaceId": to_space, "collected": if bring { "brought" } else { "discarded" } }),
        );
        let state = call.state;
        let artifact = super::get(state, call.tx().await?, id)
            .await?
            .ok_or(OpError::Unavailable)?;
        let audience = audience_of(call.tx().await?, to_space).await?;
        Ok(ArtifactMoved {
            artifact,
            audience_before,
            audience,
            links_ended,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_view_start

pub struct ArtifactViewStart;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactViewStartInput {
    pub artifact_id: IdRef,
    /// Show this revision. Left out, the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
}

impl Targeted for ArtifactViewStartInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactViewStarted {
    #[schemars(with = "String")]
    pub artifact_id: Uuid,
    pub revision: i32,
    /// The address a sandboxed frame shows: the design's entry file on the
    /// content site, let in by a pass in the address that lasts two hours.
    /// Null when this server has no content site, and on a retried call.
    pub content_url: Option<String>,
    /// When the pass stops working.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Why there is no address, when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<&'static str>,
}

impl Operation for ArtifactViewStart {
    const NAME: &'static str = "artifact_view_start";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const SHOWN_ONCE: &'static [&'static str] = &["contentUrl"];
    const EMITS: &'static [&'static str] = &["artifact.viewed"];
    // A pass is for the viewer who asked, now: no rule makes one.
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Open an artifact's frame";
    const DESCRIPTION: &'static str = "Get the address a viewer shows an artifact's design \
        at: its entry file on the content site, which serves the bundle with no sign-in and \
        no way out of its frame. The address holds a pass for this viewer and this revision \
        that lasts two hours; the web app's viewer asks for one when it opens an artifact. \
        On a server with no content site set up, there is no address and artifacts can be \
        read but not opened.";

    type Input = ArtifactViewStartInput;
    type Output = ArtifactViewStarted;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactViewStartInput,
    ) -> Result<ArtifactViewStarted, OpError> {
        let id = input.artifact_id.id();
        let viewer = call.account_id();
        let state = call.state;
        let tx = call.tx().await?;
        let (current, archived, space_id) = sqlx::query_as::<_, (i32, bool, Uuid)>(
            "SELECT revision, archived_at IS NOT NULL, space_id FROM artifacts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))?;
        let revision = input.revision.unwrap_or(current);
        let Some((manifest, _)) = host::design_manifest(tx, id, revision).await? else {
            return Err(OpError::invalid(
                "revision",
                "This artifact has no such revision. artifact_history lists them.",
            ));
        };
        if archived {
            return Ok(ArtifactViewStarted {
                artifact_id: id,
                revision,
                content_url: None,
                expires_at: None,
                unavailable: Some("archived"),
            });
        }
        let ticket =
            super::content::mint(state, tx, id, revision, &manifest.entry, Some(viewer), None)
                .await?;
        if ticket.is_some() {
            emit_to(
                tx,
                &catalog::ARTIFACT_VIEWED,
                space_id,
                id,
                viewer,
                json!({ "artifactId": id, "revision": revision }),
            )
            .await?;
        }
        Ok(match ticket {
            Some(ticket) => ArtifactViewStarted {
                artifact_id: id,
                revision,
                content_url: Some(ticket.url),
                expires_at: Some(ticket.expires_at),
                unavailable: None,
            },
            None => ArtifactViewStarted {
                artifact_id: id,
                revision,
                content_url: None,
                expires_at: None,
                unavailable: Some("no_content_site"),
            },
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_data_get

pub struct ArtifactDataGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactDataGetInput {
    pub artifact_id: IdRef,
    /// The design on screen. Left out, the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
    /// Only these bindings' values. Left out, every binding the design
    /// declares; an empty list, none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Vec<String>>,
}

impl Targeted for ArtifactDataGetInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

/// A response channel as the viewer sees it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactChannelView")]
pub struct ChannelView {
    pub channel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// How many responses it holds, for those who may read them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactData {
    #[schemars(with = "String")]
    pub artifact_id: Uuid,
    pub revision: i32,
    /// Each asked binding as you read it: its values, or why not.
    pub bindings: Vec<BindingValue>,
    /// Your own state, when the design keeps any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<std::collections::BTreeMap<String, serde_json::Value>>,
    pub polls: Vec<PollView>,
    pub channels: Vec<ChannelView>,
    /// Whether it takes responses and votes now: it is kept (not scratch),
    /// not archived, and you may take part.
    pub collecting: bool,
    /// Why it isn't collecting, when it isn't: scratch, archived or
    /// not_allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_collecting: Option<&'static str>,
}

impl Operation for ArtifactDataGet {
    const NAME: &'static str = "artifact_data_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Read an artifact's data";
    const DESCRIPTION: &'static str = "Read what one design of an artifact shows you: the \
        values of the bindings its manifest declares (each read with your own access, so a \
        source you can't open gives no values and says why), your own state, its polls as \
        you see them (your vote, and the tally where the poll shows it to you) and its \
        response channels. This is what the viewer hands the bundle; nothing a manifest \
        doesn't declare can be asked for.";

    type Input = ArtifactDataGetInput;
    type Output = ArtifactData;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactDataGetInput,
    ) -> Result<ArtifactData, OpError> {
        let id = input.artifact_id.id();
        let viewer = call.account_id();
        let manages = holds(call, Perm::ArtifactsResponses).await?;
        let takes_part = holds(call, Perm::ArtifactsUse).await?;
        let tx = call.tx().await?;
        let (current, retention, archived) = sqlx::query_as::<_, (i32, String, bool)>(
            "SELECT revision, retention, archived_at IS NOT NULL FROM artifacts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))?;
        let revision = input.revision.unwrap_or(current);
        let Some((manifest, approver)) = host::design_manifest(tx, id, revision).await? else {
            return Err(OpError::invalid(
                "revision",
                "This artifact has no such revision. artifact_history lists them.",
            ));
        };
        let mut bindings = Vec::new();
        for binding in &manifest.bindings {
            if input
                .bindings
                .as_ref()
                .is_none_or(|asked| asked.contains(&binding.name))
            {
                bindings.push(host::read_binding(tx, viewer, approver, binding).await?);
            }
        }
        if let Some(asked) = &input.bindings
            && let Some(unknown) = asked.iter().find(|name| {
                !manifest
                    .bindings
                    .iter()
                    .any(|binding| &binding.name == *name)
            })
        {
            return Err(OpError::Invalid {
                field: "bindings".into(),
                message: format!(
                    "This design declares no binding “{unknown}”. A bundle reads only what its \
                     manifest declares."
                )
                .into(),
            });
        }
        let not_collecting = if archived {
            Some("archived")
        } else if retention == "scratch" {
            Some("scratch")
        } else if !takes_part {
            Some("not_allowed")
        } else {
            None
        };
        let collecting = not_collecting.is_none();
        let state = if manifest.state {
            Some(host::state_of(tx, id, viewer).await?)
        } else {
            None
        };
        let polls = host::polls(tx, id, &manifest, viewer, manages, collecting).await?;
        let counts = if manages {
            Some(host::response_counts(tx, id).await?)
        } else {
            None
        };
        Ok(ArtifactData {
            artifact_id: id,
            revision,
            bindings,
            state,
            polls,
            channels: manifest
                .responses
                .iter()
                .map(|channel| ChannelView {
                    channel: channel.channel.clone(),
                    title: channel.title.clone(),
                    count: counts
                        .as_ref()
                        .map(|counts| counts.get(&channel.channel).copied().unwrap_or(0)),
                })
                .collect(),
            collecting,
            not_collecting,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_state_set

pub struct ArtifactStateSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactStateSetInput {
    pub artifact_id: IdRef,
    /// The value's name: up to 100 letters, digits, `_`, `.`, `:` or `-`.
    pub key: String,
    /// Any JSON up to 32 KiB; null forgets the value.
    #[serde(default)]
    pub value: serde_json::Value,
}

impl Targeted for ArtifactStateSetInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactStateSaved {
    pub key: String,
    /// False when the value was forgotten.
    pub kept: bool,
}

impl Operation for ArtifactStateSet {
    const NAME: &'static str = "artifact_state_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // One viewer's own settings in a bundle: nothing a rule should write.
    const AUTOMATION: bool = false;
    const EMITS: &'static [&'static str] = &["artifact.state_changed"];
    const TITLE: &'static str = "Keep an artifact's state for you";
    const DESCRIPTION: &'static str = "Keep one value an artifact holds for you alone (your \
        settings or progress in it), or forget it with null. Only you read it back, with \
        artifact_data_get, and it stays through new designs. The artifact's manifest must \
        say it keeps state.";

    type Input = ArtifactStateSetInput;
    type Output = ArtifactStateSaved;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactStateSetInput,
    ) -> Result<ArtifactStateSaved, OpError> {
        let id = input.artifact_id.id();
        let viewer = call.account_id();
        if !host::valid_state_key(&input.key) {
            return Err(OpError::invalid(
                "key",
                "A key is up to 100 letters, digits, '_', '.', ':' or '-'.",
            ));
        }
        if input.value.to_string().len() > host::MAX_STATE_BYTES {
            return Err(OpError::invalid(
                "value",
                "A value is at most 32 KiB of JSON.",
            ));
        }
        let tx = call.tx().await?;
        let (current, archived, space_id) = sqlx::query_as::<_, (i32, bool, Uuid)>(
            "SELECT revision, archived_at IS NOT NULL, space_id FROM artifacts WHERE id = $1 \
             FOR SHARE",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or(OpError::not_found("That artifact"))?;
        if archived {
            return Err(AppError::Conflict(
                "artifact_archived",
                "This artifact is archived, so it keeps nothing new.",
            )
            .into());
        }
        let keeps = host::design_manifest(tx, id, current)
            .await?
            .is_some_and(|(manifest, _)| manifest.state);
        if !keeps {
            return Err(OpError::invalid(
                "key",
                "This artifact's manifest doesn't say it keeps state (state: true).",
            ));
        }
        let kept = !input.value.is_null();
        host::set_state(tx, id, viewer, &input.key, Some(&input.value)).await?;
        // Only the viewer's own tabs hear it, and only that it changed.
        emit_to(
            tx,
            &catalog::ARTIFACT_STATE_CHANGED,
            space_id,
            id,
            viewer,
            json!({ "artifactId": id }),
        )
        .await?;
        Ok(ArtifactStateSaved {
            key: input.key,
            kept,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_response_send, artifact_response_list

/// The artifact's design `revision` when the artifact is collecting; why
/// not, otherwise.
async fn collecting_design(
    call: &mut OpCall<'_>,
    artifact_id: Uuid,
    revision: Option<i32>,
) -> Result<(i32, Uuid, Manifest), OpError> {
    let tx = call.tx().await?;
    // Shared with a move or an archive, which take the row for update: a
    // response never lands in a space it wasn't sent to.
    let (current, retention, archived, space_id) = sqlx::query_as::<_, (i32, String, bool, Uuid)>(
        "SELECT revision, retention, archived_at IS NOT NULL, space_id \
             FROM artifacts WHERE id = $1 FOR SHARE",
    )
    .bind(artifact_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That artifact"))?;
    if let Some(error) = host::not_collecting(&retention, archived) {
        return Err(error.into());
    }
    // What is on screen must be the current design: an older one may ask
    // for things the current one no longer collects.
    let revision = revision.unwrap_or(current);
    if revision != current {
        return Err(OpError::Conflict {
            reason: ConflictReason::Version {
                current_version: i64::from(current),
            },
            message: format!(
                "This artifact has a newer design (revision {current}). Open it again and \
                 send from that one."
            )
            .into(),
            current: Some(json!({ "revision": current })),
        });
    }
    let manifest = host::design_manifest(tx, artifact_id, current)
        .await?
        .map(|(manifest, _)| manifest)
        .unwrap_or_default();
    Ok((current, space_id, manifest))
}

pub struct ArtifactResponseSend;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactResponseSendInput {
    pub artifact_id: IdRef,
    /// The design on screen. Left out, the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
    /// A channel the design's manifest declares.
    pub channel: String,
    /// The response: any JSON up to 16 KiB.
    pub payload: serde_json::Value,
}

impl Targeted for ArtifactResponseSendInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactResponseSent {
    #[schemars(with = "String")]
    pub response_id: Uuid,
    pub channel: String,
}

impl Operation for ArtifactResponseSend {
    const NAME: &'static str = "artifact_response_send";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsUse);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Send a response to an artifact";
    const DESCRIPTION: &'static str = "Send one response on a channel an artifact's manifest \
        declares, as yourself. Responses are only ever added, never changed, and are read \
        by those who may read responses (artifact_response_list). The artifact must be kept \
        (not scratch) and not archived.";
    const EMITS: &'static [&'static str] = &["artifact.response_received"];

    type Input = ArtifactResponseSendInput;
    type Output = ArtifactResponseSent;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactResponseSendInput,
    ) -> Result<ArtifactResponseSent, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        if input.payload.is_null() {
            return Err(OpError::invalid(
                "payload",
                "Send something: payload can't be null.",
            ));
        }
        if input.payload.to_string().len() > host::MAX_RESPONSE_BYTES {
            return Err(OpError::invalid(
                "payload",
                "A response is at most 16 KiB of JSON.",
            ));
        }
        let (revision, space_id, manifest) = collecting_design(call, id, input.revision).await?;
        if !manifest
            .responses
            .iter()
            .any(|channel| channel.channel == input.channel)
        {
            return Err(OpError::invalid(
                "channel",
                "This design declares no such response channel.",
            ));
        }
        let response_id = host::respond(
            call.tx().await?,
            id,
            revision,
            &input.channel,
            actor,
            &input.payload,
        )
        .await?;
        // The event says a response came and on which channel; what it
        // says stays in its row.
        emit(
            call,
            &catalog::ARTIFACT_RESPONSE_RECEIVED,
            space_id,
            id,
            json!({ "artifactId": id, "responseId": response_id, "channel": input.channel }),
        )
        .await?;
        call.audit_target("artifact", id, json!({ "responseId": response_id }));
        Ok(ArtifactResponseSent {
            response_id,
            channel: input.channel,
        })
    }
}

pub struct ArtifactResponseList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactResponseListInput {
    pub artifact_id: IdRef,
    /// Only this channel's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Only those in this state: waiting (no decision yet), approved or
    /// declined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// Only responses after this one (a responseId), to read on from where
    /// a list ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<IdRef>,
    /// At most this many, oldest first (1 to 500). Left out, 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

impl Targeted for ArtifactResponseListInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactResponses {
    pub responses: Vec<ResponseView>,
    /// How many responses each channel holds in all.
    pub counts: std::collections::BTreeMap<String, i64>,
    /// How many still wait for a decision (artifact_response_review).
    pub waiting: i64,
}

impl Operation for ArtifactResponseList {
    const NAME: &'static str = "artifact_response_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsResponses);
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List an artifact's responses";
    const DESCRIPTION: &'static str = "List what people sent to an artifact, oldest first: \
        who sent it, when, on which channel and from which design, and whether someone \
        approved or declined it (artifact_response_review). review narrows the list to \
        waiting, approved or declined. Pass the last responseId as after to read on.";

    type Input = ArtifactResponseListInput;
    type Output = ArtifactResponses;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactResponseListInput,
    ) -> Result<ArtifactResponses, OpError> {
        let id = input.artifact_id.id();
        if let Some(review) = input.review.as_deref()
            && !host::REVIEWS.contains(&review)
        {
            return Err(OpError::invalid(
                "review",
                "review is waiting, approved or declined.",
            ));
        }
        let tx = call.tx().await?;
        Ok(ArtifactResponses {
            responses: host::responses(
                tx,
                id,
                input.channel.as_deref(),
                input.review.as_deref(),
                input.after.map(IdRef::id),
                input.limit.unwrap_or(100),
            )
            .await?,
            counts: host::response_counts(tx, id).await?,
            waiting: host::responses_waiting(tx, id).await?,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_response_review

pub struct ArtifactResponseReview;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactResponseReviewInput {
    pub artifact_id: IdRef,
    /// The response (artifact_response_list).
    pub response_id: IdRef,
    /// approved, declined, or waiting to take a decision back.
    pub decision: String,
}

impl Targeted for ArtifactResponseReviewInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactResponseReviewed {
    /// The response as it now reads.
    pub response: ResponseView,
    /// False when it was in that state already.
    pub changed: bool,
    /// How many of the artifact's responses still wait for a decision.
    pub waiting: i64,
}

impl Operation for ArtifactResponseReview {
    const NAME: &'static str = "artifact_response_review";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsResponses);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // A review is one account's own decision; a rule doesn't make one. A
    // rule waits for it instead (the response_reviewed trigger).
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Approve or decline a response to an artifact";
    const DESCRIPTION: &'static str = "Record your decision about one response an artifact \
        collected: approved, declined, or waiting to take a decision back. What was sent \
        is never changed; the response says who decided and when. Anything that should \
        happen only for a reviewed response (an automation that writes somewhere else) \
        waits for approved. Needs the role that reads the artifact's responses.";
    const EMITS: &'static [&'static str] = &["artifact.response_reviewed"];

    type Input = ArtifactResponseReviewInput;
    type Output = ArtifactResponseReviewed;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactResponseReviewInput,
    ) -> Result<ArtifactResponseReviewed, OpError> {
        let id = input.artifact_id.id();
        let response_id = input.response_id.id();
        let actor = call.account_id();
        let decision = match input.decision.as_str() {
            "approved" | "declined" => Some(input.decision.as_str()),
            "waiting" => None,
            _ => {
                return Err(OpError::invalid(
                    "decision",
                    "decision is approved, declined or waiting.",
                ));
            }
        };
        let tx = call.tx().await?;
        // Shared with a move, which takes the row for update: the event
        // names the space the artifact is in when the decision lands.
        let space_id =
            sqlx::query_scalar::<_, Uuid>("SELECT space_id FROM artifacts WHERE id = $1 FOR SHARE")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(AppError::from)?
                .ok_or(OpError::not_found("That artifact"))?;
        let (response, changed) = host::review(tx, id, response_id, decision, actor)
            .await?
            .ok_or(OpError::not_found("That response"))?;
        let waiting = host::responses_waiting(tx, id).await?;
        if changed {
            // Which response, on which channel and what was decided; what
            // the response says stays in its row.
            emit(
                call,
                &catalog::ARTIFACT_RESPONSE_REVIEWED,
                space_id,
                id,
                json!({
                    "artifactId": id,
                    "responseId": response_id,
                    "channel": response.channel,
                    "decision": input.decision,
                }),
            )
            .await?;
        }
        call.audit_target(
            "artifact",
            id,
            json!({ "responseId": response_id, "decision": input.decision }),
        );
        Ok(ArtifactResponseReviewed {
            response,
            changed,
            waiting,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_vote_set

pub struct ArtifactVoteSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactVoteSetInput {
    pub artifact_id: IdRef,
    /// The design on screen. Left out, the current one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i32>,
    /// A poll the design's manifest declares.
    pub poll: String,
    /// One of the poll's choices.
    pub choice: String,
}

impl Targeted for ArtifactVoteSetInput {
    fn target(&self) -> Target {
        Target::thing("artifact", self.artifact_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactVoted {
    /// cast, changed, or same when it was your choice already.
    pub outcome: &'static str,
    /// The poll as you see it now.
    pub poll: PollView,
}

impl Operation for ArtifactVoteSet {
    const NAME: &'static str = "artifact_vote_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = Some(Perm::ArtifactsUse);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // A vote is one account's own choice; a rule doesn't cast one.
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Vote in an artifact's poll";
    const DESCRIPTION: &'static str = "Cast your one vote in a poll an artifact's manifest \
        declares. Each account has one vote in each poll, however often it calls; a vote \
        can be changed only where the poll says so. The answer is the poll as you now see \
        it: your choice, and the tally where the poll shows it to you. Nobody is shown who \
        picked what. The artifact must be kept (not scratch) and not archived.";
    const EMITS: &'static [&'static str] = &["artifact.votes_changed"];

    type Input = ArtifactVoteSetInput;
    type Output = ArtifactVoted;

    async fn run(
        call: &mut OpCall<'_>,
        input: ArtifactVoteSetInput,
    ) -> Result<ArtifactVoted, OpError> {
        let id = input.artifact_id.id();
        let actor = call.account_id();
        let manages = holds(call, Perm::ArtifactsResponses).await?;
        let (_, space_id, manifest) = collecting_design(call, id, input.revision).await?;
        let Some(poll) = manifest.polls.iter().find(|poll| poll.id == input.poll) else {
            return Err(OpError::invalid(
                "poll",
                "This design declares no such poll.",
            ));
        };
        if !poll.choices.contains(&input.choice) {
            return Err(OpError::Invalid {
                field: "choice".into(),
                message: format!("Pick one of: {}.", poll.choices.join(", ")).into(),
            });
        }
        let voted = host::vote(call.tx().await?, id, poll, &input.choice, actor).await?;
        if voted != host::Voted::Same {
            emit(
                call,
                &catalog::ARTIFACT_VOTES_CHANGED,
                space_id,
                id,
                json!({ "artifactId": id, "poll": poll.id }),
            )
            .await?;
        }
        let seen = host::polls(call.tx().await?, id, &manifest, actor, manages, true)
            .await?
            .into_iter()
            .find(|seen| seen.id == input.poll)
            .ok_or(OpError::Unavailable)?;
        Ok(ArtifactVoted {
            outcome: match voted {
                host::Voted::Cast => "cast",
                host::Voted::Changed => "changed",
                host::Voted::Same => "same",
            },
            poll: seen,
        })
    }
}

// ---------------------------------------------------------------------------
// artifact_template_list

pub struct ArtifactTemplateList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactTemplateListInput {}

impl Targeted for ArtifactTemplateListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactTemplates {
    pub templates: Vec<TemplateInfo>,
    /// The looks a template's `brand` input can start from. Every template
    /// takes `brand`; its schema is in each template's inputs.
    pub brand_packs: Vec<super::brand::PackInfo>,
    /// The host interface a bundle can use, for anyone writing their own.
    pub host_interface: HostInterface,
}

/// What a bundle's script can ask the viewer for.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ArtifactHostInterface")]
pub struct HostInterface {
    pub version: u32,
    /// The script a bundle loads, by a path relative to its entry file.
    pub script: &'static str,
    /// How to use it.
    pub usage: &'static str,
}

impl Operation for ArtifactTemplateList {
    const NAME: &'static str = "artifact_template_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "artifacts";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List artifact templates";
    const DESCRIPTION: &'static str = "List the built-in artifact templates (a poll, a form, \
        a what-if over a sheet's numbers, options to compare, a blank page), each with the \
        schema of its inputs, a note on filling it and an example that works as sent; the \
        looks its brand input can start from (a name, a logo, colours, a font); and how a \
        bundle of your own uses the host interface. Make one with artifact_create and \
        template.";

    type Input = ArtifactTemplateListInput;
    type Output = ArtifactTemplates;

    async fn run(
        _call: &mut OpCall<'_>,
        _input: ArtifactTemplateListInput,
    ) -> Result<ArtifactTemplates, OpError> {
        Ok(ArtifactTemplates {
            templates: templates::list(),
            brand_packs: super::brand::packs(),
            host_interface: HostInterface {
                version: super::manifest::INTERFACE,
                script: super::content::SDK_PATH,
                usage: HOST_USAGE,
            },
        })
    }
}

const HOST_USAGE: &str = "Load <script src=\"_aw/host.js\"></script> before your own script, \
    then use window.workspace: await workspace.ready() gives { interface, title, revision, \
    theme, tokens, bindings, channels, polls, state, collecting }; workspace.read(name) reads \
    a binding the manifest declares ({ state, rows, truncated, sourceTitle, sourceRange }); \
    workspace.state.get(key) and workspace.state.set(key, value) keep a value for this \
    viewer alone (manifest state: true); workspace.respond(channel, payload) sends one \
    response on a declared channel; workspace.vote(poll, choice) casts this viewer's one \
    vote and workspace.polls() reads the polls as they see them; workspace.open(name) shows \
    a binding's source in the workspace; workspace.resize(height) asks for a taller frame; \
    workspace.on('theme' | 'data', fn) hears changes. The frame has no network, no forms \
    and no pop-ups: everything a bundle needs is in its files or comes through these calls.";
