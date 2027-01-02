//! An agent's answering settings, and why it did or didn't answer a message
//! (AWD-338).
//!
//! Two settings on the account decide what it is asked, wherever it is
//! connected: when it speaks up (`speaks_up`) and whose messages may ask it
//! (`who_can_ask`). Its owner and managers change them; anyone in the
//! workspace can read them, because they explain what everyone sees. The
//! instructions its managers leave for it are shown only to them and to
//! the agent itself, which reads them when it claims a request.
//!
//! `reply_reason_get` answers "Why didn't it answer?": the request the
//! message made and what became of it, how it was carried to the agent's
//! connections, or, when none was made, the reason `kernel::wakes::decide`
//! gives on the same facts it would read now.

use agent_workspace_kernel::wakes::{Because, Outcome, Skip, SpeaksUp, WhoCanAsk};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use super::reach::{Reach, reach};
use crate::{
    access,
    error::AppError,
    external_agents::setup::{self, AgentRunsOn},
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
};

/// The settings, in the agents module.
pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<AgentSettingsGet>()
        .add::<AgentSettingsSet>()
        .add::<super::ready::AgentReadyList>();
}

/// The most instructions an account keeps for itself, in characters.
pub(crate) const MAX_INSTRUCTIONS: usize = 1500;
/// The most accounts chosen to ask one agent.
const MAX_ASKERS: usize = 200;
/// How many recent requests the settings show.
const RECENT: i64 = 20;

/// An agent's answering settings and what it was asked lately.
pub struct AgentSettingsGet;
/// Change an agent's answering settings.
pub struct AgentSettingsSet;
/// Why an agent did or didn't answer a message.
pub struct ReplyReasonGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentSettingsGetInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
}

impl Targeted for AgentSettingsGetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentSettingsSetInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
    /// The version you read (agent_settings_get).
    pub expected_version: i64,
    /// when_asked (its DMs, messages that name it, group messages for
    /// everyone and follow-ups in threads it works in), joins_in (also new
    /// posts in the channels of the spaces it works in) or only_when_tagged
    /// (only its DMs and messages that name it). Left out: unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaks_up: Option<String>,
    /// anyone (people and agents), people (only accounts that don't answer
    /// requests themselves), chosen (only the accounts in `askers`, with its
    /// owner and managers) or owner (only its owner and managers). Left
    /// out: unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who_can_ask: Option<String>,
    /// The people and agents here who may ask it while whoCanAsk is chosen,
    /// at most 200: the whole list, replacing the one before. Left out:
    /// unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub askers: Option<Vec<IdRef>>,
    /// What it should keep in mind whenever it is asked, up to 1500
    /// characters; empty clears it. Left out: unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

impl Targeted for AgentSettingsSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// One request the agent was asked lately.
#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct RecentAsk {
    #[schemars(with = "String")]
    pub request_id: Uuid,
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    /// channel, thread, dm, group or comments.
    pub conversation_kind: String,
    /// The space a channel or thread is in; none for a DM or group.
    #[schemars(with = "Option<String>")]
    pub space_id: Option<Uuid>,
    /// The thread the request was made in, when it was one.
    #[schemars(with = "Option<String>")]
    pub thread_id: Option<Uuid>,
    /// The channel's or thread's name; none for a DM or group.
    pub conversation_name: Option<String>,
    #[schemars(with = "String")]
    pub message_id: Uuid,
    /// pending, claimed, replied, passed, released, expired, superseded or
    /// cancelled.
    pub status: String,
    /// direct, named, group, follow_up, joins_in or note; none for a
    /// request made before reasons were kept.
    pub asked_because: Option<String>,
    pub required: bool,
    /// What it or the app said when it ended without an answer.
    pub reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// A person or agent chosen to ask an agent.
#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Asker {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    pub handle: String,
    /// person or agent.
    pub kind: String,
}

