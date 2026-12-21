//! Whiteboards: Excalidraw boards that belong to a workspace, which people
//! draw on in the browser and agents edit through MCP, with no browser open.
//!
//! The server owns each board's scene (see `store`): browsers send the
//! elements they changed and fetch what changed since their last look, and
//! agents' operations (see `scene`) write through the same path, so both
//! merge by Excalidraw's own per-element version rule. A board without a
//! project is for everyone in its workspace; a board in a project is for
//! that project's members. Links put one board on any number of tasks,
//! projects and pages without copying it.
//!
//! Every read checks `whiteboard_visible_to` (migration 20261017070000) and,
//! for agents, `actor_can_access_project` on the board's project.

pub mod ask;
pub mod cards;
pub mod edit;
pub mod elements;
pub mod facilitation;
pub mod fractional;
mod http;
pub mod moving;
pub mod ops;
pub mod outline;
pub mod proposals;
pub mod render;
pub mod scene;
pub mod store;
pub mod templates;
pub mod to_tasks;

use rmcp::schemars;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use uuid::Uuid;

pub use http::router;

use crate::{
    auth::AuthenticatedActor,
    conversations::parse_actor_kind,
    error::AppError,
    memory,
    policy::{Action, ActorKind},
    spaces::SpaceKind,
};

pub const MAX_TITLE: usize = 200;

/// Who is acting on a board, and how far their connection reaches.
#[derive(Clone, Copy, Debug)]
pub struct Caller {
    pub actor_id: Uuid,
    pub actor_kind: ActorKind,
    /// The connected app a person acts through, recorded on revisions.
    pub via_grant_id: Option<Uuid>,
    /// An agent's connection, whose rules decide the projects it reaches.
    pub connection_id: Option<Uuid>,
    /// An older project-scoped credential that stays in one project.
    pub confined_project: Option<Uuid>,
    /// Where the call came from, for the audit log: browser or mcp.
    pub channel: &'static str,
    pub authentication_class: &'static str,
    pub session_id: Option<Uuid>,
}

impl Caller {
    pub fn browser(principal: &AuthenticatedActor) -> Result<Self, AppError> {
        Ok(Self {
            actor_id: principal.actor_id,
            actor_kind: parse_actor_kind(&principal.actor_kind)?,
            via_grant_id: None,
            connection_id: None,
            confined_project: None,
            channel: "browser",
            authentication_class: "password_session",
            session_id: Some(principal.session_id),
        })
    }
}

/// A board as lists and pages show it.
#[derive(Clone, Debug, FromRow, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardSummary {
    #[schemars(with = "String")]
    pub id: Uuid,
    #[schemars(with = "String")]
    pub organization_id: Uuid,
    pub organization_name: String,
    /// The project whose members see it; empty for the whole workspace
    /// (a board in the workspace's own space).
    #[schemars(with = "Option<String>")]
    pub project_id: Option<Uuid>,
    pub project_name: Option<String>,
    /// The kind of space the board lives in, read to present it.
    #[serde(skip)]
    #[schemars(skip)]
    pub space_kind: String,
    pub title: String,
    /// The scene's change counter: it goes up with every change.
    pub scene_seq: i64,
    /// The board's own version (title, who sees it, trash).
    pub version: i64,
    pub element_count: i32,
    pub created_at: String,
    pub created_by: Option<String>,
    pub updated_at: String,
    pub scene_updated_at: String,
    pub updated_by: Option<String>,
    /// human or external_agent: who changed it last.
    pub updated_by_kind: Option<String>,
    pub deleted: bool,
    pub link_count: i64,
    /// A template: offered when anyone starts a board from a template.
    pub is_template: bool,
}

impl BoardSummary {
    /// A board in the workspace's own space is shown as the whole
    /// workspace's (no project), as it always was.
    fn presented(mut self) -> Self {
        if SpaceKind::from_stored(&self.space_kind) == Some(SpaceKind::Workspace) {
            self.project_id = None;
            self.project_name = None;
        }
        self
    }
}

fn presented(boards: Vec<BoardSummary>) -> Vec<BoardSummary> {
    boards.into_iter().map(BoardSummary::presented).collect()
}

