//! W20: files and images on messages, tasks and task comments; C1.33:
//! files of any other thing, such as a picture pasted into a page.
//!
//! A file is uploaded into one place, a conversation or a task, by someone
//! who may post there. A message's files wait, seen only by their uploader,
//! until the message is sent with their IDs (`attach_to_message`). A task
//! comment is a message (C1.4): its files are uploaded to the task and move
//! to the comment's conversation when it is posted
//! (`rehome_comment_uploads`). Files uploaded to a task itself are attached
//! at once. Unsent uploads are cleaned up after a day.
//!
//! Reading a file checks its place every time (`readable_file`): a message's
//! file needs the project, `conversation_visible_to` and the message not
//! removed; a task's file needs the project; another thing's file needs
//! `subject_visible_to` (C1.33). File URLs carry no secret: the
//! browser's session (or the agent's credential, over MCP) is checked on
//! every request, so a link copied out of the app opens for nobody else.
//!
//! The bytes live in a [`FileStore`]; images lose their location data and
//! get a preview first (`image`). Size caps are workspace settings
//! (`files.max_upload_mb`, `files.workspace_quota_mb`), and every upload
//! passes storage admission, counting the files the database knows about.

pub mod http;
pub mod image;
pub mod link;
pub mod migrate;
pub mod object;
pub mod ops;
pub mod store;
pub mod tool_ops;
pub mod upload;
pub mod upload_link;
pub mod workspace_store;

use std::collections::BTreeMap;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

pub use store::{FileStore, Readers};

use crate::{
    AppState,
    error::AppError,
    jobs::JobRegistry,
    settings::{self, SettingsContext},
    storage_admission,
};

/// Most files on one message or comment.
pub const MAX_ATTACHMENTS: usize = 10;
/// Uploads nobody sent are removed after this long.
const UNSENT_HOURS: i32 = 24;
/// The upload route never reads more than this, whatever the setting says.
pub const MAX_UPLOAD_BYTES: usize = 100 * 1024 * 1024;
/// Files removed per cleanup run.
const CLEANUP_BATCH: i64 = 200;
const CLEANUP_KIND: &str = "files.cleanup";

/// A file as messages, tasks and agents see it. Clients build its URLs from
/// the ID: `/api/v1/files/{id}/content` (add `?download=1` to save it) and,
/// for images, `/api/v1/files/{id}/thumbnail`.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    pub content_type: String,
    pub size: i64,
    /// Set for images that show inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
    /// The task comment it belongs to, in a task's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub comment_id: Option<Uuid>,
    /// The start of a text or code file, to show before it is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// Set for video and audio a browser plays in place: its content URL
    /// answers inline, with byte ranges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaKind>,
    #[schemars(with = "String")]
    pub uploaded_by: Uuid,
    pub created_at: String,
}

#[derive(Debug, FromRow)]
pub(crate) struct FileRow {
    pub(crate) id: Uuid,
    pub(crate) project_id: Uuid,
    pub(crate) work_item_id: Option<Uuid>,
    pub(crate) comment_id: Option<Uuid>,
    pub(crate) uploaded_by_actor_id: Uuid,
    pub(crate) name: String,
    pub(crate) content_type: String,
    pub(crate) byte_size: i64,
    pub(crate) storage_key: String,
    pub(crate) image_width: Option<i32>,
    pub(crate) image_height: Option<i32>,
    pub(crate) thumbnail_key: Option<String>,
    pub(crate) preview_text: Option<String>,
    pub(crate) attached_at: Option<String>,
    pub(crate) created_at: String,
    /// Which store holds the bytes (`store::LOCAL`, `store::OBJECT`).
    pub(crate) store_id: String,
}

impl FileView {
    /// Fills in how it plays from its type, for a view read back from JSON
    /// built in SQL (a message's files), which leaves it out.
    pub(crate) fn with_media(mut self) -> Self {
        self.media = media_kind(&self.content_type);
        self
    }
}

impl FileRow {
    pub(crate) fn view(&self) -> FileView {
        FileView {
            id: self.id,
            name: self.name.clone(),
            content_type: self.content_type.clone(),
            size: self.byte_size,
            width: self.image_width,
            height: self.image_height,
            comment_id: self.comment_id,
            preview: self.preview_text.clone(),
            media: media_kind(&self.content_type),
            uploaded_by: self.uploaded_by_actor_id,
            created_at: self.created_at.clone(),
        }
    }

    pub(crate) fn is_inline_image(&self) -> bool {
        self.image_width.is_some()
    }

    /// Video or audio a browser plays in place, so its content is served
    /// inline rather than as a download.
    pub(crate) fn plays_inline(&self) -> bool {
        media_kind(&self.content_type).is_some()
    }
}

/// How a file plays in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
}

/// The kind of player for a stored type, for the types browsers commonly
/// play. None of them can run script or render as a page, so serving them
/// inline (with `nosniff`) gives a file no more reach than a download.
/// Anything a browser turns out not to play falls back to a download on
/// the web.
pub(crate) fn media_kind(content_type: &str) -> Option<MediaKind> {
    match content_type {
        "video/mp4" | "video/webm" | "video/ogg" | "video/quicktime" => Some(MediaKind::Video),
        "audio/mpeg" | "audio/mp4" | "audio/aac" | "audio/ogg" | "audio/wav" | "audio/x-wav"
        | "audio/webm" | "audio/flac" => Some(MediaKind::Audio),
        _ => None,
    }
}

const FILE_COLUMNS: &str = r#"
    file.id, COALESCE(file.project_id, direct_scope_id()) AS project_id,
    file.work_item_id, NULL::uuid AS comment_id,
    file.uploaded_by_actor_id, file.name, file.content_type, file.byte_size,
    file.storage_key, file.image_width, file.image_height, file.thumbnail_key,
    file.preview_text,
    file.attached_at::text AS attached_at, file.created_at::text AS created_at,
    file.store_id
"#;

/// Who is reading: a browser session, or an MCP caller (an agent through its
/// connection, or a person through an app they connected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reader {
    Browser {
        actor_id: Uuid,
    },
    Mcp {
        actor_id: Uuid,
        connection_id: Option<Uuid>,
        /// An older project-scoped credential reaches only this project.
        confined_project: Option<Uuid>,
    },
}

/// The condition a reader must meet to see `file` (a `files` row): $2 is the
/// reader, $3 their agent connection, $4 true for MCP, $5 the one project an
/// older MCP credential is confined to, $6 and $7 the credential's reach
/// (`access::Bounds`): a file in a space outside it, or in a DM or group
/// kept in a workspace outside it, is out of reach whatever else allows it.
const READABLE: &str = r#"
    file.removed_at IS NULL
    AND file.blob_deleted_at IS NULL
    AND ($5::uuid IS NULL OR file.project_id = $5)
    AND credential_reaches(file.project_id, file.conversation_id, $6::uuid[], $7::uuid[])
    -- A DM's or group's file (no space) by the conversation's rule alone.
    AND CASE WHEN file.project_id IS NULL
             THEN file.conversation_id IS NOT NULL
                  AND ($3::uuid IS NULL OR agent_connection_can_reach_direct($3))
        WHEN $4 THEN actor_can_access_project($2, $3, file.project_id)
        ELSE EXISTS (
            SELECT 1
            FROM project_memberships membership
            JOIN organization_memberships organization_membership
              ON organization_membership.organization_id = file.organization_id
             AND organization_membership.actor_id = $2
             AND organization_membership.enabled
            WHERE membership.project_id = file.project_id
              AND membership.actor_id = $2
              AND membership.enabled
        )
    END
    AND CASE
        WHEN file.attached_at IS NULL THEN file.uploaded_by_actor_id = $2
        WHEN file.conversation_id IS NOT NULL THEN
            EXISTS (
                SELECT 1 FROM messages message
                WHERE message.id = file.message_id AND message.removed_at IS NULL
            )
            AND conversation_visible_to(file.conversation_id, $2)
        -- Another thing's file: whoever can see the thing (C1.33).
        WHEN file.thing_id IS NOT NULL THEN
            subject_visible_to(file.thing_kind, file.thing_id, $2)
        -- A task's file (its own or a comment's): only while the reader's
        -- role there still lets them see tasks. An app's agent limit is
        -- checked in Rust (`hidden_by_agent_limit`).
        ELSE EXISTS (
            SELECT 1 FROM project_memberships task_membership
            WHERE task_membership.project_id = file.project_id
              AND task_membership.actor_id = $2
              AND task_membership.enabled
              AND role_allows(task_membership.role, task_membership.role_id, 'tasks.view')
        )
    END
"#;

impl Reader {
    fn actor_id(self) -> Uuid {
        match self {
            Self::Browser { actor_id } | Self::Mcp { actor_id, .. } => actor_id,
        }
    }
}

/// Whether the agent limit of an app acting for the reader keeps them from
/// seeing tasks, and so this task file, in its project.
fn hidden_by_agent_limit(reader: Reader, row: &FileRow) -> bool {
    row.work_item_id.is_some()
        && crate::policy::current_agent_limit(
            reader.actor_id(),
            crate::policy::MembershipScope::Project(row.project_id),
        )
        .is_some_and(|limit| !limit.contains(crate::policy::Permission::TasksView))
}

fn bind_reader<'q, O>(
    query: sqlx::query::QueryAs<'q, Postgres, O, sqlx::postgres::PgArguments>,
    reader: Reader,
) -> sqlx::query::QueryAs<'q, Postgres, O, sqlx::postgres::PgArguments> {
    match reader {
        Reader::Browser { actor_id } => crate::access::Bounds::unbounded().bind(
            query
                .bind(actor_id)
                .bind(None::<Uuid>)
                .bind(false)
                .bind(None::<Uuid>),
        ),
        Reader::Mcp {
            actor_id,
            connection_id,
            confined_project,
        } => crate::access::Bounds::current(actor_id, confined_project).bind(
            query
                .bind(actor_id)
                .bind(connection_id)
                .bind(true)
                .bind(confined_project),
        ),
    }
}