/// An agent's answering settings.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettingsView {
    #[schemars(with = "String")]
    pub agent: Uuid,
    pub display_name: String,
    pub handle: String,
    /// active, paused or disabled: whether someone switched it off.
    pub status: String,
    /// Whether it can answer now: online, asleep (it starts when asked),
    /// offline, never_connected or off.
    pub reach: Reach,
    /// When it was last in touch, to within five minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    /// Whether it takes reply requests at all.
    pub takes_requests: bool,
    pub speaks_up: String,
    pub who_can_ask: String,
    /// The accounts in this workspace chosen to ask it, which counts while
    /// whoCanAsk is chosen. Shown to its owner, its managers and itself only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub askers: Option<Vec<Asker>>,
    /// Shown to its owner, its managers and itself only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Where it runs and whether it said hello. Shown to its owner, its
    /// managers and itself only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs_on: Option<AgentRunsOn>,
    pub version: i64,
    /// Whether the caller may change these.
    pub can_edit: bool,
    /// Requests waiting for it to pick up, in conversations you can see.
    pub waiting: i64,
    /// What it was asked lately, newest first, in conversations you can see.
    pub recent: Vec<RecentAsk>,
}

#[derive(FromRow)]
struct AccountRow {
    display_name: String,
    handle: String,
    status: String,
    accepts_reply_requests: bool,
    speaks_up: String,
    who_can_ask: String,
    wake_guidance: String,
    settings_version: i64,
}

