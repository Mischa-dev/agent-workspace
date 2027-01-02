//! Updates of the app itself, as operations: `server_update_list`,
//! `server_update_decide` and `server_change_note_set`. For the accounts
//! that run the server, and the yes only for one of them signed in here:
//! an app or an agent working as them can read a build and describe it, and
//! not let it through.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::{ASKS, SELECT, UpdateRow, asks_from, asks_named, updater};
use crate::{
    error::AppError,
    events::notice,
    files::{self, FileView, Reader},
    notifications::{self, kind},
    ops::{
        ConflictReason, DenyReason, Edge, Idempotency, OpCall, OpError, OpKind, Operation, Perm,
        Registry, Target, Targeted, refs::IdRef,
    },
    server_problems::ops::require_operator,
};

/// How many finished updates the list goes back.
const MOST_PAST: i64 = 10;
/// The most pictures with one change.
const MOST_PICTURES: usize = 4;
/// The most pictures looked up for one list.
const MOST_PICTURES_LISTED: i64 = 40;

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ServerUpdateList>()
        .add::<ServerUpdateDecide>()
        .add::<ServerChangeNoteSet>();
}

/// One change in a build.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerChangeView {
    pub commit: String,
    /// The title it was merged under.
    pub title: String,
    /// What it means for the people using the app, when someone wrote that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// Pictures of it, as far as you may open them.
    pub pictures: Vec<FileView>,
}

/// One build of the app, from when it was offered to how it ended.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdateView {
    #[schemars(with = "String")]
    pub id: Uuid,
    /// The exact commit it was built from. A yes covers this one only.
    pub commit: String,
    /// The commit that ran when it was offered.
    pub from_commit: String,
    /// waiting, working, live, went_back, stopped, stuck or replaced.
    pub state: String,
    /// Why it waits for a yes: changes_database, checks_not_green,
    /// little_room, always (this server asks about every update). Empty
    /// when it goes out by itself.
    pub asks: Vec<String>,
    /// green, failed or unknown.
    pub checks: String,
    /// How many changes to the database it makes.
    pub database_changes: i32,
    /// Whether the server can undo it by itself if it doesn't work.
    pub undoes_itself: bool,
    /// Whether a yes would count now: for one that waits, and for one that
    /// was stopped by something other than its own checks.
    pub can_go: bool,
    pub free_bytes: i64,
    /// The newest first.
    pub changes: Vec<ServerChangeView>,
    /// Where its code can be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_address: Option<String>,
    /// Who said yes, while that still counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// What the server is doing: backup, rehearse, switch, check or go_back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// How it ended, in the updater's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub offered_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(FromRow)]
struct ChangeRow {
    update_id: Uuid,
    commit_id: String,
    title: String,
    words: Option<String>,
    pictures: Option<Vec<Uuid>>,
}

/// Fills in each build's changes and who said yes.
async fn views(
    connection: &mut PgConnection,
    seen: &HashMap<Uuid, FileView>,
    workspace: Uuid,
    rows: Vec<UpdateRow>,
    safe_ones_go: bool,
) -> Result<Vec<ServerUpdateView>, AppError> {
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    let mut changes = HashMap::<Uuid, Vec<ServerChangeView>>::new();
    for change in sqlx::query_as::<_, ChangeRow>(
        "SELECT change.update_id, change.commit_id, change.title, note.words, note.pictures \
         FROM server_update_changes change \
         LEFT JOIN server_change_notes note ON note.commit_id = change.commit_id \
         WHERE change.update_id = ANY($1) ORDER BY change.update_id, change.position",
    )
    .bind(&ids)
    .fetch_all(&mut *connection)
    .await?
    {
        changes
            .entry(change.update_id)
            .or_default()
            .push(ServerChangeView {
                commit: change.commit_id,
                title: change.title,
                words: change.words,
                pictures: change
                    .pictures
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|picture| seen.get(picture).cloned())
                    .collect(),
            });
    }
    let people = rows
        .iter()
        .filter_map(|row| row.approved_by_account_id)
        .collect::<Vec<_>>();
    let names = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT person.id, profile.display_name FROM unnest($2::uuid[]) AS person(id) \
         CROSS JOIN LATERAL account_profile(person.id, $1) profile",
    )
    .bind(workspace)
    .bind(&people)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .collect::<HashMap<_, _>>();
    let now = Utc::now();
    Ok(rows
        .into_iter()
        .map(|row| {
            let at = |when: Option<DateTime<Utc>>| when.map(|when| when.to_rfc3339());
            // A yes nobody acted on in time no longer counts, so the card
            // asks again.
            let counts = row.state != "waiting" || row.verdict(safe_ones_go, now).goes();
            ServerUpdateView {
                asks: asks_named(row.asks(safe_ones_go)),
                undoes_itself: agent_workspace_kernel::updates::may_go_back(
                    u32::try_from(row.migrations).unwrap_or(u32::MAX),
                ),
                can_go: row.rehearsed && matches!(row.state.as_str(), "waiting" | "stopped"),
                changes: changes.remove(&row.id).unwrap_or_default(),
                approved_by: row
                    .approved_by_account_id
                    .filter(|_| counts)
                    .and_then(|id| names.get(&id).cloned()),
                approved_at: at(row.approved_at.filter(|_| counts)),
                id: row.id,
                commit: row.commit_id,
                from_commit: row.from_commit,
                state: row.state,
                checks: row.checks,
                database_changes: row.migrations,
                free_bytes: row.free_bytes,
                code_address: row.code_address,
                step: row.step,
                detail: row.detail,
                offered_at: row.offered_at.to_rfc3339(),
                started_at: at(row.started_at),
                finished_at: at(row.finished_at),
            }
        })
        .collect())
}

