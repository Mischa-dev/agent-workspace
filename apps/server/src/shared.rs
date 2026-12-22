//! What a link opens (K1.32, C1.27, AWD-340). Someone who could change a
//! page, a sheet, a whiteboard or an artifact made a link to it
//! (`crate::access::sharing`); whoever holds the link reads that one thing
//! as it is now, and nothing from around it: no comments, history, people,
//! the space it is in or anything it links to.
//!
//! - `GET /api/v1/shared/{token}` for any signed-in account with a working
//!   link.
//! - `GET /api/v1/public/things/{token}` for anyone, signed in or not, with
//!   a link made public.
//! - `…/{token}/files/{file_id}` under either, for a picture the opened
//!   page shows. No other file is served by a link.
//!
//! A link stops opening its thing when it is revoked or runs out, while the
//! thing's module is off where it is, when the thing is archived, kept to
//! chosen people, or moved to another space. Holding a link never makes
//! someone a reader of the space: every answer here is read for nobody
//! ([`source`]), not for the caller.
//!
//! `shared_thing_duplicate` is "Save to my space": a member of the thing's workspace
//! who holds a working link takes a copy into a space of their own.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    AppState,
    access::sharing::{self, Opened, ThingKind},
    auth::AuthenticatedActor,
    error::{ApiPath, ApiQuery, AppError},
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
    spaces::moving::{Audience, audience_of},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/shared/{token}", get(open_shared_http))
        .route("/api/v1/public/things/{token}", get(open_public_http))
        .route(
            "/api/v1/shared/{token}/files/{file_id}",
            get(shared_picture_http),
        )
        .route(
            "/api/v1/public/things/{token}/files/{file_id}",
            get(public_picture_http),
        )
}

pub fn register_ops(registry: &mut Registry) {
    registry.add::<SharedCopy>();
}

/// What a link shows of the thing it opens.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SharedThing {
    Page(SharedPage),
    Sheet(crate::sheets::shared::SharedSheet),
    Whiteboard(crate::whiteboards::SharedBoard),
    Artifact(crate::artifacts::shared::SharedArtifact),
}

/// A page as a link opens it: its words, and the pictures they show.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedPage {
    id: Uuid,
    title: String,
    /// Markdown.
    body: String,
    /// The files the link serves: the page's own pictures that its text
    /// shows. Each is read at this link's `/files/{id}`.
    pictures: Vec<Uuid>,
    updated_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedAnswer {
    #[serde(flatten)]
    thing: SharedThing,
    /// The thing's workspace, told only to a signed-in member of it: they
    /// can take a copy into their own space there (`shared_thing_duplicate`).
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_id: Option<Uuid>,
    /// Its name in addresses, told with `workspace_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace_slug: Option<String>,
}

/// The thing a link opens, as far as a link may open it now.
pub(crate) struct Source {
    pub workspace: Uuid,
    pub title: String,
    pub updated_at: String,
}

/// The thing, while a link may open it: it is there and not archived (an
/// artifact is kept, not scratch), its module is on in its workspace and
/// space, and it is open to everyone in its space. Every way a link is
/// used, to read or to copy, passes this.
pub(crate) async fn source(
    connection: &mut PgConnection,
    kind: ThingKind,
    id: Uuid,
) -> Result<Option<Source>, AppError> {
    let sql = match kind {
        // A conversation's memory page follows its conversation; no link
        // opens it.
        ThingKind::Page => {
            "SELECT project.organization_id, page.project_id, page.title, page.updated_at::text \
             FROM project_pages page JOIN projects project ON project.id = page.project_id \
             WHERE page.id = $1 AND page.archived_at IS NULL \
               AND page.memory_for_kind IS DISTINCT FROM 'conversation' \
               AND module_part_on('page', page.id)"
        }
        ThingKind::Sheet => {
            "SELECT workspace_id, project_id, name, updated_at::text FROM sheets \
             WHERE id = $1 AND archived_at IS NULL AND NOT is_template"
        }
        ThingKind::Whiteboard => {
            "SELECT organization_id, project_id, title, updated_at::text FROM whiteboards \
             WHERE id = $1 AND deleted_at IS NULL AND NOT is_template"
        }
        ThingKind::Artifact => {
            "SELECT workspace_id, space_id, title, updated_at::text FROM artifacts \
             WHERE id = $1 AND archived_at IS NULL AND retention <> 'scratch' \
               AND NOT is_template"
        }
    };
    let Some((workspace, space, title, updated_at)) =
        sqlx::query_as::<_, (Uuid, Uuid, String, String)>(sql)
            .bind(id)
            .fetch_optional(&mut *connection)
            .await?
    else {
        return Ok(None);
    };
    if !sharing::link_opens(connection, kind, workspace, space, id).await? {
        return Ok(None);
    }
    Ok(Some(Source {
        workspace,
        title,
        updated_at,
    }))
}

