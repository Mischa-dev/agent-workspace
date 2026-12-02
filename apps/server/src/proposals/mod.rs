//! Proposals (C1.7): one record for a change someone made to a thing they
//! may only suggest on (or asked to propose), waiting for someone who edits
//! the thing to accept or reject it. The author may withdraw it.
//!
//! The row is the same for every kind; the `change` is the kind's own and
//! says what each part read, so accepting can never undo a change the
//! author hadn't seen. Each kind keeps, checks and applies its change
//! through its own write path: pages through `page_docs::suggestions`
//! (block edits by lasting id and hash); sheets through
//! `sheets::proposals` (cells, each with the input it read; C1.11); boards
//! through `whiteboards::proposals` (elements, each with the copy it read;
//! C1.11); records through `collections::record_proposals` (fields, each
//! with the stored value it read; T1.41); tasks through
//! `mcp::task_proposals` (their own fields and custom fields, likewise;
//! T1.41). A record or task proposal raises a request card for the people
//! who edit it (`raise_request`); answering the card decides the proposal
//! (`settled`).
//!
//! `proposal_list` and `proposal_decide` (in `ops.rs`) are the one way to
//! read and decide them; the page tools and routes for suggestions stay as
//! aliases.

pub mod ops;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{access, error::AppError, memory::Writer, page_docs::suggestions};

/// The kinds a proposal can be about today.
pub const PROPOSABLE_KINDS: &[&str] = &["page", "record", "sheet", "task", "whiteboard"];

/// A proposal as it's listed.
#[derive(Clone, Debug, Serialize, FromRow, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProposalView {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// What it changes, by kind (`page`) and id.
    pub thing_kind: String,
    #[schemars(with = "String")]
    pub thing_id: Uuid,
    /// The thing's title, for a list.
    pub thing_title: Option<String>,
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// The operation the change would have run.
    pub operation: String,
    #[schemars(with = "String")]
    pub author_id: Uuid,
    pub author: Option<String>,
    pub note: Option<String>,
    /// The thing's version the author read.
    pub base_version: i64,
    /// The change in the kind's shape: for a page, `{"edits": [...]}` by
    /// lasting block id, each with the Markdown it replaces (`before`); for
    /// a sheet, `{"cells": [...]}`, each with its tab, row, column, the
    /// input it read (`before`) and the one proposed (`after`); for a
    /// whiteboard, `{"elements": [...]}`, likewise; for a record or a task,
    /// `{"changes": [...]}`, each with its field, name, and how it reads
    /// `before` and `after`.
    #[schemars(with = "serde_json::Value")]
    pub change: sqlx::types::Json<serde_json::Value>,
    #[schemars(with = "serde_json::Value")]
    pub preview: sqlx::types::Json<serde_json::Value>,
    /// pending, accepted, partly_accepted, rejected, withdrawn or stale.
    pub status: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub decision_note: Option<String>,
    /// The thing's version accepting it made.
    pub applied_version: Option<i64>,
    pub created_at: String,
}

