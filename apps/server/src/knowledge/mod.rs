//! Knowledge: notes an account keeps about itself, as private as a DM.
//!
//! A person's notes are their personal memory: what they like, how they
//! work, what is going on for them. An agent's notes are its own working
//! memory. Project memory pages (`memory::memory_pages`) are the third
//! scope, shared with everyone in a space; these two are not.
//!
//! Who reads an account's notes in a workspace is decided in one place,
//! `knowledge_open_to` in PostgreSQL (`access-rules/knowledge_open_to.sql`,
//! modelled by the kernel's `World::knowledge_open`): the account itself,
//! the person who owns it when it is an agent or app, and the accounts it
//! let in. No role reads them, and the row rules hide every note that isn't
//! open to the account a query runs for. Who may change them: the account,
//! its owner, and readers let in to write. Who may let someone in: the
//! account and its owner.
//!
//! No admin path reaches them by another way either: the workspace's guards
//! don't see these operations (`Operation::GUARDED`), an export leaves the
//! tables behind, and a connection held to one project or to other
//! workspaces opens none (`ops::here`), as it opens no DM. What is left is
//! acting as an account: whoever may act as an agent reads what it reads,
//! so letting an agent in lets in whoever runs it, as adding it to a DM does.
//!
//! Forgetting deletes the row; nothing of a forgotten note is kept (a save
//! answers without the note's words, since answers are kept for retries). Audit
//! rows and the `knowledge.changed` event name ids only (rule 10), and the
//! event is heard by the account the notes are about and each account it
//! let in, one by one: never by a workspace or a space.

pub mod ops;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{error::AppError, ops::OpError};

pub const MAX_TOPIC: usize = 200;
pub const MAX_BODY: usize = 20_000;
pub const MAX_SOURCE: usize = 500;
/// The most notes one list answers with.
pub const MAX_LIST: i64 = 500;
/// The most notes an account keeps in one workspace.
pub const MAX_NOTES: i64 = 5_000;

/// An account, as a note or a reader names it.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeAccount {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub name: String,
    // person, agent or app: a label to show, never a reason to allow.
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeNote {
    #[schemars(with = "String")]
    pub id: Uuid,
    // Whose notes it is in.
    #[schemars(with = "String")]
    pub about: Uuid,
    pub topic: String,
    pub body: String,
    // Where it was learned, if anyone said.
    pub source: Option<String>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    // Who wrote it last.
    pub updated_by: Option<KnowledgeAccount>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeReaderLine {
    pub account: KnowledgeAccount,
    // read, or write (read, add, correct and forget).
    pub access: String,
    pub since: String,
}

/// What the caller may do with one account's notes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Standing {
    /// It is the caller's own, or an agent or app the caller owns: they
    /// change it and say who else reads it.
    pub manages: bool,
    pub writes: bool,
}

/// What `viewer` may do with the notes `owner` keeps in `workspace`, or
/// `not_found` when they are not open to them: a caller who may not read
/// someone's notes doesn't learn whether there are any.
pub async fn standing(
    connection: &mut PgConnection,
    workspace: Uuid,
    owner: Uuid,
    viewer: Uuid,
) -> Result<Standing, OpError> {
    let row = sqlx::query_as::<_, (bool, bool)>(
        "SELECT owner.id = $3 OR owner.owner_account_id IS NOT DISTINCT FROM $3, \
                COALESCE((SELECT reader.can_write FROM knowledge_readers reader \
                          WHERE reader.workspace_id = $1 AND reader.owner_id = $2 \
                            AND reader.reader_id = $3), false) \
         FROM actors owner \
         WHERE owner.id = $2 AND knowledge_open_to($2, $1, $3)",
    )
    .bind(workspace)
    .bind(owner)
    .bind(viewer)
    .fetch_optional(&mut *connection)
    .await
    .map_err(AppError::from)?;
    let (manages, can_write) = row.ok_or(OpError::not_found("Those notes"))?;
    Ok(Standing {
        manages,
        writes: manages || can_write,
    })
}