/// What the link shows. `viewer` is the signed-in account that asked, if
/// one did; nothing is read with their access.
async fn open(
    state: &AppState,
    opened: &Opened,
    viewer: Option<Uuid>,
    dark: bool,
) -> Result<SharedAnswer, AppError> {
    let gone = AppError::NotFound("link");
    let Some(kind) = ThingKind::from_key(&opened.kind) else {
        return Err(gone);
    };
    let id = opened.thing;
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    let Some(source) = source(&mut connection, kind, id).await? else {
        return Err(gone);
    };
    // A signed-in member of the thing's workspace is told which it is.
    let slug = match viewer {
        Some(viewer) => {
            sqlx::query_scalar::<_, String>(
                "SELECT workspace.slug FROM organizations workspace \
             JOIN organization_memberships membership \
               ON membership.organization_id = workspace.id \
             WHERE workspace.id = $1 AND membership.actor_id = $2 AND membership.enabled",
            )
            .bind(source.workspace)
            .bind(viewer)
            .fetch_optional(&mut *connection)
            .await?
        }
        None => None,
    };
    let Source {
        workspace,
        title,
        updated_at,
        ..
    } = source;
    let thing = match kind {
        ThingKind::Page => {
            let body = sqlx::query_scalar::<_, String>(
                "SELECT body FROM project_pages WHERE id = $1 AND archived_at IS NULL",
            )
            .bind(id)
            .fetch_optional(&mut *connection)
            .await?
            .ok_or(gone)?;
            let pictures =
                crate::memory::page_copy::shown_pictures(&mut connection, id, &body).await?;
            SharedThing::Page(SharedPage {
                id,
                title,
                body,
                pictures,
                updated_at,
            })
        }
        ThingKind::Sheet => SharedThing::Sheet(
            crate::sheets::shared::view(&mut connection, id, title, updated_at).await?,
        ),
        ThingKind::Whiteboard => {
            // The picture is drawn from the pool, outside this transaction.
            connection.commit().await?;
            let board = crate::whiteboards::shared_view(state, id, title, updated_at, dark).await?;
            return Ok(SharedAnswer {
                thing: SharedThing::Whiteboard(board),
                workspace_id: slug.as_ref().map(|_| workspace),
                workspace_slug: slug,
            });
        }
        ThingKind::Artifact => SharedThing::Artifact(
            crate::artifacts::shared::view(
                state,
                &mut connection,
                id,
                title,
                updated_at,
                opened.grant,
                viewer,
            )
            .await?
            .ok_or(gone)?,
        ),
    };
    connection.commit().await?;
    Ok(SharedAnswer {
        thing,
        workspace_id: slug.as_ref().map(|_| workspace),
        workspace_slug: slug,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OpenQuery {
    /// Draw a whiteboard for a dark page.
    dark: Option<bool>,
}

/// A link's answer is its holder's alone and changes with the thing.
fn answer(shared: SharedAnswer) -> Response {
    let mut response = Json(shared).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// The thing a link someone made opens (K1.32): any signed-in account with
/// the link reads that one thing and nothing else.
async fn open_shared_http(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(token): ApiPath<String>,
    ApiQuery(query): ApiQuery<OpenQuery>,
) -> Result<Response, AppError> {
    // A link's token names the one row it opens, before any scope is known.
    crate::tenancy::system("auth.link", async {
        let opened = sharing::by_link(&state.pool, &token)
            .await?
            .ok_or(AppError::NotFound("link"))?;
        let dark = query.dark.unwrap_or(false);
        Ok(answer(
            open(&state, &opened, Some(principal.actor_id), dark).await?,
        ))
    })
    .await
}

/// The thing a public link opens (C1.27): anyone who has it, signed in or
/// not, reads that one thing and nothing else.
async fn open_public_http(
    State(state): State<AppState>,
    ApiPath(token): ApiPath<String>,
    ApiQuery(query): ApiQuery<OpenQuery>,
) -> Result<Response, AppError> {
    // A link's token names the one row it opens, before any scope is known.
    crate::tenancy::system("auth.link", async {
        let opened = sharing::by_link(&state.pool, &token)
            .await?
            .filter(|opened| opened.public)
            .ok_or(AppError::NotFound("link"))?;
        let dark = query.dark.unwrap_or(false);
        Ok(answer(open(&state, &opened, None, dark).await?))
    })
    .await
}

/// A picture of the page a link opens. A link serves the pictures its page
/// shows and no other file: the same gate as the page ([`source`]), then
/// the file must be one of [`crate::memory::page_copy::shown_pictures`].
/// The address alone opens nothing: without a working link to that page
/// there is no picture.
async fn picture(state: &AppState, opened: &Opened, file_id: Uuid) -> Result<Response, AppError> {
    let gone = AppError::NotFound("file");
    if ThingKind::from_key(&opened.kind) != Some(ThingKind::Page) {
        return Err(gone);
    }
    let mut connection = crate::db::scoped_tx(&state.pool).await?;
    if source(&mut connection, ThingKind::Page, opened.thing)
        .await?
        .is_none()
    {
        return Err(gone);
    }
    let Some(body) = sqlx::query_scalar::<_, String>(
        "SELECT body FROM project_pages WHERE id = $1 AND archived_at IS NULL",
    )
    .bind(opened.thing)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Err(gone);
    };
    let shown =
        crate::memory::page_copy::shown_pictures(&mut connection, opened.thing, &body).await?;
    if !shown.contains(&file_id) {
        return Err(gone);
    }
    let row = crate::files::stored_picture(&mut connection, file_id)
        .await?
        .ok_or(gone)?;
    connection.commit().await?;
    // The bytes are read outside the transaction. A picture is shown, never
    // downloaded or run: its stored type is an image's, served inline.
    crate::files::http::serve(
        state,
        &row.store_id,
        &row.storage_key,
        crate::files::served_content_type(&row),
        &row.name,
        false,
    )
    .await
}

async fn shared_picture_http(
    State(state): State<AppState>,
    _principal: AuthenticatedActor,
    ApiPath((token, file_id)): ApiPath<(String, Uuid)>,
) -> Result<Response, AppError> {
    // A link's token names the one row it opens, before any scope is known.
    crate::tenancy::system("auth.link", async {
        let opened = sharing::by_link(&state.pool, &token)
            .await?
            .ok_or(AppError::NotFound("file"))?;
        picture(&state, &opened, file_id).await
    })
    .await
}

async fn public_picture_http(
    State(state): State<AppState>,
    ApiPath((token, file_id)): ApiPath<(String, Uuid)>,
) -> Result<Response, AppError> {
    // A link's token names the one row it opens, before any scope is known.
    crate::tenancy::system("auth.link", async {
        let opened = sharing::by_link(&state.pool, &token)
            .await?
            .filter(|opened| opened.public)
            .ok_or(AppError::NotFound("file"))?;
        picture(&state, &opened, file_id).await
    })
    .await
}

// ---------------------------------------------------------------------------
// shared_thing_duplicate

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SharedCopyInput {
    /// The link's secret: the last part of a shared address (`aw_ln_…`).
    pub token: String,
    /// The space the copy goes in: its id, link or key, or "me" for your
    /// own space.
    pub to_space_id: IdRef,
}

impl Targeted for SharedCopyInput {
    fn target(&self) -> Target {
        Target::Space(self.to_space_id.id())
    }
}

/// The copy, and who can open it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SharedCopied {
    /// The copy's id.
    #[schemars(with = "String")]
    pub id: Uuid,
    pub kind: ThingKind,
    pub title: String,
    /// The space the copy is in.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// Who can open what is in that space.
    pub audience: Audience,
}

pub struct SharedCopy;

impl Operation for SharedCopy {
    const NAME: &'static str = "shared_thing_duplicate";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "workspace";
    // Holding the link is what reads the original; making that kind of
    // thing where the copy goes is checked there.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Save what a link opens";
    const DESCRIPTION: &'static str = "Copy the page, sheet, whiteboard or artifact a share link \
        opens into a space of yours (toSpaceId; \"me\" is your own space, where only you can \
        open it). The copy is what the link shows now and no more: a page's text (its \
        pictures and attached files stay with the original), a sheet's values (never a \
        formula; of a sheet bigger than a shared view shows, the cells the view shows), a \
        board's drawing with the pictures in it, an artifact's current design (reading \
        only the sources you can open yourself). Comments, \
        history, responses, votes and other people's access stay with the original, which isn't \
        changed and doesn't learn of the copy. Works for a link to something in this \
        workspace, while the link still opens it. Needs a role that can make that kind of \
        thing where the copy goes.";
    const EMITS: &'static [&'static str] = &[
        "doc.tree_changed",
        "page.updated",
        "sheet.updated",
        "whiteboard.updated",
        "file.attached",
        "artifact.created",
    ];

    type Input = SharedCopyInput;
    type Output = SharedCopied;

    async fn run(call: &mut OpCall<'_>, input: SharedCopyInput) -> Result<SharedCopied, OpError> {
        let gone = || OpError::not_found("That link");
        let to = input.to_space_id.id();
        // The call's own scope: a link of another workspace isn't found.
        let opened = sharing::by_link_on(call.tx().await?, &input.token)
            .await?
            .ok_or_else(gone)?;
        let kind = ThingKind::from_key(&opened.kind).ok_or_else(gone)?;
        let id = opened.thing;
        let found = source(call.tx().await?, kind, id).await?.ok_or_else(gone)?;
        let permission = match kind {
            ThingKind::Artifact => Perm::ArtifactsEdit,
            _ => kind.permission(),
        };
        crate::spaces::moving::may_put_in(call, to, permission, kind.module(), Self::NAME).await?;
        let by = call.account_id();
        let (copy, title) = match kind {
            ThingKind::Page => {
                let writer = crate::memory::Writer::from(call.ctx);
                let tx = call.tx().await?;
                crate::memory::lock_page_trees(tx, &[to]).await?;
                crate::docs::lock_tree(tx, to).await?;
                // The text, as the link shows the page: none of its files.
                let take = crate::memory::page_copy::Take::Shown;
                crate::memory::page_copy::copy_page(tx, writer, id, to, &found.title, take)
                    .await
                    .map_err(OpError::from)?
            }
            ThingKind::Sheet => {
                let tx = call.tx().await?;
                crate::docs::lock_tree(tx, to).await?;
                // Values only, as the link shows the sheet: never a formula.
                let take = crate::sheets::copying::Take::Values;
                crate::sheets::copying::copy(tx, id, to, by, &found.title, take).await?
            }
            ThingKind::Whiteboard => {
                let caller = crate::mcp::whiteboard_commands::caller_of(call.ctx);
                let tx = call.tx().await?;
                crate::docs::lock_tree(tx, to).await?;
                let copy =
                    crate::whiteboards::copy_shared(tx, &caller, id, to, &found.title).await?;
                (copy, found.title.clone())
            }
            ThingKind::Artifact => crate::artifacts::ops::copy_shared(call, id, to).await?,
        };
        let tx = call.tx().await?;
        // While this waited the original may have been closed to links.
        if source(tx, kind, id).await?.is_none() {
            return Err(gone());
        }
        if kind != ThingKind::Artifact {
            let event = crate::events::NewEvent::thing(
                &crate::events::catalog::DOC_TREE_CHANGED,
                to,
                kind.key(),
                copy,
            )
            .workspace(found.workspace)
            .actor(by);
            crate::events::emit(tx, event).await?;
        }
        let audience = audience_of(tx, to).await?;
        // The audit row names the copy and where it went, not the link.
        call.audit_target(
            kind.key(),
            copy,
            json!({ "copiedFrom": id, "toSpaceId": to }),
        );
        Ok(SharedCopied {
            id: copy,
            kind,
            title,
            space_id: to,
            audience,
        })
    }
}
