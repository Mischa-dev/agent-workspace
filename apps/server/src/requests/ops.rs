//! A1.8: requests as operations. Anyone may ask people, agents or a role
//! something (`request_create`); whoever it is for answers (`request_respond`);
//! its raiser withdraws it (`request_cancel`); and `request_get` and
//! `request_list` read them. A run raises its requests through its
//! `interrupt` activities instead; they are answered the same way.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{AnswerError, OpenError, Origin, RequestRow, RequestView};
use crate::ops::{
    ConflictReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
    Targeted, refs::IdRef,
};

const REQUEST: &str = "That request";

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<RequestOpen>()
        .add::<RequestAnswer>()
        .add::<RequestCancel>()
        .add::<RequestGet>()
        .add::<RequestList>();
}

impl From<AnswerError> for OpError {
    fn from(error: AnswerError) -> Self {
        match error {
            AnswerError::Invalid { field, message } => Self::invalid(field, message),
            AnswerError::Settled(message) => Self::Conflict {
                reason: ConflictReason::Transition,
                message: message.into(),
                current: None,
            },
            AnswerError::NotYours => Self::invalid(
                "requestId",
                "This request isn't yours to answer: it asks someone else, or a role you don't hold.",
            ),
            AnswerError::App(error) => error.into(),
        }
    }
}

impl From<OpenError> for OpError {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Refused { field, message } => Self::Invalid {
                field: field.into(),
                message: message.into(),
            },
            OpenError::App(error) => error.into(),
        }
    }
}

// ------------------------------------------------------------------ open

/// Ask something.
pub struct RequestOpen;

/// One option to pick.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestOptionInput {
    /// A short id the answer names, such as "yes".
    pub id: String,
    /// What the option says, up to 200 characters.
    pub label: String,
    /// approve or deny, when the option says yes or no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// Who a request is for. Left out, whoever asked you: with `context` naming
/// the reply request (or run) you are working on, its asker; in a DM or a
/// group otherwise, everyone else in it.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudienceInput {
    /// People and agents in the project, by id or @handle (at most 20).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<String>,
    /// Roles by key, such as owner or admin (at most 10): whoever holds one
    /// and may answer requests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestOpenInput {
    /// The space (project): its id or link. Not needed with conversationId.
    #[serde(default, alias = "projectId", skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// question (the default), approval, proposal, or result: work of yours
    /// for someone to check, with Approve and Send back unless you give
    /// other options. What they write comes back to you as a message, and a
    /// result about a task finishes it or puts it back to work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// What you need, up to 2,000 characters, so it can be answered from
    /// the card alone.
    pub title: String,
    /// More context, up to 8,000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Up to 8 answers to pick from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<RequestOptionInput>,
    /// Whether a typed answer is taken (default: yes for a question, or
    /// when there are no options).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_text: Option<bool>,
    /// Sensitive: only someone holding "answer sensitive requests" may
    /// answer it, even when it names them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<bool>,
    /// Who it's for: accounts, or roles. Left out, whoever asked you.
    #[serde(default)]
    pub audience: AudienceInput,
    /// The conversation to ask in, where the card shows; the people asked
    /// must see it. In a DM or a group only those in it can be asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<IdRef>,
    /// The task it's about: its id, link or key (such as AWD-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// For a result: what changed, up to 20 short lines, so it can be judged
    /// without reading a report.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// For a result: your message (or your comment on the task) that holds
    /// the work. Its files and links are the preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<IdRef>,
    /// Seconds until it lapses: 60 to 604,800 (a week).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_seconds: Option<i64>,
    /// What happens then: expire (the default) or deny (picks the option
    /// styled deny).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_expiry: Option<String>,
}

impl Targeted for RequestOpenInput {
    fn target(&self) -> Target {
        match (self.space_id, self.conversation_id) {
            (Some(space), _) => Target::Space(space.id()),
            (None, Some(conversation)) => Target::thing("conversation", conversation.id()),
            (None, None) => Target::Workspace(None),
        }
    }
}

