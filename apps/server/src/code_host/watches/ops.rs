//! `code_watch_set`, `code_watch_list` and `code_watch_remove` (AWD-281,
//! AWD-282): an account's own watches on a repository, for people and
//! agents alike, through the web, the tool of the same name, the v2 API and
//! automations. Setting one needs "See code" in the repository's space;
//! listing and removing are the caller's own rows.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{MAX_WATCHES, NewWatch, Refused, WatchKind, WatchView};
use crate::{
    error::AppError,
    events::{self, Audience, NewEvent, catalog},
    ops::{
        ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<CodeWatchSet>()
        .add::<CodeWatchList>()
        .add::<CodeWatchRemove>();
}

const MODULE: &str = "code";

/// Ask to be woken about a repository.
pub struct CodeWatchSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWatchSetInput {
    /// The repository's id, from repository_list.
    pub repository: IdRef,
    /// pull_request_checks: the checks of an open pull request linked to a
    /// task or run changed. workflow_run: one run of a workflow ended.
    pub kind: WatchKind,
    /// For workflow_run: the workflow's file in the repository, such as
    /// .github/workflows/release.yml. Not its title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// The task this is for. A pull_request_checks watch with one hears only
    /// pull requests linked to that task; a workflow_run watch carries it in
    /// its wake so the result can be put on the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<IdRef>,
}

impl Targeted for CodeWatchSetInput {
    fn target(&self) -> Target {
        Target::thing("repository", self.repository.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeWatchSetOutput {
    pub watch: WatchView,
    /// False when you already had this watch.
    pub created: bool,
}

impl Operation for CodeWatchSet {
    const NAME: &'static str = "code_watch_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = Some(Perm::CodeView);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["code_watch.changed"];
    const TITLE: &'static str = "Watch a repository";
    const DESCRIPTION: &'static str = "Ask to be woken, without anyone mentioning you, when \
        something happens in a repository of a space where you can see code. kind \
        pull_request_checks wakes you with pull_request.checks_changed when the checks of an \
        open pull request linked to a task or run fail or pass on its head (pending: true \
        means other checks were still running, so it is not a finished build). kind \
        workflow_run wakes you with workflow_run.completed when one run of the workflow file \
        you name ends, once per attempt, after the server has read that attempt from the code \
        host again. The wake reaches your event subscriptions and event_list; it says what \
        happened and gives no right to merge, deploy or run anything again. Only you are \
        woken, and only while you can still see code there. Setting the same watch twice \
        keeps one. See yours with code_watch_list; end one with code_watch_remove.";

    type Input = CodeWatchSetInput;
    type Output = CodeWatchSetOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: CodeWatchSetInput,
    ) -> Result<CodeWatchSetOutput, OpError> {
        let account = call.account_id();
        let workspace_id = call.ctx.workspace_id;
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let watch = NewWatch {
            repository_id: input.repository.id(),
            kind: input.kind,
            workflow: input.workflow,
            task_id: input.task.map(IdRef::id),
        };
        let tx = call.tx().await?;
        let (watch, created) = super::set(tx, workspace_id, space_id, account, &watch)
            .await?
            .map_err(refused)?;
        if created {
            changed(tx, space_id, account, watch.id).await?;
        }
        call.audit_target(
            "code_watch",
            watch.id,
            json!({ "kind": watch.kind.key(), "created": created }),
        );
        Ok(CodeWatchSetOutput { watch, created })
    }
}

/// Tells the account's other sessions that its watches changed: an id, for
/// that account alone.
async fn changed(
    connection: &mut sqlx::PgConnection,
    space_id: Uuid,
    account: Uuid,
    watch_id: Uuid,
) -> Result<(), AppError> {
    events::emit(
        connection,
        NewEvent::thing(
            &catalog::CODE_WATCH_CHANGED,
            space_id,
            "code_watch",
            watch_id,
        )
        .audience(Audience::Account(account))
        .payload(json!({ "accountId": account })),
    )
    .await?;
    Ok(())
}

fn refused(refused: Refused) -> OpError {
    match refused {
        Refused::Repository => OpError::invalid(
            "repository",
            "That repository is archived or switched off in its space, so nothing there can \
             be watched.",
        ),
        Refused::Task => OpError::not_found("That task"),
        Refused::Workflow(message) => OpError::invalid("workflow", message),
        Refused::Full => OpError::Conflict {
            reason: ConflictReason::State {
                code: "watches_full",
            },
            message: format!(
                "You hold {MAX_WATCHES} watches in this space, the most one account can. \
                 Remove one with code_watch_remove first."
            )
            .into(),
            current: None,
        },
    }
}

/// The caller's watches.
pub struct CodeWatchList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWatchListInput {
    /// Only your watches in this space. Left out: the whole workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<IdRef>,
}

impl Targeted for CodeWatchListInput {
    fn target(&self) -> Target {
        match self.space {
            Some(space) => Target::Space(space.id()),
            None => Target::Workspace(None),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeWatchListOutput {
    pub watches: Vec<WatchView>,
}

impl Operation for CodeWatchList {
    const NAME: &'static str = "code_watch_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "What you watch in repositories";
    const DESCRIPTION: &'static str = "Your own repository watches in this workspace (or one \
        space), newest first: the repository, what each waits for, the event it wakes you \
        with, and whether the repository's code host reports that to the server now (ready, \
        with notReadyBecause if not). Set one with code_watch_set.";

    type Input = CodeWatchListInput;
    type Output = CodeWatchListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: CodeWatchListInput,
    ) -> Result<CodeWatchListOutput, OpError> {
        let account = call.account_id();
        let workspace_id = call.ctx.workspace_id;
        let space = input.space.map(IdRef::id);
        // A credential lists what it reaches, as it could set and remove:
        // one held to a space, an agent's connection or an app's limits
        // never names a watch in a space it can't act in.
        let reach = crate::drafts::Reach {
            connection_id: call.ctx.caller.connection_id,
            confined_space: call.ctx.caller.confined_space,
        };
        let limits = call.ctx.caller.limits.clone();
        let tx = call.tx().await?;
        let mut watches = super::list(tx, workspace_id, space, account, reach).await?;
        if let Some(limits) = limits {
            watches.retain(|watch| limits.projects.contains_key(&watch.space_id));
        }
        Ok(CodeWatchListOutput { watches })
    }
}

/// End one of the caller's watches.
pub struct CodeWatchRemove;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeWatchRemoveInput {
    /// The watch's id, from code_watch_list.
    pub id: IdRef,
}

impl Targeted for CodeWatchRemoveInput {
    fn target(&self) -> Target {
        Target::thing("code_watch", self.id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeWatchRemoveOutput {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub removed: bool,
}

impl Operation for CodeWatchRemove {
    const NAME: &'static str = "code_watch_remove";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = MODULE;
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["code_watch.changed"];
    const TITLE: &'static str = "Stop watching a repository";
    const DESCRIPTION: &'static str = "End one of your own repository watches. Nothing more \
        wakes you for it, including a wake already on its way. Its id is in code_watch_list.";

    type Input = CodeWatchRemoveInput;
    type Output = CodeWatchRemoveOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: CodeWatchRemoveInput,
    ) -> Result<CodeWatchRemoveOutput, OpError> {
        let account = call.account_id();
        let space_id = call.ctx.space_id;
        let id = input.id.id();
        let tx = call.tx().await?;
        let removed = super::remove(tx, id, account).await?;
        if removed && let Some(space_id) = space_id {
            changed(tx, space_id, account, id).await?;
        }
        call.audit_target("code_watch", id, json!({}));
        Ok(CodeWatchRemoveOutput { id, removed })
    }
}
