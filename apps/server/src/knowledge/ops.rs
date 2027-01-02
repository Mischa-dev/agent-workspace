//! Knowledge as operations: read, save (add or correct), forget, and say
//! who else reads. Each acts on the notes of one account in the call's
//! workspace: the caller's own when `about` is left out.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{KnowledgeAccount, KnowledgeNote, KnowledgeReaderLine, Standing};
use crate::{
    access::Reach,
    error::AppError,
    ops::{
        ConflictReason, DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm,
        Registry, Target, Targeted, refs::IdRef,
    },
    policy::Permission,
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<KnowledgeList>()
        .add::<KnowledgeSave>()
        .add::<KnowledgeForget>()
        .add::<KnowledgeReaderSet>();
}

const MODULE: &str = "knowledge";

/// Whose notes: the account named, else the caller's own.
fn whose(call: &OpCall<'_>, about: Option<IdRef>) -> Uuid {
    about.map_or_else(|| call.account_id(), IdRef::id)
}

/// The workspace the call acts in, when the connection it came through may
/// open private notes there, by what it may do in a DM: one let in to other
/// workspaces, or not allowed to read conversations (to post, for a change),
/// opens none here; and one held to a single project opens none, a run's
/// included, since what it reads is answered there. Whether the workspace
/// has notes switched on, and the caller is in it, the dispatcher has asked
/// by now: each operation acts on the workspace, never on
/// `Target::Account`, which asks neither.
fn here(call: &OpCall<'_>, writes: bool) -> Result<Uuid, OpError> {
    let workspace = call.ctx.workspace_id;
    let caller = &call.ctx.caller;
    if let Some(limits) = &caller.limits {
        let allowed = limits
            .in_direct(workspace)
            .ok_or(OpError::not_found("That workspace"))?;
        if !allowed.contains(Permission::ProjectsView)
            || (writes && !allowed.contains(Permission::ChannelsPost))
        {
            return Err(OpError::Denied {
                reason: DenyReason::Delegation,
                message: "This connection may not do that in a private conversation, so it may \
                          not do it with private notes."
                    .into(),
            });
        }
    }
    if matches!(caller.reach(), Reach::Space(_)) {
        return Err(OpError::Denied {
            reason: DenyReason::Delegation,
            message: "This connection is held to one project, so it opens no private notes.".into(),
        });
    }
    Ok(workspace)
}

fn cannot_write() -> OpError {
    OpError::Denied {
        reason: DenyReason::Rule,
        message: "You may read these notes but not change them. Whoever they are about can let \
                  you write (knowledge_reader_set with access \"write\")."
            .into(),
    }
}

fn cannot_manage() -> OpError {
    OpError::Denied {
        reason: DenyReason::Rule,
        message: "Only whoever the notes are about, or the person who owns that agent, says who \
                  else reads them."
            .into(),
    }
}

fn one_line(
    field: &'static str,
    value: &str,
    max: usize,
    what: &'static str,
) -> Result<String, OpError> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(OpError::invalid(field, what));
    }
    Ok(value.to_owned())
}

// --- knowledge_list ----------------------------------------------------------

pub struct KnowledgeList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeListInput {
    /// Whose notes (default: your own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<IdRef>,
    /// Words to search for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// 1 to 500, default 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

impl Targeted for KnowledgeListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeListView {
    pub about: KnowledgeAccount,
    pub can_write: bool,
    pub notes: Vec<KnowledgeNote>,
    // Who else reads them; only for the account itself and its owner.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers: Option<Vec<KnowledgeReaderLine>>,
    // The other accounts whose notes the caller may read here.
    pub also_open: Vec<KnowledgeAccount>,
}

impl Operation for KnowledgeList {
    const NAME: &'static str = "knowledge_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Read knowledge notes";
    const DESCRIPTION: &'static str = "Private notes about one account: your own, or (about) \
        someone who let you read theirs. Keep them out of shared places. Answers the notes, \
        newest first, whether you may change them, and alsoOpen: whose notes you may read. A \
        space's shared knowledge is its memory page (memory_page_get).";