/// An account in the space by id or @handle.
async fn account_in_space(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    space_id: Uuid,
    reference: &str,
) -> Result<Option<Uuid>, OpError> {
    let reference = reference.trim();
    let id = crate::ops::refs::parse_id(reference);
    let handle = reference.trim_start_matches('@').to_lowercase();
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT actor_id FROM project_memberships
        WHERE project_id = $1 AND enabled
          AND (actor_id = $2 OR ($2 IS NULL AND lower(handle) = $3))
        "#,
    )
    .bind(space_id)
    .bind(id)
    .bind(handle)
    .fetch_optional(&mut **tx)
    .await
    .map_err(crate::error::AppError::from)?)
}

/// The others in a DM, a group or a thread under one, or the one
/// `reference` names among them.
async fn accounts_in_direct(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    conversation: Uuid,
    asking: Uuid,
    reference: Option<&str>,
) -> Result<Vec<Uuid>, OpError> {
    let reference = reference.map(str::trim);
    let id = reference.and_then(crate::ops::refs::parse_id);
    let handle = reference.map(|name| name.trim_start_matches('@').to_lowercase());
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        -- visibility: the caller was found to be in this conversation
        SELECT member.actor_id
        FROM conversations place
        JOIN conversation_members member
          ON member.conversation_id = COALESCE(place.parent_channel_id, place.id)
        JOIN actors actor ON actor.id = member.actor_id AND actor.status = 'active'
        CROSS JOIN LATERAL place_profile(place.project_id, member.actor_id) profile
        WHERE place.id = $1 AND member.actor_id <> $2
          AND conversation_visible_to(place.id, member.actor_id)
          AND ($4::text IS NULL OR member.actor_id = $3
               OR ($3::uuid IS NULL AND lower(profile.handle) = $4))
        ORDER BY member.actor_id
        LIMIT 20
        "#,
    )
    .bind(conversation)
    .bind(asking)
    .bind(id)
    .bind(handle)
    .fetch_all(&mut **tx)
    .await
    .map_err(crate::error::AppError::from)?)
}

/// A task in the space by id, link or key.
async fn task_in_space(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    space_id: Uuid,
    reference: &str,
) -> Result<Option<Uuid>, OpError> {
    let reference = reference.trim();
    let id = crate::ops::refs::parse_id(reference);
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT item.id FROM task_rows item
        JOIN projects project ON project.id = item.project_id
        WHERE item.project_id = $1
          AND (item.id = $2
               OR ($2 IS NULL AND upper(project.project_key || '-' || item.number::text) = upper($3)))
        "#,
    )
    .bind(space_id)
    .bind(id)
    .bind(reference)
    .fetch_optional(&mut **tx)
    .await
    .map_err(crate::error::AppError::from)?)
}

impl Operation for RequestOpen {
    const NAME: &'static str = "request_create";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::RequestsRaise);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["request.raised"];
    const TITLE: &'static str = "Ask someone something";
    const DESCRIPTION: &'static str = "Ask people, agents or a role something, on a card with buttons in the conversation and in their inbox: a question, an approval or a proposal, with up to 8 options to pick from and optionally a typed answer. Use it instead of asking in a message whenever you need a choice, a yes or a confirmation. Pass conversationId (a channel, thread, DM or group) or spaceId. Name who it's for in audience (accounts by id or @handle, or roles by key); left out, it asks whoever asked you. When it is answered you get a request.answered event and an inbox card; read the answer with request_get. Withdraw it with request_cancel. To hand in work for someone to check, give reply_send a review or finish the task with outcome review: both make the card for you; kind result here does it for anything else.";
    type Input = RequestOpenInput;
    type Output = RequestView;