/// A time as the API writes it.
fn seconds(at: chrono::DateTime<chrono::Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The agent, if it is in this workspace.
async fn account(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    agent: Uuid,
) -> Result<Option<AccountRow>, AppError> {
    Ok(sqlx::query_as::<_, AccountRow>(
        r#"
        SELECT profile.display_name, profile.handle,
               actor.status, actor.accepts_reply_requests,
               actor.speaks_up, actor.who_can_ask, actor.wake_guidance,
               actor.settings_version
        FROM actors actor
        JOIN organization_memberships membership
          ON membership.organization_id = $1 AND membership.actor_id = actor.id
         AND membership.enabled
        CROSS JOIN LATERAL account_profile(actor.id, $1) profile
        WHERE actor.id = $2
        "#,
    )
    .bind(workspace_id)
    .bind(agent)
    .fetch_optional(connection)
    .await?)
}

/// Whether the caller may change the agent's settings: its owner and
/// managers may, and so may the account itself.
async fn may_edit(
    connection: &mut PgConnection,
    caller: &access::Caller,
    agent: Uuid,
) -> Result<bool, AppError> {
    if caller.account_id == agent {
        return Ok(true);
    }
    Ok(access::may_manage_account(connection, caller, agent)
        .await?
        .is_ok())
}

/// The accounts in this workspace chosen to ask the agent. Ones chosen in
/// another workspace it works in aren't said here.
async fn askers(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    agent: Uuid,
) -> Result<Vec<Asker>, AppError> {
    Ok(sqlx::query_as::<_, Asker>(
        r#"
        SELECT chosen.asker_account_id AS account_id, profile.display_name AS name, profile.handle,
               CASE WHEN actor.kind = 'human' THEN 'person' ELSE 'agent' END AS kind -- // kind-check: mechanical (a display label)
        FROM account_askers chosen
        JOIN organization_memberships member
          ON member.organization_id = $2 AND member.actor_id = chosen.asker_account_id
         AND member.enabled
        JOIN actors actor ON actor.id = chosen.asker_account_id
        CROSS JOIN LATERAL account_profile(chosen.asker_account_id, $2) profile
        WHERE chosen.account_id = $1 ORDER BY chosen.created_at, chosen.asker_account_id
        "#,
    )
    .bind(agent)
    .bind(workspace_id)
    .fetch_all(connection)
    .await?)
}

/// Replace the accounts of this workspace chosen to ask the agent.
async fn choose_askers(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    agent: Uuid,
    chosen: &[Uuid],
    by: Uuid,
) -> Result<(), OpError> {
    let here = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM organization_memberships \
         WHERE organization_id = $1 AND actor_id = ANY($2) AND enabled",
    )
    .bind(workspace_id)
    .bind(chosen)
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    if usize::try_from(here).unwrap_or(0) != chosen.len() {
        return Err(OpError::invalid(
            "askers",
            "Choose people and agents who are in this workspace.",
        ));
    }
    sqlx::query(
        "DELETE FROM account_askers chosen USING organization_memberships member \
         WHERE chosen.account_id = $1 AND NOT chosen.asker_account_id = ANY($3) \
           AND member.organization_id = $2 AND member.actor_id = chosen.asker_account_id",
    )
    .bind(agent)
    .bind(workspace_id)
    .bind(chosen)
    .execute(&mut *connection)
    .await
    .map_err(AppError::from)?;
    sqlx::query(
        "INSERT INTO account_askers (account_id, asker_account_id, added_by) \
         SELECT $1, chosen, $3 FROM unnest($2::uuid[]) chosen \
         ON CONFLICT (account_id, asker_account_id) DO NOTHING",
    )
    .bind(agent)
    .bind(chosen)
    .bind(by)
    .execute(connection)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

async fn view(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    caller: &access::Caller,
    agent: Uuid,
) -> Result<AgentSettingsView, OpError> {
    let row = account(connection, workspace_id, agent)
        .await?
        .ok_or_else(|| OpError::not_found("That agent"))?;
    let can_edit = may_edit(connection, caller, agent).await?;
    let reached = reach(connection, workspace_id, agent)
        .await?
        .ok_or_else(|| OpError::not_found("That agent"))?;
    let askers = if can_edit {
        Some(askers(connection, workspace_id, agent).await?)
    } else {
        None
    };
    let runs_on = if can_edit {
        Some(setup::runs_on(connection, workspace_id, agent).await?)
    } else {
        None
    };
    let viewer = caller.account_id;
    let recent = sqlx::query_as::<_, RecentAsk>(&format!(
        r#"
        SELECT request.id AS request_id, request.conversation_id,
               conversation.kind::text AS conversation_kind,
               conversation.project_id AS space_id,
               NULLIF({answers_in}, request.conversation_id) AS thread_id,
               CASE WHEN conversation.kind IN ('channel', 'thread', 'comments')
                    THEN NULLIF(conversation_title(conversation), '') END AS conversation_name,
               request.message_id, request.status, request.asked_because, request.required,
               request.reason,
               to_char(request.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"')
                   AS created_at,
               to_char(request.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"')
                   AS updated_at
        FROM reply_requests request
        JOIN conversations conversation ON conversation.id = request.conversation_id
        WHERE request.agent_actor_id = $1
          -- This workspace's conversations, and DMs and groups (in no workspace).
          AND conversation.workspace_id IN ($3, direct_scope_id())
          AND conversation_visible_to(conversation.id, $2)
        ORDER BY request.created_at DESC, request.id
        LIMIT $4
        "#,
        answers_in = super::place::ANSWERS_IN,
    ))
    .bind(agent)
    .bind(viewer)
    .bind(workspace_id)
    .bind(RECENT)
    .fetch_all(&mut *connection)
    .await
    .map_err(AppError::from)?;
    let waiting = sqlx::query_scalar::<_, i64>(
        r#"
        SELECT count(*)
        FROM reply_requests request
        JOIN conversations conversation ON conversation.id = request.conversation_id
        WHERE request.agent_actor_id = $1 AND request.status = 'pending'
          -- This workspace's conversations, and DMs and groups (in no workspace).
          AND conversation.workspace_id IN ($3, direct_scope_id())
          AND conversation_visible_to(conversation.id, $2)
        "#,
    )
    .bind(agent)
    .bind(viewer)
    .bind(workspace_id)
    .fetch_one(&mut *connection)
    .await
    .map_err(AppError::from)?;
    Ok(AgentSettingsView {
        agent,
        display_name: row.display_name,
        handle: row.handle,
        status: row.status,
        reach: reached.reach,
        last_seen_at: reached.seen_at.map(seconds),
        takes_requests: row.accepts_reply_requests,
        speaks_up: row.speaks_up,
        who_can_ask: row.who_can_ask,
        askers,
        runs_on,
        instructions: can_edit.then_some(row.wake_guidance),
        version: row.settings_version,
        can_edit,
        waiting,
        recent,
    })
}

impl Operation for AgentSettingsGet {
    const NAME: &'static str = "agent_settings_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See how an agent answers";
    const DESCRIPTION: &'static str = "An agent's answering settings: when it speaks up \
        (when_asked, joins_in or only_when_tagged) and who can ask it (anyone, people, \
        chosen or owner), with what it was asked lately and how many requests wait for it. Its \
        instructions show only to its owner, its managers and itself.";

    type Input = AgentSettingsGetInput;
    type Output = AgentSettingsView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentSettingsGetInput,
    ) -> Result<AgentSettingsView, OpError> {
        let workspace_id = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        view(tx, workspace_id, &caller, input.agent.id()).await
    }
}

impl Operation for AgentSettingsSet {
    const NAME: &'static str = "agent_settings_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Set how an agent answers";
    const DESCRIPTION: &'static str = "Change when an agent speaks up (when_asked, joins_in or \
        only_when_tagged), whose messages may ask it (anyone, people, chosen with askers, \
        or owner) and the instructions it reads whenever it is asked. Its owner, its managers and the agent \
        itself can change them. Pass the version you read.";
    const EMITS: &'static [&'static str] = &["account.profile_changed"];

    type Input = AgentSettingsSetInput;
    type Output = AgentSettingsView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentSettingsSetInput,
    ) -> Result<AgentSettingsView, OpError> {
        let speaks_up = match input.speaks_up.as_deref() {
            None => None,
            Some(value) => Some(SpeaksUp::parse(value).ok_or_else(|| {
                OpError::invalid("speaksUp", "Use when_asked, joins_in or only_when_tagged.")
            })?),
        };
        let who_can_ask = match input.who_can_ask.as_deref() {
            None => None,
            Some(value) => Some(WhoCanAsk::parse(value).ok_or_else(|| {
                OpError::invalid("whoCanAsk", "Use anyone, people, chosen or owner.")
            })?),
        };
        let instructions = input.instructions.as_deref().map(str::trim);
        if instructions.is_some_and(|text| text.chars().count() > MAX_INSTRUCTIONS) {
            return Err(OpError::invalid(
                "instructions",
                "Keep instructions to 1500 characters.",
            ));
        }
        let askers = input.askers.map(|askers| {
            let mut askers: Vec<Uuid> = askers.into_iter().map(IdRef::id).collect();
            askers.sort_unstable();
            askers.dedup();
            askers
        });
        if askers
            .as_ref()
            .is_some_and(|askers| askers.len() > MAX_ASKERS)
        {
            return Err(OpError::invalid("askers", "Choose at most 200."));
        }
        if speaks_up.is_none()
            && who_can_ask.is_none()
            && instructions.is_none()
            && askers.is_none()
        {
            return Err(OpError::invalid(
                "speaksUp",
                "Pass speaksUp, whoCanAsk, askers or instructions to change.",
            ));
        }
        let agent = input.agent.id();
        let workspace_id = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        if account(tx, workspace_id, agent).await?.is_none() {
            return Err(OpError::not_found("That agent"));
        }
        if !may_edit(tx, &caller, agent).await? {
            return Err(OpError::invalid(
                "agent",
                "You can't change this agent. Ask its owner or one of its managers.",
            ));
        }
        let updated = sqlx::query_scalar::<_, i64>(
            r#"
            UPDATE actors
            SET speaks_up = COALESCE($3, speaks_up),
                who_can_ask = COALESCE($4, who_can_ask),
                wake_guidance = COALESCE($5, wake_guidance),
                settings_version = settings_version + 1
            WHERE id = $1 AND settings_version = $2
            RETURNING settings_version
            "#,
        )
        .bind(agent)
        .bind(input.expected_version)
        .bind(speaks_up.map(SpeaksUp::key))
        .bind(who_can_ask.map(WhoCanAsk::key))
        .bind(instructions)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if updated.is_none() {
            return Err(AppError::Conflict(
                "agent settings",
                "changed since you read them; read them again",
            )
            .into());
        }
        if let Some(askers) = &askers {
            choose_askers(tx, workspace_id, agent, askers, caller.account_id).await?;
        }
        // Open copies of the agent's page and the people choosing whom to
        // ask read it again.
        let space = crate::spaces::workspace::ensure(tx, workspace_id).await?;
        crate::events::notice::send(
            tx,
            space,
            crate::events::notice::Notice::AccountProfileChanged(
                crate::events::notice::AccountProfileChangedPayload {
                    account_id: agent,
                    renamed: false,
                },
            ),
        )
        .await?;
        call.audit_target(
            "account",
            agent,
            json!({
                "speaksUp": speaks_up.map(SpeaksUp::key),
                "whoCanAsk": who_can_ask.map(WhoCanAsk::key),
                "askers": askers.as_ref().map(Vec::len),
                "instructions": instructions.is_some(),
            }),
        );
        let tx = call.tx().await?;
        view(tx, workspace_id, &caller, agent).await
    }
}