    type Input = KnowledgeListInput;
    type Output = KnowledgeListView;

    async fn run(
        call: &mut OpCall<'_>,
        input: KnowledgeListInput,
    ) -> Result<KnowledgeListView, OpError> {
        let viewer = call.account_id();
        let owner = whose(call, input.about);
        let workspace = here(call, false)?;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        let standing = super::standing_for(tx, workspace, owner, &caller).await?;
        let about = super::account_line(tx, workspace, owner)
            .await?
            .ok_or(OpError::not_found("Those notes"))?;
        let notes = super::list(
            tx,
            workspace,
            owner,
            viewer,
            input.query.as_deref(),
            input.limit.unwrap_or(200),
        )
        .await?;
        let readers = if standing.manages {
            Some(super::readers(tx, workspace, owner).await?)
        } else {
            None
        };
        let also_open = super::also_open(tx, workspace, &caller).await?;
        Ok(KnowledgeListView {
            about,
            can_write: standing.writes,
            notes,
            readers,
            also_open,
        })
    }
}

// --- knowledge_save ----------------------------------------------------------

pub struct KnowledgeSave;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeSaveInput {
    /// Whose notes (default: your own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<IdRef>,
    /// The note to correct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<IdRef>,
    /// With noteId: the version you read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i64>,
    /// A few words, at most 200.
    pub topic: String,
    /// At most 20,000 characters.
    pub body: String,
    /// Where it was learned, at most 500.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Targeted for KnowledgeSaveInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

// What a save answers: which note and version it is now, never its words.
// The answer is kept for a day for a retry to hear again, and a note's
// words are kept nowhere but in the note, so forgetting it leaves nothing.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeSaved {
    #[schemars(with = "String")]
    pub id: Uuid,
    // Whose notes it is in.
    #[schemars(with = "String")]
    pub about: Uuid,
    pub version: i64,
    pub updated_at: String,
}

impl Operation for KnowledgeSave {
    const NAME: &'static str = "knowledge_save";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PRIVATE: bool = true;
    const EMITS: &'static [&'static str] = &["knowledge.changed"];
    const TITLE: &'static str = "Save knowledge note";
    const DESCRIPTION: &'static str = "Add a private note to your own notes, or (about) to \
        someone's who let you write; noteId and expectedVersion correct one instead. One fact \
        or theme per note, with where you learned it (source).";

    type Input = KnowledgeSaveInput;
    type Output = KnowledgeSaved;