const SUMMARY_SELECT: &str = r#"
    SELECT board.id, board.organization_id, organization.name AS organization_name,
           board.project_id, project.name AS project_name, project.kind AS space_kind,
           board.title, board.scene_seq,
           board.version, board.element_count, board.created_at::text AS created_at,
           (SELECT COALESCE(profile.display_name, account.display_name)
              FROM actors author
              LEFT JOIN organization_actor_profiles profile
                ON profile.organization_id = board.organization_id AND profile.actor_id = author.id
              LEFT JOIN users account ON account.actor_id = author.id
             WHERE author.id = board.created_by_actor_id) AS created_by,
           board.updated_at::text AS updated_at,
           board.scene_updated_at::text AS scene_updated_at,
           (SELECT COALESCE(profile.display_name, account.display_name)
              FROM actors editor
              LEFT JOIN organization_actor_profiles profile
                ON profile.organization_id = board.organization_id AND profile.actor_id = editor.id
              LEFT JOIN users account ON account.actor_id = editor.id
             WHERE editor.id = board.updated_by_actor_id) AS updated_by,
           (SELECT editor.kind FROM actors editor WHERE editor.id = board.updated_by_actor_id)
             AS updated_by_kind,
           board.deleted_at IS NOT NULL AS deleted,
           (SELECT count(*) FROM board_links link WHERE link.whiteboard_id = board.id)
             AS link_count,
           board.is_template
    FROM whiteboards board
    JOIN organizations organization ON organization.id = board.organization_id
    JOIN projects project ON project.id = board.project_id
"#;

/// What lists may filter on.
#[derive(Clone, Debug, Default)]
pub struct ListFilter {
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub query: Option<String>,
    pub deleted: bool,
    pub limit: i64,
    /// AWD-75: when set, only boards in these projects, or across these
    /// workspaces, before the limit (where Whiteboards is on for the caller).
    pub on_in: Option<OnIn>,
}

/// The projects, and the workspaces for boards across one, where a module is on.
#[derive(Clone, Debug, Default)]
pub struct OnIn {
    pub projects: Vec<Uuid>,
    pub workspaces: Vec<Uuid>,
}

/// Where Whiteboards is on for `actor_id` among `projects`, narrowed by
/// their roles, and the workspaces where it is on for boards across one.
/// The web's list and MCP's `whiteboard_list` both filter by it (P0.7).
pub async fn on_for(
    connection: &mut sqlx::PgConnection,
    actor_id: Uuid,
    projects: &[Uuid],
) -> Result<OnIn, AppError> {
    let in_projects =
        crate::modules::state::ProjectModules::load(connection, actor_id, projects).await?;
    let workspaces = crate::modules::state::by_workspace(connection, actor_id)
        .await?
        .into_iter()
        .filter(|(_, set)| set.contains("whiteboards"))
        .map(|(workspace, _)| workspace)
        .collect();
    Ok(OnIn {
        projects: in_projects.with(projects, "whiteboards"),
        workspaces,
    })
}