/// The account, named as the workspace knows it.
pub async fn account_line(
    connection: &mut PgConnection,
    workspace: Uuid,
    account: Uuid,
) -> Result<Option<KnowledgeAccount>, AppError> {
    let row = sqlx::query_as::<_, (Uuid, String, String)>(&format!(
        "SELECT account.id, {NAME}, COALESCE(account.account_kind, 'person') \
         FROM actors account WHERE account.id = $2"
    ))
    .bind(workspace)
    .bind(account)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(row.map(|(id, name, kind)| KnowledgeAccount { id, name, kind }))
}

/// An account's name in workspace `$1`, from `account`: its name here, else
/// the one it uses elsewhere.
const NAME: &str = "COALESCE((SELECT profile.display_name FROM organization_actor_profiles profile \
     WHERE profile.actor_id = account.id ORDER BY (profile.organization_id = $1) DESC, \
     profile.created_at LIMIT 1), 'Someone')";

#[derive(FromRow)]
struct NoteRow {
    id: Uuid,
    owner_id: Uuid,
    topic: String,
    body: String,
    source: Option<String>,
    version: i64,
    created_at: String,
    updated_at: String,
    editor_id: Option<Uuid>,
    editor_name: Option<String>,
    editor_kind: Option<String>,
}

impl From<NoteRow> for KnowledgeNote {
    fn from(row: NoteRow) -> Self {
        Self {
            id: row.id,
            about: row.owner_id,
            topic: row.topic,
            body: row.body,
            source: row.source,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
            updated_by: row.editor_id.map(|id| KnowledgeAccount {
                id,
                name: row.editor_name.unwrap_or_else(|| "Someone".to_owned()),
                kind: row.editor_kind.unwrap_or_else(|| "person".to_owned()),
            }),
        }
    }
}

fn note_select() -> String {
    let name = NAME;
    format!(
        "SELECT note.id, note.owner_id, note.topic, note.body, note.source, note.version, \
                note.created_at::text AS created_at, note.updated_at::text AS updated_at, \
                account.id AS editor_id, \
                CASE WHEN account.id IS NULL THEN NULL ELSE {name} END AS editor_name, \
                COALESCE(account.account_kind, 'person') AS editor_kind \
         FROM knowledge_notes note \
         LEFT JOIN actors account ON account.id = note.updated_by_account_id"
    )
}