/// The caller, as the files module asks: an app or an agent opens no more
/// than its own connection reaches.
fn reader(call: &OpCall<'_>) -> Reader {
    let actor_id = call.account_id();
    match &call.ctx.edge {
        Edge::Web { .. } => Reader::Browser { actor_id },
        Edge::Mcp { connection_id, .. } | Edge::PublicApi { connection_id, .. } => Reader::Mcp {
            actor_id,
            connection_id: *connection_id,
            confined_project: call.ctx.caller.confined_space,
        },
        Edge::Automation { .. } | Edge::Job { .. } | Edge::Proposal { .. } => Reader::Mcp {
            actor_id,
            connection_id: None,
            confined_project: call.ctx.caller.confined_space,
        },
    }
}

/// The pictures on the builds the list shows, those the caller may open.
async fn pictures(call: &mut OpCall<'_>) -> Result<HashMap<Uuid, FileView>, OpError> {
    let reader = reader(call);
    let ids = sqlx::query_scalar::<_, Uuid>(
        "SELECT DISTINCT picture FROM server_update_changes change \
         JOIN server_updates build ON build.id = change.update_id AND build.state <> 'replaced' \
         JOIN server_change_notes note ON note.commit_id = change.commit_id \
         CROSS JOIN LATERAL unnest(note.pictures) AS picture \
         WHERE build.id IN (SELECT id FROM server_updates WHERE state <> 'replaced' \
                            ORDER BY offered_at DESC LIMIT $1) LIMIT $2",
    )
    .bind(MOST_PAST + 1)
    .bind(MOST_PICTURES_LISTED)
    .fetch_all(&mut **call.tx().await?)
    .await
    .map_err(AppError::from)?;
    let mut seen = HashMap::new();
    for id in ids {
        match files::readable_file(&call.state.pool, reader, id).await {
            Ok(file) => {
                seen.insert(id, file.view());
            }
            Err(AppError::NotFound(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(seen)
}

/// The caller's other devices read the list again. The envelope needs a
/// space: the workspace's own.
async fn changed_for(call: &mut OpCall<'_>, workspace: Uuid) -> Result<(), OpError> {
    let actor_id = call.account_id();
    let tx = call.tx().await?;
    let space = crate::spaces::workspace::ensure(tx, workspace).await?;
    notice::send(
        tx,
        space,
        notice::Notice::ServerUpdateChanged(notice::ServerUpdateChangedPayload { actor_id }),
    )
    .await?;
    Ok(())
}

/// The build that waits or is going out, and the ones before it.
pub struct ServerUpdateList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerUpdateListInput {}

impl Targeted for ServerUpdateListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// The program on the host that puts builds live.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdaterView {
    /// When it was last heard from. It looks every minute.
    pub seen_at: String,
    /// Whether its settings let safe updates go out without asking.
    pub safe_ones_go: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdateListOutput {
    /// The one that waits or is going out; null when there is none.
    pub open: Option<ServerUpdateView>,
    /// How the last ones ended, the latest first.
    pub past: Vec<ServerUpdateView>,
    /// Null when this server has no updater.
    pub updater: Option<ServerUpdaterView>,
}

impl Operation for ServerUpdateList {
    const NAME: &'static str = "server_update_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List updates of the app";
    const DESCRIPTION: &'static str = "The new version of this app that waits to go live or is \
        going live, with what changes in it and why it waits, and how the ones before it went. \
        Say what a change means with server_change_note_set. Only for the accounts that run \
        the server.";

    type Input = ServerUpdateListInput;
    type Output = ServerUpdateListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        _input: ServerUpdateListInput,
    ) -> Result<ServerUpdateListOutput, OpError> {
        require_operator(call, None).await?;
        let workspace = call.ctx.workspace_id;
        let seen = pictures(call).await?;
        let tx = call.tx().await?;
        let updater = updater(tx).await?;
        let safe_ones_go = updater.as_ref().is_some_and(|updater| updater.safe_ones_go);
        let rows = sqlx::query_as::<_, UpdateRow>(&format!(
            "({SELECT} WHERE state IN ('waiting', 'working')) UNION ALL \
             ({SELECT} WHERE state IN ('live', 'went_back', 'stopped', 'stuck') \
              ORDER BY finished_at DESC, id DESC LIMIT $1)"
        ))
        .bind(MOST_PAST)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let mut open = None;
        let mut past = Vec::new();
        for view in views(tx, &seen, workspace, rows, safe_ones_go).await? {
            if view.state == "waiting" || view.state == "working" {
                open = Some(view);
            } else {
                past.push(view);
            }
        }
        past.sort_by(|left, right| right.finished_at.cmp(&left.finished_at));
        Ok(ServerUpdateListOutput {
            open,
            past,
            updater: updater.map(|updater| ServerUpdaterView {
                seen_at: updater.seen_at.to_rfc3339(),
                safe_ones_go: updater.safe_ones_go,
            }),
        })
    }
}

/// Say yes to one exact build, or take that back.
pub struct ServerUpdateDecide;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerUpdateDecideInput {
    /// The update, from server_update_list.
    pub update_id: IdRef,
    /// The whole commit that was shown. The yes covers this one only.
    pub commit: String,
    /// Everything it was shown to ask about (its `asks`). If there is more
    /// by now, the yes is refused and it has to be looked at again.
    #[serde(default)]
    pub accepts: Vec<String>,
    /// true says yes. false takes a yes back, until the server starts.
    pub approved: bool,
}

impl Targeted for ServerUpdateDecideInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

fn changed(message: &'static str) -> OpError {
    OpError::Conflict {
        reason: ConflictReason::State {
            code: "update_changed",
        },
        message: message.into(),
        current: None,
    }
}

impl Operation for ServerUpdateDecide {
    const NAME: &'static str = "server_update_decide";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Approve an update of the app";
    const DESCRIPTION: &'static str = "Say yes to one exact new version of this app, so the \
        server backs up, puts it live and checks it, or take that back before it starts. Done \
        signed in, on the Server page in Settings, by someone who runs the server: a call \
        through an app is refused.";
    const EMITS: &'static [&'static str] = &["notification.changed", "server_update.changed"];

    type Input = ServerUpdateDecideInput;
    type Output = ServerUpdateView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ServerUpdateDecideInput,
    ) -> Result<ServerUpdateView, OpError> {
        require_operator(call, None).await?;
        // A call from the web is the person. Any other edge is an app or an
        // agent, which may have written what it would be approving.
        if !matches!(call.ctx.edge, Edge::Web { .. }) {
            return Err(OpError::Denied {
                reason: DenyReason::Rule,
                message: "An update is approved signed in, on the Server page in Settings, not \
                          through an app."
                    .into(),
            });
        }
        if let Some(unknown) = input
            .accepts
            .iter()
            .find(|name| !ASKS.contains(&name.as_str()))
        {
            tracing::debug!(length = unknown.len(), "unknown name in accepts");
            return Err(OpError::invalid(
                "accepts",
                "Pass the update's own `asks`, as server_update_list gave them.",
            ));
        }
        let id = input.update_id.id();
        let account = call.account_id();
        let workspace = call.ctx.workspace_id;
        let seen = pictures(call).await?;
        let tx = call.tx().await?;
        let row = super::held(tx, id)
            .await?
            .ok_or_else(|| OpError::not_found("That update"))?;
        if row.commit_id != input.commit {
            return Err(changed(
                "That isn't the version this update holds. Look at it again.",
            ));
        }
        match row.state.as_str() {
            "waiting" => {}
            // It was given up before anything changed, such as on a backup
            // that failed: a yes tries it again.
            "stopped" if input.approved && row.rehearsed => {
                let another = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM server_updates \
                     WHERE state IN ('waiting', 'working'))",
                )
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if another {
                    return Err(changed("There is a newer version now. Look at that one."));
                }
            }
            "working" => return Err(changed("The server is already on it.")),
            "replaced" => return Err(changed("There is a newer version now. Look at that one.")),
            _ => return Err(changed("This update is over.")),
        }
        let safe_ones_go = updater(tx)
            .await?
            .is_some_and(|updater| updater.safe_ones_go);
        let asks = row.asks(safe_ones_go);
        if input.approved {
            if !row.rehearsed {
                return Err(changed(
                    "This version failed its own checks on the server, so it can't go live.",
                ));
            }
            if !asks.within(asks_from(&input.accepts)) {
                return Err(changed(
                    "Something about this version changed since you looked. Look at it again.",
                ));
            }
            sqlx::query(
                "UPDATE server_updates SET approved_by_account_id = $2, approved_at = now(), \
                     accepted = $3, state = 'waiting', step = NULL, detail = NULL, \
                     started_at = NULL, finished_at = NULL WHERE id = $1",
            )
            .bind(id)
            .bind(account)
            .bind(&input.accepts)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
            notifications::withdraw(tx, kind::SERVER_UPDATE, &[id]).await?;
        } else {
            sqlx::query(
                "UPDATE server_updates SET approved_by_account_id = NULL, approved_at = NULL, \
                     accepted = '{}' WHERE id = $1",
            )
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        let row = super::held(tx, id)
            .await?
            .ok_or_else(|| OpError::not_found("That update"))?;
        let view = views(tx, &seen, workspace, vec![row], safe_ones_go)
            .await?
            .pop()
            .ok_or(OpError::Unavailable)?;
        changed_for(call, workspace).await?;
        call.audit_target(
            "server_update",
            id,
            json!({
                "approved": input.approved,
                "commit": view.commit,
                "accepts": input.accepts,
            }),
        );
        Ok(view)
    }
}