    async fn run(call: &mut OpCall<'_>, input: RequestOpenInput) -> Result<RequestView, OpError> {
        let direct = call.ctx.direct.filter(|_| call.ctx.space_id.is_none());
        if call.ctx.space_id.is_none() && direct.is_none() {
            return Err(OpError::invalid(
                "spaceId",
                "Say where to ask: conversationId, or spaceId for a project.",
            ));
        }
        let space_id = call.ctx.space_id;
        let workspace_id = call.ctx.workspace_id;
        let account_id = call.ctx.caller.account_id;
        // Nobody named: whoever the caller is working for.
        let asker = crate::access::acting::current()
            .requested_by
            .filter(|asker| *asker != account_id);
        let nobody = input.audience.accounts.is_empty() && input.audience.roles.is_empty();
        let named = match asker {
            Some(asker) if nobody => vec![asker.to_string()],
            _ => input.audience.accounts,
        };
        let tx = call.tx().await?;
        let mut accounts = Vec::with_capacity(named.len());
        for reference in named.iter().take(21) {
            let account = match (space_id, direct) {
                (Some(space), _) => account_in_space(tx, space, reference).await?,
                (None, Some(conversation)) => {
                    accounts_in_direct(tx, conversation, account_id, Some(reference))
                        .await?
                        .into_iter()
                        .next()
                }
                (None, None) => None,
            }
            .ok_or(OpError::invalid(
                "audience.accounts",
                if direct.is_some() {
                    "Name people and agents in this conversation, by id or @handle."
                } else {
                    "Name people and agents in this project, by id or @handle."
                },
            ))?;
            accounts.push(json!(account));
        }
        if nobody
            && accounts.is_empty()
            && let Some(conversation) = direct
        {
            accounts = accounts_in_direct(tx, conversation, account_id, None)
                .await?
                .into_iter()
                .map(|account| json!(account))
                .collect();
        }
        let conversation_id = match input.conversation_id {
            Some(conversation) => {
                // -- visibility: the raiser must see it, in this space.
                let found = sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM conversations WHERE id = $1 AND project_id IS NOT DISTINCT FROM $2 \
                     AND conversation_visible_to(id, $3)",
                )
                .bind(conversation.id())
                .bind(space_id)
                .bind(account_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(crate::error::AppError::from)?;
                Some(found.ok_or(OpError::not_found("That conversation"))?)
            }
            None => None,
        };
        let work_item_id = match (input.task_id.as_deref(), space_id) {
            (Some(_), None) => {
                return Err(OpError::invalid(
                    "taskId",
                    "A request in a DM or a group can't be about a task. Ask in the task's project.",
                ));
            }
            (Some(task), Some(space_id)) => Some(
                task_in_space(tx, space_id, task)
                    .await?
                    .ok_or(OpError::not_found("That task"))?,
            ),
            (None, _) => None,
        };
        let request = json!({
            "kind": input.kind,
            "title": input.title,
            "detail": input.detail,
            "options": input.options,
            "allowText": input.allow_text,
            "sensitive": input.sensitive,
            "audience": {"accounts": accounts, "roles": input.audience.roles},
            "changes": input.changes,
            "messageId": input.message_id.map(|message| message.id()),
            "expiresInSeconds": input.expires_in_seconds,
            "onExpiry": input.on_expiry,
        });
        let raised = super::open(
            tx,
            Origin {
                account_id,
                workspace_id,
                space_id,
                run_id: None,
                host_request_ref: None,
                conversation_id,
                work_item_id,
                subject: None,
                field: "request",
            },
            &request,
        )
        .await?;
        // The people asked must see what it is about.
        let row = super::get(tx, raised.request_id)
            .await?
            .ok_or(OpError::Unavailable)?;
        for account in &row.addressed_account_ids {
            let sees = sqlx::query_scalar::<_, bool>("SELECT request_visible_to($1, $2)")
                .bind(row.id)
                .bind(account)
                .fetch_one(&mut **tx)
                .await
                .map_err(crate::error::AppError::from)?;
            if !sees {
                return Err(OpError::invalid(
                    "audience.accounts",
                    "Someone you're asking can't see the conversation it's about.",
                ));
            }
        }
        super::announce_raised(tx, row.id).await?;
        call.audit_target("request", row.id, json!({"kind": row.kind}));
        Ok(RequestView::from(&row))
    }
}