/// A stored picture by its id, for a caller that has already decided it
/// may be shown (a link's page shows it): no reader is asked here.
pub(crate) async fn stored_picture(
    connection: &mut sqlx::PgConnection,
    file_id: Uuid,
) -> Result<Option<FileRow>, AppError> {
    let sql = format!(
        "SELECT {FILE_COLUMNS} FROM files file WHERE file.id = $1 \
         AND file.removed_at IS NULL AND file.blob_deleted_at IS NULL \
         AND file.image_width IS NOT NULL"
    );
    Ok(sqlx::query_as::<_, FileRow>(&sql)
        .bind(file_id)
        .fetch_optional(&mut *connection)
        .await?)
}

/// One file the reader may see right now, or NotFound.
pub(crate) async fn readable_file(
    pool: &PgPool,
    reader: Reader,
    file_id: Uuid,
) -> Result<FileRow, AppError> {
    let sql = format!("SELECT {FILE_COLUMNS} FROM files file WHERE file.id = $1 AND {READABLE}");
    let row = bind_reader(sqlx::query_as::<_, FileRow>(&sql).bind(file_id), reader)
        .fetch_optional(crate::db::scoped(pool))
        .await?
        .filter(|row| !hidden_by_agent_limit(reader, row))
        .ok_or(AppError::NotFound("file"))?;
    // A file in a task's discussion (a comment's, C1.4) keeps the task
    // limit its message has: hidden while the reader, or an app acting for
    // them, can't see tasks there.
    let mut connection = crate::db::scoped_tx(pool).await?;
    let conversation =
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT conversation_id FROM files WHERE id = $1")
            .bind(row.id)
            .fetch_one(&mut *connection)
            .await?;
    if let Some(conversation) = conversation
        && crate::conversations::task_discussion_hidden(
            &mut connection,
            reader.actor_id(),
            conversation,
        )
        .await?
    {
        return Err(AppError::NotFound("file"));
    }
    Ok(row)
}

/// The files of one message the reader may see, in order.
pub(crate) async fn message_files(
    pool: &PgPool,
    reader: Reader,
    message_id: Uuid,
) -> Result<Vec<FileRow>, AppError> {
    let sql = format!(
        "SELECT {FILE_COLUMNS} FROM files file WHERE file.message_id = $1 AND {READABLE}
         ORDER BY file.position, file.id"
    );
    let rows = bind_reader(sqlx::query_as::<_, FileRow>(&sql).bind(message_id), reader)
        .fetch_all(crate::db::scoped(pool))
        .await?;
    Ok(rows)
}

/// A task's files the reader may see (its own and its comments'), oldest
/// first. The caller has checked the reader may see the task.
pub(crate) async fn task_files(
    pool: &PgPool,
    reader: Reader,
    project_id: Uuid,
    work_item_id: Uuid,
) -> Result<Vec<FileRow>, AppError> {
    // A comment's files are its message's, in the task's comments.
    let columns = FILE_COLUMNS.replace("NULL::uuid AS comment_id", "file.message_id AS comment_id");
    let sql = format!(
        "SELECT {columns} FROM files file
         WHERE file.project_id = $8
           AND (file.work_item_id = $1 OR file.conversation_id = (
               -- visibility: READABLE checks each comment file's conversation
               SELECT place.id FROM conversations place
               WHERE place.kind = 'comments' AND place.subject_kind = 'task'
                 AND place.subject_id = $1))
           AND file.attached_at IS NOT NULL AND {READABLE}
         ORDER BY file.created_at, file.position, file.id"
    );
    Ok(bind_reader(
        sqlx::query_as::<_, FileRow>(&sql).bind(work_item_id),
        reader,
    )
    .bind(project_id)
    .fetch_all(crate::db::scoped(pool))
    .await?
    .into_iter()
    .filter(|row| !hidden_by_agent_limit(reader, row))
    .collect())
}

// ---------------------------------------------------------------------------
// Uploading

/// Where an upload goes. The caller has checked the uploader may post there.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Destination {
    /// For a message in this conversation; attached when the message is sent.
    Conversation {
        project_id: Uuid,
        conversation_id: Uuid,
        /// A DM or group (or a thread in one): only its members read it.
        members_only: bool,
    },
    /// A task's own file, attached at once, or (`for_comment`) for a comment
    /// on it, attached when the comment is posted.
    Task {
        project_id: Uuid,
        work_item_id: Uuid,
        for_comment: bool,
    },
    /// Another thing's own file, such as a picture in a page (C1.33),
    /// attached at once. The caller has checked the uploader may edit it.
    Thing {
        project_id: Uuid,
        thing: ThingKind,
        thing_id: Uuid,
        purpose: Purpose,
    },
}

impl Destination {
    pub(crate) fn project_id(self) -> Uuid {
        match self {
            Self::Conversation { project_id, .. }
            | Self::Task { project_id, .. }
            | Self::Thing { project_id, .. } => project_id,
        }
    }

    /// Who reads a file kept here, which decides the store it may go in.
    pub(crate) fn readers(self) -> Readers {
        match self {
            Self::Conversation {
                members_only: true, ..
            } => Readers::Members,
            Self::Conversation { .. } | Self::Task { .. } | Self::Thing { .. } => {
                Readers::Workspace
            }
        }
    }

    /// For a message in `conversation`, as the caller locked it.
    pub(crate) fn conversation(conversation: &crate::conversations::ConversationAccessRow) -> Self {
        Self::Conversation {
            project_id: conversation.place(),
            conversation_id: conversation.id,
            members_only: matches!(conversation.effective_kind(), "dm" | "group"),
        }
    }
}

/// The things other than conversations and tasks that keep files of their
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThingKind {
    Page,
    /// A board's images (C1.29), each under the id the board's elements
    /// name it by.
    Whiteboard,
    /// A collection record: its file fields hold its files (T1.20).
    Record,
}

impl ThingKind {
    /// The kinds the upload route takes. A board's images come in through
    /// the board, named by their content (`whiteboards::store::put_file`).
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "page" => Some(Self::Page),
            "record" => Some(Self::Record),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Whiteboard => "whiteboard",
            Self::Record => "record",
        }
    }

    /// What uploading to one takes: editing it.
    pub(crate) fn edit_action(self) -> crate::policy::Action {
        match self {
            Self::Page => crate::policy::Action::PageEdit,
            Self::Whiteboard => crate::policy::Action::WhiteboardEdit,
            Self::Record => crate::policy::Action::CollectionRecordEdit,
        }
    }
}

/// What a thing's file is for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Kept with the thing, such as a file added to a page.
    Attachment,
    /// Shown in place, such as a picture in a page.
    Inline,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Self::Attachment => "attachment",
            Self::Inline => "inline",
        }
    }
}