/// Boards the caller can see, most recently changed first.
pub async fn list(
    pool: &PgPool,
    caller: &Caller,
    filter: &ListFilter,
) -> Result<Vec<BoardSummary>, AppError> {
    let query = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .map(|query| query.chars().take(200).collect::<String>());
    Ok(sqlx::query_as::<_, BoardSummary>(&format!(
        r#"{SUMMARY_SELECT}
        WHERE whiteboard_visible_to(board.id, $1)
          AND actor_can_access_project($1, $2, board.project_id)
          AND ($3::uuid IS NULL OR board.project_id = $3)
          AND ($4::uuid IS NULL OR board.organization_id = $4)
          AND ($5::uuid IS NULL OR board.project_id = $5)
          AND ((board.deleted_at IS NOT NULL) = $6)
          AND (NOT $9 OR board.project_id = ANY($10))
          AND ($7::text IS NULL
               OR board.search_vector @@ plainto_tsquery('simple', $7)
               OR board.title ILIKE '%' || replace(replace(replace($7, '\', '\\'), '%', '\%'), '_', '\_') || '%')
        ORDER BY board.updated_at DESC, board.id
        LIMIT $8
        "#
    ))
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .bind(caller.confined_project)
    .bind(filter.organization_id)
    .bind(filter.project_id)
    .bind(filter.deleted)
    .bind(query)
    .bind(filter.limit.clamp(1, 200))
    .bind(filter.on_in.is_some())
    .bind(filter.on_in.as_ref().map(|on| on.projects.clone()).unwrap_or_default())
    .fetch_all(crate::db::scoped(pool))
    .await
    .map(presented)?)
}

#[derive(Clone, Copy, Debug, FromRow)]
pub struct BoardAccess {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// The space it lives in: a project, or the workspace's own space.
    pub project_id: Uuid,
    pub deleted: bool,
    pub can_edit: bool,
}

/// The board if the caller can see it; `need_edit` also requires that they
/// can change it. Boards someone can't see are "not found", never forbidden.
pub async fn access(
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    whiteboard_id: Uuid,
    need_edit: bool,
) -> Result<BoardAccess, AppError> {
    let row = sqlx::query_as::<_, (Uuid, Uuid, bool, bool, bool)>(
        r#"
        SELECT board.organization_id, board.project_id, board.deleted_at IS NOT NULL,
               whiteboard_visible_to(board.id, $2),
               actor_can_access_project($2, $3, board.project_id)
        FROM whiteboards board
        WHERE board.id = $1
        "#,
    )
    .bind(whiteboard_id)
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(AppError::NotFound("whiteboard"))?;
    let (organization_id, project_id, deleted, visible, reachable) = row;
    if !visible
        || !reachable
        // A credential's limit (a token for another workspace) doesn't reach it.
        || crate::access::limit_hides(
            caller.actor_id,
            project_id,
            crate::policy::Permission::ProjectsView,
        )
        || caller
            .confined_project
            .is_some_and(|confined| project_id != confined)
    {
        return Err(AppError::NotFound("whiteboard"));
    }
    // A board follows the roles of the space it lives in (viewers only
    // look), the workspace's own space included (K4.10).
    let can_edit = memory::project_access(
        &mut *connection,
        caller.actor_id,
        project_id,
        Action::WhiteboardEdit,
    )
    .await
    .is_ok();
    if need_edit && !can_edit {
        return Err(AppError::Forbidden);
    }
    Ok(BoardAccess {
        id: whiteboard_id,
        organization_id,
        project_id,
        deleted,
        can_edit,
    })
}

/// For realtime: whether an actor may receive a board's events right now.
pub async fn visible_to(
    pool: &PgPool,
    whiteboard_id: Uuid,
    actor_id: Uuid,
) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar::<_, bool>("SELECT whiteboard_visible_to($1, $2)")
            .bind(whiteboard_id)
            .bind(actor_id)
            .fetch_one(crate::db::scoped(pool))
            .await?,
    )
}

pub async fn summary(pool: &PgPool, whiteboard_id: Uuid) -> Result<BoardSummary, AppError> {
    sqlx::query_as::<_, BoardSummary>(&format!("{SUMMARY_SELECT} WHERE board.id = $1"))
        .bind(whiteboard_id)
        .fetch_optional(crate::db::scoped(pool))
        .await?
        .map(BoardSummary::presented)
        .ok_or(AppError::NotFound("whiteboard"))
}

pub fn normalize_title(value: &str) -> Result<String, AppError> {
    let title = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > MAX_TITLE || title.chars().any(char::is_control)
    {
        return Err(AppError::Validation("title"));
    }
    Ok(title)
}

/// Checks the caller may put a board in a project: they can edit there and
/// their connection reaches it. Returns the project's workspace.
async fn project_for_board(
    connection: &mut sqlx::PgConnection,
    caller: &Caller,
    project_id: Uuid,
) -> Result<Uuid, AppError> {
    if caller
        .confined_project
        .is_some_and(|confined| confined != project_id)
    {
        return Err(AppError::NotFound("project"));
    }
    let direct = memory::project_access(
        &mut *connection,
        caller.actor_id,
        project_id,
        Action::WhiteboardEdit,
    )
    .await?;
    let (organization_id, reachable) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT organization_id, actor_can_access_project($2, $3, id) FROM projects WHERE id = $1",
    )
    .bind(project_id)
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .fetch_one(&mut *connection)
    .await?;
    if direct || !reachable {
        return Err(AppError::NotFound("project"));
    }
    Ok(organization_id)
}

/// The workspace's own space, for a board across the whole workspace: the
/// caller must be an active, enabled member of the workspace, on a
/// connection not confined to one project.
async fn workspace_space_for_board(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    organization_id: Uuid,
) -> Result<Uuid, AppError> {
    if caller.confined_project.is_some() {
        return Err(AppError::NotFound("organization"));
    }
    crate::spaces::workspace::join(transaction, organization_id, caller.actor_id)
        .await?
        .ok_or(AppError::NotFound("organization"))
}

/// Where a new board goes: a project (its members see it) or a workspace
/// (everyone there does: it goes in the workspace's own space).
#[derive(Clone, Copy, Debug)]
pub enum Placement {
    Project(Uuid),
    Workspace(Uuid),
}

/// Creates an empty board. The caller commits.
pub async fn create(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    placement: Placement,
    title: &str,
) -> Result<Uuid, AppError> {
    let title = normalize_title(title)?;
    let project_id = match placement {
        Placement::Project(project_id) => project_id,
        Placement::Workspace(organization_id) => {
            workspace_space_for_board(transaction, caller, organization_id).await?
        }
    };
    let organization_id = project_for_board(transaction, caller, project_id).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO whiteboards (
            id, organization_id, project_id, title, created_by_actor_id, updated_by_actor_id
        ) VALUES ($1, $2, $3, $4, $5, $5)
        "#,
    )
    .bind(id)
    .bind(organization_id)
    .bind(project_id)
    .bind(&title)
    .bind(caller.actor_id)
    .execute(&mut **transaction)
    .await?;
    audit(
        transaction,
        caller,
        organization_id,
        project_id,
        "whiteboard.created",
        id,
    )
    .await?;
    store::notify(transaction, id).await?;
    Ok(id)
}

