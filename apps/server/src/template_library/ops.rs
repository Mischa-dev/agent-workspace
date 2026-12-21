//! `thing_template_list`, `thing_template_save` and `thing_from_template`.
//!
//! What a template copy takes, by kind (the copy functions say it in full):
//!
//! | Kind | Kept | Left with the original |
//! |---|---|---|
//! | Page | Its text and the pictures the text shows. | Other files, an embed of something outside the space the copy goes to, comments, suggestions, history. |
//! | Sheet | Tabs, cells with their formulas and formats, rules, named ranges, charts and shared views. | Comments, proposals, history, people's own views. |
//! | Whiteboard | The drawing: every shape, frame and note, and the images shown. | A card of something outside the space the copy goes to, comments, votes, the timer, history. |
//! | Artifact | The current design: its files, and the polls and response channels it declares. | Responses, votes, viewers' state, history, the repository and commit it shows, and a binding whose source is outside the space the copy goes to. |

use std::borrow::Cow;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    access::sharing::ThingKind,
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
    spaces::{
        SpaceKind,
        moving::{Audience, audience_of, may_put_in},
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<TemplateList>();
    registry.add::<ThingTemplateSave>();
    registry.add::<ThingFromTemplate>();
}

/// The most templates one listing answers.
const MAX_LISTED: i64 = 500;

/// What making a thing of this kind takes where it goes.
pub(crate) const fn makes(kind: ThingKind) -> Perm {
    match kind {
        ThingKind::Page => Perm::PagesEdit,
        ThingKind::Sheet => Perm::SheetsEdit,
        ThingKind::Whiteboard => Perm::WhiteboardsEdit,
        ThingKind::Artifact => Perm::ArtifactsEdit,
    }
}

/// What seeing a thing of this kind takes where it is, beyond reading the
/// space.
const fn sees(kind: ThingKind) -> Option<Perm> {
    match kind {
        ThingKind::Page => Some(Perm::PagesSee),
        _ => None,
    }
}

/// The longest title a thing of this kind takes.
const fn longest_title(kind: ThingKind) -> usize {
    match kind {
        ThingKind::Sheet => crate::sheets::MAX_NAME_CHARACTERS,
        _ => 200,
    }
}

const fn noun(kind: ThingKind) -> &'static str {
    match kind {
        ThingKind::Page => "page",
        ThingKind::Sheet => "sheet",
        ThingKind::Whiteboard => "whiteboard",
        ThingKind::Artifact => "artifact",
    }
}

const KINDS: [ThingKind; 4] = [
    ThingKind::Page,
    ThingKind::Sheet,
    ThingKind::Whiteboard,
    ThingKind::Artifact,
];

/// Which library a template is in.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "TemplateLibrary")]
pub enum Library {
    /// It ships with the server.
    BuiltIn,
    /// The workspace's own space: everyone in the workspace.
    Workspace,
    /// A project's or a team's space: whoever reads that space.
    Space,
    /// Your own space: only you.
    Personal,
}

impl Library {
    const fn of(kind: SpaceKind) -> Self {
        match kind {
            SpaceKind::Workspace => Self::Workspace,
            SpaceKind::Personal => Self::Personal,
            SpaceKind::Project | SpaceKind::Team => Self::Space,
        }
    }
}

/// Whether the caller sees things of `kind` in `space`: its module is on
/// there for them and their role there may see that kind. The caller reads
/// the space, or the answer is no.
pub(crate) async fn sees_in(
    call: &mut OpCall<'_>,
    space: Uuid,
    kind: ThingKind,
) -> Result<bool, OpError> {
    let caller = call.ctx.caller.clone();
    let account = call.account_id();
    let tx = call.tx().await?;
    let on = crate::modules::state::for_project(tx, space, account)
        .await?
        .is_some_and(|modules| modules.contains(kind.module()));
    if !on {
        return Ok(false);
    }
    let need = crate::access::Need::maybe(sees(kind));
    Ok(
        crate::access::check(tx, &caller, need, crate::access::Target::Space(space))
            .await
            .map_err(|error| OpError::logged("access", &error))?
            .is_ok(),
    )
}