// ---------------------------------------------------------------- answer

/// Answer a request.
pub struct RequestAnswer;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestAnswerInput {
    /// The request: its id or link.
    pub request_id: IdRef,
    /// The option you pick, by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    /// A typed answer, up to 4,000 characters, when the request takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Targeted for RequestAnswerInput {
    fn target(&self) -> Target {
        Target::thing("request", self.request_id.id())
    }
}

impl Operation for RequestAnswer {
    const NAME: &'static str = "request_respond";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    // A proposal's card decides the proposal (T1.41).
    const EMITS: &'static [&'static str] = &[
        "request.answered",
        "record.updated",
        "record.proposals_changed",
        "task.updated",
        "task.proposals_changed",
    ];
    const TITLE: &'static str = "Answer a request";
    const DESCRIPTION: &'static str = "Answer a request asked of you or a role you hold (request_list for_me lists them): pick an option by its id, type an answer, or both. An answer is final; it goes back to whoever asked, and a run waiting on it goes on.";
    type Input = RequestAnswerInput;
    type Output = RequestView;

    async fn run(call: &mut OpCall<'_>, input: RequestAnswerInput) -> Result<RequestView, OpError> {
        let caller = call.ctx.caller.clone();
        let state = call.state;
        let space = call.ctx.space_id;
        let tx = call.tx().await?;
        // An answer can set a run going again: a suspended or closing
        // workspace answers nothing, and a suspension waits for this one
        // (the workspace is held before the request's row is locked).
        if let Some(space) = space {
            crate::workspace::lifecycle::hold_open_for_space(tx, space, "request_respond").await?;
        }
        let row = super::visible(tx, input.request_id.id(), caller.account_id, true)
            .await?
            .ok_or(OpError::not_found(REQUEST))?;
        let row = super::answer(
            tx,
            state,
            &caller,
            &row,
            input.option_id.as_deref(),
            input.text.as_deref(),
        )
        .await?;
        // An approved run request queued its run (`external_execution`).
        if row.subject_kind.as_deref() == Some(crate::external_execution::REQUEST_SUBJECT) {
            call.start_queued_runs();
        }
        call.audit_target("request", row.id, json!({"status": row.status}));
        Ok(RequestView::from(&row))
    }
}

// ---------------------------------------------------------------- cancel

/// Withdraw a request you raised.
pub struct RequestCancel;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestCancelInput {
    /// The request: its id or link.
    pub request_id: IdRef,
}

impl Targeted for RequestCancelInput {
    fn target(&self) -> Target {
        Target::thing("request", self.request_id.id())
    }
}

impl Operation for RequestCancel {
    const NAME: &'static str = "request_cancel";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["request.cancelled"];
    const TITLE: &'static str = "Withdraw a request";
    const DESCRIPTION: &'static str = "Withdraw a request you raised that nobody has answered yet; its cards go away. Withdrawing one already settled changes nothing.";
    type Input = RequestCancelInput;
    type Output = RequestView;

    async fn run(call: &mut OpCall<'_>, input: RequestCancelInput) -> Result<RequestView, OpError> {
        let account_id = call.ctx.caller.account_id;
        let state = call.state;
        let tx = call.tx().await?;
        let row = super::visible(tx, input.request_id.id(), account_id, true)
            .await?
            .ok_or(OpError::not_found(REQUEST))?;
        let row =
            super::cancel(tx, state, account_id, &row)
                .await
                .map_err(|error| match error {
                    AnswerError::NotYours => {
                        OpError::invalid("requestId", "Only whoever raised a request withdraws it.")
                    }
                    other => other.into(),
                })?;
        call.audit_target("request", row.id, json!({"status": row.status}));
        Ok(RequestView::from(&row))
    }
}

// ------------------------------------------------------------------ reads

/// One request.
pub struct RequestGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestGetInput {
    /// The request: its id or link.
    pub request_id: IdRef,
}