/// Copies a board's scene and images into a new board next to it. Links stay
/// with the original.
pub async fn duplicate(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    title: Option<&str>,
) -> Result<Uuid, AppError> {
    let source = access(transaction, caller, whiteboard_id, false).await?;
    let original = sqlx::query_scalar::<_, String>("SELECT title FROM whiteboards WHERE id = $1")
        .bind(whiteboard_id)
        .fetch_one(&mut **transaction)
        .await?;
    let title = match title {
        Some(title) => normalize_title(title)?,
        None => normalize_title(&format!(
            "Copy of {}",
            original.chars().take(MAX_TITLE - 8).collect::<String>()
        ))?,
    };
    copy_into(
        transaction,
        caller,
        whiteboard_id,
        Placement::Project(source.project_id),
        &title,
        Take::Whole,
    )
    .await
}

/// Copies a board the caller can see into the space `to`, where they must
/// be able to make boards (`doc_duplicate`). Links, comments and history
/// stay with the original.
pub(crate) async fn copy_to_space(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    to: Uuid,
    title: &str,
) -> Result<Uuid, AppError> {
    access(transaction, caller, whiteboard_id, false).await?;
    let title = normalize_title(title)?;
    copy_into(
        transaction,
        caller,
        whiteboard_id,
        Placement::Project(to),
        &title,
        Take::Whole,
    )
    .await
}

/// Copies a board a link opens into the space `to` (`shared_thing_duplicate`). The
/// caller has checked the link opens it and that the copier may make
/// boards there.
pub(crate) async fn copy_shared(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    to: Uuid,
    title: &str,
) -> Result<Uuid, AppError> {
    let title = normalize_title(title)?;
    let id = copy_into(
        transaction,
        caller,
        whiteboard_id,
        Placement::Project(to),
        &title,
        Take::Shown,
    )
    .await?;
    Ok(id)
}

/// Copies a board as a template takes it (`crate::template_library`): to
/// save a board as a template (`as_template`), or to start a board from
/// one. The copy holds the drawing (every shape, frame and note) and the
/// images it shows. A card of something that isn't in the space the copy
/// goes to is left out: the copy's readers may not be the original's.
/// Comments, votes, the timer and history stay with the original, as with
/// any copy. Answers the copy and how many cards were left out. The caller
/// has checked the copier may see the board and make boards in `to`.
pub(crate) async fn copy_structure(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    to: Uuid,
    title: &str,
    as_template: bool,
) -> Result<(Uuid, i64), AppError> {
    let title = normalize_title(title)?;
    let id = copy_into(
        transaction,
        caller,
        whiteboard_id,
        Placement::Project(to),
        &title,
        Take::Structure,
    )
    .await?;
    let (kept, all) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT (SELECT count(*) FROM whiteboard_elements WHERE whiteboard_id = $1), \
                (SELECT count(*) FROM whiteboard_elements \
                 WHERE whiteboard_id = $2 AND NOT is_deleted)",
    )
    .bind(id)
    .bind(whiteboard_id)
    .fetch_one(&mut **transaction)
    .await?;
    sqlx::query("UPDATE whiteboards SET is_template = $2, element_count = $3 WHERE id = $1")
        .bind(id)
        .bind(as_template)
        .bind(i32::try_from(kept).unwrap_or(i32::MAX))
        .execute(&mut **transaction)
        .await?;
    Ok((id, (all - kept).max(0)))
}

/// What a copy of a board takes from the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    /// The scene and every image the board keeps: the copier can open it.
    Whole,
    /// What the board's picture shows, which is all a link opens: the
    /// shapes drawn now and the images they show. An image nothing on the
    /// board shows any more, an address behind a shape and data other
    /// tools left on one stay with the original.
    Shown,
    /// What a template takes: the drawing and the images it shows, without
    /// a card of something outside the space the copy goes to.
    Structure,
}

/// A board as a link opens it (AWD-340): its title and a picture of the
/// drawing, and nothing from around it. No comments, history or who drew
/// what.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedBoard {
    pub id: Uuid,
    pub title: String,
    pub updated_at: String,
    /// The drawing as an SVG image, to show as a picture (never as markup
    /// of the page).
    pub picture: String,
    pub width: f64,
    pub height: f64,
}

/// The board's picture. The caller has checked a link may open it
/// (`crate::shared::source`).
pub(crate) async fn shared_view(
    state: &crate::AppState,
    whiteboard_id: Uuid,
    title: String,
    updated_at: String,
    dark: bool,
) -> Result<SharedBoard, AppError> {
    let elements = store::live_elements(&state.pool, whiteboard_id).await?;
    let files = store::files_for(state, whiteboard_id, &elements).await?;
    let rendered = render::svg(
        &elements,
        &files,
        &render::Options {
            only: None,
            background: true,
            dark,
        },
    );
    Ok(SharedBoard {
        id: whiteboard_id,
        title,
        updated_at,
        picture: rendered.svg,
        width: rendered.width,
        height: rendered.height,
    })
}

