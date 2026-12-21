//! The web app's routes for sheets (AWD-54 slice 2). Everyone in a project
//! reads its sheets; `sheets.edit` creates and changes them. Agents use the
//! tools in `mcp::sheet_tools`, over the same code (`sheets::apply`).
//!
//! Every write takes the project lock first, then the sheet's row, and is
//! idempotent by its `Idempotency-Key`. Open screens hear `sheet.updated`
//! with the new revision and read the tab they show again over these routes.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json_, json};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{
    Change, ChangeOutcome, CreateOutcome, ProblemKind, Sheet, SheetChange, SheetSummary,
    StoredCell, Tab,
    transfer::{self, Format},
};
use crate::{
    AppState,
    auth::{AuthenticatedActor, require_authenticated_write},
    conversations::parse_actor_kind,
    error::{ApiJson, ApiPath, ApiQuery, AppError},
    events::notice,
    idempotency::{
        IdempotencyKey, IdempotencyOutcome, IdempotencyReservation, RequestHash, complete, reserve,
        resource_bound_scope,
    },
    policy::Action,
    work_item_commands::{
        AuditAttribution, CommandActor, ProjectMembership, authorize_mutation, lock_membership,
        read_membership, record_audit_for, share_membership,
    },
};

/// Changed cells a write sends back; the screen refetches past this.
const MAX_ECHOED_CELLS: usize = 2_000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/projects/{project_id}/sheets",
            get(list_sheets).post(create_sheet),
        )
        .route(
            "/api/v1/projects/{project_id}/sheets/{sheet_id}",
            get(get_sheet).patch(update_sheet),
        )
        .route(
            "/api/v1/projects/{project_id}/sheets/import",
            post(import_sheet).layer(DefaultBodyLimit::max(transfer::MAX_IMPORT_BYTES + 1024)),
        )
        .route(
            "/api/v1/projects/{project_id}/sheets/{sheet_id}/changes",
            // A pasted block is one request, and a tab's worth of cells is more text than
            // other requests carry.
            post(change_sheet).layer(DefaultBodyLimit::max(MAX_CHANGE_BYTES)),
        )
        .route(
            "/api/v1/projects/{project_id}/sheets/{sheet_id}/export",
            get(export_sheet),
        )
}

/// The most bytes one request of changes carries: room for a block of
/// `MAX_CELLS` cells of ordinary length, and no more than an imported file.
pub const MAX_CHANGE_BYTES: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Access

fn browser_actor(
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
    project_id: Uuid,
) -> Result<CommandActor, AppError> {
    let request_id = headers
        .get(crate::REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 128)
        .map(str::to_owned);
    Ok(CommandActor {
        actor_id: principal.actor_id,
        actor_kind: parse_actor_kind(&principal.actor_kind)?,
        project_id,
        audit: AuditAttribution::Browser {
            session_id: principal.session_id,
            request_id,
        },
    })
}

fn allows(
    actor: &CommandActor,
    membership: &ProjectMembership,
    action: Action,
) -> Result<bool, AppError> {
    Ok(membership.enabled && authorize_mutation(actor, membership, action, None)?.is_allowed())
}

/// Whether the project can hold sheets: the Messages space can't.
async fn holds_sheets(connection: &mut PgConnection, project_id: Uuid) -> Result<bool, AppError> {
    Ok(
        sqlx::query_scalar::<_, String>("SELECT kind FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(&mut *connection)
            .await?
            .is_some_and(|kind| kind != "direct"),
    )
}

/// Whether someone who can see the project may change its sheets now.
async fn reader(
    connection: &mut PgConnection,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
    project_id: Uuid,
) -> Result<bool, AppError> {
    let membership = read_membership(connection, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    let actor = browser_actor(headers, principal, project_id)?;
    if !allows(&actor, &membership, Action::ProjectView)? {
        return Err(AppError::NotFound("project"));
    }
    if !holds_sheets(connection, project_id).await? {
        return Err(AppError::NotFound("project"));
    }
    Ok(allows(&actor, &membership, Action::SheetEdit)? && membership.project_archived_at.is_none())
}

/// How someone whose role doesn't edit sheets may change this one's cells
/// (C1.11): directly with edit-own on a sheet they made, as a proposal with
/// suggest, or not at all.
async fn cell_mode(
    connection: &mut PgConnection,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    sheet_id: Uuid,
) -> Result<Option<crate::access::WriteMode>, AppError> {
    let own = sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT created_by_actor_id FROM sheets WHERE id = $1",
    )
    .bind(sheet_id)
    .fetch_optional(&mut *connection)
    .await?
    .flatten()
        == Some(principal.actor_id);
    let caller =
        crate::access::Caller::person(principal.actor_id, parse_actor_kind(&principal.actor_kind)?);
    Ok(crate::access::write_mode(
        connection,
        &caller,
        "sheet",
        project_id,
        own,
        Some("sheets"),
    )
    .await?
    .ok()
    .map(|grant| grant.mode))
}

/// What a proposed cell change answers.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProposedBody {
    /// Unchanged: nothing is written until someone who edits accepts.
    revision: i64,
    /// None when it wouldn't change any cell.
    proposal_id: Option<Uuid>,
    proposed: Vec<super::proposals::ProposedCell>,
}

/// A write that holds the project lock and an idempotency reservation.
struct Write {
    transaction: Transaction<'static, Postgres>,
    reservation: IdempotencyReservation,
    actor: CommandActor,
    /// Whether the role edits sheets. Only a change to a sheet's cells gets
    /// this far without it, to be kept as a proposal or allowed on the
    /// caller's own sheet (C1.11).
    edits: bool,
}