    async fn run(
        call: &mut OpCall<'_>,
        input: KnowledgeSaveInput,
    ) -> Result<KnowledgeSaved, OpError> {
        let viewer = call.account_id();
        let owner = whose(call, input.about);
        let workspace = here(call, true)?;
        let topic = one_line(
            "topic",
            &input.topic,
            super::MAX_TOPIC,
            "Give the topic in one line of 1 to 200 characters.",
        )?;
        let body = input.body.trim().to_owned();
        if body.is_empty() || body.chars().count() > super::MAX_BODY {
            return Err(OpError::invalid(
                "body",
                "Write what is known in 1 to 20,000 characters.",
            ));
        }
        let source = input
            .source
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(|source| {
                one_line(
                    "source",
                    source,
                    super::MAX_SOURCE,
                    "Give the source in one line of at most 500 characters.",
                )
            })
            .transpose()?;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        let Standing { writes, .. } = super::standing_for(tx, workspace, owner, &caller).await?;
        if !writes {
            return Err(cannot_write());
        }
        let id = match input.note_id.map(IdRef::id) {
            Some(note) => {
                // The version is asked where the row is written, so of two
                // corrections to one version only the first goes in.
                let written = sqlx::query(
                    "UPDATE knowledge_notes SET topic = $4, body = $5, source = $6, \
                            version = version + 1, updated_by_account_id = $7, updated_at = now() \
                     WHERE id = $1 AND workspace_id = $2 AND owner_id = $3 \
                       AND ($8::bigint IS NULL OR version = $8)",
                )
                .bind(note)
                .bind(workspace)
                .bind(owner)
                .bind(&topic)
                .bind(&body)
                .bind(&source)
                .bind(viewer)
                .bind(input.expected_version)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if written.rows_affected() == 0 {
                    let current = super::get(tx, workspace, owner, note, viewer)
                        .await?
                        .ok_or(OpError::not_found("That note"))?;
                    return Err(OpError::Conflict {
                        reason: ConflictReason::Version {
                            current_version: current.version,
                        },
                        message: format!(
                            "This note changed since you read it (now version {}). Read it \
                             again, then retry.",
                            current.version
                        )
                        .into(),
                        current: None,
                    });
                }
                note
            }
            None => {
                let kept = sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM knowledge_notes WHERE workspace_id = $1 AND owner_id = $2",
                )
                .bind(workspace)
                .bind(owner)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if kept >= super::MAX_NOTES {
                    return Err(OpError::Conflict {
                        reason: ConflictReason::State {
                            code: "knowledge_full",
                        },
                        message: "These notes are full (5,000). Forget or merge some first.".into(),
                        current: None,
                    });
                }
                let id = Uuid::now_v7();
                sqlx::query(
                    "INSERT INTO knowledge_notes \
                         (id, workspace_id, owner_id, topic, body, source, \
                          created_by_account_id, updated_by_account_id) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
                )
                .bind(id)
                .bind(workspace)
                .bind(owner)
                .bind(&topic)
                .bind(&body)
                .bind(&source)
                .bind(viewer)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
                id
            }
        };
        let note = super::get(tx, workspace, owner, id, viewer)
            .await?
            .ok_or(OpError::Unavailable)?;
        super::tell(tx, workspace, owner, None, Some(id), "saved").await?;
        Ok(KnowledgeSaved {
            id: note.id,
            about: note.about,
            version: note.version,
            updated_at: note.updated_at,
        })
    }
}

// --- knowledge_forget --------------------------------------------------------

pub struct KnowledgeForget;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeForgetInput {
    /// Whose notes (default: your own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<IdRef>,
    /// The note to forget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<IdRef>,
    /// Instead of noteId: every note.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub everything: bool,
}

impl Targeted for KnowledgeForgetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeForgetView {
    // How many notes were deleted. Nothing of them is kept.
    pub forgotten: i64,
}

impl Operation for KnowledgeForget {
    const NAME: &'static str = "knowledge_forget";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PRIVATE: bool = true;
    const EMITS: &'static [&'static str] = &["knowledge.changed"];
    const TITLE: &'static str = "Forget knowledge notes";
    const DESCRIPTION: &'static str = "Delete a private note for good (noteId), or all of an \
        account's notes (everything: true). Do it when someone asks you to forget.";

    type Input = KnowledgeForgetInput;
    type Output = KnowledgeForgetView;

    async fn run(
        call: &mut OpCall<'_>,
        input: KnowledgeForgetInput,
    ) -> Result<KnowledgeForgetView, OpError> {
        let owner = whose(call, input.about);
        let workspace = here(call, true)?;
        let note = input.note_id.map(IdRef::id);
        if note.is_none() == !input.everything {
            return Err(OpError::invalid(
                "noteId",
                "Name the note to forget (noteId), or pass everything: true, not both.",
            ));
        }
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        if !super::standing_for(tx, workspace, owner, &caller)
            .await?
            .writes
        {
            return Err(cannot_write());
        }
        let forgotten = sqlx::query_scalar::<_, Uuid>(
            "DELETE FROM knowledge_notes \
             WHERE workspace_id = $1 AND owner_id = $2 AND ($3::uuid IS NULL OR id = $3) \
             RETURNING id",
        )
        .bind(workspace)
        .bind(owner)
        .bind(note)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if !forgotten.is_empty() {
            super::tell(tx, workspace, owner, None, note, "forgotten").await?;
        }
        if note.is_some() && forgotten.is_empty() {
            return Err(OpError::not_found("That note"));
        }
        Ok(KnowledgeForgetView {
            forgotten: i64::try_from(forgotten.len()).unwrap_or(i64::MAX),
        })
    }
}

