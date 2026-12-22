//! The Docs tree's operations: `doc_list`, `doc_folder_create`,
//! `doc_folder_update`, `doc_move`, `doc_access_get` and `doc_access_set`.
//! They work the same on every kind of document; making and opening one
//! stays with its own kind's tools.

use std::{borrow::Cow, collections::HashSet};

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{DocEntry, DocKind, Found, MAX_FOLDER_DEPTH, RecentDoc, upkeep};
use crate::spaces::moving::Audience;
use crate::{
    access::{self, Need, Target as AccessTarget},
    error::AppError,
    ops::{
        DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<DocList>()
        .add::<DocRecentList>()
        .add::<DocFolderCreate>()
        .add::<DocFolderUpdate>()
        .add::<DocMove>()
        .add::<DocDuplicate>()
        .add::<DocAccessGet>()
        .add::<DocAccessSet>()
        .add::<DocUpkeepGet>()
        .add::<DocUpkeepSet>()
        .add::<DocSettingsSet>();
}

const MAX_TITLE: usize = 200;
/// The most people one thing names.
const MAX_PEOPLE: usize = 200;

fn invalid(field: &'static str, message: impl Into<Cow<'static, str>>) -> OpError {
    OpError::Invalid {
        field: Cow::Borrowed(field),
        message: message.into(),
    }
}

/// Whether the caller's role holds `permission` in the call's space.
async fn holds(call: &mut OpCall<'_>, permission: Perm) -> Result<bool, OpError> {
    let space = call.ctx.space_id.ok_or(OpError::Unavailable)?;
    let caller = call.ctx.caller.clone();
    let tx = call.tx().await?;
    Ok(access::check(
        tx,
        &caller,
        Need::permission(permission),
        AccessTarget::Space(space),
    )
    .await?
    .is_ok())
}

/// Whether the caller may change things of `kind` here: a document by its
/// kind's edit permission, a folder by any of them.
async fn edits(call: &mut OpCall<'_>, kind: DocKind) -> Result<bool, OpError> {
    match kind.edit() {
        Some(permission) => holds(call, permission).await,
        None => {
            for kind in DocKind::DOCUMENTS {
                if let Some(permission) = kind.edit()
                    && holds(call, permission).await?
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

async fn need_edit(call: &mut OpCall<'_>, kind: DocKind) -> Result<(), OpError> {
    if edits(call, kind).await? {
        return Ok(());
    }
    Err(OpError::Denied {
        reason: DenyReason::Role {
            permission: kind.edit().unwrap_or(Perm::PagesEdit),
        },
        message: Cow::Borrowed(match kind {
            DocKind::Folder => {
                "Folders need a role that can edit some kind of document in this space."
            }
            _ => "That needs a role that can edit this kind of document here.",
        }),
    })
}

/// The kinds of document the caller sees in the call's space: the kind's
/// module on there, and its own permission to see it where it has one.
async fn kinds_seen(call: &mut OpCall<'_>) -> Result<Vec<DocKind>, OpError> {
    let space = call.ctx.space_id.ok_or(OpError::Unavailable)?;
    let account = call.account_id();
    let tx = call.tx().await?;
    let modules = crate::modules::state::for_project(tx, space, account).await?;
    let mut kinds = vec![DocKind::Folder];
    for kind in DocKind::DOCUMENTS {
        let on = kind
            .module()
            .is_some_and(|module| modules.is_some_and(|modules| modules.contains(module)));
        if !on {
            continue;
        }
        if match kind.see() {
            Some(permission) => holds(call, permission).await?,
            None => true,
        } {
            kinds.push(kind);
        }
    }
    Ok(kinds)
}

fn title_of(value: &str) -> Result<String, OpError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > MAX_TITLE || value.chars().any(char::is_control)
    {
        return Err(invalid(
            "title",
            format!("Give the folder a name of 1 to {MAX_TITLE} characters, on one line."),
        ));
    }
    Ok(value.to_owned())
}

/// The document or folder the call names, as the caller sees it.
async fn found(call: &mut OpCall<'_>, id: Uuid) -> Result<Found, OpError> {
    let viewer = call.account_id();
    let space = call.ctx.space_id;
    let tx = call.tx().await?;
    super::find(tx, id, viewer)
        .await?
        .filter(|found| Some(found.space_id) == space)
        .ok_or(OpError::not_found("That document or folder"))
}

const GUIDE_STAYS_OPEN: &str = "The guide is in there, and everyone here reads it. Make another \
    page the guide, or move it out, first.";

/// Whether `id` is the space's guide or holds it, however deep.
async fn holds_guide(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar(
        r#"
        WITH RECURSIVE down(id, depth) AS (
            SELECT $1::uuid, 0
            UNION ALL
            SELECT place.thing_id, down.depth + 1
            FROM doc_places place JOIN down ON place.parent_id = down.id
            WHERE down.depth < 64
        )
        SELECT EXISTS (
            SELECT 1 FROM project_pages page JOIN down ON down.id = page.id
            WHERE page.is_guide AND page.archived_at IS NULL)
        "#,
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?)
}

/// `id` read again once the call holds the tree: still there, still in
/// `space`, and still open to `viewer`, whatever happened while it waited.
async fn still(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    viewer: Uuid,
    space: Uuid,
) -> Result<Found, OpError> {
    super::find(tx, id, viewer)
        .await?
        .filter(|found| found.space_id == space)
        .ok_or(OpError::not_found("That document or folder"))
}

/// The folder `id` of the call's space, as the caller sees it.
async fn folder(call: &mut OpCall<'_>, field: &'static str, id: Uuid) -> Result<Found, OpError> {
    let viewer = call.account_id();
    let space = call.ctx.space_id;
    let tx = call.tx().await?;
    super::find(tx, id, viewer)
        .await?
        .filter(|found| found.kind == DocKind::Folder && Some(found.space_id) == space)
        .ok_or_else(|| invalid(field, "That isn't a folder of this space you can see."))
}

/// `doc.tree_changed`, heard by the space (ids only), in the change's
/// transaction.
async fn tree_changed(call: &mut OpCall<'_>, kind: DocKind, id: Uuid) -> Result<(), OpError> {
    let workspace_id = call.ctx.workspace_id;
    let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
    let by = call.account_id();
    let event = crate::events::NewEvent::thing(
        &crate::events::catalog::DOC_TREE_CHANGED,
        space_id,
        kind.key(),
        id,
    )
    .workspace(workspace_id)
    .actor(by);
    let tx = call.tx().await?;
    crate::events::emit(tx, event).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// doc_list

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocListInput {
    /// The space (a project): its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// List what is in this folder. Left out, the top of the tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<IdRef>,
    /// Also list everything inside the folders below, the whole way down.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deep: bool,
}

impl Targeted for DocListInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocListView {
    /// Folders first, then documents by title. parentId says what each one
    /// is inside.
    pub entries: Vec<DocEntry>,
    /// The kinds you may move, file and restrict here (`folder` among them
    /// when you may make folders).
    pub can_edit: Vec<DocKind>,
    /// The untouched reports archived by themselves in the last 30 days, up
    /// to 50.
    pub put_away: Vec<upkeep::PutAway>,
    /// After how many days an untouched report is archived by itself; none
    /// keeps them for good (doc_settings_set).
    pub reports_kept_days: Option<i32>,
}

pub struct DocList;

impl Operation for DocList {
    const NAME: &'static str = "doc_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List a space's documents";
    const DESCRIPTION: &'static str = "The Docs tree of a space: its folders and the pages, \
        sheets, whiteboards, collections and dashboards in them, as you may see them. Lists the \
        top of the tree, or one folder (folderId); deep: true lists everything below as well. \
        Each entry has its kind, its title and what it is inside (parentId); restricted means \
        only named people see it, and outOfDate says why one may no longer be right (doc_upkeep_set \
        says it still is). Open one with its kind's own tool (page_get, sheet_get, \
        whiteboard_get, collection_get, dashboard_get), file it with doc_move, and make a new \
        one with its kind's create tool, then doc_move to put it in a folder.";

    type Input = DocListInput;
    type Output = DocListView;

    async fn run(call: &mut OpCall<'_>, input: DocListInput) -> Result<DocListView, OpError> {
        let space = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let viewer = call.account_id();
        let kinds = kinds_seen(call).await?;
        let mut can_edit = Vec::new();
        for kind in &kinds {
            if edits(call, *kind).await? {
                can_edit.push(*kind);
            }
        }
        let tx = call.tx().await?;
        let all = super::entries(tx, space, viewer, &kinds).await?;
        let under = input.folder_id.map(IdRef::id);
        if let Some(under) = under
            && !all
                .iter()
                .any(|entry| entry.id == under && entry.kind == DocKind::Folder)
        {
            return Err(OpError::not_found("That folder"));
        }
        let entries = match (under, input.deep) {
            (None, true) => all,
            (under, false) => all
                .into_iter()
                .filter(|entry| entry.parent_id == under)
                .collect(),
            (Some(under), true) => {
                let mut inside = HashSet::from([under]);
                // Parents may list after their children, so sweep until
                // nothing more joins.
                loop {
                    let before = inside.len();
                    for entry in &all {
                        if entry
                            .parent_id
                            .is_some_and(|parent| inside.contains(&parent))
                        {
                            inside.insert(entry.id);
                        }
                    }
                    if inside.len() == before {
                        break;
                    }
                }
                all.into_iter()
                    .filter(|entry| entry.id != under && inside.contains(&entry.id))
                    .collect()
            }
        };
        let tx = call.tx().await?;
        Ok(DocListView {
            entries,
            can_edit,
            put_away: upkeep::put_away_lately(tx, space, viewer).await?,
            reports_kept_days: upkeep::reports_kept_days(tx, space).await?,
        })
    }
}

// ---------------------------------------------------------------------------
// doc_recent_list

const MAX_RECENT: u32 = 200;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocRecentListInput {
    /// Only this space (a project): its id, link or key. Left out, every
    /// space you are in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// Only these kinds: page, sheet, whiteboard, collection, dashboard.
    /// Left out, all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<DocKind>>,
    /// Only documents with these words in their title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// How many, 60 by default and 200 at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl Targeted for DocRecentListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocRecentListView {
    /// Newest change first.
    pub docs: Vec<RecentDoc>,
}

pub struct DocRecentList;

impl Operation for DocRecentList {
    const NAME: &'static str = "doc_recent_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const SPANS_WORKSPACES: bool = true;
    // Its transaction sees every workspace the caller is in; the query
    // keeps to the ones the call reaches.
    const ACROSS_WORKSPACES: bool = true;
    const TITLE: &'static str = "List recent documents";
    const DESCRIPTION: &'static str = "The pages, sheets, whiteboards, collections and \
        dashboards of every space you are in, the latest change first, with the space each one \
        is in and who changed it last. Narrow to one space (spaceId), by kinds or by words in the \
        title (query). For one space's folders and everything in them, use doc_list.";

    type Input = DocRecentListInput;
    type Output = DocRecentListView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocRecentListInput,
    ) -> Result<DocRecentListView, OpError> {
        let caller = call.ctx.caller.clone();
        let workspace_id = call.ctx.workspace_id;
        let words = input
            .query
            .as_deref()
            .map(str::trim)
            .filter(|words| !words.is_empty())
            .map(str::to_owned);
        if words
            .as_deref()
            .is_some_and(|words| words.chars().count() > MAX_TITLE)
        {
            return Err(invalid(
                "query",
                format!("Search for {MAX_TITLE} characters at most."),
            ));
        }
        let limit = input.limit.unwrap_or(60).clamp(1, MAX_RECENT);
        let only = input.space_id.map(IdRef::id);
        let tx = call.tx().await?;
        let workspaces = if workspace_id.is_nil() {
            access::workspaces(&mut *tx, &caller)
                .await
                .map_err(|error| OpError::logged(Self::NAME, &error))?
        } else {
            vec![workspace_id]
        };
        let mut places = Vec::new();
        for kind in DocKind::DOCUMENTS {
            if input
                .kinds
                .as_ref()
                .is_some_and(|only| !only.contains(&kind))
            {
                continue;
            }
            // A kind with no permission of its own is seen by whoever
            // sees the space.
            let need = kind.see().unwrap_or(Perm::ProjectsView);
            let filter = access::sql_filter(&caller, need, "space.id", 3);
            let sql = format!(
                "SELECT space.id FROM projects space \
                 WHERE space.organization_id = ANY($1) AND space.archived_at IS NULL \
                   AND ($2::uuid IS NULL OR space.id = $2) AND {}",
                filter.sql
            );
            let mut query = sqlx::query_scalar::<_, Uuid>(&sql)
                .bind(&workspaces)
                .bind(caller.confined_space)
                .bind(filter.account_id)
                .bind(filter.connection_id)
                .bind(filter.permission);
            if let Some(limited) = &filter.limited_to {
                query = query.bind(limited);
            }
            let mut spaces = query.fetch_all(&mut **tx).await.map_err(AppError::from)?;
            if let Some(only) = only {
                spaces.retain(|space| *space == only);
            }
            let modules =
                crate::modules::state::ProjectModules::load(tx, caller.account_id, &spaces).await?;
            if let Some(module) = kind.module() {
                places.push((kind, modules.with(&spaces, module)));
            }
        }
        let docs = super::recent(
            tx,
            caller.account_id,
            &places,
            words.as_deref(),
            i64::from(limit),
        )
        .await?;
        Ok(DocRecentListView { docs })
    }
}

// ---------------------------------------------------------------------------
// doc_folder_create

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocFolderCreateInput {
    /// The space (a project): its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// The folder's name.
    pub title: String,
    /// Make it inside this folder. Left out, at the top of the tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_folder_id: Option<IdRef>,
}

impl Targeted for DocFolderCreateInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocPlaced {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: DocKind,
    pub title: String,
    /// The folder it is in now. Left out at the top of the tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub parent_id: Option<Uuid>,
}

pub struct DocFolderCreate;

impl Operation for DocFolderCreate {
    const NAME: &'static str = "doc_folder_create";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Make a folder";
    const DESCRIPTION: &'static str = "Make a folder in a space's Docs tree, at the top or \
        inside another folder (parentFolderId). A folder holds any kind of document and other \
        folders. Put things in it with doc_move, and say who sees it with doc_access_set. Needs \
        a role that can edit some kind of document there.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed"];

    type Input = DocFolderCreateInput;
    type Output = DocPlaced;

    async fn run(call: &mut OpCall<'_>, input: DocFolderCreateInput) -> Result<DocPlaced, OpError> {
        let workspace_id = call.ctx.workspace_id;
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let by = call.account_id();
        need_edit(call, DocKind::Folder).await?;
        let title = title_of(&input.title)?;
        let parent = match input.parent_folder_id {
            Some(parent) => Some(folder(call, "parentFolderId", parent.id()).await?.id),
            None => None,
        };
        let tx = call.tx().await?;
        super::lock_tree(tx, space_id).await?;
        if let Some(parent) = parent
            && still(tx, parent, by, space_id).await?.kind != DocKind::Folder
        {
            return Err(invalid(
                "parentFolderId",
                "That isn't a folder of this space you can see.",
            ));
        }
        if let Some(parent) = parent
            && super::folders_above(tx, parent).await?.len() >= MAX_FOLDER_DEPTH
        {
            return Err(invalid(
                "parentFolderId",
                format!("Folders go {MAX_FOLDER_DEPTH} deep at most. Make it higher up."),
            ));
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO doc_folders (id, workspace_id, space_id, title, \
                 created_by_account_id, updated_by_account_id) \
             VALUES ($1, $2, $3, $4, $5, $5)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(space_id)
        .bind(&title)
        .bind(by)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let made = Found {
            id,
            kind: DocKind::Folder,
            workspace_id,
            space_id,
            title,
            parent_id: parent,
            restricted_here: false,
        };
        if parent.is_some() {
            super::place(tx, &made, parent).await?;
        }
        call.audit_target("folder", id, json!({ "parent": parent }));
        tree_changed(call, DocKind::Folder, id).await?;
        Ok(DocPlaced {
            id,
            kind: DocKind::Folder,
            title: made.title,
            parent_id: parent,
        })
    }
}

// ---------------------------------------------------------------------------
// doc_folder_update

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocFolderUpdateInput {
    /// The folder: its id.
    pub folder_id: IdRef,
    /// A new name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// true removes the folder. It has to be empty: move what it holds
    /// somewhere else first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
}

impl Targeted for DocFolderUpdateInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.folder_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocFolderUpdated {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: String,
    /// The folder is gone.
    pub removed: bool,
}

pub struct DocFolderUpdate;

impl Operation for DocFolderUpdate {
    const NAME: &'static str = "doc_folder_update";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Rename or remove a folder";
    const DESCRIPTION: &'static str = "Rename a folder of the Docs tree (title), or remove it \
        (remove: true). Only an empty folder is removed, so nothing is lost with it: move what \
        it holds out with doc_move first. Needs a role that can edit some kind of document \
        there.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed"];

    type Input = DocFolderUpdateInput;
    type Output = DocFolderUpdated;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocFolderUpdateInput,
    ) -> Result<DocFolderUpdated, OpError> {
        let id = input.folder_id.id();
        let by = call.account_id();
        let viewer = by;
        let current = found(call, id).await?;
        if current.kind != DocKind::Folder {
            return Err(invalid(
                "folderId",
                "That is a document, not a folder. Rename it with its own kind's tool.",
            ));
        }
        need_edit(call, DocKind::Folder).await?;
        if input.title.is_none() && !input.remove {
            return Err(invalid("title", "Pass a new title, or remove: true."));
        }
        let title = match input.title.as_deref() {
            Some(title) => title_of(title)?,
            None => current.title.clone(),
        };
        let tx = call.tx().await?;
        super::lock_tree(tx, current.space_id).await?;
        // Read again now that the tree is this call's: where the folder
        // sits and who it is kept to may have changed while this waited.
        let current = still(tx, id, viewer, current.space_id).await?;
        if input.remove {
            let holds_something = super::entries(
                tx,
                current.space_id,
                viewer,
                &[DocKind::Folder]
                    .into_iter()
                    .chain(DocKind::DOCUMENTS)
                    .collect::<Vec<_>>(),
            )
            .await?
            .iter()
            .any(|entry| entry.parent_id == Some(id));
            if holds_something {
                return Err(invalid(
                    "remove",
                    "The folder still holds something. Move what is in it somewhere else first.",
                ));
            }
            // What the caller doesn't see in it (kept to other people, or
            // archived) goes up to where the folder was, never left filed
            // under a folder that is gone. What restricts each stays on it;
            // what the folder itself kept to chosen people would be opened
            // by that, so such a folder is opened on purpose first.
            if current.restricted_here {
                let covers = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM doc_places WHERE parent_id = $1)",
                )
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if covers {
                    return Err(invalid(
                        "remove",
                        "This folder is kept to chosen people and still covers something \
                         archived or kept from you. Open it to everyone first, then remove it.",
                    ));
                }
            }
            sqlx::query(
                "UPDATE doc_places SET parent_id = $2, updated_at = now() WHERE parent_id = $1",
            )
            .bind(id)
            .bind(current.parent_id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        sqlx::query(
            "UPDATE doc_folders SET title = $2, updated_by_account_id = $3, updated_at = now(), \
                 version = version + 1, archived_at = CASE WHEN $4 THEN now() END \
             WHERE id = $1",
        )
        .bind(id)
        .bind(&title)
        .bind(by)
        .bind(input.remove)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        call.audit_target("folder", id, json!({ "removed": input.remove }));
        tree_changed(call, DocKind::Folder, id).await?;
        Ok(DocFolderUpdated {
            id,
            title,
            removed: input.remove,
        })
    }
}

// ---------------------------------------------------------------------------
// doc_move

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocMoveInput {
    /// What to move: the id of a page, sheet, whiteboard, collection,
    /// dashboard or folder, or a link to it.
    pub id: IdRef,
    /// The folder it goes into. Left out, the top of the tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<IdRef>,
    /// Move it to another space of the workspace: its id, link or key, or
    /// "me" for your own space. A page, sheet or whiteboard can move;
    /// folderId is then a folder there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_space_id: Option<IdRef>,
}

/// Where a moved document is now, and who could open it before and can now
/// when it changed space.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocMoved {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: DocKind,
    pub title: String,
    /// The space it is in now.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// The folder it is in now. Left out at the top of the tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub parent_id: Option<Uuid>,
    /// After a move to another space: who could open what is in the space
    /// it left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience_before: Option<Audience>,
    /// After a move to another space: who can open what is in the space it
    /// is in now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audience: Option<Audience>,
    /// Before the move it was kept to chosen people (itself or its folder).
    pub was_restricted: bool,
    /// It is kept to chosen people now (itself or the folder it went into).
    pub restricted: bool,
    /// After a move to another space: how many links to it stopped
    /// working. Who may hold a link is decided again where it is now.
    pub links_ended: i64,
    /// After a move into someone's own space: how many people it was
    /// shared with or kept to, who can no longer open it.
    pub shares_ended: i64,
}

impl Targeted for DocMoveInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

pub struct DocMove;

impl Operation for DocMove {
    const NAME: &'static str = "doc_move";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PREVIEW: bool = true;
    const TITLE: &'static str = "Move a document or folder";
    const DESCRIPTION: &'static str = "Put a page, sheet, whiteboard, collection, dashboard or \
        folder into a folder of its space's Docs tree (folderId), or at the top (folderId left \
        out). A folder takes everything in it along. Whatever is in a restricted folder is seen \
        only by the people that folder names, so moving something in or out changes who sees \
        it. A page inside another page moves with that page. With toSpaceId a page, sheet or \
        whiteboard moves to another space (\"me\" is your own), such as a draft from your \
        space into a project: it keeps its id, versions and comments, links to it keep \
        working, and who can open it becomes the new space's. The answer says who could \
        before and who can now; preview: true shows that without moving it. Needs a role \
        that can edit that kind of document at both ends.";
    /// `page.updated` is staged by the page's trigger as its space changes;
    /// `sheet.updated` tells a moved sheet's open tabs and both spaces' lists.
    const EMITS: &'static [&'static str] = &["doc.tree_changed", "page.updated", "sheet.updated"];

    type Input = DocMoveInput;
    type Output = DocMoved;

    async fn run(call: &mut OpCall<'_>, input: DocMoveInput) -> Result<DocMoved, OpError> {
        let id = input.id.id();
        let moving = found(call, id).await?;
        need_edit(call, moving.kind).await?;
        if let Some(to_space) = input
            .to_space_id
            .map(|to| to.id())
            .filter(|to| *to != moving.space_id)
        {
            return move_between(call, moving, to_space, input.folder_id.map(|to| to.id())).await;
        }
        let to = match input.folder_id {
            Some(to) => Some(folder(call, "folderId", to.id()).await?.id),
            None => None,
        };
        let by = call.account_id();
        let tx = call.tx().await?;
        super::lock_tree(tx, moving.space_id).await?;
        // Looked at again now that the tree is this call's: what was kept
        // from the caller while this waited isn't moved back into the open.
        still(tx, id, by, moving.space_id).await?;
        if let Some(to) = to {
            if still(tx, to, by, moving.space_id).await?.kind != DocKind::Folder {
                return Err(invalid(
                    "folderId",
                    "That isn't a folder of this space you can see.",
                ));
            }
            let open = sqlx::query_scalar::<_, bool>("SELECT doc_open_to($1, $2)")
                .bind(to)
                .bind(Uuid::nil())
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
            if !open && holds_guide(tx, id).await? {
                return Err(invalid("folderId", GUIDE_STAYS_OPEN));
            }
        }
        if moving.kind == DocKind::Page {
            let inside_page = sqlx::query_scalar::<_, bool>(
                "SELECT parent_page_id IS NOT NULL FROM project_pages WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?
            .unwrap_or(false);
            if inside_page {
                return Err(invalid(
                    "id",
                    "That page is inside another page and moves with it. Take it out first \
                     (page_update with parentPageId: null), then move it.",
                ));
            }
        }
        if let Some(to) = to {
            let above = super::folders_above(tx, to).await?;
            if moving.kind == DocKind::Folder {
                if above.contains(&id) {
                    return Err(invalid(
                        "folderId",
                        "A folder can't go inside itself or a folder it holds.",
                    ));
                }
                if above.len() + super::height(tx, id).await? > MAX_FOLDER_DEPTH {
                    return Err(invalid(
                        "folderId",
                        format!("Folders go {MAX_FOLDER_DEPTH} deep at most. Put it higher up."),
                    ));
                }
            }
        }
        super::place(tx, &moving, to).await?;
        call.audit_target(
            moving.kind.key(),
            id,
            json!({ "from": moving.parent_id, "to": to }),
        );
        tree_changed(call, moving.kind, id).await?;
        // What the people there may see changed: live connections check
        // what they watch again.
        let tx = call.tx().await?;
        access_changed(tx, moving.workspace_id, moving.space_id).await?;
        let restricted = restricted_now(tx, id).await?;
        Ok(DocMoved {
            id,
            kind: moving.kind,
            title: moving.title,
            space_id: moving.space_id,
            parent_id: to,
            audience_before: None,
            audience: None,
            was_restricted: false,
            restricted,
            links_ended: 0,
            shares_ended: 0,
        })
    }
}

/// Whether the Docs rule keeps `id` to chosen people as it stands.
async fn restricted_now(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT NOT doc_open_to($1, NULL)")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )
}

/// `doc_move` to another space: a page, sheet or whiteboard leaves the
/// call's space for `to`, into `folder` there or at the top. The caller
/// already holds edit on its kind where it is; here it needs the same where
/// it goes, with the kind's module on there.
async fn move_between(
    call: &mut OpCall<'_>,
    moving: Found,
    to: Uuid,
    folder: Option<Uuid>,
) -> Result<DocMoved, OpError> {
    let id = moving.id;
    let from = moving.space_id;
    let (permission, module) = match (moving.kind.edit(), moving.kind.module()) {
        (Some(permission), Some(module))
            if matches!(
                moving.kind,
                DocKind::Page | DocKind::Sheet | DocKind::Whiteboard
            ) =>
        {
            (permission, module)
        }
        (None, _) | (_, None) => {
            return Err(invalid(
                "id",
                "A folder stays in its space. Move what is in it, one document at a time.",
            ));
        }
        _ => {
            return Err(invalid(
                "id",
                "Pages, sheets and whiteboards move between spaces. A collection or a dashboard \
                 stays in the space it was made in.",
            ));
        }
    };
    crate::spaces::moving::may_put_in(call, to, permission, module, DocMove::NAME).await?;
    let by = call.account_id();
    let tx = call.tx().await?;
    // Both trees change. Pages' own locks first, as a page move takes them,
    // then each tree's, in one order whoever moves which way.
    crate::memory::lock_page_trees(tx, &[from, to]).await?;
    let mut trees = [from, to];
    trees.sort();
    for tree in trees {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('doc-tree:' || $1::text, 0))")
            .bind(tree)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
    }
    still(tx, id, by, from).await?;
    if let Some(folder) = folder {
        let there = super::find(tx, folder, by)
            .await?
            .is_some_and(|found| found.kind == DocKind::Folder && found.space_id == to);
        if !there {
            return Err(invalid(
                "folderId",
                "That isn't a folder of the space it is going to that you can see.",
            ));
        }
    }
    let was_restricted = restricted_now(tx, id).await?;
    let audience_before = crate::spaces::moving::audience_of(tx, from).await?;
    // What opened it on its own stops with the move: its links, and into
    // someone's own space the people it was shared with or kept to.
    let to_personal = crate::spaces::moving::audience_of(tx, to).await?.private;
    let (links_ended, shares_ended) =
        crate::access::sharing::ending_on_move(tx, id, to_personal).await?;
    match moving.kind {
        // A page ends them itself, for the pages inside it too.
        DocKind::Page => {
            crate::memory::page_move::move_page(call, id, to, None, None).await?;
        }
        DocKind::Sheet => crate::sheets::moving::to_space(tx, id, to, by).await?,
        _ => crate::whiteboards::moving::to_space(tx, id, to, by).await?,
    }
    let tx = call.tx().await?;
    if moving.kind != DocKind::Page {
        crate::access::sharing::end_on_move(tx, id, to, to_personal).await?;
    }
    // Where it sits: the folder asked for, or the top of the new tree. A
    // page's place follows its row; it keeps whether it is restricted.
    sqlx::query(
        "INSERT INTO doc_places (thing_id, thing_kind, workspace_id, space_id, parent_id) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (thing_id) DO UPDATE \
             SET space_id = EXCLUDED.space_id, parent_id = EXCLUDED.parent_id, updated_at = now()",
    )
    .bind(id)
    .bind(moving.kind.key())
    .bind(moving.workspace_id)
    .bind(to)
    .bind(folder)
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let restricted = restricted_now(tx, id).await?;
    let audience = crate::spaces::moving::audience_of(tx, to).await?;
    // Both spaces hear of it (one tree loses it, one gains it), and live
    // connections in both check again what their accounts may watch.
    for space in [from, to] {
        let event = crate::events::NewEvent::thing(
            &crate::events::catalog::DOC_TREE_CHANGED,
            space,
            moving.kind.key(),
            id,
        )
        .workspace(moving.workspace_id)
        .actor(by);
        crate::events::emit(tx, event).await?;
        access_changed(tx, moving.workspace_id, space).await?;
    }
    call.audit_target(
        moving.kind.key(),
        id,
        json!({ "fromSpaceId": from, "toSpaceId": to, "folderId": folder }),
    );
    Ok(DocMoved {
        id,
        kind: moving.kind,
        title: moving.title,
        space_id: to,
        parent_id: folder,
        audience_before: Some(audience_before),
        audience: Some(audience),
        was_restricted,
        restricted,
        links_ended,
        shares_ended,
    })
}

// ---------------------------------------------------------------------------
// doc_duplicate

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocDuplicateInput {
    /// What to copy: the id of a page, sheet or whiteboard, or a link to it.
    pub id: IdRef,
    /// The space the copy goes in: its id, link or key, or "me" for your
    /// own space. Left out, the same space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_space_id: Option<IdRef>,
    /// The folder the copy goes into, in the space it goes to. Left out:
    /// beside the original in the same space, the top of the tree in
    /// another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<IdRef>,
    /// The copy's title. Left out: the original's in another space, "Copy
    /// of …" in the same one. A page or sheet title already taken there is
    /// numbered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Targeted for DocDuplicateInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

/// The copy, and who can open it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocDuplicated {
    /// The copy's id.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: DocKind,
    pub title: String,
    /// The space the copy is in.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// The folder it is in. Left out at the top of the tree.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub parent_id: Option<Uuid>,
    /// What it was copied from, which stays as it was.
    #[schemars(with = "String")]
    pub copied_from_id: Uuid,
    /// Who can open what is in the space the copy is in.
    pub audience: Audience,
    /// The copy is kept to chosen people: it sits in a restricted folder,
    /// or the original was restricted and the copy, made beside it, is
    /// yours alone until you say who else sees it (doc_access_set).
    pub restricted: bool,
}

pub struct DocDuplicate;

impl Operation for DocDuplicate {
    const NAME: &'static str = "doc_duplicate";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Reading the original; making that kind of document where the copy
    // goes is checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PREVIEW: bool = true;
    const TITLE: &'static str = "Copy a document";
    const DESCRIPTION: &'static str = "Copy a page, sheet or whiteboard as it is now into a new \
        one, in the same space or another (toSpaceId; \"me\" is your own space). A page's \
        text and files, a sheet's tabs, cells, formats, rules, named ranges and charts, a \
        board's drawing and images are copied; comments, suggestions, history and links to \
        the original are not, and the original stays where it is. This is how to put a \
        private draft in front of a project while keeping your own, or to take a copy of a \
        shared document to work on alone. Who can open the copy is the space it goes to \
        (the answer says who; preview: true shows that without copying). Needs a role that \
        can edit that kind of document where the copy goes.";
    /// `file.attached` is staged as a page's files get rows on the copy.
    const EMITS: &'static [&'static str] = &[
        "doc.tree_changed",
        "page.updated",
        "sheet.updated",
        "whiteboard.updated",
        "file.attached",
    ];

    type Input = DocDuplicateInput;
    type Output = DocDuplicated;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocDuplicateInput,
    ) -> Result<DocDuplicated, OpError> {
        let id = input.id.id();
        let source = found(call, id).await?;
        let (permission, module) = match (source.kind.edit(), source.kind.module()) {
            (Some(permission), Some(module))
                if matches!(
                    source.kind,
                    DocKind::Page | DocKind::Sheet | DocKind::Whiteboard
                ) =>
            {
                (permission, module)
            }
            (None, _) | (_, None) => {
                return Err(invalid(
                    "id",
                    "A folder isn't copied whole. Copy what is in it, one document at a time.",
                ));
            }
            _ => {
                return Err(invalid(
                    "id",
                    "Pages, sheets and whiteboards can be copied. A collection or a dashboard \
                     can't yet.",
                ));
            }
        };
        // Its kind is one the caller sees here: the module on, and the
        // permission to see it where the kind has one.
        if !kinds_seen(call).await?.contains(&source.kind) {
            return Err(OpError::not_found("That document or folder"));
        }
        let here = source.space_id;
        let to = input.to_space_id.map_or(here, |to| to.id());
        crate::spaces::moving::may_put_in(call, to, permission, module, Self::NAME).await?;
        let wanted = match input.title.as_deref() {
            Some(title) => {
                let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
                let most = match source.kind {
                    DocKind::Sheet => crate::sheets::MAX_NAME_CHARACTERS,
                    _ => MAX_TITLE,
                };
                if title.is_empty()
                    || title.chars().count() > most
                    || title.chars().any(char::is_control)
                {
                    return Err(invalid(
                        "title",
                        format!("Give the copy a title of 1 to {most} characters, on one line."),
                    ));
                }
                title
            }
            None if to == here => {
                let most = match source.kind {
                    DocKind::Sheet => crate::sheets::MAX_NAME_CHARACTERS,
                    _ => MAX_TITLE,
                } - "Copy of ".len()
                    - 6;
                format!(
                    "Copy of {}",
                    source
                        .title
                        .chars()
                        .take(most)
                        .collect::<String>()
                        .trim_end()
                )
            }
            None => source.title.clone(),
        };
        let by = call.account_id();
        let writer = crate::memory::Writer::from(call.ctx);
        let board_caller = crate::mcp::whiteboard_commands::caller_of(call.ctx);
        let tx = call.tx().await?;
        // The tree it goes into is this call's while it is placed; a page
        // takes its space's page lock first, as making a page does.
        if source.kind == DocKind::Page {
            crate::memory::lock_page_trees(tx, &[to]).await?;
        }
        super::lock_tree(tx, to).await?;
        // Read again now: what was kept from the caller while this waited
        // isn't copied into the open.
        let source = still(tx, id, by, here).await?;
        let folder = match input.folder_id {
            Some(folder) => {
                let folder = folder.id();
                let there = super::find(tx, folder, by)
                    .await?
                    .is_some_and(|found| found.kind == DocKind::Folder && found.space_id == to);
                if !there {
                    return Err(invalid(
                        "folderId",
                        "That isn't a folder of the space the copy goes to that you can see.",
                    ));
                }
                Some(folder)
            }
            // Beside the original, so a copy made in a restricted folder
            // stays in it. A page inside a page is copied to the top.
            None if to == here => match source.parent_id {
                Some(parent) => super::find(tx, parent, by)
                    .await?
                    .filter(|found| found.kind == DocKind::Folder)
                    .map(|found| found.id),
                None => None,
            },
            None => None,
        };
        let (copy, title) = match source.kind {
            DocKind::Page => {
                let take = crate::memory::page_copy::Take::Whole;
                crate::memory::page_copy::copy_page(tx, writer, id, to, &wanted, take)
                    .await
                    .map_err(OpError::from)?
            }
            DocKind::Sheet => {
                let take = crate::sheets::copying::Take::Whole;
                crate::sheets::copying::copy(tx, id, to, by, &wanted, take).await?
            }
            _ => {
                let copy =
                    crate::whiteboards::copy_to_space(tx, &board_caller, id, to, &wanted).await?;
                (copy, wanted)
            }
        };
        let placed = Found {
            id: copy,
            kind: source.kind,
            workspace_id: source.workspace_id,
            space_id: to,
            title: title.clone(),
            parent_id: folder,
            restricted_here: false,
        };
        if folder.is_some() {
            super::place(tx, &placed, folder).await?;
        }
        // The original named who sees it: its copy, made in the same space,
        // doesn't open to everyone there by being copied. It starts as the
        // copier's alone.
        if to == here && source.restricted_here {
            sqlx::query(
                "INSERT INTO thing_grants (id, workspace_id, space_id, thing_kind, thing_id, \
                     grantee_account_id, level, granted_by_account_id) \
                 VALUES (gen_random_uuid(), $1, $2, $3, $4, $5, 'see', $5)",
            )
            .bind(source.workspace_id)
            .bind(to)
            .bind(source.kind.key())
            .bind(copy)
            .bind(by)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
            super::restrict(tx, &placed, true).await?;
        }
        let restricted = restricted_now(tx, copy).await?;
        let audience = crate::spaces::moving::audience_of(tx, to).await?;
        let event = crate::events::NewEvent::thing(
            &crate::events::catalog::DOC_TREE_CHANGED,
            to,
            source.kind.key(),
            copy,
        )
        .workspace(source.workspace_id)
        .actor(by);
        crate::events::emit(tx, event).await?;
        call.audit_target(
            source.kind.key(),
            copy,
            json!({ "copiedFrom": id, "toSpaceId": to, "folderId": folder }),
        );
        Ok(DocDuplicated {
            id: copy,
            kind: source.kind,
            title,
            space_id: to,
            parent_id: folder,
            copied_from_id: id,
            audience,
            restricted,
        })
    }
}

/// Stages `account.access_changed` for everyone in the space, as a
/// membership change does for one account.
async fn access_changed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace: Uuid,
    space: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        "SELECT stage_access_changed($1, $2, membership.actor_id) \
         FROM project_memberships membership \
         WHERE membership.project_id = $2 AND membership.enabled",
    )
    .bind(workspace)
    .bind(space)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// doc_access_get, doc_access_set

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocAccessGetInput {
    /// The document or folder: its id or a link to it.
    pub id: IdRef,
}