impl Write {
    async fn finish<T: Serialize>(
        mut self,
        status: StatusCode,
        body: &T,
    ) -> Result<Response, AppError> {
        complete(&mut self.transaction, &self.reservation, status, body).await?;
        self.transaction.commit().await?;
        Ok((status, Json(body)).into_response())
    }

    /// The sheet's row, locked after the project lock.
    async fn sheet(&mut self, sheet_id: Uuid) -> Result<Sheet, AppError> {
        super::lock(&mut self.transaction, self.actor.project_id, sheet_id)
            .await?
            .ok_or(AppError::NotFound("sheet"))
    }
}

enum Started {
    Replay(Response),
    Write(Box<Write>),
}

/// What a write locks before the sheet's row (C1.12).
#[derive(Clone, Copy)]
enum ProjectLock {
    /// The project row: making, renaming, archiving or restoring a sheet
    /// checks per-project counts and unique names.
    Project,
    /// Only the membership, shared: cell and tab changes, so a long
    /// recalculation never holds up other writes in the project.
    Membership,
}

/// Checks the session, locks the project (or, for cell changes, only the
/// membership), authorizes `sheets.edit` (someone
/// who can't see the project gets not found, someone who can but may not
/// change sheets gets forbidden) and reserves the idempotency key. A
/// retried request gets the first response back.
async fn start_write<T: Serialize>(
    state: &AppState,
    headers: &HeaderMap,
    principal: &AuthenticatedActor,
    project_id: Uuid,
    scope: String,
    request: &T,
    lock: ProjectLock,
) -> Result<Started, AppError> {
    require_authenticated_write(state, headers, principal).await?;
    let key = IdempotencyKey::from_headers(headers)?;
    let request_hash = RequestHash::for_value(request)?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let membership = match lock {
        ProjectLock::Project => {
            lock_membership(&mut transaction, principal.actor_id, project_id).await?
        }
        ProjectLock::Membership => {
            share_membership(&mut transaction, principal.actor_id, project_id).await?
        }
    }
    .ok_or(AppError::NotFound("project"))?;
    let actor = browser_actor(headers, principal, project_id)?;
    if !allows(&actor, &membership, Action::ProjectView)? {
        return Err(AppError::NotFound("project"));
    }
    if !holds_sheets(&mut transaction, project_id).await? {
        return Err(AppError::NotFound("project"));
    }
    let edits = allows(&actor, &membership, Action::SheetEdit)?;
    if !edits && !matches!(lock, ProjectLock::Membership) {
        return Err(AppError::Forbidden);
    }
    if membership.project_archived_at.is_some() {
        return Err(AppError::ProjectArchived);
    }
    match reserve(
        &mut transaction,
        principal.actor_id,
        &scope,
        &key,
        request_hash,
    )
    .await?
    {
        IdempotencyOutcome::Replay(replay) => {
            let body: Json_ = replay.decode()?;
            transaction.commit().await?;
            Ok(Started::Replay(
                (replay.status(), Json(body)).into_response(),
            ))
        }
        IdempotencyOutcome::Reserved(reservation) => Ok(Started::Write(Box::new(Write {
            transaction,
            reservation,
            actor,
            edits,
        }))),
    }
}

macro_rules! begin {
    ($started:expr) => {
        match $started? {
            Started::Replay(response) => return Ok(response),
            Started::Write(write) => *write,
        }
    };
}

/// An error with a message written for the person, and optional details.
fn refusal(status: StatusCode, code: &str, message: impl Into<String>, details: Json_) -> Response {
    (
        status,
        Json(json!({ "error": { "code": code, "message": message.into(), "details": details } })),
    )
        .into_response()
}

fn invalid(field: &str, message: impl Into<String>) -> Response {
    refusal(
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
        message,
        json!({ "field": field }),
    )
}

fn name_message() -> String {
    format!(
        "Give it a name of 1 to {} characters, on one line.",
        super::MAX_NAME_CHARACTERS
    )
}

fn description_message() -> String {
    format!(
        "The description is one line of at most {} characters.",
        super::MAX_DESCRIPTION_CHARACTERS
    )
}

fn full_message() -> String {
    format!(
        "This project has as many active sheets as it can keep ({}). Archive one first.",
        super::MAX_ACTIVE_SHEETS
    )
}

// ---------------------------------------------------------------------------
// Bodies

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TabBody {
    id: Uuid,
    name: String,
    position: i32,
    structure_revision: i64,
    frozen_rows: i32,
    /// `{"<column number>": width}` for columns not at the default width.
    column_widths: Json_,
    /// Its conditional formats, the first that applies winning.
    conditional_formats: Json_,
    /// Its validation rules (dropdowns, checkboxes, limits).
    validations: Json_,
    /// The last row and column holding something (0 when it's empty).
    rows: i32,
    columns: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CellBody {
    row: i32,
    column: i32,
    /// Empty for a cell that only has a look.
    input: String,
    kind: String,
    value: Json_,
    revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<Json_>,
    /// The value as its number format shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    /// How it looks once conditional formats apply, when that differs.
    #[serde(skip_serializing_if = "Option::is_none")]
    conditional: Option<Json_>,
}

impl From<StoredCell> for CellBody {
    fn from(cell: StoredCell) -> Self {
        Self {
            row: cell.row_number,
            column: cell.column_number,
            input: cell.input,
            kind: cell.kind,
            value: cell.value,
            revision: cell.revision,
            format: cell.format,
            style: cell.style,
            display: cell.display,
            conditional: cell.conditional,
        }
    }
}

/// A sheet as its screen reads it: the sheet, its tabs, and every cell of
/// one tab (a tab holds at most `MAX_CELLS`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SheetBody {
    sheet: SheetSummary,
    tabs: Vec<TabBody>,
    tab: Uuid,
    cells: Vec<CellBody>,
    can_edit: bool,
    /// The role only suggests here: cell changes are kept as a proposal
    /// for someone who edits the sheet (C1.11).
    can_suggest: bool,
    /// The sheet's named ranges, by name (C1.20).
    ranges: Vec<super::ranges::NamedRange>,
    /// The sheet's charts, in order (C1.18).
    charts: Vec<super::charts::Chart>,
}