/// Say what a change means, for the card its build is shown on.
pub struct ServerChangeNoteSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerChangeNoteSetInput {
    /// The whole commit the change was merged as.
    pub commit: String,
    /// What it means for the people using the app, in a sentence or two
    /// (up to 500 characters): what they can do now, or what stopped going
    /// wrong. No code names. An empty text removes the note.
    pub words: String,
    /// Up to 4 pictures of it: ids or links of image files you can open
    /// here, such as ones on its task.
    #[serde(default)]
    pub pictures: Vec<IdRef>,
}

impl Targeted for ServerChangeNoteSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerChangeNoteView {
    pub commit: String,
    /// What the card says; null once removed.
    pub words: Option<String>,
    #[schemars(with = "Vec<String>")]
    pub pictures: Vec<Uuid>,
}

impl Operation for ServerChangeNoteSet {
    const NAME: &'static str = "server_change_note_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const AUTOMATION: bool = false;
    const EMITS: &'static [&'static str] = &["server_update.changed"];
    const TITLE: &'static str = "Say what a change to the app means";
    const DESCRIPTION: &'static str = "Write what one merged change means for the people using \
        this app, in plain words and with pictures. It is shown to whoever approves the next \
        update, in place of the title the change was merged under. Do it when you merge \
        something they would notice; it can be done before any update has it. Only for the \
        accounts that run the server.";

    type Input = ServerChangeNoteSetInput;
    type Output = ServerChangeNoteView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ServerChangeNoteSetInput,
    ) -> Result<ServerChangeNoteView, OpError> {
        require_operator(call, None).await?;
        let commit = input.commit.trim().to_ascii_lowercase();
        if commit.len() != 40 || !commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(OpError::invalid(
                "commit",
                "Give the whole commit: 40 characters, 0 to 9 and a to f.",
            ));
        }
        let words = super::one_line(&input.words, 501);
        if words.chars().count() > 500 {
            return Err(OpError::invalid(
                "words",
                "Say it in 500 characters or fewer.",
            ));
        }
        if input.pictures.len() > MOST_PICTURES {
            return Err(OpError::invalid("pictures", "Pick at most 4 pictures."));
        }
        let account = call.account_id();
        let workspace = call.ctx.workspace_id;
        let reader = reader(call);
        let mut pictures = Vec::new();
        for picture in input.pictures.iter().map(|picture| picture.id()) {
            // Only what the caller may open, and only what a card can draw.
            let file = files::readable_file(&call.state.pool, reader, picture).await?;
            if file.image_width.is_none() {
                return Err(OpError::invalid(
                    "pictures",
                    "One of those files isn't a picture.",
                ));
            }
            pictures.push(picture);
        }
        let tx = call.tx().await?;
        if words.is_empty() {
            sqlx::query("DELETE FROM server_change_notes WHERE commit_id = $1")
                .bind(&commit)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
            pictures.clear();
        } else {
            sqlx::query(
                "INSERT INTO server_change_notes \
                     (commit_id, words, pictures, written_by_account_id) \
                 VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (commit_id) DO UPDATE SET words = EXCLUDED.words, \
                     pictures = EXCLUDED.pictures, \
                     written_by_account_id = EXCLUDED.written_by_account_id, written_at = now()",
            )
            .bind(&commit)
            .bind(&words)
            .bind(&pictures)
            .bind(account)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        changed_for(call, workspace).await?;
        call.audit_target("account", account, json!({ "commit": commit }));
        Ok(ServerChangeNoteView {
            commit,
            words: Some(words).filter(|words| !words.is_empty()),
            pictures,
        })
    }
}