impl Targeted for DocAccessGetInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

/// Someone a document or folder names.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocPerson {
    #[schemars(with = "String")]
    pub account: Uuid,
    pub display_name: String,
}

/// The restricted thing above that decides who sees this one.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocAbove {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// Its title, when you may see it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocAccessView {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: DocKind,
    /// Restricted on its own: only `people` see it. false means everyone
    /// who sees what it is inside sees it.
    pub restricted: bool,
    /// The people it names. They count while it is restricted.
    pub people: Vec<DocPerson>,
    /// Set when it isn't restricted itself but something above it is: the
    /// people that one names are the ones who see this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited_from: Option<DocAbove>,
    /// You may change this with doc_access_set.
    pub can_change: bool,
    /// Your own account: doc_access_set always keeps it on the list.
    #[schemars(with = "String")]
    pub you: Uuid,
}

async fn access_view(call: &mut OpCall<'_>, thing: &Found) -> Result<DocAccessView, OpError> {
    let can_change = edits(call, thing.kind).await?;
    let viewer = call.account_id();
    let tx = call.tx().await?;
    let restricted = sqlx::query_scalar::<_, bool>(
        "SELECT COALESCE((SELECT restricted FROM doc_places WHERE thing_id = $1), false)",
    )
    .bind(thing.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let people = sqlx::query_as::<_, (Uuid, Option<String>)>(
        "SELECT named.grantee_account_id, \
                (SELECT profile.display_name \
                 FROM account_profile(named.grantee_account_id, named.workspace_id) profile) \
         FROM thing_grants named \
         WHERE named.thing_id = $1 AND named.grantee_account_id IS NOT NULL \
           AND named.revoked_at IS NULL \
           AND (named.expires_at IS NULL OR named.expires_at > now()) \
         ORDER BY named.created_at, named.id",
    )
    .bind(thing.id)
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?
    .into_iter()
    .map(|(account, name)| DocPerson {
        account,
        display_name: name.unwrap_or_default(),
    })
    .collect();
    let above = if restricted {
        None
    } else {
        sqlx::query_scalar::<_, Uuid>(
            "WITH RECURSIVE up(id, depth) AS ( \
                 SELECT parent_id, 1 FROM doc_places WHERE thing_id = $1 \
                 UNION ALL \
                 SELECT place.parent_id, up.depth + 1 \
                 FROM up JOIN doc_places place ON place.thing_id = up.id \
                 WHERE up.depth < 64) \
             SELECT up.id FROM up JOIN doc_places place ON place.thing_id = up.id \
             WHERE place.restricted ORDER BY up.depth LIMIT 1",
        )
        .bind(thing.id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
    };
    let inherited_from = match above {
        Some(id) => Some(DocAbove {
            id,
            title: super::find(tx, id, viewer).await?.map(|found| found.title),
        }),
        None => None,
    };
    Ok(DocAccessView {
        id: thing.id,
        kind: thing.kind,
        restricted,
        people,
        inherited_from,
        can_change,
        you: viewer,
    })
}

pub struct DocAccessGet;

impl Operation for DocAccessGet {
    const NAME: &'static str = "doc_access_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See who can see a document or folder";
    const DESCRIPTION: &'static str = "Who sees one document or folder of the Docs tree: \
        everyone in its space, or only the people it names (restricted), or the people named by \
        a restricted folder or page above it (inheritedFrom). Anyone who sees the document may \
        ask.";

    type Input = DocAccessGetInput;
    type Output = DocAccessView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocAccessGetInput,
    ) -> Result<DocAccessView, OpError> {
        let thing = found(call, input.id.id()).await?;
        access_view(call, &thing).await
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocAccessSetInput {
    /// The document or folder: its id or a link to it.
    pub id: IdRef,
    /// true: only the people named see it, and for a folder, everything in
    /// it. false: everyone who sees what it is inside sees it again.
    pub restricted: bool,
    /// With restricted: true, the whole list of accounts that see it (ids;
    /// people_search finds them). You are always kept on it. Anyone
    /// named before and left out here stops seeing it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<IdRef>,
}

impl Targeted for DocAccessSetInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

pub struct DocAccessSet;

impl Operation for DocAccessSet {
    const NAME: &'static str = "doc_access_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Say who can see a document or folder";
    const DESCRIPTION: &'static str = "Restrict a document or folder of the Docs tree to the \
        people you name (restricted: true with people), or open it again to everyone who sees \
        what it is inside (restricted: false). A restricted folder covers everything in it. \
        Everyone else in the space stops finding it anywhere: lists, search, links and its \
        comments. What the named people may do with it still follows their role. Needs a role \
        that can edit that kind of document there.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed"];

    type Input = DocAccessSetInput;
    type Output = DocAccessView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocAccessSetInput,
    ) -> Result<DocAccessView, OpError> {
        let thing = found(call, input.id.id()).await?;
        need_edit(call, thing.kind).await?;
        let by = call.account_id();
        if input.people.len() > MAX_PEOPLE {
            return Err(invalid(
                "people",
                format!("Name {MAX_PEOPLE} people at most."),
            ));
        }
        let tx = call.tx().await?;
        super::lock_tree(tx, thing.space_id).await?;
        // Looked at again now that the tree is this call's: someone left off
        // the list while this waited doesn't write it back.
        still(tx, thing.id, by, thing.space_id).await?;
        if input.restricted && holds_guide(tx, thing.id).await? {
            return Err(invalid("restricted", GUIDE_STAYS_OPEN));
        }
        if input.restricted {
            let mut people = vec![by];
            for person in &input.people {
                if !people.contains(&person.id()) {
                    people.push(person.id());
                }
            }
            let known = sqlx::query_scalar::<_, Uuid>(
                "SELECT membership.actor_id FROM organization_memberships membership \
                 JOIN actors account ON account.id = membership.actor_id \
                  AND account.status = 'active' \
                 WHERE membership.organization_id = $1 AND membership.actor_id = ANY($2) \
                   AND membership.enabled",
            )
            .bind(thing.workspace_id)
            .bind(&people)
            .fetch_all(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if known.len() != people.len() {
                return Err(invalid(
                    "people",
                    "One of those accounts isn't an active member of this workspace.",
                ));
            }
            // Whoever is left out stops being named; whoever is new is
            // named to see it (what they do with it follows their role).
            sqlx::query(
                "UPDATE thing_grants SET revoked_at = now() \
                 WHERE thing_id = $1 AND grantee_account_id IS NOT NULL \
                   AND revoked_at IS NULL \
                   AND (NOT (grantee_account_id = ANY($2)) OR expires_at <= now())",
            )
            .bind(thing.id)
            .bind(&people)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
            sqlx::query(
                "INSERT INTO thing_grants (id, workspace_id, space_id, thing_kind, thing_id, \
                     grantee_account_id, level, granted_by_account_id) \
                 SELECT gen_random_uuid(), $1, $2, $3, $4, person, 'see', $6 \
                 FROM unnest($5::uuid[]) AS person \
                 WHERE NOT EXISTS ( \
                     SELECT 1 FROM thing_grants named \
                     WHERE named.thing_id = $4 AND named.grantee_account_id = person \
                       AND named.revoked_at IS NULL \
                       AND (named.expires_at IS NULL OR named.expires_at > now()))",
            )
            .bind(thing.workspace_id)
            .bind(thing.space_id)
            .bind(thing.kind.key())
            .bind(thing.id)
            .bind(&people)
            .bind(by)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        } else if thing.kind != DocKind::Page {
            // A page's named people are its shares, which stand on their
            // own; nothing else is shared with a person one by one. Its
            // links stay: they open it again now it is open to its space.
            sqlx::query(
                "UPDATE thing_grants SET revoked_at = now() \
                 WHERE thing_id = $1 AND revoked_at IS NULL \
                   AND grantee_account_id IS NOT NULL",
            )
            .bind(thing.id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        super::restrict(tx, &thing, input.restricted).await?;
        access_changed(tx, thing.workspace_id, thing.space_id).await?;
        call.audit_target(
            thing.kind.key(),
            thing.id,
            json!({ "restricted": input.restricted }),
        );
        tree_changed(call, thing.kind, thing.id).await?;
        access_view(call, &thing).await
    }
}

// ---------------------------------------------------------------------------
// doc_upkeep_get (AWD-353)

/// Whether a document may be out of date, and why.
pub struct DocUpkeepGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocUpkeepGetInput {
    /// The document: its id or link.
    pub id: IdRef,
}

impl Targeted for DocUpkeepGetInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

impl Operation for DocUpkeepGet {
    const NAME: &'static str = "doc_upkeep_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Whether a document is still right";
    const DESCRIPTION: &'static str = "Why a page, sheet, whiteboard or collection may be out of \
        date: another one replaced it, someone said so, it is a report whose work has finished \
        since, or nobody has changed or checked it in 120 days. page_get says it too. Say it is \
        still right, or not, with doc_upkeep_set.";

    type Input = DocUpkeepGetInput;
    type Output = DocUpkeepView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocUpkeepGetInput,
    ) -> Result<DocUpkeepView, OpError> {
        let doc = found(call, input.id.id()).await?;
        let viewer = call.account_id();
        let tx = call.tx().await?;
        let changed_at = super::changed_at(tx, doc.id).await?;
        Ok(DocUpkeepView {
            id: doc.id,
            upkeep: upkeep::of(tx, doc.id, changed_at, viewer).await?,
        })
    }
}

// ---------------------------------------------------------------------------
// doc_upkeep_set (AWD-353)

/// Say a document is still right, out of date, or a report.
pub struct DocUpkeepSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocUpkeepSetInput {
    /// The document: its id or link.
    pub id: IdRef,
    /// still_right: you read it and it holds. out_of_date: it no longer
    /// does. report: it was written once, about a moment, and may be put
    /// away when nobody touches it. not_report: keep it.
    pub mark: upkeep::Mark,
    /// With out_of_date: the document to read instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<IdRef>,
}

impl Targeted for DocUpkeepSetInput {
    fn target(&self) -> Target {
        Target::thing("doc", self.id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocUpkeepView {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[serde(flatten)]
    pub upkeep: upkeep::Upkeep,
}

impl Operation for DocUpkeepSet {
    const NAME: &'static str = "doc_upkeep_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Say whether a document is still right";
    const DESCRIPTION: &'static str = "Keep a space's documents true. After reading one that \
        says it may be out of date, say it is still_right, which clears that, or fix it with its \
        own tool. When one is wrong and you can't fix it, mark it out_of_date, with replacedBy \
        when another document says it better: readers and agents are pointed there. report marks \
        something written once (findings, a summary, an audit), so it is archived by itself when \
        nobody touches it; not_report keeps it. Needs a role that can edit that kind of document.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed"];

    type Input = DocUpkeepSetInput;
    type Output = DocUpkeepView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocUpkeepSetInput,
    ) -> Result<DocUpkeepView, OpError> {
        let doc = found(call, input.id.id()).await?;
        if matches!(doc.kind, DocKind::Folder | DocKind::Dashboard) {
            return Err(invalid(
                "id",
                "Name a page, sheet, whiteboard or collection: a folder says nothing, and a \
                 dashboard always shows what is so now.",
            ));
        }
        need_edit(call, doc.kind).await?;
        let by = call.account_id();
        let replaced_by = match input.replaced_by.map(IdRef::id) {
            Some(_) if input.mark != upkeep::Mark::OutOfDate => {
                return Err(invalid("replacedBy", "Pass it with out_of_date."));
            }
            Some(other) if other == doc.id => {
                return Err(invalid("replacedBy", "A document can't replace itself."));
            }
            Some(other) => {
                let other = found(call, other).await?;
                if other.kind == DocKind::Folder {
                    return Err(invalid("replacedBy", "Name a document, not a folder."));
                }
                Some(other.id)
            }
            None => None,
        };
        let tx = call.tx().await?;
        upkeep::mark(tx, &doc, by, input.mark, replaced_by).await?;
        let changed_at = super::changed_at(tx, doc.id).await?;
        let view = upkeep::of(tx, doc.id, changed_at, by).await?;
        call.audit_target(doc.kind.key(), doc.id, json!({ "mark": input.mark }));
        tree_changed(call, doc.kind, doc.id).await?;
        Ok(DocUpkeepView {
            id: doc.id,
            upkeep: view,
        })
    }
}

// ---------------------------------------------------------------------------
// doc_settings_set (AWD-353)

/// How long untouched reports stay.
pub struct DocSettingsSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DocSettingsSetInput {
    /// The space (a project): its id, link or key.
    #[serde(alias = "projectId")]
    pub space_id: IdRef,
    /// After how many days, 7 to 365, a report nobody touched is archived by
    /// itself. Null keeps them for good.
    pub reports_kept_days: Option<i32>,
}

impl Targeted for DocSettingsSetInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocSettingsView {
    pub reports_kept_days: Option<i32>,
}

impl Operation for DocSettingsSet {
    const NAME: &'static str = "doc_settings_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = Some(Perm::ProjectsManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Set how long reports are kept";
    const DESCRIPTION: &'static str = "After how many days a report nobody touched is archived \
        by itself in a space: 30 unless you change it, or null to keep them for good. Archiving \
        deletes nothing, a report brought back stays, and pages that aren't reports are never \
        touched.";
    const EMITS: &'static [&'static str] = &["doc.tree_changed"];

    type Input = DocSettingsSetInput;
    type Output = DocSettingsView;

    async fn run(
        call: &mut OpCall<'_>,
        input: DocSettingsSetInput,
    ) -> Result<DocSettingsView, OpError> {
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let workspace_id = call.ctx.workspace_id;
        let by = call.account_id();
        if input
            .reports_kept_days
            .is_some_and(|days| !(7..=365).contains(&days))
        {
            return Err(invalid(
                "reportsKeptDays",
                "Keep them 7 to 365 days, or null.",
            ));
        }
        let tx = call.tx().await?;
        sqlx::query(
            "INSERT INTO doc_settings (space_id, workspace_id, reports_kept_days, \
                 updated_by_account_id) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (space_id) DO UPDATE SET reports_kept_days = EXCLUDED.reports_kept_days, \
                 updated_by_account_id = EXCLUDED.updated_by_account_id, updated_at = now()",
        )
        .bind(space_id)
        .bind(workspace_id)
        .bind(input.reports_kept_days)
        .bind(by)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        call.audit_target(
            "space",
            space_id,
            json!({ "reportsKeptDays": input.reports_kept_days }),
        );
        tree_changed(call, DocKind::Folder, space_id).await?;
        Ok(DocSettingsView {
            reports_kept_days: input.reports_kept_days,
        })
    }
}