async fn sheet_body(
    connection: &mut PgConnection,
    sheet: &Sheet,
    tab: Option<&str>,
    (can_edit, can_suggest): (bool, bool),
) -> Result<SheetBody, AppError> {
    let tabs = super::tabs(&mut *connection, sheet.id).await?;
    let chosen = pick_tab(&tabs, tab).ok_or(AppError::NotFound("tab"))?;
    let chosen_id = chosen.id;
    let extents = sqlx::query_as::<_, (Uuid, i32, i32, i64)>(
        "SELECT tab_id, max(row_number), max(column_number), \
                count(*) FILTER (WHERE input <> '') \
         FROM sheet_cells WHERE sheet_id = $1 GROUP BY tab_id",
    )
    .bind(sheet.id)
    .fetch_all(&mut *connection)
    .await?;
    let cell_count = extents.iter().map(|(_, _, _, count)| count).sum();
    let cells = super::cells_in(
        &mut *connection,
        chosen_id,
        (1, super::MAX_ROWS),
        (1, super::MAX_COLUMNS),
        super::MAX_CELLS as i64,
        false,
    )
    .await?;
    let ranges = super::ranges::named(&mut *connection, sheet.id).await?;
    let charts = super::charts::list(&mut *connection, sheet.id).await?;
    Ok(SheetBody {
        sheet: SheetSummary {
            id: sheet.id.to_string(),
            name: sheet.name.clone(),
            description: sheet.description.clone(),
            tabs: tabs.iter().map(|tab| tab.name.clone()).collect(),
            cells: cell_count,
            revision: sheet.revision,
            archived: sheet.archived,
            is_template: sheet.is_template,
            created_at: sheet.created_at.clone(),
            updated_at: sheet.updated_at.clone(),
        },
        tabs: tabs
            .into_iter()
            .map(|tab| {
                let (rows, columns) = extents
                    .iter()
                    .find(|(id, ..)| *id == tab.id)
                    .map(|(_, rows, columns, _)| (*rows, *columns))
                    .unwrap_or((0, 0));
                TabBody {
                    id: tab.id,
                    name: tab.name,
                    position: tab.position,
                    structure_revision: tab.structure_revision,
                    frozen_rows: tab.frozen_rows,
                    column_widths: tab.column_widths,
                    conditional_formats: tab.conditional_formats,
                    validations: tab.validations,
                    rows,
                    columns,
                }
            })
            .collect(),
        tab: chosen_id,
        cells: cells.into_iter().map(CellBody::from).collect(),
        // Whether this person may change sheets: an archived one they can
        // restore. The screen keeps its cells read only while archived.
        can_edit,
        can_suggest,
        ranges,
        charts,
    })
}

/// A tab by ID or name (ignoring case), or the first one.
fn pick_tab<'a>(tabs: &'a [Tab], reference: Option<&str>) -> Option<&'a Tab> {
    match reference.map(str::trim).filter(|value| !value.is_empty()) {
        None => tabs.first(),
        Some(reference) => {
            let id = reference.parse::<Uuid>().ok();
            tabs.iter()
                .find(|tab| Some(tab.id) == id || tab.name.eq_ignore_ascii_case(reference))
        }
    }
}

// ---------------------------------------------------------------------------
// Sheets

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    include_archived: Option<bool>,
}