const SELECT: &str = r#"
    SELECT proposal.id, proposal.thing_kind, proposal.thing_id,
           CASE proposal.thing_kind
             WHEN 'page' THEN (SELECT page.title FROM project_pages page WHERE page.id = proposal.thing_id)
             WHEN 'sheet' THEN (SELECT sheet.name FROM sheets sheet WHERE sheet.id = proposal.thing_id)
             WHEN 'whiteboard' THEN (SELECT board.title FROM whiteboards board WHERE board.id = proposal.thing_id)
             WHEN 'record' THEN (SELECT record.title FROM collection_records record WHERE record.id = proposal.thing_id)
             WHEN 'task' THEN (SELECT task.title FROM task_rows task WHERE task.id = proposal.thing_id)
           END AS thing_title,
           proposal.space_id, proposal.operation, proposal.author_actor_id AS author_id,
           author.display_name AS author, proposal.note, proposal.base_version,
           proposal.change, proposal.preview, proposal.status, decider.display_name AS decided_by,
           to_char(proposal.decided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS decided_at,
           proposal.decision_note, proposal.applied_version,
           to_char(proposal.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS created_at
    FROM proposals proposal
    LEFT JOIN project_memberships author
      ON author.project_id = proposal.space_id AND author.actor_id = proposal.author_actor_id
    LEFT JOIN project_memberships decider
      ON decider.project_id = proposal.space_id AND decider.actor_id = proposal.decided_by_actor_id
"#;

/// Which proposals to list.
#[derive(Clone, Copy, Debug)]
pub enum Listing {
    /// The ones on one thing.
    Thing(&'static str, Uuid),
    /// The ones the viewer made.
    Mine,
}

/// Proposals the viewer can see (every row is checked against the thing it
/// changes), newest first. `pending_only` leaves out decided ones.
pub async fn list(
    connection: &mut PgConnection,
    viewer: Uuid,
    listing: Listing,
    pending_only: bool,
    limit: i64,
    offset: i64,
) -> Result<Vec<ProposalView>, AppError> {
    let (kind, thing, author) = match listing {
        Listing::Thing(kind, id) => (Some(kind), Some(id), None),
        Listing::Mine => (None, None, Some(viewer)),
    };
    Ok(sqlx::query_as::<_, ProposalView>(&format!(
        "{SELECT}
         WHERE ($1::text IS NULL OR (proposal.thing_kind = $1 AND proposal.thing_id = $2))
           AND ($3::uuid IS NULL OR proposal.author_actor_id = $3)
           AND (NOT $4 OR proposal.status = 'pending')
           AND subject_visible_to(proposal.thing_kind, proposal.thing_id, $5)
         ORDER BY proposal.created_at DESC, proposal.id DESC
         LIMIT $6 OFFSET $7"
    ))
    .bind(kind)
    .bind(thing)
    .bind(author)
    .bind(pending_only)
    .bind(viewer)
    .bind(limit)
    .bind(offset)
    .fetch_all(connection)
    .await?)
}

/// One proposal, if the viewer can see the thing it changes.
pub async fn get(
    connection: &mut PgConnection,
    viewer: Uuid,
    id: Uuid,
) -> Result<Option<ProposalView>, AppError> {
    Ok(sqlx::query_as::<_, ProposalView>(&format!(
        "{SELECT} WHERE proposal.id = $1 AND subject_visible_to(proposal.thing_kind, proposal.thing_id, $2)"
    ))
    .bind(id)
    .bind(viewer)
    .fetch_optional(connection)
    .await?)
}

/// What someone decides.
pub use suggestions::Decision;

/// Accepts, rejects or withdraws a proposal as `caller`. Accepting and
/// rejecting need edit on the thing (`access::write_mode` answers
/// `Direct`); only the author withdraws. `parts` accepts only some of a
/// sheet proposal's cells. Returns the proposal's new status and the
/// thing's version.
pub async fn decide(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &access::Caller,
    writer: Writer,
    proposal_id: Uuid,
    decision: Decision,
    parts: Option<&[u16]>,
) -> Result<Result<suggestions::Decided, suggestions::Refusal>, AppError> {
    let Some((kind, thing_id, space_id)) = sqlx::query_as::<_, (String, Uuid, Uuid)>(
        "SELECT thing_kind, thing_id, space_id FROM proposals WHERE id = $1",
    )
    .bind(proposal_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(Err(suggestions::Refusal::NotFound));
    };
    let decided = match kind.as_str() {
        "page" if parts.is_some() => Ok(Err(suggestions::Refusal::NotYours(
            "A page proposal is accepted whole; parts are for sheets and whiteboards.",
        ))),
        "sheet" => {
            let creator = sqlx::query_scalar::<_, Option<Uuid>>(
                "SELECT created_by_actor_id FROM sheets WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(&mut **transaction)
            .await?
            .flatten();
            let may_edit = access::write_mode(
                transaction,
                caller,
                "sheet",
                space_id,
                creator == Some(caller.account_id),
                Some("sheets"),
            )
            .await?
            .is_ok_and(|grant| grant.mode == access::WriteMode::Direct);
            crate::sheets::proposals::decide(
                transaction,
                writer,
                may_edit,
                thing_id,
                proposal_id,
                decision,
                parts,
            )
            .await
        }
        "whiteboard" => {
            let creator = sqlx::query_scalar::<_, Uuid>(
                "SELECT created_by_actor_id FROM whiteboards WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(&mut **transaction)
            .await?;
            let may_edit = access::write_mode(
                transaction,
                caller,
                "whiteboard",
                space_id,
                creator == Some(caller.account_id),
                Some("whiteboards"),
            )
            .await?
            .is_ok_and(|grant| grant.mode == access::WriteMode::Direct);
            crate::whiteboards::proposals::decide(
                transaction,
                writer,
                may_edit,
                thing_id,
                proposal_id,
                decision,
                parts,
            )
            .await
        }
        "page" => {
            let creator = suggestions::page_creator(transaction, thing_id).await?;
            let may_edit = access::write_mode(
                transaction,
                caller,
                "page",
                space_id,
                creator == Some(caller.account_id),
                Some("pages"),
            )
            .await?
            .is_ok_and(|grant| grant.mode == access::WriteMode::Direct);
            suggestions::decide(
                transaction,
                writer,
                may_edit,
                space_id,
                thing_id,
                proposal_id,
                decision,
            )
            .await
        }
        "record" if parts.is_some() => Ok(Err(suggestions::Refusal::NotYours(
            "A record proposal is accepted whole; parts are for sheets and whiteboards.",
        ))),
        "record" => {
            let creator = sqlx::query_scalar::<_, Uuid>(
                "SELECT created_by_actor_id FROM collection_records WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(&mut **transaction)
            .await?;
            let may_edit = access::write_mode(
                transaction,
                caller,
                "record",
                space_id,
                creator == Some(caller.account_id),
                Some("collections"),
            )
            .await?
            .is_ok_and(|grant| grant.mode == access::WriteMode::Direct);
            let may_build = access::check(
                transaction,
                caller,
                access::Need::permission(crate::ops::Perm::CollectionsBuild),
                access::Target::Space(space_id),
            )
            .await?
            .is_ok();
            let decided = crate::collections::record_proposals::decide(
                transaction,
                writer,
                may_edit,
                may_build,
                thing_id,
                proposal_id,
                decision,
            )
            .await?;
            if decided.is_ok() {
                crate::requests::withdraw_about(transaction, REQUEST_SUBJECT, &[proposal_id])
                    .await?;
            }
            Ok(decided)
        }
        "task" if parts.is_some() => Ok(Err(suggestions::Refusal::NotYours(
            "A task proposal is accepted whole; parts are for sheets and whiteboards.",
        ))),
        "task" => {
            let creator = sqlx::query_scalar::<_, Uuid>(
                "SELECT created_by_actor_id FROM work_items WHERE id = $1",
            )
            .bind(thing_id)
            .fetch_optional(&mut **transaction)
            .await?;
            let may_edit = access::write_mode(
                transaction,
                caller,
                "task",
                space_id,
                creator == Some(caller.account_id),
                Some("tasks"),
            )
            .await?
            .is_ok_and(|grant| grant.mode == access::WriteMode::Direct);
            let decided = crate::mcp::task_proposals::decide(
                transaction,
                writer,
                may_edit,
                thing_id,
                proposal_id,
                decision,
            )
            .await?;
            if decided.is_ok() {
                crate::requests::withdraw_about(transaction, REQUEST_SUBJECT, &[proposal_id])
                    .await?;
            }
            Ok(decided)
        }
        _ => Ok(Err(suggestions::Refusal::NotYours(
            "Proposals on this kind of thing can't be decided yet.",
        ))),
    }?;
    if decided.is_ok() {
        announce_fact(transaction, proposal_id, true).await?;
    }
    Ok(decided)
}

/// Tells rules, webhooks and the log (C1.28) that a proposal was made or
/// decided: about the thing it changes, with the proposal's id and status
/// (never its content).
pub async fn announce_fact(
    connection: &mut PgConnection,
    proposal_id: Uuid,
    decided: bool,
) -> Result<(), AppError> {
    use crate::events::{NewEvent, catalog};
    let Some((space_id, kind, thing_id, author, decider, status)) =
        sqlx::query_as::<_, (Uuid, String, Uuid, Uuid, Option<Uuid>, String)>(
            "SELECT space_id, thing_kind, thing_id, author_actor_id, decided_by_actor_id, status \
             FROM proposals WHERE id = $1",
        )
        .bind(proposal_id)
        .fetch_optional(&mut *connection)
        .await?
    else {
        return Ok(());
    };
    let (ty, actor) = if decided {
        (&catalog::PROPOSAL_DECIDED, decider.unwrap_or(author))
    } else {
        (&catalog::PROPOSAL_CREATED, author)
    };
    crate::events::emit(
        connection,
        NewEvent::thing(ty, space_id, &kind, thing_id)
            .actor(actor)
            .payload(serde_json::json!({"proposalId": proposal_id, "status": status})),
    )
    .await?;
    Ok(())
}

/// What a proposal's request card is about.
pub const REQUEST_SUBJECT: &str = "proposal";

/// Where the thing a proposal would change opens, for its request card.
pub async fn thing_target(
    transaction: &mut Transaction<'_, Postgres>,
    proposal_id: Uuid,
) -> Result<Option<crate::addresses::Target>, AppError> {
    use crate::addresses::{Place, Target};
    let Some((kind, thing, space, collection)) = sqlx::query_as::<
        _,
        (String, Uuid, Uuid, Option<Uuid>),
    >(
        "SELECT proposal.thing_kind, proposal.thing_id, proposal.space_id, record.collection_id \
             FROM proposals proposal \
             LEFT JOIN collection_records record \
               ON proposal.thing_kind = 'record' AND record.id = proposal.thing_id \
             WHERE proposal.id = $1",
    )
    .bind(proposal_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(None);
    };
    Ok(match (kind.as_str(), collection) {
        ("page", _) => Some(Target::page(space, thing)),
        ("task", _) => Some(Target::task(space, thing)),
        ("sheet", _) => Some(Target::space(space, Place::Sheet(thing))),
        ("whiteboard", _) => Some(Target::Whiteboard(thing)),
        ("record", Some(collection)) => Some(Target::space(
            space,
            Place::Record {
                collection,
                record: thing,
            },
        )),
        _ => None,
    })
}

/// Raises the request card that asks the people who edit a thing to decide
/// a proposal on it: its creator (when that isn't the author) and the
/// space's owners and admins. Answering it decides the proposal
/// (`settled`).
pub async fn raise_request(
    transaction: &mut Transaction<'_, Postgres>,
    proposal_id: Uuid,
    title: &str,
    creator: Option<Uuid>,
) -> Result<Option<Uuid>, AppError> {
    let Some((workspace_id, space_id, author)) = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT workspace_id, space_id, author_actor_id FROM proposals WHERE id = $1",
    )
    .bind(proposal_id)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(None);
    };
    let accounts = creator
        .filter(|creator| *creator != author)
        .map(|creator| vec![creator.to_string()])
        .unwrap_or_default();
    let raised = crate::requests::open(
        transaction,
        crate::requests::Origin {
            account_id: author,
            workspace_id,
            space_id: Some(space_id),
            run_id: None,
            host_request_ref: None,
            conversation_id: None,
            work_item_id: None,
            subject: Some((REQUEST_SUBJECT, proposal_id)),
            field: "proposal",
        },
        &serde_json::json!({
            "kind": "proposal",
            "title": title,
            "options": [
                {"id": "accept", "label": "Accept", "style": "approve"},
                {"id": "reject", "label": "Reject", "style": "deny"},
            ],
            "allowText": false,
            "audience": {"accounts": accounts, "roles": ["owner", "admin"]},
            "expiresInSeconds": 7 * 24 * 3600,
        }),
    )
    .await;
    let raised = match raised {
        Ok(raised) => raised,
        // Nobody to ask (or too many open): the proposal still waits on
        // the thing itself.
        Err(crate::requests::OpenError::Refused { .. }) => return Ok(None),
        Err(crate::requests::OpenError::App(error)) => return Err(error),
    };
    sqlx::query("UPDATE proposals SET request_id = $2 WHERE id = $1")
        .bind(proposal_id)
        .bind(raised.request_id)
        .execute(&mut **transaction)
        .await?;
    crate::requests::announce_raised(transaction, raised.request_id).await?;
    Ok(Some(raised.request_id))
}

/// A proposal's request card was answered: accept or reject the proposal
/// as whoever answered, who must edit the thing. A card that expired or
/// was withdrawn leaves the proposal waiting.
pub(crate) async fn settled(
    transaction: &mut Transaction<'_, Postgres>,
    row: &crate::requests::RequestRow,
    by: Option<Uuid>,
) -> Result<(), AppError> {
    let (Some(proposal_id), Some(by)) = (row.subject_id, by) else {
        return Ok(());
    };
    if row.status != "answered" {
        return Ok(());
    }
    let decision = match row
        .answer
        .as_ref()
        .and_then(|answer| answer.get("optionId"))
        .and_then(serde_json::Value::as_str)
    {
        Some("accept") => Decision::Accept,
        Some("reject") => Decision::Reject,
        _ => return Ok(()),
    };
    let kind = sqlx::query_scalar::<_, String>("SELECT kind FROM actors WHERE id = $1")
        .bind(by)
        .fetch_one(&mut **transaction)
        .await?;
    let actor_kind = crate::accounts::actor_kind(&kind)?;
    let caller = access::Caller::person(by, actor_kind);
    let writer = Writer {
        actor_id: by,
        actor_kind,
        via_grant_id: None,
        confined_project: None,
    };
    match decide(transaction, &caller, writer, proposal_id, decision, None).await? {
        Ok(_) | Err(suggestions::Refusal::AlreadyDecided(_)) => Ok(()),
        Err(suggestions::Refusal::NotYours(_)) => Err(AppError::Forbidden),
        Err(suggestions::Refusal::NotFound) => Err(AppError::NotFound("proposal")),
        Err(suggestions::Refusal::Archived | suggestions::Refusal::Stale(_)) => {
            Err(AppError::Conflict("proposal", "stale"))
        }
    }
}