/// Makes a board at `placement` with a copy of another board's scene and
/// images. The caller has checked they may see the source.
async fn copy_into(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    placement: Placement,
    title: &str,
    take: Take,
) -> Result<Uuid, AppError> {
    let to = match placement {
        Placement::Project(space) => Some(space),
        _ => None,
    };
    let id = create(transaction, caller, placement, title).await?;
    let shown = take == Take::Shown;
    // The picture draws an embed's address and no other shape's.
    sqlx::query(
        r#"
        INSERT INTO whiteboard_elements (
            whiteboard_id, element_id, element_type, version, version_nonce, is_deleted,
            sort_index, data, seq, updated_by_actor_id
        )
        SELECT $2, element_id, element_type, version, version_nonce, false, sort_index,
               CASE WHEN NOT $4 THEN data
                    WHEN element_type = 'embeddable' THEN data - 'customData'
                    ELSE data - 'customData' - 'link' END,
               1, $3
        FROM whiteboard_elements WHERE whiteboard_id = $1 AND NOT is_deleted
          AND NOT ($5 AND data #>> '{customData,resource,id}' IS NOT NULL
                   AND NOT EXISTS (
                       SELECT 1 FROM things thing
                       WHERE thing.id::text = data #>> '{customData,resource,id}'
                         AND thing.space_id = $6))
        "#,
    )
    .bind(whiteboard_id)
    .bind(id)
    .bind(caller.actor_id)
    .bind(shown)
    .bind(take == Take::Structure)
    .bind(to)
    .execute(&mut **transaction)
    .await?;
    // A whole copy keeps the original's cards, and so links what they name.
    if !shown {
        cards::sync(transaction, id, caller.actor_id).await?;
    }
    let only = if shown || take == Take::Structure {
        Some(
            sqlx::query_scalar::<_, String>(
                "SELECT DISTINCT data->>'fileId' FROM whiteboard_elements \
                 WHERE whiteboard_id = $1 AND NOT is_deleted AND data->>'fileId' IS NOT NULL",
            )
            .bind(whiteboard_id)
            .fetch_all(&mut **transaction)
            .await?,
        )
    } else {
        None
    };
    let copied = store::copy_files(
        transaction,
        whiteboard_id,
        id,
        caller.actor_id,
        only.as_deref(),
    )
    .await?;
    sqlx::query(
        r#"
        UPDATE whiteboards copy
        SET scene_seq = 1, duplicated_from_id = source.id,
            element_count = source.element_count, text_content = source.text_content,
            file_bytes = CASE WHEN $3 THEN $4 ELSE source.file_bytes END
        FROM whiteboards source
        WHERE copy.id = $2 AND source.id = $1
        "#,
    )
    .bind(whiteboard_id)
    .bind(id)
    .bind(shown || take == Take::Structure)
    .bind(copied)
    .execute(&mut **transaction)
    .await?;
    Ok(id)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BoardChange {
    pub title: Option<String>,
    /// Move the board into a project (its members see it), or with null to
    /// the whole workspace.
    #[serde(default, with = "double_option")]
    pub project_id: Option<Option<Uuid>>,
    /// Move the board to the trash (true) or bring it back (false).
    pub deleted: Option<bool>,
    /// Make the board a template (true) or an ordinary board again (false).
    pub is_template: Option<bool>,
    /// Refuse the change if someone else changed the board since.
    pub expected_version: Option<i64>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

/// Renames a board, changes who sees it, or moves it to or from the trash.
/// Nothing in its scene changes, and a board in the trash keeps its links.
pub async fn change(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    change: &BoardChange,
) -> Result<(), AppError> {
    let board = access(transaction, caller, whiteboard_id, true).await?;
    let (version, title, project_id, deleted, is_template) =
        sqlx::query_as::<_, (i64, String, Uuid, bool, bool)>(
            "SELECT version, title, project_id, deleted_at IS NOT NULL, is_template \
             FROM whiteboards WHERE id = $1 FOR UPDATE",
        )
        .bind(whiteboard_id)
        .fetch_one(&mut **transaction)
        .await?;
    if let Some(expected) = change.expected_version
        && expected != version
    {
        return Err(AppError::VersionConflict {
            resource: "whiteboard",
            current_version: version,
        });
    }
    let new_title = match change.title.as_deref() {
        Some(title) => normalize_title(title)?,
        None => title.clone(),
    };
    // Moved to the whole workspace (null): into the workspace's own space.
    let new_project = match change.project_id {
        None => project_id,
        Some(Some(target)) => target,
        Some(None) => workspace_space_for_board(transaction, caller, board.organization_id).await?,
    };
    if new_project != project_id {
        let organization_id = project_for_board(transaction, caller, new_project).await?;
        if organization_id != board.organization_id {
            return Err(AppError::NotFound("project"));
        }
    }
    let new_deleted = change.deleted.unwrap_or(deleted);
    let new_template = change.is_template.unwrap_or(is_template);
    if new_title == title
        && new_project == project_id
        && new_deleted == deleted
        && new_template == is_template
    {
        return Ok(());
    }
    sqlx::query(
        r#"
        UPDATE whiteboards
        SET title = $2, project_id = $3,
            deleted_at = CASE WHEN $4 THEN COALESCE(deleted_at, now()) ELSE NULL END,
            deleted_by_actor_id = CASE WHEN $4 THEN COALESCE(deleted_by_actor_id, $5) ELSE NULL END,
            version = version + 1, updated_by_actor_id = $5, updated_at = now(),
            is_template = $6
        WHERE id = $1
        "#,
    )
    .bind(whiteboard_id)
    .bind(&new_title)
    .bind(new_project)
    .bind(new_deleted)
    .bind(caller.actor_id)
    .bind(new_template)
    .execute(&mut **transaction)
    .await?;
    if new_project != project_id {
        crate::discussion::follow(
            transaction,
            crate::discussion::SubjectKind::Whiteboard,
            whiteboard_id,
            new_project,
        )
        .await?;
        crate::memory::page_move::follow_space(
            transaction,
            "whiteboard",
            whiteboard_id,
            new_project,
        )
        .await?;
    }
    let action = match (deleted, new_deleted) {
        (false, true) => "whiteboard.deleted",
        (true, false) => "whiteboard.restored",
        _ if new_project != project_id => "whiteboard.moved",
        _ if new_template != is_template => "whiteboard.template_set",
        _ => "whiteboard.renamed",
    };
    audit(
        transaction,
        caller,
        board.organization_id,
        new_project,
        action,
        whiteboard_id,
    )
    .await?;
    store::notify(transaction, whiteboard_id).await?;
    Ok(())
}

/// Deletes a board in the trash for good, with its drawing, images, saved
/// versions and links. Nothing is purged on a timer; this is the only way.
pub async fn purge(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
) -> Result<(), AppError> {
    let board = access(transaction, caller, whiteboard_id, true).await?;
    let deleted = sqlx::query_scalar::<_, bool>(
        "SELECT deleted_at IS NOT NULL FROM whiteboards WHERE id = $1 FOR UPDATE",
    )
    .bind(whiteboard_id)
    .fetch_one(&mut **transaction)
    .await?;
    if !deleted {
        return Err(AppError::Conflict(
            "whiteboard",
            "move the board to the trash first",
        ));
    }
    audit(
        transaction,
        caller,
        board.organization_id,
        board.project_id,
        "whiteboard.purged",
        whiteboard_id,
    )
    .await?;
    // The board's last fact, for rules and webhooks; nothing shows a
    // trashed board live.
    crate::events::emit(
        transaction,
        crate::events::NewEvent::thing(
            &crate::events::catalog::WHITEBOARD_PURGED,
            board.project_id,
            "whiteboard",
            whiteboard_id,
        )
        .actor(caller.actor_id),
    )
    .await?;
    store::remove_files(transaction, whiteboard_id, caller.actor_id).await?;
    sqlx::query("DELETE FROM whiteboards WHERE id = $1")
        .bind(whiteboard_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// The trash a caller sees, in the scope they asked for: `$1` the actor, `$2`
/// their connection, `$3` the project they're confined to, then the
/// workspace (`$4`) and project (`$5`) asked about.
const TRASH_IN_SCOPE: &str = r#"
    board.deleted_at IS NOT NULL
    AND whiteboard_visible_to(board.id, $1)
    AND actor_can_access_project($1, $2, board.project_id)
    AND ($3::uuid IS NULL OR board.project_id = $3)
    AND ($4::uuid IS NULL OR board.organization_id = $4)
    AND ($5::uuid IS NULL OR board.project_id = $5)
"#;

/// Empties the trash the caller sees (one workspace or project, or all of
/// them): every board there they can change goes for good, up to 200 at a
/// time. Returns how many. With `on`, only boards where Whiteboards is on
/// for the caller (AWD-75): in those projects, or across those workspaces.
pub async fn empty_trash(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    organization_id: Option<Uuid>,
    project_id: Option<Uuid>,
    on: Option<&OnIn>,
) -> Result<usize, AppError> {
    // A project viewer sees the project's trash but can't empty it. Which
    // projects the caller can change is the policy's call, so ask it first:
    // picking 200 boards and skipping the ones they can't change would let
    // a viewer's boards fill every batch.
    let projects = sqlx::query_scalar::<_, Uuid>(&format!(
        "SELECT DISTINCT board.project_id FROM whiteboards board WHERE {TRASH_IN_SCOPE}"
    ))
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .bind(caller.confined_project)
    .bind(organization_id)
    .bind(project_id)
    .fetch_all(&mut **transaction)
    .await?;
    let mut editable = Vec::with_capacity(projects.len());
    for project in projects {
        if on.is_some_and(|on| !on.projects.contains(&project)) {
            continue;
        }
        if memory::project_access(
            &mut **transaction,
            caller.actor_id,
            project,
            Action::WhiteboardEdit,
        )
        .await
        .is_ok()
        {
            editable.push(project);
        }
    }
    let trashed = sqlx::query_scalar::<_, Uuid>(&format!(
        r#"
        SELECT board.id FROM whiteboards board
        WHERE {TRASH_IN_SCOPE}
          AND board.project_id = ANY($6)
        ORDER BY board.deleted_at, board.id
        LIMIT 200
        "#
    ))
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .bind(caller.confined_project)
    .bind(organization_id)
    .bind(project_id)
    .bind(&editable)
    .fetch_all(&mut **transaction)
    .await?;
    for whiteboard_id in &trashed {
        purge(transaction, caller, *whiteboard_id).await?;
    }
    Ok(trashed.len())
}

// ---------------------------------------------------------------------------
// Links

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Project,
    WorkItem,
    Page,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::WorkItem => "work_item",
            Self::Page => "page",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "project" => Some(Self::Project),
            "work_item" | "task" => Some(Self::WorkItem),
            "page" => Some(Self::Page),
            _ => None,
        }
    }
}

/// The project a link target is in, and that project's workspace.
async fn target_project(
    executor: impl sqlx::PgExecutor<'_>,
    kind: TargetKind,
    target_id: Uuid,
) -> Result<(Uuid, Uuid), AppError> {
    let sql = match kind {
        TargetKind::Project => {
            "SELECT id, organization_id FROM projects WHERE id = $1 AND kind <> 'workspace'"
        }
        TargetKind::WorkItem => {
            "SELECT project.id, project.organization_id FROM task_rows item JOIN projects project ON project.id = item.project_id WHERE item.id = $1"
        }
        TargetKind::Page => {
            "SELECT project.id, project.organization_id FROM project_pages page JOIN projects project ON project.id = page.project_id WHERE page.id = $1"
        }
    };
    sqlx::query_as::<_, (Uuid, Uuid)>(sql)
        .bind(target_id)
        .fetch_optional(executor)
        .await?
        .ok_or(AppError::NotFound("link target"))
}

/// Puts a board on a task, project or page, or (with `linked` false) takes
/// it off. Needs edit access to the board and to the target's project, and
/// both in the same workspace. Returns whether anything changed.
pub async fn set_link(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    whiteboard_id: Uuid,
    kind: TargetKind,
    target_id: Uuid,
    linked: bool,
) -> Result<bool, AppError> {
    let board = access(transaction, caller, whiteboard_id, linked).await?;
    let (project_id, organization_id) = target_project(&mut **transaction, kind, target_id).await?;
    let reachable = caller
        .confined_project
        .is_none_or(|confined| confined == project_id)
        && sqlx::query_scalar::<_, bool>("SELECT actor_can_access_project($1, $2, $3)")
            .bind(caller.actor_id)
            .bind(caller.connection_id)
            .bind(project_id)
            .fetch_one(&mut **transaction)
            .await?;
    memory::project_access(
        &mut **transaction,
        caller.actor_id,
        project_id,
        Action::WhiteboardEdit,
    )
    .await
    .map_err(|_| AppError::NotFound("link target"))?;
    if !reachable || organization_id != board.organization_id {
        return Err(AppError::NotFound("link target"));
    }
    let changed = if linked {
        crate::links::put_checked(
            transaction,
            whiteboard_id,
            target_id,
            "about",
            Some(caller.actor_id),
        )
        .await?
    } else {
        crate::links::drop_explicit(transaction, whiteboard_id, target_id, "about", false).await?
    };
    if changed {
        audit(
            transaction,
            caller,
            board.organization_id,
            project_id,
            if linked {
                "whiteboard.linked"
            } else {
                "whiteboard.unlinked"
            },
            whiteboard_id,
        )
        .await?;
        sqlx::query(
            "UPDATE whiteboards SET version = version + 1, updated_at = now() WHERE id = $1",
        )
        .bind(whiteboard_id)
        .execute(&mut **transaction)
        .await?;
        store::notify(transaction, whiteboard_id).await?;
    }
    Ok(changed)
}

/// Something a board is linked to, as the viewer may see it.
#[derive(Clone, Debug, FromRow, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    /// project, work_item, or page.
    pub target_kind: String,
    #[schemars(with = "String")]
    pub target_id: Uuid,
    #[schemars(with = "String")]
    pub project_id: Uuid,
    pub project_name: String,
    pub title: String,
    /// A task's key, such as AWD-15.
    pub key: Option<String>,
    pub url: String,
}