async fn list_sheets(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<Json_>, AppError> {
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    let can_edit = reader(&mut connection, &headers, &principal, project_id).await?;
    let sheets = super::list(
        &mut *connection,
        project_id,
        query.include_archived.unwrap_or(false),
    )
    .await?;
    Ok(Json(json!({ "sheets": sheets, "canEdit": can_edit })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SheetQuery {
    /// The tab whose cells come back, by ID or name; the first by default.
    tab: Option<String>,
}

async fn get_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, sheet_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(query): ApiQuery<SheetQuery>,
) -> Result<Json<SheetBody>, AppError> {
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    let can_edit = reader(&mut connection, &headers, &principal, project_id).await?;
    let sheet = super::find(&mut *connection, project_id, &sheet_id.to_string())
        .await?
        .filter(|sheet| sheet.id == sheet_id)
        .ok_or(AppError::NotFound("sheet"))?;
    let mode = if can_edit {
        None
    } else {
        cell_mode(&mut connection, &principal, project_id, sheet.id).await?
    };
    let open = !sheet.archived;
    let access = (
        can_edit || (open && mode == Some(crate::access::WriteMode::Direct)),
        open && mode == Some(crate::access::WriteMode::Propose),
    );
    Ok(Json(
        sheet_body(&mut connection, &sheet, query.tab.as_deref(), access).await?,
    ))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateSheetRequest {
    name: String,
    #[serde(default)]
    description: String,
}

async fn create_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<CreateSheetRequest>,
) -> Result<Response, AppError> {
    let Some(name) = super::normalize_name(&request.name) else {
        return Ok(invalid("name", name_message()));
    };
    let Some(description) = super::normalize_description(&request.description) else {
        return Ok(invalid("description", description_message()));
    };
    let mut write = begin!(
        start_write(
            &state,
            &headers,
            &principal,
            project_id,
            resource_bound_scope("projects", project_id, "sheets_create")?,
            &request,
            ProjectLock::Project,
        )
        .await
    );
    let sheet = match super::create(
        &mut write.transaction,
        project_id,
        principal.actor_id,
        &name,
        &description,
        super::FIRST_TAB_NAME,
    )
    .await?
    {
        CreateOutcome::Created(sheet) => sheet,
        CreateOutcome::NameTaken(sheet) => {
            return Ok(refusal(
                StatusCode::CONFLICT,
                "sheet_name_taken",
                format!("A sheet is already called \"{}\".", sheet.name),
                json!({ "field": "name" }),
            ));
        }
        CreateOutcome::ProjectFull => {
            return Ok(refusal(
                StatusCode::CONFLICT,
                "sheet_limit",
                full_message(),
                Json_::Null,
            ));
        }
    };
    record_audit_for(
        &mut write.transaction,
        &write.actor,
        "sheet",
        "sheet.created",
        sheet.id,
        json!({ "revision": sheet.revision, "cells": 0 }),
    )
    .await?;
    notice::sheet_updated(&mut write.transaction, project_id, sheet.id, sheet.revision).await?;
    let body = sheet_body(&mut write.transaction, &sheet, None, (true, false)).await?;
    write.finish(StatusCode::CREATED, &body).await
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateSheetRequest {
    name: Option<String>,
    description: Option<String>,
    archived: Option<bool>,
    /// The tab whose cells come back.
    tab: Option<String>,
}

async fn update_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, sheet_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<UpdateSheetRequest>,
) -> Result<Response, AppError> {
    let name = match request.name.as_deref() {
        Some(value) => match super::normalize_name(value) {
            Some(name) => Some(name),
            None => return Ok(invalid("name", name_message())),
        },
        None => None,
    };
    let description = match request.description.as_deref() {
        Some(value) => match super::normalize_description(value) {
            Some(description) => Some(description),
            None => return Ok(invalid("description", description_message())),
        },
        None => None,
    };
    let mut write = begin!(
        start_write(
            &state,
            &headers,
            &principal,
            project_id,
            resource_bound_scope("sheets", sheet_id, "update")?,
            &request,
            ProjectLock::Project,
        )
        .await
    );
    let sheet = write.sheet(sheet_id).await?;
    let change = SheetChange {
        name,
        description,
        archived: request.archived,
    };
    let sheet =
        match super::change(&mut write.transaction, &sheet, principal.actor_id, &change).await? {
            ChangeOutcome::Unchanged(sheet) => sheet,
            ChangeOutcome::Changed(sheet) => {
                record_audit_for(
                    &mut write.transaction,
                    &write.actor,
                    "sheet",
                    "sheet.changed",
                    sheet.id,
                    json!({ "revision": sheet.revision, "cells": 0 }),
                )
                .await?;
                notice::sheet_updated(&mut write.transaction, project_id, sheet.id, sheet.revision)
                    .await?;
                sheet
            }
            ChangeOutcome::NameTaken(taken) => {
                return Ok(refusal(
                    StatusCode::CONFLICT,
                    "sheet_name_taken",
                    format!("Another sheet here is called \"{}\".", taken.name),
                    json!({ "field": "name" }),
                ));
            }
            ChangeOutcome::ProjectFull => {
                return Ok(refusal(
                    StatusCode::CONFLICT,
                    "sheet_limit",
                    full_message(),
                    Json_::Null,
                ));
            }
        };
    let body = sheet_body(
        &mut write.transaction,
        &sheet,
        request.tab.as_deref(),
        (true, false),
    )
    .await?;
    write.finish(StatusCode::OK, &body).await
}

// ---------------------------------------------------------------------------
// Cells and tabs

/// One change from the grid. Tabs are named by ID (or name); rows and
/// columns are numbers from 1.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum ChangeRequest {
    #[serde(rename_all = "camelCase")]
    Cell {
        tab: String,
        row: i32,
        column: i32,
        /// What was typed; empty clears the cell.
        input: String,
        /// The sheet revision the cell was read at.
        if_revision: Option<i64>,
    },
    /// A block of inputs from the cell at `row`, `column`: a paste or a
    /// fill as one change, row by row, each row left to right.
    #[serde(rename_all = "camelCase")]
    Block {
        tab: String,
        row: i32,
        column: i32,
        rows: Vec<Vec<String>>,
        /// The sheet revision the cells were read at.
        if_revision: Option<i64>,
    },
    #[serde(rename_all = "camelCase")]
    InsertRows { tab: String, row: i32, count: i32 },
    #[serde(rename_all = "camelCase")]
    DeleteRows { tab: String, row: i32, count: i32 },
    #[serde(rename_all = "camelCase")]
    InsertColumns {
        tab: String,
        column: i32,
        count: i32,
    },
    #[serde(rename_all = "camelCase")]
    DeleteColumns {
        tab: String,
        column: i32,
        count: i32,
    },
    #[serde(rename_all = "camelCase")]
    AddTab { name: String },
    #[serde(rename_all = "camelCase")]
    RenameTab { tab: String, name: String },
    #[serde(rename_all = "camelCase")]
    RemoveTab { tab: String },
    #[serde(rename_all = "camelCase")]
    MoveTab { tab: String, position: i32 },
    #[serde(rename_all = "camelCase")]
    FreezeRows { tab: String, rows: i32 },
    #[serde(rename_all = "camelCase")]
    ColumnWidth {
        tab: String,
        column: i32,
        /// Pixels; null puts the column back to the default.
        width: Option<i32>,
    },
    /// Sort a block's rows by its columns: `by` is `[column, descending]`
    /// pairs, most important first.
    #[serde(rename_all = "camelCase")]
    Sort {
        tab: String,
        rows: (i32, i32),
        columns: (i32, i32),
        by: Vec<(i32, bool)>,
    },
    /// Number format and style for a block, `[first, last]` rows and
    /// columns.
    #[serde(rename_all = "camelCase")]
    Format {
        tab: String,
        rows: (i32, i32),
        columns: (i32, i32),
        look: super::LookInput,
    },
    /// Replace a tab's conditional formats.
    #[serde(rename_all = "camelCase")]
    ConditionalFormats {
        tab: String,
        rules: Vec<super::conditional::ConditionalRule>,
    },
    /// Replace a tab's validation rules.
    #[serde(rename_all = "camelCase")]
    Validations {
        tab: String,
        rules: Vec<super::validation::ValidationRule>,
    },
}

impl ChangeRequest {
    /// The changes it stands for (a block is its cells; anything else is
    /// one), or the field that's wrong and why.
    fn into_changes(self) -> Result<Vec<Change>, (&'static str, String)> {
        match self {
            Self::Block {
                tab,
                row,
                column,
                rows,
                if_revision,
            } => super::block_changes(&Some(tab), (row, column), &rows, if_revision)
                .map_err(|message| ("rows", message)),
            other => other.into_change().map(|change| vec![change]),
        }
    }

    /// The change, or the look field that's wrong and why.
    fn into_change(self) -> Result<Change, (&'static str, String)> {
        Ok(match self {
            Self::Block { .. } => {
                return Err(("rows", "A block is written out by into_changes.".to_owned()));
            }
            Self::Cell {
                tab,
                row,
                column,
                input,
                if_revision,
            } => Change::Cell {
                tab: Some(tab),
                row,
                column,
                input,
                if_revision,
            },
            Self::InsertRows { tab, row, count } => Change::InsertRows {
                tab: Some(tab),
                row,
                count,
            },
            Self::DeleteRows { tab, row, count } => Change::DeleteRows {
                tab: Some(tab),
                row,
                count,
            },
            Self::InsertColumns { tab, column, count } => Change::InsertColumns {
                tab: Some(tab),
                column,
                count,
            },
            Self::DeleteColumns { tab, column, count } => Change::DeleteColumns {
                tab: Some(tab),
                column,
                count,
            },
            Self::AddTab { name } => Change::AddTab { name },
            Self::RenameTab { tab, name } => Change::RenameTab {
                tab: Some(tab),
                name,
            },
            Self::RemoveTab { tab } => Change::RemoveTab { tab: Some(tab) },
            Self::MoveTab { tab, position } => Change::MoveTab {
                tab: Some(tab),
                position,
            },
            Self::FreezeRows { tab, rows } => Change::FreezeRows {
                tab: Some(tab),
                rows,
            },
            Self::ColumnWidth { tab, column, width } => Change::ColumnWidth {
                tab: Some(tab),
                column,
                width,
            },
            Self::Sort {
                tab,
                rows,
                columns,
                by,
            } => Change::Sort {
                tab: Some(tab),
                rows,
                columns,
                by,
            },
            Self::Format {
                tab,
                rows,
                columns,
                look,
            } => Change::Format {
                tab: Some(tab),
                rows,
                columns,
                patch: look.patch()?,
            },
            Self::ConditionalFormats { tab, rules } => Change::ConditionalFormats {
                tab: Some(tab),
                rules,
            },
            Self::Validations { tab, rules } => Change::Validations {
                tab: Some(tab),
                rules,
            },
        })
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeSheetRequest {
    changes: Vec<ChangeRequest>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangedCellBody {
    tab: String,
    row: i32,
    column: i32,
    input: Option<String>,
    kind: &'static str,
    value: Json_,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style: Option<super::CellStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    conditional: Option<super::CellStyle>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangeSheetBody {
    revision: i64,
    /// The revision this write started from: equal to `revision` when it
    /// changed nothing, so the caller knows whether the revision is its own.
    previous_revision: i64,
    inputs_changed: usize,
    values_changed: usize,
    /// Cells whose number format or style changed.
    looks_changed: usize,
    /// Tabs were added, removed, renamed, moved or resized, or rows and
    /// columns moved: read the sheet again rather than patching cells.
    tabs_changed: bool,
    /// The cells that changed, by tab name, when there were few enough.
    changed: Vec<ChangedCellBody>,
    /// More cells changed than `changed` holds.
    truncated: bool,
}

async fn change_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, sheet_id)): ApiPath<(Uuid, Uuid)>,
    ApiJson(request): ApiJson<ChangeSheetRequest>,
) -> Result<Response, AppError> {
    if request.changes.is_empty() {
        return Ok(invalid("changes", "Send at least one change."));
    }
    if request.changes.len() > super::MAX_CHANGES {
        return Ok(invalid(
            "changes",
            format!("Send at most {} changes at once.", super::MAX_CHANGES),
        ));
    }
    let mut write = begin!(
        start_write(
            &state,
            &headers,
            &principal,
            project_id,
            resource_bound_scope("sheets", sheet_id, "changes")?,
            &request,
            ProjectLock::Membership,
        )
        .await
    );
    let sheet = write.sheet(sheet_id).await?;
    if sheet.archived {
        return Ok(refusal(
            StatusCode::CONFLICT,
            "sheet_archived",
            format!("{} is archived. Restore it to change it.", sheet.name),
            Json_::Null,
        ));
    }
    let mut changes = Vec::with_capacity(request.changes.len());
    // Which change as sent each one came from: a block is many.
    let mut sent_as = Vec::with_capacity(request.changes.len());
    for (index, change) in request.changes.iter().cloned().enumerate() {
        let block = matches!(change, ChangeRequest::Block { .. });
        match change.into_changes() {
            Ok(written) => {
                sent_as.extend(std::iter::repeat_n(index, written.len()));
                changes.extend(written);
            }
            Err((field, message)) => {
                let field = if block {
                    format!("changes[{index}].{field}")
                } else {
                    format!("changes[{index}].look.{field}")
                };
                return Ok(refusal(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "validation_failed",
                    format!("Nothing was saved. {message}"),
                    json!({ "field": field, "index": index }),
                ));
            }
        }
    }
    if !write.edits {
        match cell_mode(&mut write.transaction, &principal, project_id, sheet.id).await? {
            Some(crate::access::WriteMode::Direct) => {}
            Some(crate::access::WriteMode::Propose) => {
                return propose_changes(write, &principal, &sheet, &changes).await;
            }
            None => return Err(AppError::Forbidden),
        }
    }
    let applied = match super::apply(
        &mut write.transaction,
        &sheet,
        principal.actor_id,
        &changes,
        MAX_ECHOED_CELLS,
    )
    .await?
    {
        Ok(applied) => applied,
        Err(problem) => {
            let (status, code) = match problem.kind {
                ProblemKind::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "validation_failed"),
                ProblemKind::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                ProblemKind::Conflict => (StatusCode::CONFLICT, "sheet_conflict"),
                ProblemKind::Full => (StatusCode::CONFLICT, "sheet_limit"),
            };
            return Ok(refusal(
                status,
                code,
                format!("Nothing was saved. {}", problem.message),
                {
                    let index = sent_as.get(problem.index).copied().unwrap_or(problem.index);
                    json!({ "field": format!("changes[{index}]"), "index": index })
                },
            ));
        }
    };
    if applied.revision != sheet.revision {
        record_audit_for(
            &mut write.transaction,
            &write.actor,
            "sheet",
            "sheet.changed",
            sheet.id,
            json!({ "revision": applied.revision, "cells": applied.inputs_changed }),
        )
        .await?;
        notice::sheet_updated(
            &mut write.transaction,
            project_id,
            sheet.id,
            applied.revision,
        )
        .await?;
    }
    let body = ChangeSheetBody {
        revision: applied.revision,
        previous_revision: sheet.revision,
        inputs_changed: applied.inputs_changed,
        values_changed: applied.values_changed,
        looks_changed: applied.looks_changed,
        tabs_changed: applied.tabs_changed,
        truncated: applied.changed.len()
            < applied.inputs_changed + applied.values_changed + applied.looks_changed,
        changed: applied
            .changed
            .into_iter()
            .map(|cell| ChangedCellBody {
                tab: cell.tab,
                row: cell.row,
                column: cell.column,
                input: cell.input,
                kind: cell.value.kind(),
                value: cell.value.to_json(),
                format: cell.look.format,
                style: (!cell.look.style.is_plain()).then_some(cell.look.style),
                display: cell.display,
                conditional: cell.conditional,
            })
            .collect(),
    };
    write.finish(StatusCode::OK, &body).await
}

/// Cell changes from someone whose role only suggests: kept as a proposal
/// for someone who edits the sheet (C1.11).
async fn propose_changes(
    mut write: Write,
    principal: &AuthenticatedActor,
    sheet: &Sheet,
    changes: &[Change],
) -> Result<Response, AppError> {
    use super::proposals::Proposed;
    let author = crate::memory::browser_writer(principal)?;
    let (proposal_id, proposed) = match super::proposals::propose(
        &mut write.transaction,
        author,
        sheet,
        changes,
        None,
    )
    .await?
    {
        Proposed::Made { id, cells } => (Some(id), cells),
        Proposed::Unchanged => (None, Vec::new()),
        Proposed::Refused(message) => {
            return Ok(refusal(
                StatusCode::FORBIDDEN,
                "suggest_only",
                message,
                Json_::Null,
            ));
        }
        Proposed::Problem(problem) => {
            let (status, code) = match problem.kind {
                ProblemKind::Invalid => (StatusCode::UNPROCESSABLE_ENTITY, "validation_failed"),
                ProblemKind::NotFound => (StatusCode::NOT_FOUND, "not_found"),
                ProblemKind::Conflict => (StatusCode::CONFLICT, "sheet_conflict"),
                ProblemKind::Full => (StatusCode::CONFLICT, "sheet_limit"),
            };
            return Ok(refusal(
                status,
                code,
                format!("Nothing was proposed. {}", problem.message),
                json!({ "field": format!("changes[{}]", problem.index), "index": problem.index }),
            ));
        }
    };
    if let Some(id) = proposal_id {
        record_audit_for(
            &mut write.transaction,
            &write.actor,
            "proposal",
            "sheet.proposal_created",
            id,
            json!({ "sheet": sheet.id, "cells": proposed.len() }),
        )
        .await?;
    }
    let body = ProposedBody {
        revision: sheet.revision,
        proposal_id,
        proposed,
    };
    write.finish(StatusCode::OK, &body).await
}

// ---------------------------------------------------------------------------
// Files

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportQuery {
    name: String,
    /// "xlsx" or "csv".
    format: String,
}

/// What an import's idempotency key is bound to: the file by its digest.
#[derive(Serialize)]
struct ImportRecord<'a> {
    name: &'a str,
    format: &'a str,
    sha256: String,
}

/// A new sheet from an Excel (.xlsx) or CSV file sent as the body.
async fn import_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
    ApiQuery(query): ApiQuery<ImportQuery>,
    body: Bytes,
) -> Result<Response, AppError> {
    let Some(name) = super::normalize_name(&query.name) else {
        return Ok(invalid("name", name_message()));
    };
    let Some(format) = Format::parse(&query.format) else {
        return Ok(invalid("format", "Import an Excel (.xlsx) or CSV file."));
    };
    if body.is_empty() {
        return Ok(invalid("file", "That file is empty."));
    }
    if body.len() > transfer::MAX_IMPORT_BYTES {
        return Ok(invalid("file", transfer::too_large()));
    }
    let record = ImportRecord {
        name: &name,
        format: format.extension(),
        sha256: hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&body)),
    };
    // Read the file before taking any lock: it's the slow part.
    let bytes = body.clone();
    let read = tokio::task::spawn_blocking(move || {
        transfer::read(
            &super::engine::IronCalc,
            format,
            &bytes,
            super::FIRST_TAB_NAME,
        )
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "sheet import stopped");
        AppError::Internal("sheet import stopped")
    })?;
    let tabs = match read {
        Ok(tabs) => tabs,
        Err(message) => return Ok(invalid("file", message)),
    };
    let mut write = begin!(
        start_write(
            &state,
            &headers,
            &principal,
            project_id,
            resource_bound_scope("projects", project_id, "sheets_import")?,
            &record,
            ProjectLock::Project,
        )
        .await
    );
    let sheet = match super::create(
        &mut write.transaction,
        project_id,
        principal.actor_id,
        &name,
        "",
        super::FIRST_TAB_NAME,
    )
    .await?
    {
        CreateOutcome::Created(sheet) => sheet,
        CreateOutcome::NameTaken(sheet) => {
            return Ok(refusal(
                StatusCode::CONFLICT,
                "sheet_name_taken",
                format!("A sheet is already called \"{}\".", sheet.name),
                json!({ "field": "name" }),
            ));
        }
        CreateOutcome::ProjectFull => {
            return Ok(refusal(
                StatusCode::CONFLICT,
                "sheet_limit",
                full_message(),
                Json_::Null,
            ));
        }
    };
    let changes = transfer::changes_for(super::FIRST_TAB_NAME, &tabs);
    let applied = match super::apply_import(
        &mut write.transaction,
        &sheet,
        principal.actor_id,
        &changes,
        0,
    )
    .await?
    {
        Ok(applied) => applied,
        Err(problem) => {
            return Ok(invalid(
                "file",
                format!("That file can't be a sheet. {}", problem.message),
            ));
        }
    };
    record_audit_for(
        &mut write.transaction,
        &write.actor,
        "sheet",
        "sheet.created",
        sheet.id,
        json!({
            "revision": applied.revision,
            "cells": applied.inputs_changed,
            "importedFrom": format.extension(),
        }),
    )
    .await?;
    notice::sheet_updated(
        &mut write.transaction,
        project_id,
        sheet.id,
        applied.revision,
    )
    .await?;
    let sheet = write.sheet(sheet.id).await?;
    let body = sheet_body(&mut write.transaction, &sheet, None, (true, false)).await?;
    write.finish(StatusCode::CREATED, &body).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportQuery {
    /// "xlsx" (every tab) or "csv" (one tab).
    format: String,
    /// For CSV, the tab by ID or name; the first by default.
    tab: Option<String>,
}