/// Where an upload to a thing goes, once `editor` may edit it: its space,
/// and the thing still open. A thing the editor can't edit or see is
/// NotFound, so its existence isn't told.
pub(crate) async fn thing_destination(
    pool: &PgPool,
    editor: Uuid,
    thing: ThingKind,
    thing_id: Uuid,
) -> Result<Destination, AppError> {
    match thing {
        ThingKind::Whiteboard => Err(AppError::NotFound("thing")),
        ThingKind::Page => {
            let project_id = crate::memory::page_project(pool, thing_id, editor).await?;
            crate::memory::project_access(
                pool,
                editor,
                project_id,
                crate::policy::Action::PageEdit,
            )
            .await
            .map_err(|_| AppError::NotFound("page"))?;
            let open = sqlx::query_scalar::<_, bool>(
                "SELECT archived_at IS NULL FROM project_pages WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(crate::db::scoped(pool))
            .await?
            .ok_or(AppError::NotFound("page"))?;
            if !open {
                return Err(AppError::Conflict("page", "archived"));
            }
            Ok(Destination::Thing {
                project_id,
                thing,
                thing_id,
                purpose: Purpose::Inline,
            })
        }
        ThingKind::Record => {
            let (project_id, archived) = sqlx::query_as::<_, (Uuid, bool)>(
                "SELECT project_id, archived_at IS NOT NULL FROM collection_records WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(crate::db::scoped(pool))
            .await?
            .ok_or(AppError::NotFound("record"))?;
            crate::memory::project_access(
                pool,
                editor,
                project_id,
                crate::policy::Action::CollectionRecordEdit,
            )
            .await
            .map_err(|_| AppError::NotFound("record"))?;
            // A record of a collection that acts like tasks also wants
            // seeing tasks there.
            let visible =
                sqlx::query_scalar::<_, bool>("SELECT subject_visible_to('record', $1, $2)")
                    .bind(thing_id)
                    .bind(editor)
                    .fetch_one(crate::db::scoped(pool))
                    .await?;
            if !visible {
                return Err(AppError::NotFound("record"));
            }
            if archived {
                return Err(AppError::Conflict("record", "archived"));
            }
            Ok(Destination::Thing {
                project_id,
                thing,
                thing_id,
                purpose: Purpose::Attachment,
            })
        }
    }
}

/// An upload as it arrived.
pub(crate) struct Upload {
    pub(crate) name: String,
    /// What the sender said it is. Images are recognized from their bytes;
    /// for anything else this (or the name's extension) is kept.
    pub(crate) declared_type: Option<String>,
    pub(crate) bytes: Vec<u8>,
}

/// The largest upload this project's workspace takes, in bytes.
pub(crate) async fn upload_limit(
    connection: &mut PgConnection,
    project_id: Uuid,
) -> Result<usize, AppError> {
    let organization_id = organization_of(&mut *connection, project_id).await?;
    let effective = settings::resolve(
        &mut *connection,
        SettingsContext {
            organization_id,
            project_id: None,
            actor_id: None,
        },
        &BTreeMap::new(),
    )
    .await?;
    let megabytes = effective
        .value::<i64>("files.max_upload_mb")
        .unwrap_or(25)
        .clamp(1, 100);
    // The plan's largest file, when it is smaller.
    let plan = crate::metering::largest(connection, organization_id, "file_bytes")
        .await?
        .and_then(|bytes| usize::try_from(bytes.max(0)).ok())
        .unwrap_or(usize::MAX);
    Ok(usize::try_from(megabytes)
        .unwrap_or(25)
        .saturating_mul(1024 * 1024)
        .min(MAX_UPLOAD_BYTES)
        .min(plan))
}

pub(crate) async fn organization_of(
    executor: impl sqlx::PgExecutor<'_>,
    project_id: Uuid,
) -> Result<Uuid, AppError> {
    // A place: a space's workspace, or the direct scope for a DM's file.
    sqlx::query_scalar::<_, Uuid>(
        "SELECT organization_id FROM projects WHERE id = $1 \
         UNION ALL SELECT id FROM organizations WHERE id = $1 AND id = direct_scope_id()",
    )
    .bind(project_id)
    .fetch_optional(executor)
    .await?
    .ok_or(AppError::NotFound("project"))
}

/// Stores an upload in `destination` for `uploader` and returns it. The
/// caller has checked the uploader may post there and that the bytes are
/// within [`upload_limit`].
pub(crate) async fn store_upload(
    state: &AppState,
    uploader: Uuid,
    destination: Destination,
    upload: Upload,
) -> Result<FileRow, AppError> {
    let prepared = prepare_upload(upload).await?;
    let staged = stage_prepared(state, destination, prepared).await?;
    let mut transaction = match crate::db::scoped_tx(&state.pool).await {
        Ok(transaction) => transaction,
        Err(error) => {
            abandon_staged(state, &staged).await;
            return Err(error.into());
        }
    };
    let row = store_prepared(state, &mut transaction, uploader, destination, staged).await?;
    if let Err(error) = transaction.commit().await {
        discard_stored(state, &row).await;
        return Err(error.into());
    }
    Ok(row)
}

/// An upload ready to store: a picture re-encoded without where it was
/// taken, its type and size worked out. Made before any transaction opens.
pub(crate) struct PreparedUpload {
    name: String,
    bytes: Vec<u8>,
    content_type: String,
    dimensions: Option<(u32, u32)>,
    thumbnail: Option<Vec<u8>>,
    preview: Option<String>,
}

pub(crate) async fn prepare_upload(upload: Upload) -> Result<PreparedUpload, AppError> {
    let name = clean_name(&upload.name);
    let declared = upload.declared_type;
    let processed = if image::sniff(&upload.bytes).is_some() {
        let bytes = upload.bytes;
        let processed = image::one_at_a_time(move || image::process(bytes))
            .await
            .ok_or(AppError::Internal("process an uploaded image"))?;
        // A picture we can't read could still carry where it was taken, so
        // it isn't kept at all rather than kept as it came.
        Ok(processed.ok_or(AppError::Refused {
            field: "file",
            message: "This picture couldn't be read well enough to remove its location data, so it wasn't saved. Save it again as a PNG or JPEG and attach that.",
        })?)
    } else {
        Err(upload.bytes)
    };
    Ok(match processed {
        Ok(image) => PreparedUpload {
            name,
            bytes: image.bytes,
            content_type: image.format.content_type().to_owned(),
            dimensions: Some((image.width, image.height)),
            thumbnail: image.thumbnail.map(|thumbnail| thumbnail.bytes),
            preview: None,
        },
        Err(bytes) => {
            let content_type = file_content_type(&name, declared.as_deref(), &bytes);
            let preview = text_preview(&content_type, &bytes);
            PreparedUpload {
                name,
                bytes,
                content_type,
                dimensions: None,
                thumbnail: None,
                preview,
            }
        }
    })
}

/// A prepared upload's bytes, already in the workspace's store, waiting for
/// [`store_prepared`] to give them a row. Written before any transaction
/// opens (the store may be a bucket across the network), and noted as
/// pending so the sweep takes them away if no row ever claims them.
pub(crate) struct StagedUpload {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    content_type: String,
    dimensions: Option<(u32, u32)>,
    byte_size: u64,
    sha256: String,
    thumbnail_bytes: Option<u64>,
    storage_key: String,
    thumbnail_key: Option<String>,
    store: FileStore,
    preview: Option<String>,
    /// Bytes the database counts now that leave once this file is recorded.
    replacing: u64,
}

impl StagedUpload {
    pub(crate) fn incoming(&self) -> u64 {
        self.byte_size
            .saturating_add(self.thumbnail_bytes.unwrap_or(0))
    }

    fn keys(&self) -> Vec<&str> {
        std::iter::once(self.storage_key.as_str())
            .chain(self.thumbnail_key.as_deref())
            .collect()
    }
}

/// Writes a prepared upload's bytes for a file in `destination`, outside any
/// transaction: a full workspace or disk refuses first. Pair it with
/// [`store_prepared`], or [`abandon_staged`] when no row will follow.
pub(crate) async fn stage_prepared(
    state: &AppState,
    destination: Destination,
    prepared: PreparedUpload,
) -> Result<StagedUpload, AppError> {
    stage_prepared_replacing(state, destination, prepared, 0).await
}

/// [`stage_prepared`] for bytes that take the place of `replacing` bytes
/// the server's watermark counts already (a picture sent by link, whose
/// original goes once its stripped copy is recorded).
pub(crate) async fn stage_prepared_replacing(
    state: &AppState,
    destination: Destination,
    prepared: PreparedUpload,
    replacing: u64,
) -> Result<StagedUpload, AppError> {
    let organization_id =
        organization_of(crate::db::scoped(&state.pool), destination.project_id()).await?;
    let PreparedUpload {
        name,
        bytes,
        content_type,
        dimensions,
        thumbnail,
        preview,
    } = prepared;
    let byte_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let thumbnail_bytes = thumbnail
        .as_ref()
        .map(|thumbnail| u64::try_from(thumbnail.len()).unwrap_or(u64::MAX));
    let store = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        require_room_for(
            state,
            &mut transaction,
            organization_id,
            Room {
                replacing,
                ..Room::of(byte_size.saturating_add(thumbnail_bytes.unwrap_or(0)), 0)
            },
        )
        .await?;
        FileStore::for_uploads(
            state,
            &mut transaction,
            organization_id,
            destination.readers(),
        )
        .await?
    };
    let id = Uuid::now_v7();
    let storage_key = storage_key(organization_id, id);
    let thumbnail_key = thumbnail.as_ref().map(|_| format!("{storage_key}.thumb"));
    let staged = StagedUpload {
        id,
        organization_id,
        name,
        content_type,
        dimensions,
        byte_size,
        sha256: hex::encode(Sha256::digest(&bytes)),
        thumbnail_bytes,
        storage_key,
        thumbnail_key,
        store,
        preview,
        replacing,
    };
    begin_objects(state, &staged.store, organization_id, &staged.keys()).await?;
    let mut put = staged.store.put(&staged.storage_key, &bytes).await;
    if let (Ok(()), Some(key), Some(thumbnail)) = (&put, &staged.thumbnail_key, &thumbnail) {
        put = staged.store.put(key, thumbnail).await;
    }
    if let Err(error) = put {
        abandon_staged(state, &staged).await;
        return Err(error);
    }
    Ok(staged)
}

/// Takes away staged bytes no row will claim.
pub(crate) async fn abandon_staged(state: &AppState, staged: &StagedUpload) {
    drop_objects(state, &staged.store, &staged.keys()).await;
}

/// Records a staged upload in `transaction`, which the caller commits (with
/// anything else that belongs with it, such as a retry key). If that commit
/// fails, [`discard_stored`] takes the stored bytes away again.
pub(crate) async fn store_prepared(
    state: &AppState,
    transaction: &mut Transaction<'_, Postgres>,
    uploader: Uuid,
    destination: Destination,
    staged: StagedUpload,
) -> Result<FileRow, AppError> {
    let project_id = destination.project_id();
    let incoming = staged.incoming();
    let recorded = async {
        if organization_of(&mut **transaction, project_id).await? != staged.organization_id {
            return Err(AppError::NotFound("project"));
        }
        hold_room_for(
            state,
            transaction,
            staged.organization_id,
            Room {
                replacing: staged.replacing,
                ..Room::of(incoming, incoming)
            },
        )
        .await?;
        insert_file(
            transaction,
            &NewFile {
                id: staged.id,
                organization_id: staged.organization_id,
                project_id,
                destination,
                uploader,
                name: &staged.name,
                content_type: &staged.content_type,
                byte_size: staged.byte_size,
                sha256: &staged.sha256,
                storage_key: &staged.storage_key,
                store_id: staged.store.id(),
                dimensions: staged.dimensions,
                thumbnail_key: staged.thumbnail_key.as_deref(),
                thumbnail_bytes: staged.thumbnail_bytes,
                preview: staged.preview.as_deref(),
            },
        )
        .await
    }
    .await;
    if recorded.is_err() {
        abandon_staged(state, &staged).await;
    }
    recorded
}

/// Stores an upload as its body arrives (K5.11). A picture is read whole,
/// since it is re-encoded without its location data; anything else streams
/// into the store, never held whole, before any transaction opens, and is
/// counted against the workspace's room once its size is known. A refused
/// upload's bytes are deleted again.
pub(crate) async fn store_body(
    state: &AppState,
    uploader: Uuid,
    destination: Destination,
    name: String,
    declared_type: Option<String>,
    body: axum::body::Body,
    limit: usize,
) -> Result<FileRow, AppError> {
    use futures_util::StreamExt;

    let mut chunks = body.into_data_stream();
    let mut head = Vec::new();
    while head.len() < SNIFF_BYTES {
        match chunks.next().await {
            Some(Ok(chunk)) => head.extend_from_slice(&chunk),
            Some(Err(_)) => return Err(AppError::Validation("file")),
            None => break,
        }
        if head.len() > limit {
            return Err(AppError::PayloadTooLarge);
        }
    }
    if head.is_empty() {
        return Err(AppError::Validation("file"));
    }
    if image::sniff(&head).is_some() {
        let mut bytes = head;
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| AppError::Validation("file"))?;
            if bytes.len().saturating_add(chunk.len()) > limit {
                return Err(AppError::PayloadTooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        return store_upload(
            state,
            uploader,
            destination,
            Upload {
                name,
                declared_type,
                bytes,
            },
        )
        .await;
    }

    let name = clean_name(&name);
    let content_type = file_content_type(&name, declared_type.as_deref(), &head);
    // A text file's preview comes from the bytes read so far.
    let preview = text_preview(&content_type, &head);
    let project_id = destination.project_id();
    let organization_id = organization_of(crate::db::scoped(&state.pool), project_id).await?;
    // A full workspace or disk refuses before a byte is written.
    let store = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        require_room(
            state,
            &mut transaction,
            organization_id,
            u64::try_from(head.len()).unwrap_or(u64::MAX),
            0,
        )
        .await?;
        FileStore::for_uploads(
            state,
            &mut transaction,
            organization_id,
            destination.readers(),
        )
        .await?
    };
    let id = Uuid::now_v7();
    let storage_key = storage_key(organization_id, id);
    begin_objects(state, &store, organization_id, &[&storage_key]).await?;
    let first = futures_util::stream::iter([Ok::<_, axum::Error>(axum::body::Bytes::from(head))]);
    let written = match store
        .put_stream(
            &storage_key,
            first.chain(chunks),
            u64::try_from(limit).unwrap_or(u64::MAX),
        )
        .await
    {
        Ok(written) => written,
        Err(error) => {
            drop_objects(state, &store, &[&storage_key]).await;
            return Err(error);
        }
    };
    let stored = async {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        hold_room(
            state,
            &mut transaction,
            organization_id,
            written.length,
            written.length,
        )
        .await?;
        let row = insert_file(
            &mut transaction,
            &NewFile {
                id,
                organization_id,
                project_id,
                destination,
                uploader,
                name: &name,
                content_type: &content_type,
                byte_size: written.length,
                sha256: &written.sha256,
                storage_key: &storage_key,
                store_id: store.id(),
                dimensions: None,
                thumbnail_key: None,
                thumbnail_bytes: None,
                preview: preview.as_deref(),
            },
        )
        .await?;
        transaction.commit().await?;
        Ok(row)
    }
    .await;
    if stored.is_err() {
        drop_objects(state, &store, &[&storage_key]).await;
    }
    stored
}

/// Bytes read to tell a picture from anything else, and to guess a type.
const SNIFF_BYTES: usize = 4096;
/// Bytes written but never claimed by a file row are deleted after this.
const PENDING_OBJECT_MINUTES: i32 = 60;

fn storage_key(organization_id: Uuid, id: Uuid) -> String {
    format!("{}/{}", organization_id.simple(), id.simple())
}

/// One upload at a time per workspace from the room check to the insert, so
/// uploads side by side can't each see room and together overfill it.
async fn hold_room(
    state: &AppState,
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    incoming: u64,
    already_written: u64,
) -> Result<(), AppError> {
    hold_room_for(
        state,
        transaction,
        organization_id,
        Room::of(incoming, already_written),
    )
    .await
}

/// [`hold_room`] for a write whose bytes the database already counts in
/// part (an upload by link, whose row holds its size from its start).
async fn hold_room_for(
    state: &AppState,
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    room: Room,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("files-quota:{organization_id}"))
        .execute(&mut **transaction)
        .await?;
    require_room_for(state, transaction, organization_id, room).await
}