/// Why the caller can't make a thing of `kind` in `space`, when they
/// can't: the module is off there, or their role doesn't make that kind.
async fn cannot_make(
    call: &mut OpCall<'_>,
    space: Uuid,
    kind: ThingKind,
) -> Result<Option<String>, OpError> {
    let caller = call.ctx.caller.clone();
    let account = call.account_id();
    let tx = call.tx().await?;
    let on = crate::modules::state::for_project(tx, space, account)
        .await?
        .is_some_and(|modules| modules.contains(kind.module()));
    if !on {
        let name = crate::modules::manifest::core()
            .iter()
            .find(|manifest| manifest.id == kind.module())
            .map_or(kind.module(), |manifest| manifest.name.as_str());
        return Ok(Some(format!("{name} is turned off in this space.")));
    }
    let need = crate::access::Need::permission(makes(kind)).writes();
    let may = crate::access::check(tx, &caller, need, crate::access::Target::Space(space))
        .await
        .map_err(|error| OpError::logged("access", &error))?
        .is_ok();
    Ok((!may).then(|| format!("Your role in this space doesn't make {}s.", noun(kind))))
}

fn one_line(kind: ThingKind, title: &str) -> Result<String, OpError> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let most = longest_title(kind);
    if title.is_empty() || title.chars().count() > most || title.chars().any(char::is_control) {
        return Err(OpError::Invalid {
            field: Cow::Borrowed("title"),
            message: Cow::Owned(format!(
                "Give it a title of 1 to {most} characters, on one line."
            )),
        });
    }
    Ok(title)
}

fn cut(title: &str, most: usize) -> String {
    title
        .chars()
        .take(most)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

// ---------------------------------------------------------------------------
// thing_template_list

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateListInput {
    /// The space a template would be used in: its id, link or key, or "me"
    /// for your own space. Its library, the workspace's and your own are
    /// listed, with the built-in ones.
    pub space_id: IdRef,
    /// Only templates of this kind: `page`, `sheet`, `whiteboard` or
    /// `artifact`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ThingKind>,
    /// Only templates whose title or summary holds these words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

impl Targeted for TemplateListInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

/// One template, and how to start from it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateEntry {
    pub kind: ThingKind,
    /// The template thing's id, or a built-in template's name. Pass it as
    /// templateId.
    pub id: String,
    pub title: String,
    /// What it is for, or how it starts. Empty when it says nothing.
    pub summary: String,
    pub library: Library,
    /// The space it lives in. Left out for a built-in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_name: Option<String>,
    /// The template's version now. What is made from it records this, and
    /// stays as made when the template changes later.
    pub version: i64,
    /// When it last changed. Left out for a built-in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// The module its kind needs on where it is used.
    pub module: String,
    /// Whether you can start from it in the space asked about.
    pub usable: bool,
    /// Why not, when you can't: the module is off there, or your role there
    /// doesn't make that kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// The operation that starts from it: thing_from_template, or
    /// artifact_create with `template: {key, inputs}` for a built-in
    /// artifact template, whose inputs this entry describes.
    pub start_with: String,
    /// For a built-in artifact template: the JSON Schema of the inputs it
    /// is filled with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateListOutput {
    /// Built-in ones first, then by title.
    pub templates: Vec<TemplateEntry>,
    /// The libraries a template can be saved to from here, where you may
    /// make at least one kind: this space's, the workspace's and your own.
    pub libraries: Vec<LibraryPlace>,
}

/// A space that is a library, as `thing_template_save` takes it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "TemplateLibraryPlace")]
pub struct LibraryPlace {
    pub library: Library,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    pub space_name: String,
    /// The kinds you can save a template of there.
    pub kinds: Vec<ThingKind>,
}

#[derive(sqlx::FromRow)]
struct TemplateRow {
    kind: String,
    id: Uuid,
    title: String,
    summary: String,
    version: i64,
    updated_at: String,
    space_id: Uuid,
}

const TEMPLATES: &str = r#"
    SELECT template.kind, template.id, template.title, template.summary, template.version,
           template.updated_at::text AS updated_at, template.space_id
    FROM (
        SELECT 'page' AS kind, page.id, page.title,
               left(regexp_replace(page.body, '\s+', ' ', 'g'), 240) AS summary,
               page.version, page.updated_at, page.project_id AS space_id
        FROM project_pages page
        WHERE page.is_template AND page.archived_at IS NULL AND page.memory_for_kind IS NULL
        UNION ALL
        SELECT 'sheet', sheet.id, sheet.name, sheet.description, sheet.revision,
               sheet.updated_at, sheet.project_id
        FROM sheets sheet
        WHERE sheet.is_template AND sheet.archived_at IS NULL
        UNION ALL
        SELECT 'whiteboard', board.id, board.title, '', board.version, board.updated_at,
               board.project_id
        FROM whiteboards board
        WHERE board.is_template AND board.deleted_at IS NULL
        UNION ALL
        SELECT 'artifact', artifact.id, artifact.title, COALESCE(artifact.summary, ''),
               artifact.revision::bigint, artifact.updated_at, artifact.space_id
        FROM artifacts artifact
        WHERE artifact.is_template AND artifact.archived_at IS NULL
    ) template
    WHERE template.space_id = ANY($1) AND doc_open_to(template.id, $2)
    ORDER BY lower(template.title), template.id
    LIMIT $3
"#;

/// The spaces whose libraries a call about `here` reaches, each once: the
/// space itself, the workspace's own space and the caller's own space,
/// with its name and kind. Only the ones the caller reads.
async fn libraries_of(
    call: &mut OpCall<'_>,
    here: Uuid,
) -> Result<Vec<(Uuid, String, SpaceKind)>, OpError> {
    let workspace = call.ctx.workspace_id;
    let account = call.account_id();
    let tx = call.tx().await?;
    let own = crate::spaces::personal::existing(tx, workspace, account).await?;
    let rows = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT space.id, space.name, space.kind FROM projects space \
         WHERE space.organization_id = $1 AND space.archived_at IS NULL \
           AND (space.id = $2 OR space.id = $3 OR space.kind = $4) \
           AND space_readable_by(space.id, $5)",
    )
    .bind(workspace)
    .bind(here)
    .bind(own)
    .bind(SpaceKind::Workspace.stored())
    .bind(account)
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let mut spaces = rows
        .into_iter()
        .filter_map(|(id, name, kind)| Some((id, name, SpaceKind::from_stored(&kind)?)))
        .collect::<Vec<_>>();
    // This space first, then the workspace's, then the caller's own.
    spaces.sort_by_key(|(id, _, kind)| {
        (
            *id != here,
            *kind != SpaceKind::Workspace,
            *kind != SpaceKind::Personal,
        )
    });
    Ok(spaces)
}