// ---------------------------------------------------------------------------
// Why didn't it answer?

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyReasonGetInput {
    /// The conversation the message is in (a thread's own id for a message
    /// in a thread).
    pub conversation_id: IdRef,
    pub message_id: IdRef,
    /// The account to explain.
    pub agent: IdRef,
}

impl Targeted for ReplyReasonGetInput {
    fn target(&self) -> Target {
        Target::thing("conversation", self.conversation_id.id())
    }
}

/// One of the agent's connections, and what it did with the request.
#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ReasonDelivery {
    pub connection_name: String,
    /// start_call, webhook, app_events or read (it reads the feed itself).
    pub shape: String,
    /// pending, delivered, failed, skipped; none when it reads the feed
    /// itself and nothing was pushed.
    pub state: Option<String>,
    pub attempts: Option<i32>,
    pub last_error: Option<String>,
    pub delivered_at: Option<String>,
    /// The connection's own state: active, push_disabled, removed.
    pub connection_state: String,
}

/// Why an agent did or didn't answer.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReplyReasonView {
    #[schemars(with = "String")]
    pub agent: Uuid,
    pub display_name: String,
    /// Whether the message asked it.
    pub asked: bool,
    /// Why it was asked: direct, named, group, follow_up, joins_in or note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
    /// Why it wasn't: author, inactive, takes_no_requests, cant_see,
    /// not_working_here, sender_not_allowed, chain_limit, not_addressed,
    /// only_when_tagged, stepped_out or stopped. Worked out from today's
    /// settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// The request's status when one was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// What it or the app said when it ended without an answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How the request was carried to its connections.
    pub deliveries: Vec<ReasonDelivery>,
    /// When it last used any of its connections.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    /// The whole answer in a sentence or two.
    pub summary: String,
}