/// The notes `owner` keeps in workspace `workspace` that match `query`
/// (any words of it, in the topic or the text), newest first. The caller
/// checked `standing` first; `knowledge_open_to` is asked again here so the
/// list stands on its own.
pub async fn list(
    connection: &mut PgConnection,
    workspace: Uuid,
    owner: Uuid,
    viewer: Uuid,
    query: Option<&str>,
    limit: i64,
) -> Result<Vec<KnowledgeNote>, AppError> {
    let pattern = query
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .map(|query| {
            format!(
                "%{}%",
                query
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
    let rows = sqlx::query_as::<_, NoteRow>(&format!(
        "{} WHERE note.workspace_id = $1 AND note.owner_id = $2 \
           AND knowledge_open_to(note.owner_id, note.workspace_id, $3) \
           AND ($4::text IS NULL OR note.topic ILIKE $4 OR note.body ILIKE $4) \
         ORDER BY note.updated_at DESC, note.id LIMIT $5",
        note_select()
    ))
    .bind(workspace)
    .bind(owner)
    .bind(viewer)
    .bind(pattern)
    .bind(limit.clamp(1, MAX_LIST))
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().map(KnowledgeNote::from).collect())
}

pub async fn get(
    connection: &mut PgConnection,
    workspace: Uuid,
    owner: Uuid,
    note: Uuid,
    viewer: Uuid,
) -> Result<Option<KnowledgeNote>, AppError> {
    Ok(sqlx::query_as::<_, NoteRow>(&format!(
        "{} WHERE note.workspace_id = $1 AND note.owner_id = $2 \
           AND knowledge_open_to(note.owner_id, note.workspace_id, $3) AND note.id = $4",
        note_select()
    ))
    .bind(workspace)
    .bind(owner)
    .bind(viewer)
    .bind(note)
    .fetch_optional(&mut *connection)
    .await?
    .map(KnowledgeNote::from))
}

/// Who `owner` let read its notes in `workspace`, by name.
pub async fn readers(
    connection: &mut PgConnection,
    workspace: Uuid,
    owner: Uuid,
) -> Result<Vec<KnowledgeReaderLine>, AppError> {
    let rows = sqlx::query_as::<_, (Uuid, String, String, bool, String)>(&format!(
        "SELECT account.id, {NAME}, COALESCE(account.account_kind, 'person'), \
                reader.can_write, reader.created_at::text \
         FROM knowledge_readers reader JOIN actors account ON account.id = reader.reader_id \
         WHERE reader.workspace_id = $1 AND reader.owner_id = $2 \
         ORDER BY reader.created_at, account.id"
    ))
    .bind(workspace)
    .bind(owner)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, kind, can_write, since)| KnowledgeReaderLine {
            account: KnowledgeAccount { id, name, kind },
            access: if can_write { "write" } else { "read" }.to_owned(),
            since,
        })
        .collect())
}

/// The other accounts whose notes are open to `viewer` in `workspace`: the
/// ones that let them in, and the agents and apps they own.
pub async fn also_open(
    connection: &mut PgConnection,
    workspace: Uuid,
    viewer: Uuid,
) -> Result<Vec<KnowledgeAccount>, AppError> {
    let rows = sqlx::query_as::<_, (Uuid, String, String)>(&format!(
        "SELECT account.id, {NAME}, COALESCE(account.account_kind, 'person') \
         FROM actors account \
         WHERE account.id <> $2 \
           AND (account.owner_account_id = $2 \
                OR EXISTS (SELECT 1 FROM knowledge_readers reader \
                           WHERE reader.workspace_id = $1 AND reader.owner_id = account.id \
                             AND reader.reader_id = $2)) \
           AND knowledge_open_to(account.id, $1, $2) \
         ORDER BY 2, account.id LIMIT 200"
    ))
    .bind(workspace)
    .bind(viewer)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, kind)| KnowledgeAccount { id, name, kind })
        .collect())
}

/// Tells the account the notes are about, and each account it let in, that
/// they changed: `change` is saved, forgotten or readers. `also` is someone
/// who was let in until now. Ids only.
pub async fn tell(
    connection: &mut PgConnection,
    workspace: Uuid,
    owner: Uuid,
    also: Option<Uuid>,
    note: Option<Uuid>,
    change: &'static str,
) -> Result<(), AppError> {
    let mut heard = sqlx::query_scalar::<_, Uuid>(
        "SELECT reader_id FROM knowledge_readers WHERE workspace_id = $1 AND owner_id = $2",
    )
    .bind(workspace)
    .bind(owner)
    .fetch_all(&mut *connection)
    .await?;
    heard.push(owner);
    heard.extend(also.filter(|account| !heard.contains(account)));
    for account in heard {
        crate::events::emit(
            &mut *connection,
            crate::events::NewEvent {
                id: Uuid::now_v7(),
                ty: &crate::events::catalog::KNOWLEDGE_CHANGED,
                workspace_id: Some(workspace),
                space_id: None,
                thing: None,
                access_thing: None,
                version: None,
                changes: &[],
                audience: crate::events::Audience::Account(account),
                payload: serde_json::json!({
                    "aboutId": owner,
                    "noteId": note,
                    "change": change,
                }),
                actor: None,
            },
        )
        .await?;
    }
    Ok(())
}