pub struct TemplateList;

impl Operation for TemplateList {
    const NAME: &'static str = "thing_template_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    // Reading the space asked about; each library is read as the caller.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List templates";
    const DESCRIPTION: &'static str = "The templates you can start a page, sheet, whiteboard \
        or artifact from in a space (spaceId; \"me\" is your own space): the built-in ones, \
        this space's library, the workspace's and your own. Each says its kind, the library \
        it is in, its version, whether you can use it there (usable, and whyNot when not: \
        its module is off there or your role doesn't make that kind) and the operation that \
        starts from it (startWith). A built-in artifact template carries the JSON Schema of \
        its inputs, to fill with artifact_create. Start from any other with \
        thing_from_template; save something as a template with thing_template_save into one \
        of the libraries listed.";

    type Input = TemplateListInput;
    type Output = TemplateListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: TemplateListInput,
    ) -> Result<TemplateListOutput, OpError> {
        let here = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let account = call.account_id();
        let wanted = |kind: ThingKind| input.kind.is_none_or(|only| only == kind);
        let words = input
            .query
            .as_deref()
            .map(|query| {
                query
                    .split_whitespace()
                    .map(str::to_lowercase)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let matches = |title: &str, summary: &str| {
            let text = format!("{title} {summary}").to_lowercase();
            words.iter().all(|word| text.contains(word))
        };

        // What the caller can make here decides `usable`.
        let mut refusal: Vec<(ThingKind, Option<String>)> = Vec::new();
        for kind in KINDS {
            refusal.push((kind, cannot_make(call, here, kind).await?));
        }
        let why_not = |kind: ThingKind| {
            refusal
                .iter()
                .find(|(of, _)| *of == kind)
                .and_then(|(_, why)| why.clone())
        };
        let module_on = |kind: ThingKind| {
            !why_not(kind).is_some_and(|why| why.ends_with("is turned off in this space."))
        };

        let mut templates = Vec::new();
        let built_in = |kind: ThingKind,
                        id: String,
                        title: String,
                        summary: String,
                        version: i64,
                        inputs: Option<serde_json::Value>| {
            let why = why_not(kind);
            TemplateEntry {
                kind,
                id,
                title,
                summary,
                library: Library::BuiltIn,
                space_id: None,
                space_name: None,
                version,
                updated_at: None,
                module: kind.module().to_owned(),
                usable: why.is_none(),
                why_not: why,
                start_with: if inputs.is_some() {
                    "artifact_create"
                } else {
                    ThingFromTemplate::NAME
                }
                .to_owned(),
                inputs,
            }
        };
        // A built-in template of a kind this space doesn't have is left out.
        if wanted(ThingKind::Page) && module_on(ThingKind::Page) {
            for template in crate::memory::templates::built_ins() {
                templates.push(built_in(
                    ThingKind::Page,
                    template.id,
                    template.title,
                    template.excerpt,
                    1,
                    None,
                ));
            }
        }
        if wanted(ThingKind::Whiteboard) && module_on(ThingKind::Whiteboard) {
            for template in crate::whiteboards::templates::built_ins() {
                templates.push(built_in(
                    ThingKind::Whiteboard,
                    template.id,
                    template.title,
                    String::new(),
                    1,
                    None,
                ));
            }
        }
        if wanted(ThingKind::Artifact) && module_on(ThingKind::Artifact) {
            for template in crate::artifacts::templates::list() {
                templates.push(built_in(
                    ThingKind::Artifact,
                    template.key.to_owned(),
                    template.title.to_owned(),
                    template.description.to_owned(),
                    i64::from(template.version),
                    Some(template.inputs),
                ));
            }
        }
        templates.retain(|entry| matches(&entry.title, &entry.summary));

        let spaces = libraries_of(call, here).await?;
        let mut seen: Vec<(Uuid, ThingKind)> = Vec::new();
        let mut places = Vec::new();
        for (space, name, kind) in &spaces {
            let mut makes_here = Vec::new();
            for of in KINDS {
                if sees_in(call, *space, of).await? {
                    seen.push((*space, of));
                }
                let can = if *space == here {
                    why_not(of).is_none()
                } else {
                    cannot_make(call, *space, of).await?.is_none()
                };
                if can {
                    makes_here.push(of);
                }
            }
            if !makes_here.is_empty() {
                places.push(LibraryPlace {
                    library: Library::of(*kind),
                    space_id: *space,
                    space_name: name.clone(),
                    kinds: makes_here,
                });
            }
        }
        let ids = spaces.iter().map(|(id, ..)| *id).collect::<Vec<_>>();
        let tx = call.tx().await?;
        let rows = sqlx::query_as::<_, TemplateRow>(TEMPLATES)
            .bind(&ids)
            .bind(account)
            .bind(MAX_LISTED)
            .fetch_all(&mut **tx)
            .await
            .map_err(AppError::from)?;
        for row in rows {
            let Some(kind) = ThingKind::from_key(&row.kind) else {
                continue;
            };
            if !wanted(kind)
                || !seen.contains(&(row.space_id, kind))
                || !matches(&row.title, &row.summary)
            {
                continue;
            }
            let Some((_, space_name, space_kind)) =
                spaces.iter().find(|(id, ..)| *id == row.space_id)
            else {
                continue;
            };
            let why = why_not(kind);
            templates.push(TemplateEntry {
                kind,
                id: row.id.to_string(),
                title: row.title,
                summary: row.summary,
                library: Library::of(*space_kind),
                space_id: Some(row.space_id),
                space_name: Some(space_name.clone()),
                version: row.version,
                updated_at: Some(row.updated_at),
                module: kind.module().to_owned(),
                usable: why.is_none(),
                why_not: why,
                start_with: ThingFromTemplate::NAME.to_owned(),
                inputs: None,
            });
        }
        Ok(TemplateListOutput {
            templates,
            libraries: places,
        })
    }
}

// ---------------------------------------------------------------------------
// The copies

/// What a template copy left with the original, said so nobody has to
/// guess what travelled.
#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "TemplateLeftOut")]
pub struct LeftOut {
    /// Embeds (in a page) or cards (on a whiteboard) of things outside the
    /// space the copy went to: taken out of the copy.
    pub outside_things: i64,
    /// Files of a page that its text doesn't show as a picture.
    pub files: i64,
    /// An artifact's bindings whose source is outside the space the copy
    /// went to, by name: the copy asks for them and gets nothing until
    /// someone binds a source there (artifact_update).
    pub bindings: Vec<String>,
}

/// Copies `source` of `kind` into `to` as a template takes it, titled
/// `title`. The caller has checked the copier reads the source and may
/// make that kind in `to`.
async fn copy(
    call: &mut OpCall<'_>,
    kind: ThingKind,
    source: Uuid,
    to: Uuid,
    title: &str,
    as_template: bool,
) -> Result<(Uuid, String, LeftOut), OpError> {
    let by = call.account_id();
    match kind {
        ThingKind::Page => {
            let writer = crate::memory::Writer::from(call.ctx);
            let tx = call.tx().await?;
            crate::memory::lock_page_trees(tx, &[to]).await?;
            crate::docs::lock_tree(tx, to).await?;
            let (copy, title, left) = crate::memory::page_copy::copy_structure(
                tx,
                writer,
                source,
                to,
                title,
                as_template,
            )
            .await?;
            let left = LeftOut {
                outside_things: i64::try_from(left.embeds).unwrap_or(i64::MAX),
                files: left.files,
                bindings: Vec::new(),
            };
            Ok((copy, title, left))
        }
        ThingKind::Sheet => {
            let tx = call.tx().await?;
            crate::docs::lock_tree(tx, to).await?;
            let take = crate::sheets::copying::Take::Whole;
            let (copy, title) =
                crate::sheets::copying::copy(tx, source, to, by, title, take).await?;
            crate::sheets::copying::set_template(tx, copy, as_template).await?;
            Ok((copy, title, LeftOut::default()))
        }
        ThingKind::Whiteboard => {
            let caller = crate::mcp::whiteboard_commands::caller_of(call.ctx);
            let tx = call.tx().await?;
            crate::docs::lock_tree(tx, to).await?;
            let (copy, cards) =
                crate::whiteboards::copy_structure(tx, &caller, source, to, title, as_template)
                    .await?;
            let left = LeftOut {
                outside_things: cards,
                ..LeftOut::default()
            };
            Ok((copy, title.to_owned(), left))
        }
        ThingKind::Artifact => {
            let (copy, bindings) = crate::artifacts::ops::copy_structure(
                call,
                source,
                to,
                title.to_owned(),
                as_template,
            )
            .await?;
            let left = LeftOut {
                bindings,
                ..LeftOut::default()
            };
            Ok((copy, title.to_owned(), left))
        }
    }
}

/// Tells the tree of `space` that a document joined it.
pub(crate) async fn joined(
    call: &mut OpCall<'_>,
    kind: ThingKind,
    copy: Uuid,
    space: Uuid,
) -> Result<(), OpError> {
    if kind == ThingKind::Artifact {
        return Ok(());
    }
    let workspace = call.ctx.workspace_id;
    let by = call.account_id();
    let event = crate::events::NewEvent::thing(
        &crate::events::catalog::DOC_TREE_CHANGED,
        space,
        kind.key(),
        copy,
    )
    .workspace(workspace)
    .actor(by);
    crate::events::emit(call.tx().await?, event).await?;
    Ok(())
}

const EMITS: &[&str] = &[
    "doc.tree_changed",
    "page.updated",
    "sheet.updated",
    "whiteboard.updated",
    "file.attached",
    "artifact.created",
    "link.created",
];

// ---------------------------------------------------------------------------
// thing_template_save

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThingTemplateSaveInput {
    /// What kind of thing: `page`, `sheet`, `whiteboard` or `artifact`.
    pub kind: ThingKind,
    /// The thing to make a template from: its id or a link to it. It stays
    /// as it is.
    pub id: IdRef,
    /// The library the template goes in, as a space: its id, link or key,
    /// or "me" for your own. Left out, the space the thing is in.
    /// thing_template_list names the libraries you can save to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_space_id: Option<IdRef>,
    /// The template's title. Left out, the thing's title with "template".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Targeted for ThingTemplateSaveInput {
    fn target(&self) -> Target {
        Target::thing(self.kind.key(), self.id.id())
    }
}

/// The template, and who can use it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSaved {
    /// The template's id: pass it to thing_from_template as templateId.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: ThingKind,
    pub title: String,
    pub library: Library,
    /// The space the template is in.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// Who can open what is in that space, and so use the template.
    pub audience: Audience,
    /// What was made a template of, which stays as it was.
    #[schemars(with = "String")]
    pub copied_from_id: Uuid,
    pub left_out: LeftOut,
}