#[derive(FromRow)]
struct RequestRow {
    id: Uuid,
    status: String,
    asked_because: Option<String>,
    reason: Option<String>,
    claim_due_at: Option<chrono::DateTime<chrono::Utc>>,
    unresponsive_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl Operation for ReplyReasonGet {
    const NAME: &'static str = "reply_reason_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Why didn't it answer?";
    const DESCRIPTION: &'static str = "Why an agent did or didn't answer a message: whether the \
        message asked it and why, what became of the request, and how it was carried to the \
        agent's connections. When nothing asked it, the reason is worked out from its \
        settings as they are now.";

    type Input = ReplyReasonGetInput;
    type Output = ReplyReasonView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReplyReasonGetInput,
    ) -> Result<ReplyReasonView, OpError> {
        let viewer = call.account_id();
        let conversation_id = input.conversation_id.id();
        let message_id = input.message_id.id();
        let agent = input.agent.id();
        let workspace_id = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        let conversation =
            crate::conversations::seen_conversation(tx, viewer, conversation_id).await?;
        let (author, mentioned, note, reply_to, by_hand) =
            sqlx::query_as::<_, (Uuid, Vec<Uuid>, bool, Option<Uuid>, bool)>(
                r#"
                -- visibility: a message of the conversation just checked for the viewer
                SELECT message.author_actor_id,
                       COALESCE(array_agg(mention.actor_id)
                                FILTER (WHERE mention.actor_id IS NOT NULL), '{}'),
                       message.register = 'note', message.reply_to_message_id,
                       NOT message.automated AND message.via_oauth_grant_id IS NULL
                FROM messages message
                LEFT JOIN message_mentions mention ON mention.message_id = message.id
                WHERE message.id = $1 AND message.conversation_id = $2
                  AND message.removed_at IS NULL
                GROUP BY message.id
                "#,
            )
            .bind(message_id)
            .bind(conversation_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?
            .ok_or_else(|| OpError::not_found("That message"))?;
        let display_name =
            sqlx::query_scalar::<_, String>("SELECT display_name FROM place_profile($1, $2)")
                .bind(conversation.project_id)
                .bind(agent)
                .fetch_optional(&mut **tx)
                .await
                .map_err(AppError::from)?
                .ok_or_else(|| OpError::not_found("That agent"))?;
        let request = sqlx::query_as::<_, RequestRow>(
            r#"
            SELECT id, status, asked_because, reason, claim_due_at, unresponsive_at
            FROM reply_requests
            WHERE message_id = $1 AND agent_actor_id = $2
            "#,
        )
        .bind(message_id)
        .bind(agent)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let reached = reach(tx, workspace_id, agent).await?;
        let last_seen_at = reached.and_then(|reached| reached.seen_at).map(seconds);
        let mut view = ReplyReasonView {
            agent,
            display_name,
            asked: false,
            because: None,
            skipped: None,
            status: None,
            reason: None,
            deliveries: Vec::new(),
            last_seen_at,
            summary: String::new(),
        };
        match request {
            Some(request) => {
                // How it was carried names the agent's connections: only
                // those who manage it see them, and only connections that
                // reach this workspace. Everyone reads the summary.
                view.deliveries = deliveries(tx, agent, workspace_id, request.id).await?;
                let manages = may_edit(tx, &caller, agent).await?;
                view.asked = true;
                view.because = request.asked_because.clone();
                view.summary = asked_summary(
                    &view,
                    &request,
                    manages,
                    reached.map_or(Reach::Off, |reached| reached.reach),
                );
                if !manages {
                    view.deliveries.clear();
                }
                view.status = Some(request.status);
                view.reason = request.reason;
            }
            None => {
                let message = crate::replies::NewMessage {
                    project_id: conversation.place(),
                    conversation_id,
                    members_conversation_id: conversation.membership_conversation_id(),
                    conversation_kind: conversation.effective_kind(),
                    message_id,
                    author_actor_id: author,
                    mentioned_actor_ids: &mentioned,
                    note,
                    reply_to_message_id: reply_to,
                    asker: None,
                    while_working: None,
                    hand_off: false,
                    by_hand,
                };
                // A tag of one that answers by a run made a launch instead.
                if let Some(launch) = launch_of(tx, message_id, agent).await? {
                    view.asked = true;
                    view.because = Some(Because::Named.key().to_owned());
                    view.summary = launch_summary(&view.display_name, &launch);
                    view.reason = launch.reason;
                    return Ok(view);
                }
                let outcome = crate::replies::explain(tx, &message, agent).await?;
                // A casual room (AWD-269) tells a few of its agents to look
                // and leaves the rest be: one its own settings would let be
                // asked simply wasn't picked.
                let in_room = matches!(outcome, Some(Outcome::Ask { .. }))
                    && message.conversation_kind == "group"
                    && conversation_id == message.members_conversation_id
                    && crate::replies::room::is_casual(tx, conversation_id).await?;
                match outcome {
                    Some(Outcome::Ask { .. }) if in_room => {
                        view.skipped = Some(Skip::NotAddressed.key().to_owned());
                        view.summary = format!(
                            "{} wasn't picked this time. In this group a few agents join in \
                             after each message and the rest stay quiet.",
                            view.display_name
                        );
                    }
                    Some(Outcome::Ask { because, .. }) => {
                        // The rules would ask it today; when the message
                        // was sent they didn't, most likely because it was
                        // set differently or wasn't here yet.
                        view.summary = format!(
                            "{} wasn't asked when this was sent. With today's settings it \
                             would be ({}).",
                            view.display_name,
                            because_words(because)
                        );
                    }
                    Some(Outcome::Skip(skip)) => {
                        view.skipped = Some(skip.key().to_owned());
                        view.summary =
                            format!("{} wasn't asked: {}", view.display_name, skip_words(skip));
                    }
                    None => {
                        view.skipped = Some(Skip::NotAddressed.key().to_owned());
                        view.summary = format!(
                            "{} wasn't asked: nobody is asked about this kind of conversation.",
                            view.display_name
                        );
                    }
                }
            }
        }
        Ok(view)
    }
}

/// The run a tag asked for.
#[derive(FromRow)]
struct TagLaunch {
    state: String,
    reason: Option<String>,
}

async fn launch_of(
    connection: &mut PgConnection,
    message_id: Uuid,
    agent: Uuid,
) -> Result<Option<TagLaunch>, OpError> {
    Ok(sqlx::query_as::<_, TagLaunch>(
        r#"
        SELECT launch.state, launch.status_reason AS reason
        FROM launches launch
        LEFT JOIN agent_profiles profile ON profile.id = launch.agent_profile_id
        WHERE launch.source_message_id = $1 AND launch.source = 'tag'
          AND COALESCE(launch.agent_account_id, profile.actor_id) = $2
        ORDER BY launch.created_at DESC LIMIT 1
        "#,
    )
    .bind(message_id)
    .bind(agent)
    .fetch_optional(connection)
    .await
    .map_err(AppError::from)?)
}

fn launch_summary(name: &str, launch: &TagLaunch) -> String {
    let reason = launch.reason.as_deref().unwrap_or_default();
    match launch.state.as_str() {
        "started" => format!("{name} started a run for it."),
        "queued" => format!("A run of {name} is waiting to start. {reason}"),
        _ => format!("{name} didn't start. {reason}"),
    }
    .trim_end()
    .to_owned()
}

/// How the request was carried to each of the agent's connections.
async fn deliveries(
    connection: &mut PgConnection,
    agent: Uuid,
    workspace_id: Uuid,
    request_id: Uuid,
) -> Result<Vec<ReasonDelivery>, OpError> {
    Ok(sqlx::query_as::<_, ReasonDelivery>(
        r#"
        SELECT target.name AS connection_name,
               CASE WHEN target.push_shape = 'call' THEN 'start_call'
                    WHEN target.subscription_key IS NOT NULL THEN 'app_events'
                    WHEN target.webhook_url IS NOT NULL THEN 'webhook'
                    ELSE 'read' END AS shape,
               delivery.state, delivery.attempts, delivery.last_error,
               to_char(delivery.delivered_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"')
                   AS delivered_at,
               target.state AS connection_state
        FROM agent_connections target
        LEFT JOIN events event
          ON event.thing_id = $2 AND event.audience_account_id = $1
         AND event.type IN ('reply.requested', 'reply.followup')
        LEFT JOIN deliveries delivery
          ON delivery.connection_id = target.id AND delivery.event_position = event.position
        WHERE target.account_id = $1 AND target.state <> 'removed'
          AND (target.reaches_all OR target.home_workspace_id = $3
               OR delivery.connection_id IS NOT NULL)
        ORDER BY (delivery.state IS NULL), target.name
        "#,
    )
    .bind(agent)
    .bind(request_id)
    .bind(workspace_id)
    .fetch_all(connection)
    .await
    .map_err(AppError::from)?)
}

fn because_words(because: Because) -> &'static str {
    match because {
        Because::Direct => "a DM to it",
        Because::Named => "the message names it",
        Because::Group => "a group message for everyone in it",
        Because::FollowUp => "a follow-up in a thread it is working in",
        Because::JoinsIn => "it names nobody, so every agent here heard it",
        Because::Note => "a working note addressed to it",
        Because::Ready => "the task was ready and nobody had it",
        Because::Check => "the work was finished and could do with a second look",
        Because::Notice => "it concerns a task it manages, holds or made",
    }
}

fn skip_words(skip: Skip) -> &'static str {
    match skip {
        Skip::Author => "it wrote this message.",
        Skip::Inactive => "it is paused or turned off.",
        Skip::TakesNoRequests => "it doesn't take reply requests.",
        Skip::CantSee => "it can't see this conversation.",
        Skip::NotWorkingHere => "it isn't a member here.",
        Skip::SenderNotAllowed => "its settings don't let the sender ask it.",
        Skip::ChainLimit => {
            "the agents here answered each other as many times as allowed. Write a new \
             message or press Continue to let them go on."
        }
        Skip::NotAddressed => "the message wasn't for it. Name it to ask it.",
        Skip::OnlyWhenTagged => "it speaks only when named. Name it to ask it.",
        Skip::SteppedOut => "it said this thread isn't for it. Name it to bring it back.",
        Skip::Stopped => {
            "someone stopped the agents that kept waking each other here. Write a new message, \
             or let them go on."
        }
    }
}