/// The room a write asks for.
#[derive(Clone, Copy, Debug)]
struct Room {
    /// Bytes the workspace's storage limit is asked for.
    metered: u64,
    /// Bytes about to be stored that no row counts yet, for the server's
    /// watermark.
    incoming: u64,
    /// Of `incoming`, the bytes already on disk.
    already_written: u64,
    /// Bytes the watermark counts now that this write takes the place of.
    /// They leave the count, never the disk space asked for: both copies
    /// are on disk until the old one goes.
    replacing: u64,
}

impl Room {
    fn of(incoming: u64, already_written: u64) -> Self {
        Self {
            metered: incoming,
            incoming,
            already_written,
            replacing: 0,
        }
    }

    /// Whether the server's watermark refuses this write: `counted` bytes
    /// are stored or held already, of `quota` at most, and `available`
    /// bytes are free on a disk that keeps `minimum_free` of them.
    fn over_watermark(self, counted: u64, quota: u64, available: u64, minimum_free: u64) -> bool {
        let allocated = counted
            .saturating_add(self.incoming)
            .saturating_sub(self.replacing);
        allocated >= quota || leaves_too_little(available, self.to_write(), minimum_free)
    }

    /// The bytes this write still puts on disk.
    fn to_write(self) -> u64 {
        self.incoming.saturating_sub(self.already_written)
    }
}

/// Whether writing `incoming` bytes leaves the disk less free than it keeps.
fn leaves_too_little(available: u64, incoming: u64, minimum_free: u64) -> bool {
    available.saturating_sub(incoming) <= minimum_free
}

/// Refuses bytes about to be written to this server's disk that would
/// leave it less free space than it keeps. A write that held room earlier
/// (an upload by link, at its start) asks again here: free space is only
/// known when the bytes arrive, and uploads started side by side each saw
/// the same.
pub(crate) fn require_free_space(state: &AppState, incoming: u64) -> Result<(), AppError> {
    let available = storage_admission::available_bytes(&state.config.data_root)?;
    if leaves_too_little(available, incoming, state.config.minimum_free_bytes) {
        return Err(AppError::Conflict(
            "storage",
            "disk growth is blocked by the configured watermark",
        ));
    }
    Ok(())
}

/// Notes keys about to be written, so the sweep deletes their bytes if no
/// file row ever claims them (a crash between the write and the insert).
async fn begin_objects(
    state: &AppState,
    store: &FileStore,
    organization_id: Uuid,
    keys: &[&str],
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        INSERT INTO file_objects_pending (storage_key, workspace_id, store_id)
        SELECT key, $2, $3 FROM unnest($1::text[]) AS key
        "#,
    )
    .bind(keys)
    .bind(organization_id)
    .bind(store.id())
    .execute(crate::db::scoped(&state.pool))
    .await?;
    Ok(())
}

async fn delete_objects(store: &FileStore, keys: &[&str]) {
    for key in keys {
        let _ = store.delete(key).await;
    }
}

/// Deletes bytes no file row will claim, and their pending entries.
async fn drop_objects(state: &AppState, store: &FileStore, keys: &[&str]) {
    let mut deleted = Vec::new();
    for key in keys {
        if store.delete(key).await.is_ok() {
            deleted.push(*key);
        }
    }
    // An entry whose bytes couldn't be deleted stays for the sweep.
    let _ = sqlx::query("DELETE FROM file_objects_pending WHERE storage_key = ANY($1)")
        .bind(&deleted)
        .execute(crate::db::scoped(&state.pool))
        .await;
}

/// A file row about to be written.
struct NewFile<'a> {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    destination: Destination,
    uploader: Uuid,
    name: &'a str,
    content_type: &'a str,
    byte_size: u64,
    sha256: &'a str,
    storage_key: &'a str,
    store_id: &'a str,
    dimensions: Option<(u32, u32)>,
    thumbnail_key: Option<&'a str>,
    thumbnail_bytes: Option<u64>,
    preview: Option<&'a str>,
}

/// Writes a file's row and claims its bytes, in the caller's transaction.
async fn insert_file(
    transaction: &mut Transaction<'_, Postgres>,
    file: &NewFile<'_>,
) -> Result<FileRow, AppError> {
    let (conversation_id, work_item_id, attached) = match file.destination {
        Destination::Conversation {
            conversation_id, ..
        } => (Some(conversation_id), None, false),
        Destination::Task {
            work_item_id,
            for_comment,
            ..
        } => (None, Some(work_item_id), !for_comment),
        Destination::Thing { .. } => (None, None, true),
    };
    let (thing_kind, thing_id, purpose) = match file.destination {
        Destination::Thing {
            thing,
            thing_id,
            purpose,
            ..
        } => (Some(thing.name()), Some(thing_id), purpose.name()),
        _ => (None, None, Purpose::Attachment.name()),
    };
    let row = sqlx::query_as::<_, FileRow>(&format!(
        r#"
        INSERT INTO files AS file (
            id, organization_id, project_id, conversation_id, work_item_id,
            uploaded_by_actor_id, name, content_type, byte_size, sha256,
            storage_key, image_width, image_height, thumbnail_key,
            thumbnail_bytes, attached_at, thing_kind, thing_id, purpose, preview_text,
            store_id
        )
        VALUES ($1, $2, NULLIF($3, direct_scope_id()), $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15,
                CASE WHEN $16 THEN now() END, $17, $18, $19, $20, $21)
        RETURNING {FILE_COLUMNS}
        "#
    ))
    .bind(file.id)
    .bind(file.organization_id)
    .bind(file.project_id)
    .bind(conversation_id)
    .bind(work_item_id)
    .bind(file.uploader)
    .bind(file.name)
    .bind(file.content_type)
    .bind(i64::try_from(file.byte_size).unwrap_or(i64::MAX))
    .bind(file.sha256)
    .bind(file.storage_key)
    .bind(
        file.dimensions
            .map(|(width, _)| i32::try_from(width).unwrap_or(i32::MAX)),
    )
    .bind(
        file.dimensions
            .map(|(_, height)| i32::try_from(height).unwrap_or(i32::MAX)),
    )
    .bind(file.thumbnail_key)
    .bind(
        file.thumbnail_bytes
            .map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX)),
    )
    .bind(attached)
    .bind(thing_kind)
    .bind(thing_id)
    .bind(purpose)
    .bind(file.preview)
    .bind(file.store_id)
    .fetch_one(&mut **transaction)
    .await?;
    let keys = std::iter::once(file.storage_key)
        .chain(file.thumbnail_key)
        .collect::<Vec<_>>();
    sqlx::query("DELETE FROM file_objects_pending WHERE storage_key = ANY($1)")
        .bind(&keys)
        .execute(&mut **transaction)
        .await?;
    Ok(row)
}