/// The thing a template is saved from, as the caller sees it: its space
/// and title. A template is not saved from a template.
pub(crate) async fn source_of(
    call: &mut OpCall<'_>,
    kind: ThingKind,
    id: Uuid,
) -> Result<(Uuid, String), OpError> {
    let gone = || OpError::not_found("That");
    let account = call.account_id();
    let found = match kind {
        ThingKind::Artifact => {
            let tx = call.tx().await?;
            sqlx::query_as::<_, (Uuid, String)>(
                "SELECT space_id, title FROM artifacts \
                 WHERE id = $1 AND archived_at IS NULL AND NOT is_template",
            )
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?
        }
        _ => {
            let tx = call.tx().await?;
            crate::docs::find(tx, id, account)
                .await?
                .filter(|found| found.kind.key() == kind.key())
                .map(|found| (found.space_id, found.title))
        }
    };
    let (space, title) = found.ok_or_else(gone)?;
    if !sees_in(call, space, kind).await? {
        return Err(gone());
    }
    Ok((space, title))
}

pub struct ThingTemplateSave;

impl Operation for ThingTemplateSave {
    const NAME: &'static str = "thing_template_save";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Reading the original; making that kind of thing where the template
    // goes is checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Save as a template";
    const DESCRIPTION: &'static str = "Make a template from a page, sheet, whiteboard or \
        artifact: a copy that keeps its structure, for new ones to start from \
        (thing_from_template). A page keeps its text and the pictures it shows; a sheet its \
        tabs, formulas, formats, rules, named ranges and charts; a whiteboard its drawing \
        and frames; an artifact its current design. Comments, history, votes, responses, \
        other people's access, a page's other files, and embeds, cards and bindings of things \
        outside the space the template goes to stay with the original (leftOut says what). \
        The template goes in a library (toSpaceId): the same space when left out, the \
        workspace's own space for everyone, or \"me\" for yourself. Whoever reads that space \
        can use it. The original isn't changed. Needs a role that makes that kind of thing \
        where the template goes.";
    const EMITS: &'static [&'static str] = EMITS;

    type Input = ThingTemplateSaveInput;
    type Output = TemplateSaved;

    async fn run(
        call: &mut OpCall<'_>,
        input: ThingTemplateSaveInput,
    ) -> Result<TemplateSaved, OpError> {
        let kind = input.kind;
        let id = input.id.id();
        let (here, original) = source_of(call, kind, id).await?;
        let to = input.to_space_id.map_or(here, |to| to.id());
        may_put_in(call, to, makes(kind), kind.module(), Self::NAME).await?;
        let title = match input.title.as_deref() {
            Some(title) => one_line(kind, title)?,
            None => format!(
                "{} template",
                cut(&original, longest_title(kind) - " template".len() - 6)
            ),
        };
        let (copy, title, left_out) = copy(call, kind, id, to, &title, true).await?;
        // What was kept from the caller while this waited isn't copied
        // into a library.
        source_of(call, kind, id).await?;
        let tx = call.tx().await?;
        let audience = audience_of(tx, to).await?;
        call.audit_target(
            kind.key(),
            copy,
            json!({ "templateOf": id, "toSpaceId": to }),
        );
        Ok(TemplateSaved {
            id: copy,
            kind,
            title,
            library: Library::of(audience.space_kind),
            space_id: to,
            audience,
            copied_from_id: id,
            left_out,
        })
    }
}