fn asked_summary(
    view: &ReplyReasonView,
    request: &RequestRow,
    names_connections: bool,
    reach: Reach,
) -> String {
    let name = &view.display_name;
    let carried = view
        .deliveries
        .iter()
        .any(|delivery| delivery.state.as_deref() == Some("delivered"));
    let failed = view
        .deliveries
        .iter()
        .find(|delivery| delivery.state.as_deref() == Some("failed"));
    match request.status.as_str() {
        "replied" => format!("{name} answered."),
        "passed" => format!("{name} chose not to answer."),
        "claimed" => format!("{name} is working on it."),
        "released" => format!("{name} handed it back."),
        "cancelled" => "Someone stopped it.".to_owned(),
        "superseded" => "It was taken back before it was answered.".to_owned(),
        "expired" if request.claim_due_at.is_none() && request.unresponsive_at.is_none() => {
            format!("{name} stopped checking in, or nobody picked it up in time.")
        }
        "expired" => format!("Nobody picked it up in time, so {name} wasn't counted on."),
        _ => match failed {
            Some(delivery) if names_connections => format!(
                "{name} was asked, but telling it failed through {}.",
                delivery.connection_name
            ),
            Some(_) => format!("{name} was asked, but telling it failed."),
            None if matches!(reach, Reach::Offline | Reach::NeverConnected | Reach::Off) => {
                format!("{name} was asked. {}", Reach::silence(reach.key()))
            }
            // Told, the time to pick it up has passed, and nothing came.
            None if carried && request.unresponsive_at.is_some() => format!(
                "{name} was told, and the call arrived, but it never picked the message up. \
                 Look at what it does when it is started: its own instructions there may tell \
                 it to leave this conversation alone."
            ),
            None if carried => format!("{name} was told but hasn't picked it up yet."),
            None if view.deliveries.is_empty() => {
                format!("{name} was asked, and sees this the next time it checks.")
            }
            None => format!("{name} was asked and is waiting to be told."),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_words() {
        for skip in [
            Skip::Author,
            Skip::Inactive,
            Skip::TakesNoRequests,
            Skip::CantSee,
            Skip::NotWorkingHere,
            Skip::SenderNotAllowed,
            Skip::ChainLimit,
            Skip::NotAddressed,
            Skip::OnlyWhenTagged,
            Skip::SteppedOut,
            Skip::Stopped,
        ] {
            assert!(skip_words(skip).ends_with('.'));
        }
    }
}