/// A board's links, leaving out targets in projects the caller can't see.
pub async fn links(
    pool: &PgPool,
    caller: &Caller,
    whiteboard_id: Uuid,
) -> Result<Vec<LinkView>, AppError> {
    let mut links = sqlx::query_as::<_, LinkView>(
        r#"
        -- not null: project_id: the link is joined to its target's project
        SELECT link.target_kind, link.target_id, link.target_project_id AS project_id,
               project.name AS project_name,
               CASE link.target_kind
                 WHEN 'project' THEN project.name
                 WHEN 'work_item' THEN COALESCE(item.title, 'Task')
                 ELSE COALESCE(page.title, 'Page')
               END AS title,
               CASE WHEN link.target_kind = 'work_item' AND item.id IS NOT NULL
                 THEN project.project_key || '-' || item.number::text END AS key,
               '' AS url
        FROM board_links link
        JOIN projects project ON project.id = link.target_project_id AND project.archived_at IS NULL
        LEFT JOIN task_rows item ON link.target_kind = 'work_item' AND item.id = link.target_id
        LEFT JOIN project_pages page ON link.target_kind = 'page' AND page.id = link.target_id
        WHERE link.whiteboard_id = $1
          AND actor_can_access_project($2, $3, link.target_project_id)
          AND ($4::uuid IS NULL OR link.target_project_id = $4)
        ORDER BY link.created_at, link.target_id
        "#,
    )
    .bind(whiteboard_id)
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .bind(caller.confined_project)
    .fetch_all(crate::db::scoped(pool))
    .await?;
    for link in &mut links {
        use crate::addresses::{Place, Target};
        let place = match link.target_kind.as_str() {
            "project" => Place::Home,
            "work_item" => Place::Task(link.target_id),
            _ => Place::Page(link.target_id),
        };
        link.url = Target::space(link.project_id, place).href();
    }
    // A linked task's title is its current one: shown only with "see tasks"
    // in its project (role, and an app's agent limit), as task_open would;
    // otherwise the link keeps its key.
    let mut task_projects = links
        .iter()
        .filter(|link| link.target_kind == "work_item")
        .map(|link| link.project_id)
        .collect::<Vec<_>>();
    if !task_projects.is_empty() {
        task_projects.sort_unstable();
        task_projects.dedup();
        let showing =
            crate::search::projects_showing_tasks(pool, caller.actor_id, &task_projects).await?;
        for link in &mut links {
            if link.target_kind == "work_item" && !showing.contains(&link.project_id) {
                link.title = "Task".to_owned();
            }
        }
    }
    Ok(links)
}