// ---------------------------------------------------------------------------
// thing_from_template

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThingFromTemplateInput {
    /// What kind of thing the template makes: `page`, `sheet`, `whiteboard`
    /// or `artifact`.
    pub kind: ThingKind,
    /// The template: its id or a link to it, or a built-in page or
    /// whiteboard template's name, as thing_template_list gives it.
    pub template_id: String,
    /// The space the new thing goes in: its id, link or key, or "me" for
    /// your own space.
    pub to_space_id: IdRef,
    /// The new thing's title. Left out, the template's own. A page or
    /// sheet title already taken there is numbered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Targeted for ThingFromTemplateInput {
    fn target(&self) -> Target {
        Target::Space(self.to_space_id.id())
    }
}

/// What was made, and who can open it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MadeFromTemplate {
    /// The new thing's id.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: ThingKind,
    pub title: String,
    /// The space it is in.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// Who can open what is in that space.
    pub audience: Audience,
    /// The template it was made from: a thing's id or a built-in's name.
    pub template_id: String,
    /// The template's version it was made from. It stays as made when the
    /// template changes.
    pub template_version: i64,
    pub left_out: LeftOut,
}

/// The id a reference names: an id, or the id at the end of a link.
fn id_in(reference: &str) -> Option<Uuid> {
    if reference.len() > 2048 {
        return None;
    }
    reference
        .trim()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|segment| segment.split(['?', '#']).next())
        .and_then(|segment| segment.parse().ok())
}