/// A thing's file kept under a key named by its content: board images
/// (C1.29). The same bytes in a workspace are stored once however many
/// boards show them (a duplicated board adds rows, not bytes), and bytes a
/// write left behind when it didn't commit are found again by the next
/// write of the same image rather than stored a second time.
pub(crate) struct ContentFile<'a> {
    pub(crate) project_id: Uuid,
    pub(crate) thing: ThingKind,
    pub(crate) thing_id: Uuid,
    pub(crate) purpose: Purpose,
    /// The thing's own name for it, unique among its live files.
    pub(crate) external_key: &'a str,
    pub(crate) name: &'a str,
    pub(crate) content_type: &'a str,
    pub(crate) bytes: &'a [u8],
}

/// The store key for content `sha256` in a workspace.
fn content_key(organization_id: Uuid, sha256: &str) -> String {
    format!("{}/c-{sha256}", organization_id.simple())
}

/// A [`ContentFile`]'s bytes, written by [`stage_content`] before any
/// transaction opens.
#[derive(Clone)]
pub(crate) struct StagedContent {
    organization_id: Uuid,
    sha256: String,
    store_id: String,
    key: String,
}

impl StagedContent {
    /// Where the bytes are in the store.
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}

/// Writes the bytes of content files for a workspace to the file store
/// before the write's transaction opens (no transaction is held across the
/// store's network call), after the workspace's room check. Bytes a live
/// row already holds aren't written again. Bytes no row then claims (the
/// write was refused or didn't commit) stay noted as pending, and the
/// sweep takes them away unless a row came to hold them.
pub(crate) async fn stage_content(
    state: &AppState,
    organization_id: Uuid,
    bytes: &[u8],
) -> Result<StagedContent, AppError> {
    let sha256 = hex::encode(Sha256::digest(bytes));
    let store = FileStore::from_config(&state.config);
    // Under the workspace's files lock, which cleanup takes too: the bytes
    // are pinned by a pending note whether they're written now or a row
    // already holds them, and cleanup leaves pinned bytes alone until the
    // row that claims them is in.
    let (key, fresh) = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("files-quota:{organization_id}"))
            .execute(&mut *transaction)
            .await?;
        let (key, fresh) =
            content_target(&mut transaction, store.id(), organization_id, &sha256).await?;
        if fresh {
            require_room(state, &mut transaction, organization_id, size, 0).await?;
        }
        // Fresh bytes count toward the room checks until a row holds them.
        sqlx::query(
            r#"
            INSERT INTO file_objects_pending (storage_key, workspace_id, store_id, byte_size)
            VALUES ($1, $2, $3, $4)
            ON CONFLICT (storage_key) DO UPDATE SET started_at = now(),
                holders = file_objects_pending.holders + 1,
                byte_size = COALESCE(EXCLUDED.byte_size, file_objects_pending.byte_size)
            "#,
        )
        .bind(&key)
        .bind(organization_id)
        .bind(store.id())
        .bind(fresh.then(|| i64::try_from(size).unwrap_or(i64::MAX)))
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        (key, fresh)
    };
    if fresh {
        store.put(&key, bytes).await?;
    }
    Ok(StagedContent {
        organization_id,
        sha256,
        store_id: store.id().to_owned(),
        key,
    })
}

/// Takes back a stage no row claimed: the write stored nothing new (the
/// board already had that image) or didn't commit. Its hold on the pin
/// goes; once no other in-flight stage of the same content holds it, the
/// pin goes too, and the bytes unless a row holds them, deleted outside any
/// transaction under a claim as cleanup does. Never fails the caller: what
/// it can't take back, the sweep does.
pub(crate) async fn abandon_content(state: &AppState, staged: &StagedContent) {
    if let Err(error) = abandon_staged_content(state, staged).await {
        tracing::warn!(
            category = error.log_category(),
            "staged file bytes not taken back"
        );
    }
}

async fn abandon_staged_content(state: &AppState, staged: &StagedContent) -> Result<(), AppError> {
    let claimed = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("files-quota:{}", staged.organization_id))
            .execute(&mut *transaction)
            .await?;
        let left = sqlx::query_scalar::<_, i32>(
            "UPDATE file_objects_pending SET holders = GREATEST(holders - 1, 0) \
             WHERE storage_key = $1 AND store_id = $2 AND deleting_since IS NULL \
             RETURNING holders",
        )
        .bind(&staged.key)
        .bind(&staged.store_id)
        .fetch_optional(&mut *transaction)
        .await?;
        // Gone already (the sweep took it), or another stage still needs it.
        if left != Some(0) {
            transaction.commit().await?;
            return Ok(());
        }
        let held = content_stored(&mut transaction, &staged.store_id, &staged.key).await?;
        let query = if held {
            "DELETE FROM file_objects_pending WHERE storage_key = $1 AND holders = 0 \
               AND deleting_since IS NULL RETURNING true"
        } else {
            "UPDATE file_objects_pending SET deleting_since = now(), byte_size = NULL \
             WHERE storage_key = $1 AND holders = 0 AND deleting_since IS NULL RETURNING true"
        };
        let ours = sqlx::query_scalar::<_, bool>(query)
            .bind(&staged.key)
            .fetch_optional(&mut *transaction)
            .await?
            .is_some();
        transaction.commit().await?;
        ours && !held
    };
    if !claimed {
        return Ok(());
    }
    let store = FileStore::resolve(state, &staged.store_id).await?;
    finish_claim(state, &staged.key, store.delete(&staged.key).await.is_ok()).await
}

/// Lifts a deletion claim once the store's delete ran: the note goes with
/// the bytes, or stays as a pending note for the sweep when they couldn't
/// be deleted.
async fn finish_claim(state: &AppState, key: &str, deleted: bool) -> Result<(), AppError> {
    let finish = if deleted {
        "DELETE FROM file_objects_pending WHERE storage_key = $1 AND deleting_since IS NOT NULL"
    } else {
        "UPDATE file_objects_pending SET deleting_since = NULL WHERE storage_key = $1"
    };
    sqlx::query(finish)
        .bind(key)
        .execute(crate::db::scoped(&state.pool))
        .await?;
    Ok(())
}

/// Records a [`ContentFile`] for `uploader` in `transaction`, over the
/// bytes [`stage_content`] wrote or pinned for its workspace. No network
/// call here.
pub(crate) async fn store_content(
    state: &AppState,
    transaction: &mut Transaction<'_, Postgres>,
    uploader: Uuid,
    file: ContentFile<'_>,
    staged: &StagedContent,
) -> Result<FileRow, AppError> {
    if organization_of(&mut **transaction, file.project_id).await? != staged.organization_id {
        return Err(AppError::NotFound("thing"));
    }
    // The room check again, under the lock, now the bytes count: staged
    // uploads side by side each passed theirs before any row was in.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("files-quota:{}", staged.organization_id))
        .execute(&mut **transaction)
        .await?;
    // This write's hold on the pin goes first, and the size it counted with
    // it, so the bytes aren't counted twice; the pin itself stays while
    // another in-flight stage of the same bytes still holds it.
    let pinned = sqlx::query_scalar::<_, i32>(
        "UPDATE file_objects_pending SET holders = GREATEST(holders - 1, 0), byte_size = NULL \
         WHERE store_id = $1 AND storage_key = $2 AND deleting_since IS NULL RETURNING holders",
    )
    .bind(&staged.store_id)
    .bind(&staged.key)
    .fetch_optional(&mut **transaction)
    .await?;
    sqlx::query(
        "DELETE FROM file_objects_pending WHERE store_id = $1 AND storage_key = $2 \
           AND holders = 0 AND deleting_since IS NULL",
    )
    .bind(&staged.store_id)
    .bind(&staged.key)
    .execute(&mut **transaction)
    .await?;
    let stored = content_stored(transaction, &staged.store_id, &staged.key).await?;
    // Neither pinned nor held by a row: cleanup may have taken the bytes,
    // so no row may point at them.
    if pinned.is_none() && !stored {
        return Err(AppError::Conflict(
            "file",
            "That upload took too long and was cleared away. Try again.",
        ));
    }
    if !stored {
        let size = u64::try_from(file.bytes.len()).unwrap_or(u64::MAX);
        require_room(state, transaction, staged.organization_id, size, size).await?;
    }
    let row = insert_content_row(
        transaction,
        staged.organization_id,
        uploader,
        &file,
        &staged.sha256,
        (&staged.store_id, &staged.key),
        None,
    )
    .await?
    .ok_or(AppError::Conflict(
        "file",
        "That file was added a moment ago.",
    ))?;
    Ok(row)
}

/// Whether a live row already holds bytes under `key`.
async fn content_stored(
    connection: &mut PgConnection,
    store_id: &str,
    key: &str,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM files \
         WHERE store_id = $2 AND storage_key = $1 AND blob_deleted_at IS NULL)",
    )
    .bind(key)
    .bind(store_id)
    .fetch_one(&mut *connection)
    .await?)
}

/// Where content `sha256` goes in a workspace, and whether its bytes must
/// be written: its content key, written unless a live row already holds
/// it. While cleanup or the sweep is deleting the bytes under that key
/// (a claim), a key of its own, so the delete in flight can't take them.
/// Called under the workspace's files lock.
async fn content_target(
    connection: &mut PgConnection,
    store_id: &str,
    organization_id: Uuid,
    sha256: &str,
) -> Result<(String, bool), AppError> {
    let key = content_key(organization_id, sha256);
    let claimed = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM file_objects_pending \
         WHERE storage_key = $1 AND deleting_since IS NOT NULL)",
    )
    .bind(&key)
    .fetch_one(&mut *connection)
    .await?;
    if claimed {
        return Ok((storage_key(organization_id, Uuid::now_v7()), true));
    }
    let fresh = !content_stored(connection, store_id, &key).await?;
    Ok((key, fresh))
}