/// A file name made of the sheet's name, safe in a header.
fn file_name(name: &str, extension: &str) -> String {
    let stem = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, ' ' | '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stem = stem.trim_matches(|character| character == ' ' || character == '.');
    format!(
        "{}.{extension}",
        if stem.is_empty() { "sheet" } else { stem }
    )
}

/// A sheet as a file's bytes with the name it takes (without extension):
/// every tab as an Excel file, or one tab's values as CSV (the first tab,
/// or `tab` by ID or name; `None` when the sheet has no such tab).
pub async fn sheet_file(
    connection: &mut sqlx::PgConnection,
    sheet: &Sheet,
    format: Format,
    tab: Option<&str>,
) -> Result<Option<(Vec<u8>, String)>, AppError> {
    let tabs = super::tabs(&mut *connection, sheet.id).await?;
    let cells = super::cells(&mut *connection, sheet.id).await?;
    let of = |tab: &Tab| {
        cells
            .iter()
            .filter(|cell| cell.tab_id == tab.id)
            .collect::<Vec<_>>()
    };
    let (bytes, name) = match format {
        Format::Csv => {
            let Some(tab) = pick_tab(&tabs, tab) else {
                return Ok(None);
            };
            let bytes = transfer::csv_of(&of(tab)).map_err(|error| {
                tracing::error!(%error, "sheet CSV export failed");
                AppError::Internal("sheet CSV export failed")
            })?;
            let name = if tabs.len() > 1 {
                format!("{} - {}", sheet.name, tab.name)
            } else {
                sheet.name.clone()
            };
            (bytes, name)
        }
        Format::Xlsx => {
            let inputs = tabs
                .iter()
                .map(|tab| transfer::input_of(&tab.name, &of(tab), tab.rules()))
                .collect::<Vec<_>>();
            let bytes = tokio::task::spawn_blocking(move || {
                use super::engine::FormulaEngine;
                super::engine::IronCalc.to_xlsx(&inputs)
            })
            .await
            .map_err(|error| {
                tracing::error!(%error, "sheet export stopped");
                AppError::Internal("sheet export stopped")
            })?
            .map_err(|error| {
                tracing::error!(message = %error.message, "sheet export failed");
                AppError::Internal("sheet export failed")
            })?;
            (bytes, sheet.name.clone())
        }
    };
    Ok(Some((bytes, name)))
}