/// The locks a copy into `to` takes on that space's tree, taken before the
/// template's row is held: a copy takes them in that order, and so does
/// whoever renames or moves a template.
async fn hold_destination(call: &mut OpCall<'_>, kind: ThingKind, to: Uuid) -> Result<(), OpError> {
    let tx = call.tx().await?;
    match kind {
        ThingKind::Page => {
            crate::memory::lock_page_trees(tx, &[to]).await?;
            crate::docs::lock_tree(tx, to).await?;
        }
        ThingKind::Sheet | ThingKind::Whiteboard => crate::docs::lock_tree(tx, to).await?,
        _ => {}
    }
    Ok(())
}

/// A saved template the caller can use: its space, title and version. One
/// they can't see, of another kind, or no template at all isn't found.
///
/// Its row is held until the call ends, so the version read here is the
/// version of the structure the copy then reads: someone saving the
/// template at the same moment waits, and whichever of the two went first,
/// what is made records the version it holds. It is held as the copy will
/// hold it (a sheet's copy takes its source for update, the others read
/// it), so two calls starting from one template never each wait for the
/// other to let go; `hold_destination` goes first for the same reason.
async fn template_of(
    call: &mut OpCall<'_>,
    kind: ThingKind,
    id: Uuid,
) -> Result<(Uuid, String, i64), OpError> {
    let gone = || OpError::not_found("That template");
    let account = call.account_id();
    let sql = match kind {
        ThingKind::Page => {
            "SELECT project_id, title, version FROM project_pages \
             WHERE id = $1 AND is_template AND archived_at IS NULL AND memory_for_kind IS NULL \
               AND doc_open_to(id, $2) FOR SHARE"
        }
        ThingKind::Sheet => {
            "SELECT project_id, name, revision FROM sheets \
             WHERE id = $1 AND is_template AND archived_at IS NULL AND doc_open_to(id, $2) FOR UPDATE"
        }
        ThingKind::Whiteboard => {
            "SELECT project_id, title, version FROM whiteboards \
             WHERE id = $1 AND is_template AND deleted_at IS NULL AND doc_open_to(id, $2) FOR SHARE"
        }
        ThingKind::Artifact => {
            "SELECT space_id, title, revision::bigint FROM artifacts \
             WHERE id = $1 AND is_template AND archived_at IS NULL AND doc_open_to(id, $2) FOR SHARE"
        }
    };
    let tx = call.tx().await?;
    let (space, title, version) = sqlx::query_as::<_, (Uuid, String, i64)>(sql)
        .bind(id)
        .bind(account)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or_else(gone)?;
    if !sees_in(call, space, kind).await? {
        return Err(gone());
    }
    Ok((space, title, version))
}