/// Inserts a content file's row, attached at once (or at `attached_at`,
/// for a row moved from elsewhere). None when the thing already has a live
/// file under that external key.
async fn insert_content_row(
    connection: &mut PgConnection,
    organization_id: Uuid,
    uploader: Uuid,
    file: &ContentFile<'_>,
    sha256: &str,
    (store_id, key): (&str, &str),
    attached_at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Option<FileRow>, AppError> {
    Ok(sqlx::query_as::<_, FileRow>(&format!(
        r#"
        INSERT INTO files AS file (
            id, organization_id, project_id, uploaded_by_actor_id, name, content_type,
            byte_size, sha256, storage_key, attached_at, created_at, thing_kind, thing_id,
            purpose, external_key, store_id
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, COALESCE($10, now()), COALESCE($10, now()),
                $11, $12, $13, $14, $15)
        ON CONFLICT (thing_kind, thing_id, external_key)
            WHERE external_key IS NOT NULL AND removed_at IS NULL
            DO NOTHING
        RETURNING {FILE_COLUMNS}
        "#
    ))
    .bind(Uuid::now_v7())
    .bind(organization_id)
    .bind(file.project_id)
    .bind(uploader)
    .bind(clean_name(file.name))
    .bind(file.content_type)
    .bind(i64::try_from(file.bytes.len()).unwrap_or(i64::MAX))
    .bind(sha256)
    .bind(key)
    .bind(attached_at)
    .bind(file.thing.name())
    .bind(file.thing_id)
    .bind(file.purpose.name())
    .bind(file.external_key)
    .bind(store_id)
    .fetch_optional(&mut *connection)
    .await?)
}

/// Moves one stored file into the file store as a content file, outside any
/// transaction for the bytes, then inserts its row in `transaction`. Used
/// by the job that moves board images out of their old table: no room
/// check, since the bytes were already the workspace's. False when the
/// thing already had it.
pub(crate) async fn move_content(
    state: &AppState,
    transaction: &mut Transaction<'_, Postgres>,
    uploader: Uuid,
    file: ContentFile<'_>,
    attached_at: chrono::DateTime<chrono::Utc>,
) -> Result<bool, AppError> {
    let organization_id = organization_of(&mut **transaction, file.project_id).await?;
    // The same lock as uploads and cleanup: bytes found stored here stay
    // until this row commits beside them.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("files-quota:{organization_id}"))
        .execute(&mut **transaction)
        .await?;
    let sha256 = hex::encode(Sha256::digest(file.bytes));
    let store = FileStore::from_config(&state.config);
    let (key, fresh) = content_target(transaction, store.id(), organization_id, &sha256).await?;
    if fresh {
        store.put(&key, file.bytes).await?;
    }
    Ok(insert_content_row(
        transaction,
        organization_id,
        uploader,
        &file,
        &sha256,
        (store.id(), &key),
        Some(attached_at),
    )
    .await?
    .is_some())
}

/// Takes away the bytes [`store_prepared`] stored, when the transaction
/// that held its row didn't commit.
pub(crate) async fn discard_stored(state: &AppState, row: &FileRow) {
    let Ok(store) = FileStore::resolve(state, &row.store_id).await else {
        return;
    };
    let keys = std::iter::once(row.storage_key.as_str())
        .chain(row.thumbnail_key.as_deref())
        .collect::<Vec<_>>();
    drop_objects(state, &store, &keys).await;
}

/// Refuses an upload that would take the workspace over its storage limit
/// (metering's: the plan's, `files.workspace_quota_mb` and any spend
/// limit), or the server over its storage watermark. The walk of the data
/// root leaves the file store out (`storage_admission`), so the files the
/// database knows about are added here.
pub(crate) async fn require_room(
    state: &AppState,
    connection: &mut sqlx::PgConnection,
    organization_id: Uuid,
    incoming: u64,
    already_written: u64,
) -> Result<(), AppError> {
    require_room_for(
        state,
        connection,
        organization_id,
        Room::of(incoming, already_written),
    )
    .await
}

async fn require_room_for(
    state: &AppState,
    connection: &mut sqlx::PgConnection,
    organization_id: Uuid,
    room: Room,
) -> Result<(), AppError> {
    crate::metering::admit(
        &mut *connection,
        crate::metering::Ask::new(
            organization_id,
            "storage_bytes",
            i64::try_from(room.metered).unwrap_or(i64::MAX),
        ),
    )
    .await?;
    // The watermark is the server's, so it counts every workspace's files:
    // this one read is widened server-wide in the transaction in hand (a
    // second connection could wait on a pool this caller already holds).
    // Link preview pictures live in the file store too, so they count.
    let own_scope = crate::tenancy::widen_to_system(&mut *connection, "files.quota").await?;
    let all_bytes = sqlx::query_scalar::<_, i64>(
        r#"
        SELECT COALESCE(sum(bytes), 0)::bigint FROM (
            -- Bytes several rows share (content files) count once.
            SELECT bytes FROM (
                SELECT DISTINCT ON (store_id, storage_key)
                       byte_size + COALESCE(thumbnail_bytes, 0) AS bytes
                FROM files WHERE blob_deleted_at IS NULL
            ) kept
            UNION ALL
            SELECT image_bytes FROM link_previews WHERE image_key IS NOT NULL
            UNION ALL
            -- Staged bytes no row holds yet.
            SELECT byte_size FROM file_objects_pending WHERE byte_size IS NOT NULL
            UNION ALL
            -- Uploads by link not finished yet, in any workspace: their
            -- bytes are on the way or already here, and nothing above
            -- counts them until they finish or are swept.
            SELECT byte_size FROM file_uploads
            WHERE finished_at IS NULL AND file_id IS NULL
        ) stored
        "#,
    )
    .fetch_one(&mut *connection)
    .await?;
    crate::tenancy::restore(&mut *connection, &own_scope).await?;
    let config = &state.config;
    // A fresh install may not have made its data folder yet.
    tokio::fs::create_dir_all(&config.data_root)
        .await
        .map_err(|_| AppError::Internal("create the data folder"))?;
    let report = storage_admission::inspect(
        &config.data_root,
        config.data_quota_bytes,
        config.minimum_free_bytes,
    )?;
    let counted = report
        .allocated_bytes
        .saturating_add(u64::try_from(all_bytes).unwrap_or(0));
    if room.over_watermark(
        counted,
        config.data_quota_bytes,
        report.available_bytes,
        config.minimum_free_bytes,
    ) {
        return Err(AppError::Conflict(
            "storage",
            "disk growth is blocked by the configured watermark",
        ));
    }
    Ok(())
}

/// A file name safe to store and show: no folders, no control characters,
/// at most 255 characters, never empty.
pub(crate) fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned = base
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    let trimmed = cleaned.trim().trim_start_matches('.');
    let mut name = trimmed.chars().take(255).collect::<String>();
    if name.trim().is_empty() {
        name = "file".to_owned();
    }
    name
}

/// The type a non-image file is stored with: what the sender said when it is
/// well formed and specific, else a guess from the name, else plain text for
/// UTF-8 that looks like text, else octet-stream.
fn file_content_type(name: &str, declared: Option<&str>, bytes: &[u8]) -> String {
    let declared = declared
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| valid_content_type(value) && value != "application/octet-stream");
    if let Some(declared) = declared {
        return declared;
    }
    if let Some(guess) = mime_guess::from_path(name).first() {
        let guess = guess.essence_str().to_ascii_lowercase();
        if valid_content_type(&guess) {
            return guess;
        }
    }
    let sample = &bytes[..bytes.len().min(4096)];
    if !sample.is_empty() && !sample.contains(&0) && std::str::from_utf8(sample).is_ok() {
        "text/plain".to_owned()
    } else {
        "application/octet-stream".to_owned()
    }
}

/// The most of a text file's start kept to show before it is opened.
const PREVIEW_CHARACTERS: usize = 1_200;
const PREVIEW_LINES: usize = 24;

/// The start of a text or code file, for its preview: up to 24 lines or
/// 1,200 characters of what is valid UTF-8 at its start. None for
/// anything else.
fn text_preview(content_type: &str, bytes: &[u8]) -> Option<String> {
    let texty = content_type.starts_with("text/")
        || content_type.ends_with("+json")
        || content_type.ends_with("+xml")
        || matches!(
            content_type,
            "application/json"
                | "application/xml"
                | "application/yaml"
                | "application/toml"
                | "application/sql"
                | "application/javascript"
                | "application/x-sh"
        );
    if !texty {
        return None;
    }
    let head = &bytes[..bytes.len().min(PREVIEW_CHARACTERS * 4)];
    let valid = match std::str::from_utf8(head) {
        Ok(text) => text,
        Err(error) => std::str::from_utf8(&head[..error.valid_up_to()]).unwrap_or_default(),
    };
    let preview = valid
        .lines()
        .take(PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .take(PREVIEW_CHARACTERS)
        .collect::<String>();
    let preview = preview.trim_end().to_owned();
    (!preview.trim().is_empty()).then_some(preview)
}

fn valid_content_type(value: &str) -> bool {
    let Some((kind, subtype)) = value.split_once('/') else {
        return false;
    };
    let part = |part: &str| {
        (1..=64).contains(&part.len())
            && part
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && part.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(
                        byte,
                        b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
                    )
            })
    };
    part(kind) && part(subtype)
}

/// Types a browser would run or render as a page. They are always served as
/// downloads of `application/octet-stream`.
pub(crate) fn served_content_type(row: &FileRow) -> &str {
    let content_type = row.content_type.as_str();
    let active = content_type.contains("html")
        || content_type.contains("xml")
        || content_type.contains("javascript")
        || content_type.contains("ecmascript")
        || content_type == "application/pdf"
        || content_type.starts_with("multipart/");
    if active {
        "application/octet-stream"
    } else {
        content_type
    }
}

// ---------------------------------------------------------------------------
// Attaching