/// Boards linked to a task, project or page that the caller can see. The
/// caller must be able to see the target itself.
pub async fn linked_to(
    pool: &PgPool,
    caller: &Caller,
    kind: TargetKind,
    target_id: Uuid,
) -> Result<Vec<BoardSummary>, AppError> {
    let (project_id, _) = target_project(pool, kind, target_id).await?;
    memory::project_access(pool, caller.actor_id, project_id, Action::ProjectView)
        .await
        .map_err(|_| AppError::NotFound("link target"))?;
    let reachable = caller
        .confined_project
        .is_none_or(|confined| confined == project_id)
        && sqlx::query_scalar::<_, bool>("SELECT actor_can_access_project($1, $2, $3)")
            .bind(caller.actor_id)
            .bind(caller.connection_id)
            .bind(project_id)
            .fetch_one(crate::db::scoped(pool))
            .await?;
    if !reachable {
        return Err(AppError::NotFound("link target"));
    }
    Ok(sqlx::query_as::<_, BoardSummary>(&format!(
        r#"{SUMMARY_SELECT}
        JOIN board_links target_link
          ON target_link.whiteboard_id = board.id
         AND target_link.target_kind = $3 AND target_link.target_id = $4
        WHERE whiteboard_visible_to(board.id, $1)
          AND actor_can_access_project($1, $2, board.project_id)
          AND board.deleted_at IS NULL
        ORDER BY target_link.created_at, board.id
        LIMIT 100
        "#
    ))
    .bind(caller.actor_id)
    .bind(caller.connection_id)
    .bind(kind.as_str())
    .bind(target_id)
    .fetch_all(crate::db::scoped(pool))
    .await?)
}

pub(crate) async fn audit(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    organization_id: Uuid,
    project_id: Uuid,
    action: &str,
    whiteboard_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        INSERT INTO audit_events (
            id, actor_id, project_id, organization_id, session_id, authentication_class,
            action, target_kind, target_id, outcome, metadata, channel,
            mcp_oauth_grant_id, external_agent_connection_id
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, 'whiteboard', $8, 'succeeded', '{}'::jsonb, $9, $10, $11)
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(caller.actor_id)
    .bind(project_id)
    .bind(organization_id)
    .bind(caller.session_id)
    .bind(caller.authentication_class)
    .bind(action)
    .bind(whiteboard_id)
    .bind(caller.channel)
    .bind(caller.via_grant_id)
    .bind(caller.connection_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