pub struct ThingFromTemplate;

impl Operation for ThingFromTemplate {
    const NAME: &'static str = "thing_from_template";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Reading the template; making that kind of thing where the new one
    // goes is checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Start from a template";
    const DESCRIPTION: &'static str = "Make a new page, sheet, whiteboard or artifact from a \
        template (thing_template_list has them) in a space (toSpaceId; \"me\" is your own space). \
        The new one holds the template's structure: a page's text and pictures with \
        {{date}}, {{author}} and {{project}} filled in, a sheet's tabs, formulas, formats \
        and charts, a whiteboard's drawing and frames, an artifact's design. Embeds, cards \
        and bindings of things outside the space it goes to are left out (leftOut says \
        what): bind sources of your own with artifact_update. It records the template and \
        the version it was made from, and stays as made when the template changes. For a \
        built-in artifact template use artifact_create with template: {key, inputs}. A \
        template grants nothing: needs a role that makes that kind of thing where it goes.";
    const EMITS: &'static [&'static str] = EMITS;

    type Input = ThingFromTemplateInput;
    type Output = MadeFromTemplate;

    async fn run(
        call: &mut OpCall<'_>,
        input: ThingFromTemplateInput,
    ) -> Result<MadeFromTemplate, OpError> {
        let kind = input.kind;
        let to = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let reference = input.template_id.trim().to_owned();
        may_put_in(call, to, makes(kind), kind.module(), Self::NAME).await?;
        let wanted = match input.title.as_deref() {
            Some(title) => Some(one_line(kind, title)?),
            None => None,
        };
        let by = call.account_id();

        // A built-in page or whiteboard template is filled by its own maker.
        let built_in = match kind {
            ThingKind::Page if crate::memory::templates::is_built_in(&reference) => {
                let writer = crate::memory::Writer::from(call.ctx);
                let tx = call.tx().await?;
                crate::memory::lock_page_trees(tx, &[to]).await?;
                crate::docs::lock_tree(tx, to).await?;
                // A title someone chose is numbered when the space has it
                // already, as a saved template's is: starting from a
                // template never fails over a name.
                let title = match wanted.as_deref() {
                    Some(title) => Some(crate::memory::free_page_title(tx, to, title).await?),
                    None => None,
                };
                let page = crate::memory::PageInput {
                    title,
                    from_template_id: Some(reference.clone()),
                    ..crate::memory::PageInput::default()
                };
                Some(crate::memory::create_page(tx, writer, to, &page).await?)
            }
            ThingKind::Whiteboard if crate::whiteboards::templates::is_built_in(&reference) => {
                let caller = crate::mcp::whiteboard_commands::caller_of(call.ctx);
                let tx = call.tx().await?;
                crate::docs::lock_tree(tx, to).await?;
                Some(
                    crate::whiteboards::templates::create_from(
                        tx,
                        &caller,
                        &reference,
                        crate::whiteboards::Placement::Project(to),
                        wanted.as_deref(),
                    )
                    .await
                    .map_err(crate::mcp::whiteboard_commands::edit_error)?,
                )
            }
            ThingKind::Artifact
                if crate::artifacts::templates::list()
                    .iter()
                    .any(|template| template.key == reference) =>
            {
                return Err(OpError::Invalid {
                    field: Cow::Borrowed("templateId"),
                    message: Cow::Owned(format!(
                        "“{reference}” is a built-in artifact template that is filled with \
                         inputs. Use artifact_create with template: {{key: \"{reference}\", \
                         inputs}}; thing_template_list gives the inputs' schema."
                    )),
                });
            }
            _ => None,
        };
        if let Some(made) = built_in {
            joined(call, kind, made, to).await?;
            let tx = call.tx().await?;
            let title = title_of(tx, kind, made).await?;
            let audience = audience_of(tx, to).await?;
            call.audit_target(kind.key(), made, json!({ "fromTemplate": reference }));
            return Ok(MadeFromTemplate {
                id: made,
                kind,
                title,
                space_id: to,
                audience,
                template_id: reference,
                template_version: 1,
                left_out: LeftOut::default(),
            });
        }

        let gone = || OpError::not_found("That template");
        let template = id_in(&reference).ok_or_else(gone)?;
        hold_destination(call, kind, to).await?;
        let (_, original, version) = template_of(call, kind, template).await?;
        let title = match wanted {
            Some(title) => title,
            // A page template's own title has its blanks filled in, as its
            // text has: "Notes {{date}}" starts a page named for today.
            None if kind == ThingKind::Page => {
                let tx = call.tx().await?;
                let filled = crate::memory::templates::filled_in(tx, by, to, &original, "").await?;
                cut(&filled.title, longest_title(kind))
            }
            None => original,
        };
        let (made, title, left_out) = copy(call, kind, template, to, &title, false).await?;
        // What was closed to the caller while this waited isn't used.
        template_of(call, kind, template).await?;
        let tx = call.tx().await?;
        // Where it came from, and at which version. An end the registry
        // doesn't hold (yet) leaves the new thing without the note.
        if let Ok(true) =
            crate::links::put_explicit(tx, made, template, "made_from", Some(by)).await?
        {
            sqlx::query(
                "UPDATE links SET parts = ARRAY[$3] \
                 WHERE from_thing_id = $1 AND to_thing_id = $2 AND kind = 'made_from' \
                   AND origin = 'explicit'",
            )
            .bind(made)
            .bind(template)
            .bind(format!("version:{version}"))
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        joined(call, kind, made, to).await?;
        let tx = call.tx().await?;
        let audience = audience_of(tx, to).await?;
        call.audit_target(
            kind.key(),
            made,
            json!({ "fromTemplate": template, "templateVersion": version }),
        );
        Ok(MadeFromTemplate {
            id: made,
            kind,
            title,
            space_id: to,
            audience,
            template_id: template.to_string(),
            template_version: version,
            left_out,
        })
    }
}