/// Attaches the sender's unsent uploads in this conversation to a new
/// message, in the order given. Any ID that isn't one of them refuses the
/// whole message.
pub(crate) async fn attach_to_message(
    transaction: &mut Transaction<'_, Postgres>,
    conversation_id: Uuid,
    message_id: Uuid,
    sender: Uuid,
    file_ids: &[Uuid],
) -> Result<Vec<FileView>, AppError> {
    if file_ids.is_empty() {
        return Ok(Vec::new());
    }
    check_attachment_ids(file_ids)?;
    let rows = sqlx::query_as::<_, FileRow>(&format!(
        r#"
        UPDATE files AS file
        SET message_id = $1, attached_at = now(), position = chosen.position - 1
        FROM unnest($2::uuid[]) WITH ORDINALITY AS chosen(id, position)
        WHERE file.id = chosen.id
          AND file.conversation_id = $3
          AND file.uploaded_by_actor_id = $4
          AND file.attached_at IS NULL
          AND file.removed_at IS NULL
        RETURNING {FILE_COLUMNS}
        "#
    ))
    .bind(message_id)
    .bind(file_ids)
    .bind(conversation_id)
    .bind(sender)
    .fetch_all(&mut **transaction)
    .await?;
    in_order(rows, file_ids)
}

/// Moves the author's unsent uploads for a comment on this task (`?for=
/// comment`) into the conversation the comment is posted in, so the send
/// pipeline attaches them as the message's (C1.4). Anything else in the
/// list is left for `attach_to_message` to refuse.
pub(crate) async fn rehome_comment_uploads(
    transaction: &mut Transaction<'_, Postgres>,
    work_item_id: Uuid,
    conversation_id: Uuid,
    author: Uuid,
    file_ids: &[Uuid],
) -> Result<(), AppError> {
    if file_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        r#"
        UPDATE files
        SET conversation_id = $2, work_item_id = NULL
        WHERE id = ANY($3) AND work_item_id = $1 AND uploaded_by_actor_id = $4
          AND attached_at IS NULL AND removed_at IS NULL
        "#,
    )
    .bind(work_item_id)
    .bind(conversation_id)
    .bind(file_ids)
    .bind(author)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Moves the author's unsent uploads in a thing's discussion to the thread
/// under it that a comment is posted in.
pub(crate) async fn rehome_thread_uploads(
    transaction: &mut Transaction<'_, Postgres>,
    comments_id: Uuid,
    thread_id: Uuid,
    author: Uuid,
    file_ids: &[Uuid],
) -> Result<(), AppError> {
    if file_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        r#"
        UPDATE files SET conversation_id = $2
        WHERE id = ANY($3) AND conversation_id = $1 AND uploaded_by_actor_id = $4
          AND attached_at IS NULL AND removed_at IS NULL
        "#,
    )
    .bind(comments_id)
    .bind(thread_id)
    .bind(file_ids)
    .bind(author)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn check_attachment_ids(file_ids: &[Uuid]) -> Result<(), AppError> {
    let mut unique = file_ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if file_ids.len() > MAX_ATTACHMENTS || unique.len() != file_ids.len() {
        return Err(AppError::Validation("attachments"));
    }
    Ok(())
}

fn in_order(rows: Vec<FileRow>, file_ids: &[Uuid]) -> Result<Vec<FileView>, AppError> {
    if rows.len() != file_ids.len() {
        return Err(AppError::Validation("attachments"));
    }
    let mut views = rows.iter().map(FileRow::view).collect::<Vec<_>>();
    views.sort_by_key(|view| file_ids.iter().position(|id| *id == view.id));
    Ok(views)
}