/// A sheet file's name, safe in a header and in a store.
pub fn sheet_file_name(name: &str, format: Format) -> String {
    file_name(name, format.extension())
}

/// The sheet as an Excel file, or one tab's values as CSV, to download.
async fn export_sheet(
    State(state): State<AppState>,
    headers: HeaderMap,
    principal: AuthenticatedActor,
    ApiPath((project_id, sheet_id)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(query): ApiQuery<ExportQuery>,
) -> Result<Response, AppError> {
    let Some(format) = Format::parse(&query.format) else {
        return Ok(invalid("format", "Export as xlsx or csv."));
    };
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    reader(&mut connection, &headers, &principal, project_id).await?;
    let sheet = super::find(&mut *connection, project_id, &sheet_id.to_string())
        .await?
        .filter(|sheet| sheet.id == sheet_id)
        .ok_or(AppError::NotFound("sheet"))?;
    let (bytes, name) = sheet_file(&mut connection, &sheet, format, query.tab.as_deref())
        .await?
        .ok_or(AppError::NotFound("tab"))?;
    let disposition = format!(
        "attachment; filename=\"{}\"",
        file_name(&name, format.extension())
    );
    let mut response = bytes.into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).map_err(|_| AppError::Internal("export file name"))?,
    );
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;

    #[test]
    fn grid_changes_read_as_tagged_objects() {
        let request: ChangeSheetRequest = serde_json::from_value(json!({
            "changes": [
                {"type": "cell", "tab": "Sheet1", "row": 2, "column": 3, "input": "=A1", "ifRevision": 4},
                {"type": "insertRows", "tab": "Sheet1", "row": 2, "count": 1},
                {"type": "columnWidth", "tab": "Sheet1", "column": 1, "width": null},
            ]
        }))
        .expect("changes parse");
        assert!(matches!(
            request.changes[0].clone().into_change().expect("cell"),
            Change::Cell {
                row: 2,
                column: 3,
                if_revision: Some(4),
                ..
            }
        ));
        assert!(matches!(
            request.changes[2].clone().into_change().expect("width"),
            Change::ColumnWidth { width: None, .. }
        ));
        let format: ChangeSheetRequest = serde_json::from_value(json!({
            "changes": [
                {"type": "format", "tab": "Sheet1", "rows": [2, 40], "columns": [2, 2],
                 "look": {"numberFormat": "0.0%", "bold": true, "fill": "#ffeeaa"}},
                {"type": "format", "tab": "Sheet1", "rows": [1, 1], "columns": [1, 1],
                 "look": {"fill": "yellow"}},
            ]
        }))
        .expect("formats parse");
        let Change::Format { rows, patch, .. } =
            format.changes[0].clone().into_change().expect("format")
        else {
            panic!("a format change");
        };
        assert_eq!(rows, (2, 40));
        assert_eq!(patch.format, Some(Some("0.0%".to_owned())));
        assert_eq!(patch.fill, Some(Some("#FFEEAA".to_owned())));
        assert_eq!(
            format.changes[1]
                .clone()
                .into_change()
                .err()
                .map(|(field, _)| field),
            Some("fill")
        );
        let unknown = serde_json::from_value::<ChangeSheetRequest>(json!({
            "changes": [{"type": "cell", "tab": "Sheet1", "row": 1, "column": 1, "input": "", "extra": 1}]
        }));
        assert!(unknown.is_err());
    }

    #[test]
    fn export_file_names_are_safe_in_a_header() {
        assert_eq!(file_name("Budget 2026", "xlsx"), "Budget 2026.xlsx");
        assert_eq!(file_name("Q1 \"plan\"/é", "csv"), "Q1 _plan___.csv");
        assert_eq!(file_name("...", "csv"), "sheet.csv");
    }

    #[test]
    fn a_tab_is_found_by_id_or_name() {
        let tab = |name: &str| Tab {
            id: Uuid::now_v7(),
            name: name.to_owned(),
            position: 0,
            structure_revision: 1,
            frozen_rows: 1,
            column_widths: Json_::Object(Map::new()),
            conditional_formats: Json_::Array(Vec::new()),
            validations: Json_::Array(Vec::new()),
        };
        let tabs = vec![tab("Summary"), tab("Data")];
        assert_eq!(
            pick_tab(&tabs, None).map(|tab| tab.name.as_str()),
            Some("Summary")
        );
        assert_eq!(
            pick_tab(&tabs, Some("data")).map(|tab| tab.name.as_str()),
            Some("Data")
        );
        let id = tabs[1].id.to_string();
        assert_eq!(
            pick_tab(&tabs, Some(&id)).map(|tab| tab.name.as_str()),
            Some("Data")
        );
        assert!(pick_tab(&tabs, Some("Nope")).is_none());
    }
}