impl Targeted for RequestGetInput {
    fn target(&self) -> Target {
        Target::thing("request", self.request_id.id())
    }
}

/// A request and whether you may answer it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestDetail {
    pub request: RequestView,
    /// Who raised it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raiser: Option<crate::replies::working::Worker>,
    /// Whether request_respond would take your answer now.
    pub may_answer: bool,
    /// For a result: the work it is about, while you can read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<WorkToCheck>,
}

/// The message (or task comment) a result names.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkToCheck {
    /// What was said with it.
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::mcp::file_tools::FileSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::link_attachments::LinkAttachment>,
}

impl Operation for RequestGet {
    const NAME: &'static str = "request_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Read a request";
    const DESCRIPTION: &'static str = "Read one request: what it asks, its options, who it is for, and its answer once given. Says whether you may answer it.";
    type Input = RequestGetInput;
    type Output = RequestDetail;

    async fn run(call: &mut OpCall<'_>, input: RequestGetInput) -> Result<RequestDetail, OpError> {
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        let row = super::visible(tx, input.request_id.id(), caller.account_id, false)
            .await?
            .ok_or(OpError::not_found(REQUEST))?;
        let may_answer = super::may_answer(tx, &caller, &row).await?;
        let raiser = sqlx::query_as::<_, crate::replies::working::Worker>(
            "SELECT raiser.id, named.display_name AS name, named.handle, raiser.kind \
             FROM actors raiser CROSS JOIN LATERAL place_profile($2, raiser.id) named \
             WHERE raiser.id = $1",
        )
        .bind(row.raised_by_account_id)
        .bind(row.space_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(crate::error::AppError::from)?;
        let work = match row.message_id {
            Some(message) => super::results::message_readable(tx, message, caller.account_id)
                .await?
                .map(|text| (message, text)),
            None => None,
        };
        let work = match work {
            Some((message, text)) => {
                // What goes with the message is read on its own connection.
                call.let_go().await?;
                let mut files =
                    crate::mcp::file_tools::message_attachments(call.state, &[message]).await?;
                let mut links =
                    crate::link_attachments::for_messages_in(&call.state.pool, &[message]).await?;
                Some(WorkToCheck {
                    text,
                    files: files.remove(&message).unwrap_or_default(),
                    links: links.remove(&message).unwrap_or_default(),
                })
            }
            None => None,
        };
        Ok(RequestDetail {
            request: RequestView::from(&row),
            raiser,
            may_answer,
            work,
        })
    }
}

/// Requests for you, or that you raised.
pub struct RequestList;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestListInput {
    /// for_me (the default: open requests you may answer) or raised (ones
    /// you asked, with their answers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// For raised: open, answered, or all (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Only this space (project).
    #[serde(default, alias = "projectId", skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// Only those about this task: its id or link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<IdRef>,
    /// How many, newest first (default 20, at most 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    /// nextCursor from the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl Targeted for RequestListInput {
    fn target(&self) -> Target {
        match self.space_id {
            Some(space) => Target::Space(space.id()),
            None => Target::Workspace(None),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequestListOutput {
    pub requests: Vec<RequestView>,
    /// Pass it as cursor for the rest; missing when this is the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

impl Operation for RequestList {
    const NAME: &'static str = "request_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List requests";
    const DESCRIPTION: &'static str = "List open requests you may answer (role for_me, the default), or requests you raised with their answers (role raised; filter by status open, answered or all). Answer with request_respond.";
    type Input = RequestListInput;
    type Output = RequestListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: RequestListInput,
    ) -> Result<RequestListOutput, OpError> {
        let caller = call.ctx.caller.clone();
        let workspace_id = call.ctx.workspace_id;
        let space_id = call.ctx.space_id;
        let limit = i64::from(input.limit.unwrap_or(20).clamp(1, 50));
        let raised = match input.role.as_deref() {
            None | Some("for_me") => false,
            Some("raised") => true,
            Some(_) => return Err(OpError::invalid("role", "role is for_me or raised.")),
        };
        let status = match input.status.as_deref() {
            None | Some("all") => None,
            Some(status @ ("open" | "answered")) => Some(status.to_owned()),
            Some(_) => {
                return Err(OpError::invalid(
                    "status",
                    "status is open, answered or all.",
                ));
            }
        };
        // The last request a page looked at: the next page reads on from
        // there, newest first.
        let after = match input.cursor.as_deref() {
            None => None,
            Some(cursor) => Some(
                cursor
                    .split_once('_')
                    .and_then(|(at, id)| {
                        Some((
                            chrono::DateTime::parse_from_rfc3339(at)
                                .ok()?
                                .with_timezone(&chrono::Utc),
                            id.parse::<Uuid>().ok()?,
                        ))
                    })
                    .ok_or_else(|| {
                        OpError::invalid("cursor", crate::mcp::common::CURSOR_MESSAGE)
                    })?,
            ),
        };
        let reach = crate::access::Bounds::current(caller.account_id, None);
        let batch = if raised { limit + 1 } else { 200 };
        let tx = call.tx().await?;
        let bound = crate::replies::asker::read_bound(tx, caller.account_id).await?;
        let rows = sqlx::query_as::<_, RequestRow>(&format!(
            r#"
            SELECT {columns} FROM requests request
            WHERE (request.workspace_id = $1
                   -- Those in the caller's DMs and groups are in no workspace.
                   OR ($2::uuid IS NULL AND request.workspace_id = direct_scope_id()))
              AND (request.space_id IS NOT NULL OR request.conversation_id IS NULL
                   OR credential_reaches(NULL, request.conversation_id, $9::uuid[], $10::uuid[]))
              AND ($2::uuid IS NULL OR request.space_id = $2)
              AND ($12::uuid IS NULL OR request.work_item_id = $12)
              AND CASE WHEN $4 THEN request.raised_by_account_id = $3
                       ELSE request.raised_by_account_id <> $3 AND request.status = 'open' END
              AND ($5::text IS NULL OR request.status = $5)
              AND request_visible_to(request.id, $3)
              -- An agent held to its requester (K1.25) lists only what was
              -- asked where they could read it too.
              AND ($11::uuid IS NULL OR request.conversation_id IS NULL
                   OR conversation_visible_to(request.conversation_id, $11))
              AND ($11::uuid IS NULL OR NOT request.only_addressed
                   OR request_visible_to(request.id, $11))
              AND ($7::timestamptz IS NULL OR (request.created_at, request.id) < ($7, $8))
            ORDER BY request.created_at DESC, request.id DESC
            LIMIT $6
            "#,
            columns = super::REQUEST_COLUMNS
        ))
        .bind(workspace_id)
        .bind(space_id)
        .bind(caller.account_id)
        .bind(raised)
        .bind(&status)
        // For me: read more, then keep the ones this caller may answer.
        .bind(batch)
        .bind(after.map(|(at, _)| at))
        .bind(after.map(|(_, id)| id))
        .bind(&reach.spaces)
        .bind(&reach.direct)
        .bind(bound)
        .bind(input.task_id.map(|task| task.id()))
        .fetch_all(&mut **tx)
        .await
        .map_err(crate::error::AppError::from)?;
        let read_all = (rows.len() as i64) < batch;
        let mut requests = Vec::new();
        let mut last = None;
        let mut stopped_early = false;
        for row in &rows {
            if requests.len() as i64 >= limit {
                stopped_early = true;
                break;
            }
            last = Some((row.created_at, row.id));
            if raised || super::may_answer(tx, &caller, row).await? {
                requests.push(RequestView::from(row));
            }
        }
        let next_cursor = (stopped_early || !read_all)
            .then_some(last)
            .flatten()
            .map(|(at, id)| format!("{}_{id}", at.to_rfc3339()));
        Ok(RequestListOutput {
            requests,
            next_cursor,
        })
    }
}