/// A removed message's files stop showing at once (and its link previews
/// are forgotten); their bytes are deleted by the next cleanup.
pub(crate) async fn forget_message_files(
    transaction: &mut Transaction<'_, Postgres>,
    message_id: Uuid,
    removed_by: Uuid,
) -> Result<(), AppError> {
    sqlx::query(
        r#"
        UPDATE files SET removed_at = now(), removed_by_actor_id = $2
        WHERE message_id = $1 AND removed_at IS NULL
        "#,
    )
    .bind(message_id)
    .bind(removed_by)
    .execute(&mut **transaction)
    .await?;
    sqlx::query("DELETE FROM message_link_previews WHERE message_id = $1")
        .bind(message_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// Removes a file: an unsent upload by its uploader, a task's own file by
/// anyone who may edit the task (checked by the caller, `may_edit_task`, so
/// an archived task or a viewer can't), or another thing's file by the one
/// who added it (the page keeps showing where it was, as gone). Message
/// files (a task comment's too) go with their message instead.
pub(crate) async fn remove_file(
    transaction: &mut Transaction<'_, Postgres>,
    row: &FileRow,
    actor: Uuid,
    may_edit_task: bool,
) -> Result<(), AppError> {
    // Decided on the row as it is now, locked: an upload sent with a message
    // a moment ago is the message's, not an unsent upload any more.
    let Some((attached, work_item_id, thing, uploader)) =
        sqlx::query_as::<_, (bool, Option<Uuid>, bool, Uuid)>(
            r#"
            SELECT attached_at IS NOT NULL, work_item_id, thing_id IS NOT NULL,
                   uploaded_by_actor_id
            FROM files WHERE id = $1 AND removed_at IS NULL
            FOR UPDATE
            "#,
        )
        .bind(row.id)
        .fetch_optional(&mut **transaction)
        .await?
    else {
        return Ok(());
    };
    let allowed = if thing {
        uploader == actor
    } else if attached {
        work_item_id.is_some() && may_edit_task
    } else {
        uploader == actor
    };
    if !allowed {
        return Err(AppError::Forbidden);
    }
    sqlx::query(
        "UPDATE files SET removed_at = now(), removed_by_actor_id = $2 WHERE id = $1 AND removed_at IS NULL",
    )
    .bind(row.id)
    .bind(actor)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Gives a copy of a document the files the original keeps (a page's
/// pictures and attachments): one new row per file under `ids` (old id,
/// new id), on `to` in the space `to_space`. The bytes are shared, as a
/// copied board's are, and stay while either row holds them; a thumbnail
/// belongs to one row, so the copies have none.
pub(crate) async fn copy_to_thing(
    transaction: &mut Transaction<'_, Postgres>,
    kind: &str,
    ids: &[(Uuid, Uuid)],
    to: Uuid,
    to_space: Uuid,
    actor: Uuid,
) -> Result<(), AppError> {
    if ids.is_empty() {
        return Ok(());
    }
    let (old, new): (Vec<Uuid>, Vec<Uuid>) = ids.iter().copied().unzip();
    sqlx::query(
        r#"
        INSERT INTO files (
            id, organization_id, project_id, uploaded_by_actor_id, name, content_type,
            byte_size, sha256, store_id, storage_key, image_width, image_height, attached_at,
            thing_kind, thing_id, purpose, external_key, preview_text, position
        )
        SELECT pair.new_id, file.organization_id, $4, $5, file.name, file.content_type,
               file.byte_size, file.sha256, file.store_id, file.storage_key, file.image_width,
               file.image_height, now(), file.thing_kind, $3, file.purpose, file.external_key,
               file.preview_text, file.position
        FROM unnest($1::uuid[], $2::uuid[]) AS pair(old_id, new_id)
        JOIN files file ON file.id = pair.old_id
        WHERE file.thing_kind = $6 AND file.removed_at IS NULL
        "#,
    )
    .bind(&old)
    .bind(&new)
    .bind(to)
    .bind(to_space)
    .bind(actor)
    .bind(kind)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Cleanup

pub fn register_jobs(registry: &mut JobRegistry) {
    migrate::register_jobs(registry);
    registry.register(CLEANUP_KIND, |context| async move {
        cleanup(&context.state).await?;
        Ok(())
    });
    registry.every(CLEANUP_KIND, std::time::Duration::from_secs(30 * 60));
}

/// Removes uploads nobody sent within a day, then deletes the bytes of
/// removed files (and link preview images nothing shows any more).
pub async fn cleanup(state: &AppState) -> Result<u64, AppError> {
    // Removes unattached files in every workspace.
    crate::tenancy::system("files.sweep", Box::pin(cleanup_here(state))).await
}

async fn cleanup_here(state: &AppState) -> Result<u64, AppError> {
    sqlx::query(
        r#"
        UPDATE files SET removed_at = now(), removed_by_actor_id = uploaded_by_actor_id
        WHERE attached_at IS NULL AND removed_at IS NULL
          AND created_at < now() - make_interval(hours => $1)
        "#,
    )
    .bind(UNSENT_HOURS)
    .execute(crate::db::scoped(&state.pool))
    .await?;
    let removed = sqlx::query_as::<_, (Uuid, Uuid, String, Option<String>, String)>(
        r#"
        SELECT id, organization_id, storage_key, thumbnail_key, store_id FROM files
        WHERE removed_at IS NOT NULL AND blob_deleted_at IS NULL
        ORDER BY removed_at
        LIMIT $1
        "#,
    )
    .bind(CLEANUP_BATCH)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    let mut deleted = 0;
    for (id, organization_id, key, thumbnail_key, store_id) in removed {
        if delete_removed(state, id, organization_id, key, thumbnail_key, &store_id).await? {
            deleted += 1;
        }
    }
    for store in FileStore::all(&state.config) {
        deleted += sweep_pending_objects(state, &store).await?;
    }
    // Pending bytes in a workspace's own bucket, by the stores they name.
    let workspace_stores = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT store_id FROM file_objects_pending WHERE store_id LIKE 'ws-%'",
    )
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    for store_id in workspace_stores {
        if let Ok(store) = FileStore::resolve(state, &store_id).await {
            deleted += sweep_pending_objects(state, &store).await?;
        }
    }
    deleted += upload::sweep(state).await?;
    deleted += crate::link_previews::cleanup(state).await?;
    Ok(deleted)
}

/// Deletes one removed file's bytes and marks it, true when it's done.
/// Bytes named by content can be another file's too (a duplicated board's
/// images): they stay while any other row still holds them, or an upload
/// staging the same content has pinned them. That check is made under the
/// lock `stage_content` takes, and bytes this file alone holds are claimed
/// in the same transaction; the store's delete runs outside any
/// transaction, and a second one marks the file and lifts the claim. An
/// upload of the same content meanwhile writes its bytes under a key of its
/// own ([`content_target`]).
async fn delete_removed(
    state: &AppState,
    id: Uuid,
    organization_id: Uuid,
    key: String,
    thumbnail_key: Option<String>,
    store_id: &str,
) -> Result<bool, AppError> {
    let delete_key = {
        let mut transaction = crate::db::scoped_tx(&state.pool).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("files-quota:{organization_id}"))
            .execute(&mut *transaction)
            .await?;
        let shared = sqlx::query_scalar::<_, bool>(
            r#"
            SELECT EXISTS (
                SELECT 1 FROM files
                WHERE store_id = $3 AND storage_key = $1 AND id <> $2
                  AND blob_deleted_at IS NULL
            ) OR EXISTS (
                SELECT 1 FROM file_objects_pending WHERE storage_key = $1
            )
            "#,
        )
        .bind(&key)
        .bind(id)
        .bind(store_id)
        .fetch_one(&mut *transaction)
        .await?;
        // Only content is staged again under the same key: an upload's own
        // key needs no claim.
        if !shared && is_content_key(organization_id, &key) {
            sqlx::query(
                "INSERT INTO file_objects_pending (storage_key, workspace_id, store_id, deleting_since) \
                 VALUES ($1, $2, $3, now())",
            )
            .bind(&key)
            .bind(organization_id)
            .bind(store_id)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        !shared
    };
    let claimed = delete_key && is_content_key(organization_id, &key);
    // One file the store can't delete mustn't stop every later one: it
    // stays unmarked and is tried again next time.
    let mut failed = false;
    match FileStore::resolve(state, store_id).await {
        Ok(store) => {
            let keys = delete_key.then_some(key.as_str());
            for key in keys.into_iter().chain(thumbnail_key.as_deref()) {
                if let Err(error) = store.delete(key).await {
                    tracing::warn!(file_id = %id, category = error.log_category(), "file bytes not deleted");
                    failed = true;
                }
            }
        }
        Err(_) => {
            tracing::warn!(file_id = %id, "file bytes are in a store this server doesn't have");
            failed = true;
        }
    }
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    if !failed {
        sqlx::query("UPDATE files SET blob_deleted_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *transaction)
            .await?;
    }
    if claimed {
        sqlx::query(
            "DELETE FROM file_objects_pending WHERE storage_key = $1 AND deleting_since IS NOT NULL",
        )
        .bind(&key)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(!failed)
}

/// Deletes bytes written more than an hour ago that no file row claimed:
/// an upload that stopped between writing its bytes and recording them.
pub(crate) async fn sweep_pending_objects(
    state: &AppState,
    store: &FileStore,
) -> Result<u64, AppError> {
    // Removes unfinished uploads in every workspace.
    crate::tenancy::system(
        "files.sweep",
        Box::pin(sweep_pending_objects_here(state, store)),
    )
    .await
}

async fn sweep_pending_objects_here(state: &AppState, store: &FileStore) -> Result<u64, AppError> {
    let due = sqlx::query_as::<_, (String, Uuid)>(
        r#"
        SELECT storage_key, workspace_id FROM file_objects_pending
        WHERE store_id = $1 AND started_at < now() - make_interval(mins => $2)
        ORDER BY started_at
        LIMIT $3
        "#,
    )
    .bind(store.id())
    .bind(PENDING_OBJECT_MINUTES)
    .bind(CLEANUP_BATCH)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    let (content, own): (Vec<_>, Vec<_>) = due
        .iter()
        .partition(|(key, workspace)| is_content_key(*workspace, key));
    // An upload's own key is never written again: its bytes just go.
    let keys = own.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>();
    drop_objects(state, store, &keys).await;
    // Bytes named by content may be held by a row another write made, or
    // pinned again by an upload staging the same content: one at a time,
    // under the workspace's files lock that staging and cleanup take, the
    // note goes if a row holds them, or else becomes a claim. The delete
    // runs outside any transaction, and a second one lifts the claim, or
    // puts the note back when the store couldn't delete the bytes.
    for (key, workspace) in content {
        let claimed = {
            let mut transaction = crate::db::scoped_tx(&state.pool).await?;
            sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
                .bind(format!("files-quota:{workspace}"))
                .execute(&mut *transaction)
                .await?;
            let still_due = sqlx::query_scalar::<_, bool>(
                "SELECT true FROM file_objects_pending WHERE store_id = $1 AND storage_key = $2 \
                   AND started_at < now() - make_interval(mins => $3)",
            )
            .bind(store.id())
            .bind(key)
            .bind(PENDING_OBJECT_MINUTES)
            .fetch_optional(&mut *transaction)
            .await?
            .is_some();
            let claimed = if !still_due {
                false
            } else if content_stored(&mut transaction, store.id(), key).await? {
                sqlx::query("DELETE FROM file_objects_pending WHERE storage_key = $1")
                    .bind(key)
                    .execute(&mut *transaction)
                    .await?;
                false
            } else {
                sqlx::query(
                    "UPDATE file_objects_pending SET deleting_since = now(), started_at = now(), \
                     byte_size = NULL WHERE storage_key = $1",
                )
                .bind(key)
                .execute(&mut *transaction)
                .await?;
                true
            };
            transaction.commit().await?;
            claimed
        };
        if !claimed {
            continue;
        }
        finish_claim(state, key, store.delete(key).await.is_ok()).await?;
    }
    Ok(u64::try_from(due.len()).unwrap_or(0))
}

/// Whether `key` names content of `workspace` ([`content_key`]).
fn is_content_key(workspace: Uuid, key: &str) -> bool {
    key.starts_with(&format!("{}/c-", workspace.simple()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watermark's sums: bytes a write takes the place of leave the
    /// count but still need their disk space, and bytes already on disk
    /// need none.
    #[test]
    fn the_watermark_counts_a_replaced_copy_once_and_keeps_the_free_reserve() {
        const MB: u64 = 1024 * 1024;
        let plenty = 1024 * MB;
        // 96 of 100 counted, 8 of them a picture's original: its 7 MiB
        // stripped copy fits in its place, and wouldn't beside it.
        let beside = Room::of(7 * MB, 0);
        let in_place = Room {
            replacing: 8 * MB,
            ..beside
        };
        assert!(beside.over_watermark(96 * MB, 100 * MB, plenty, 0));
        assert!(!in_place.over_watermark(96 * MB, 100 * MB, plenty, 0));
        // The count still has to fit: 13 in place of 8 doesn't.
        let larger = Room {
            replacing: 8 * MB,
            ..Room::of(13 * MB, 0)
        };
        assert!(larger.over_watermark(96 * MB, 100 * MB, plenty, 0));
        // Both copies are on disk for a moment, so the free space kept is
        // asked for the new one in full.
        assert!(in_place.over_watermark(96 * MB, 100 * MB, 12 * MB, 5 * MB));
        assert!(!in_place.over_watermark(96 * MB, 100 * MB, 13 * MB, 5 * MB));
        // Bytes written already ask for no more disk.
        let written = Room::of(7 * MB, 7 * MB);
        assert!(!written.over_watermark(0, 100 * MB, 6 * MB, 5 * MB));
        assert!(written.over_watermark(0, 100 * MB, 5 * MB, 5 * MB));
        // Two uploads of 10 with 15 free above the 5 kept: each fits when
        // it starts, and the second doesn't once the first is on disk.
        assert!(!leaves_too_little(20 * MB, 10 * MB, 5 * MB));
        assert!(leaves_too_little(10 * MB, 10 * MB, 5 * MB));
    }

    #[test]
    fn names_lose_folders_and_control_characters() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\me\\report.pdf"), "report.pdf");
        assert_eq!(clean_name("a\u{0}b\nc.txt"), "abc.txt");
        assert_eq!(clean_name("   "), "file");
        assert_eq!(clean_name(".hidden"), "hidden");
        assert_eq!(clean_name(&"x".repeat(300)).chars().count(), 255);
    }

    #[test]
    fn content_types_come_from_the_sender_or_the_name() {
        assert_eq!(
            file_content_type("notes.txt", Some("text/markdown; charset=utf-8"), b"# hi"),
            "text/markdown"
        );
        assert_eq!(
            file_content_type("report.pdf", Some("application/octet-stream"), b"%PDF"),
            "application/pdf"
        );
        assert_eq!(file_content_type("run", None, b"plain words"), "text/plain");
        assert_eq!(
            file_content_type("blob", Some("not a type"), &[0, 1, 2]),
            "application/octet-stream"
        );
    }

    #[test]
    fn active_types_are_served_as_downloads() {
        let row = |content_type: &str| FileRow {
            id: Uuid::nil(),
            project_id: Uuid::nil(),
            work_item_id: None,
            comment_id: None,
            uploaded_by_actor_id: Uuid::nil(),
            name: "x".to_owned(),
            content_type: content_type.to_owned(),
            byte_size: 0,
            storage_key: "a/b".to_owned(),
            image_width: None,
            image_height: None,
            thumbnail_key: None,
            preview_text: None,
            attached_at: None,
            created_at: String::new(),
            store_id: store::LOCAL.to_owned(),
        };
        for active in [
            "text/html",
            "image/svg+xml",
            "application/xhtml+xml",
            "text/javascript",
        ] {
            assert_eq!(
                served_content_type(&row(active)),
                "application/octet-stream"
            );
        }
        assert_eq!(served_content_type(&row("text/plain")), "text/plain");
    }

    #[test]
    fn text_files_keep_their_first_lines_as_a_preview() {
        let many = (1..=40)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let preview = text_preview("text/plain", many.as_bytes()).expect("a preview");
        assert_eq!(preview.lines().count(), PREVIEW_LINES);
        assert!(preview.starts_with("line 1\nline 2"));
        assert_eq!(
            text_preview("application/json", b"{\"a\": 1}").as_deref(),
            Some("{\"a\": 1}")
        );
        // Cut inside a character: what is whole is kept.
        assert_eq!(
            text_preview("text/plain", "ab\u{e9}".as_bytes()[..3].as_ref()).as_deref(),
            Some("ab")
        );
        assert_eq!(text_preview("application/pdf", b"%PDF-1.7"), None);
        assert_eq!(text_preview("text/plain", b"   \n  "), None);
    }
}