// --- knowledge_reader_set ----------------------------------------------------

pub struct KnowledgeReaderSet;

// What a reader may do.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReaderAccess {
    // Read the notes.
    Read,
    // Read, add, correct and forget them.
    Write,
    // No longer read them.
    None,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnowledgeReaderSetInput {
    /// Whose notes: yours, or an agent's you own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<IdRef>,
    /// Who to let in or shut out.
    pub reader_id: IdRef,
    /// read, write, or none.
    pub access: ReaderAccess,
}

impl Targeted for KnowledgeReaderSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeReadersView {
    pub readers: Vec<KnowledgeReaderLine>,
}

impl Operation for KnowledgeReaderSet {
    const NAME: &'static str = "knowledge_reader_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const PRIVATE: bool = true;
    const EMITS: &'static [&'static str] = &["knowledge.changed"];
    const TITLE: &'static str = "Let someone read knowledge notes";
    const DESCRIPTION: &'static str = "Say who else reads your private notes (or an agent's you \
        own): access read, write, or none. No role opens them by itself; letting an \
        agent in also lets in whoever can manage it.";

    type Input = KnowledgeReaderSetInput;
    type Output = KnowledgeReadersView;

    async fn run(
        call: &mut OpCall<'_>,
        input: KnowledgeReaderSetInput,
    ) -> Result<KnowledgeReadersView, OpError> {
        let viewer = call.account_id();
        let owner = whose(call, input.about);
        let reader = input.reader_id.id();
        let workspace = here(call, true)?;
        if reader == owner {
            return Err(OpError::invalid(
                "readerId",
                "Name someone other than whoever the notes are about.",
            ));
        }
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        if !super::standing_for(tx, workspace, owner, &caller)
            .await?
            .manages
        {
            return Err(cannot_manage());
        }
        let mut shut_out = None;
        match input.access {
            ReaderAccess::None => {
                let gone = sqlx::query(
                    "DELETE FROM knowledge_readers \
                     WHERE workspace_id = $1 AND owner_id = $2 AND reader_id = $3",
                )
                .bind(workspace)
                .bind(owner)
                .bind(reader)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
                // They hear it too, so a page they have open closes.
                shut_out = (gone.rows_affected() > 0).then_some(reader);
            }
            access => {
                let here = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM organization_memberships membership \
                     JOIN actors account ON account.id = membership.actor_id \
                     WHERE membership.organization_id = $1 AND membership.actor_id = $2 \
                       AND membership.enabled AND account.status = 'active')",
                )
                .bind(workspace)
                .bind(reader)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if !here {
                    return Err(OpError::not_found("That person or agent"));
                }
                sqlx::query(
                    "INSERT INTO knowledge_readers \
                         (workspace_id, owner_id, reader_id, can_write, granted_by_account_id) \
                     VALUES ($1, $2, $3, $4, $5) \
                     ON CONFLICT (workspace_id, owner_id, reader_id) \
                     DO UPDATE SET can_write = EXCLUDED.can_write, \
                                   granted_by_account_id = EXCLUDED.granted_by_account_id, \
                                   updated_at = now()",
                )
                .bind(workspace)
                .bind(owner)
                .bind(reader)
                .bind(access == ReaderAccess::Write)
                .bind(viewer)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
            }
        }
        super::tell(tx, workspace, owner, shut_out, None, "readers").await?;
        let tx = call.tx().await?;
        Ok(KnowledgeReadersView {
            readers: super::readers(tx, workspace, owner).await?,
        })
    }
}