/// A thing's title as it was just made.
async fn title_of(
    connection: &mut sqlx::PgConnection,
    kind: ThingKind,
    id: Uuid,
) -> Result<String, OpError> {
    let sql = match kind {
        ThingKind::Page => "SELECT title FROM project_pages WHERE id = $1",
        ThingKind::Sheet => "SELECT name FROM sheets WHERE id = $1",
        ThingKind::Whiteboard => "SELECT title FROM whiteboards WHERE id = $1",
        ThingKind::Artifact => "SELECT title FROM artifacts WHERE id = $1",
    };
    Ok(sqlx::query_scalar::<_, String>(sql)
        .bind(id)
        .fetch_one(&mut *connection)
        .await
        .map_err(AppError::from)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_an_id_or_a_link_ending_in_one() {
        let id = "018f3b1c-7a2e-7c11-9d55-2f7b6a1e0c02";
        assert_eq!(id_in(id).map(|id| id.to_string()).as_deref(), Some(id));
        let link = format!("https://example.test/s/abc/sheets/{id}?tab=1");
        assert_eq!(id_in(&link).map(|id| id.to_string()).as_deref(), Some(id));
        assert_eq!(id_in("retrospective"), None);
    }

    #[test]
    fn a_title_is_one_line_within_its_kind() {
        assert_eq!(
            one_line(ThingKind::Page, "  Plan \n two ").ok().as_deref(),
            Some("Plan two")
        );
        assert!(one_line(ThingKind::Sheet, &"x".repeat(81)).is_err());
        assert!(one_line(ThingKind::Page, "   ").is_err());
    }
}
