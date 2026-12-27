//! What a channel or thread says about an agent: that it hears everything
//! here, or only what is for it. It counts over the agent's own setting
//! (`speaks_up`) and its space's, for this place alone, unless the agent acts
//! only when it is called. Where nothing is set, those decide
//! (`kernel::wakes`).
//!
//! Only channels and threads: in a DM or group every member who takes
//! reply requests is already asked on every message.

use agent_workspace_kernel::wakes::SpeaksUp;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    error::AppError,
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::IdRef,
    },
};

/// The most accounts the settings list returns.
const MAX_LISTED: i64 = 200;

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ConversationAgentSettingsSet>()
        .add::<ConversationAgentSettingsList>();
}

/// One account's settings in a conversation.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentSettingsView {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub display_name: String,
    pub handle: String,
    /// It hears what names nobody here, as things stand.
    pub hears_everything: bool,
    /// What is set for this place: true, false, or missing where nothing is
    /// and its own setting decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_here: Option<bool>,
}

async fn kind_of(
    connection: &mut PgConnection,
    conversation_id: Uuid,
    viewer: Uuid,
) -> Result<Option<String>, AppError> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT kind::text FROM conversations \
         WHERE id = $1 AND conversation_visible_to(id, $2)",
    )
    .bind(conversation_id)
    .bind(viewer)
    .fetch_optional(&mut *connection)
    .await?)
}

/// The accounts that could be invited in `conversation` (they take reply
/// requests and may see it), with their settings, or only `only`.
async fn settings(
    connection: &mut PgConnection,
    space_id: Uuid,
    conversation_id: Uuid,
    only: Option<Uuid>,
) -> Result<Vec<AgentSettingsView>, AppError> {
    let everyone = crate::settings::space_flag(&mut *connection, space_id, "team.messages").await?;
    let rows = sqlx::query_as::<_, (Uuid, String, String, Option<bool>, String)>(
        r#"
        SELECT actor.id, membership.display_name, membership.handle,
               setting.joins_in, actor.speaks_up
        FROM project_memberships membership
        JOIN actors actor ON actor.id = membership.actor_id
        LEFT JOIN conversation_agent_settings setting
          ON setting.conversation_id = $2 AND setting.account_id = actor.id
        WHERE membership.project_id = $1
          AND membership.enabled
          AND actor.status = 'active'
          AND actor.accepts_reply_requests
          AND conversation_visible_to($2, actor.id)
          AND ($3::uuid IS NULL OR actor.id = $3)
        ORDER BY lower(membership.display_name), actor.id
        LIMIT $4
        "#,
    )
    .bind(space_id)
    .bind(conversation_id)
    .bind(only)
    .bind(MAX_LISTED)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(account_id, display_name, handle, set_here, speaks_up)| AgentSettingsView {
                account_id,
                display_name,
                handle,
                hears_everything: match SpeaksUp::parse(&speaks_up) {
                    // Its own wish to act only when called stands everywhere.
                    Some(SpeaksUp::OnlyWhenTagged) => false,
                    own => set_here.unwrap_or(everyone && own == Some(SpeaksUp::JoinsIn)),
                },
                set_here,
            },
        )
        .collect())
}

fn open_place(kind: Option<String>) -> Result<(), OpError> {
    match kind.as_deref() {
        Some("channel" | "thread") => Ok(()),
        Some(_) => Err(OpError::invalid(
            "conversation",
            "This is for channels and threads: in a DM or group the agents are asked by being \
             there.",
        )),
        None => Err(OpError::not_found("That conversation")),
    }
}

/// Set what an agent hears in a conversation.
pub struct ConversationAgentSettingsSet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationAgentSettingsSetInput {
    /// The channel or thread, or a link to it.
    pub conversation: IdRef,
    /// The account (one that takes reply requests and can see the
    /// conversation).
    pub account: IdRef,
    /// true: it hears everything here. false: only what is for it. null: its
    /// own setting decides again.
    pub hears_everything: Option<bool>,
}

impl Targeted for ConversationAgentSettingsSetInput {
    fn target(&self) -> Target {
        Target::thing("conversation", self.conversation.id())
    }
}

impl Operation for ConversationAgentSettingsSet {
    const NAME: &'static str = "conversation_agent_settings_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "channels";
    const PERMISSION: Option<Perm> = Some(Perm::RepliesSteer);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Set what an agent hears here";
    const DESCRIPTION: &'static str = "Say what an agent hears in one channel or thread: \
        everything, or only what names it and the threads it is part of. This counts over its \
        own setting, for this place alone; null goes back to that.";
    const EMITS: &'static [&'static str] = &["conversation.updated"];

    type Input = ConversationAgentSettingsSetInput;
    type Output = AgentSettingsView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConversationAgentSettingsSetInput,
    ) -> Result<AgentSettingsView, OpError> {
        let caller = call.account_id();
        let workspace_id = call.ctx.workspace_id;
        let space_id = call.ctx.space_id.ok_or(OpError::Unavailable)?;
        let conversation_id = input.conversation.id();
        let account = input.account.id();
        let tx = call.tx().await?;
        open_place(kind_of(tx, conversation_id, caller).await?)?;
        if settings(tx, space_id, conversation_id, Some(account))
            .await?
            .is_empty()
        {
            return Err(OpError::invalid(
                "account",
                "That account can't be asked to reply here: it must take reply requests and \
                 be able to see this conversation.",
            ));
        }
        let speaks_up =
            sqlx::query_scalar::<_, String>("SELECT speaks_up FROM actors WHERE id = $1")
                .bind(account)
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
        if input.hears_everything == Some(true)
            && SpeaksUp::parse(&speaks_up) == Some(SpeaksUp::OnlyWhenTagged)
        {
            return Err(OpError::invalid(
                "hearsEverything",
                "It acts only when it is called. That is its own setting, for everywhere: \
                 change it on its page first.",
            ));
        }
        match input.hears_everything {
            Some(hears) => sqlx::query(
                r#"
                INSERT INTO conversation_agent_settings (
                    workspace_id, space_id, conversation_id, account_id, joins_in,
                    set_by_account_id
                )
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (conversation_id, account_id) DO UPDATE SET
                    joins_in = $5, set_by_account_id = $6, updated_at = now()
                "#,
            )
            .bind(workspace_id)
            .bind(space_id)
            .bind(conversation_id)
            .bind(account)
            .bind(hears)
            .bind(caller),
            None => sqlx::query(
                "DELETE FROM conversation_agent_settings \
                 WHERE conversation_id = $1 AND account_id = $2",
            )
            .bind(conversation_id)
            .bind(account),
        }
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let view = settings(tx, space_id, conversation_id, Some(account))
            .await?
            .pop()
            .ok_or(OpError::Unavailable)?;
        // Open copies of the conversation read who hears everything again.
        let version = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM conversations \
             WHERE id = $1 AND conversation_visible_to(id, $2)",
        )
        .bind(conversation_id)
        .bind(caller)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        crate::events::notice::send(
            tx,
            space_id,
            crate::events::notice::Notice::ConversationUpdated(
                crate::events::notice::ConversationUpdatedPayload {
                    conversation_id,
                    version,
                },
            ),
        )
        .await?;
        call.audit_target(
            "conversation",
            conversation_id,
            json!({ "account": account, "hears_everything": input.hears_everything }),
        );
        Ok(view)
    }
}

/// What each agent hears in a conversation.
pub struct ConversationAgentSettingsList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationAgentSettingsListInput {
    /// The channel or thread, or a link to it.
    pub conversation: IdRef,
}

impl Targeted for ConversationAgentSettingsListInput {
    fn target(&self) -> Target {
        Target::thing("conversation", self.conversation.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConversationAgentSettingsListOutput {
    /// The accounts that take reply requests and can see it.
    pub accounts: Vec<AgentSettingsView>,
}

impl Operation for ConversationAgentSettingsList {
    const NAME: &'static str = "conversation_agent_settings_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "channels";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "What agents hear here";
    const DESCRIPTION: &'static str = "In a channel or thread: the agents that can see it, each \
        with whether it hears everything said here or only what is for it, and whether that is \
        set for this place. Change one with conversation_agent_settings_set.";

    type Input = ConversationAgentSettingsListInput;
    type Output = ConversationAgentSettingsListOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConversationAgentSettingsListInput,
    ) -> Result<ConversationAgentSettingsListOutput, OpError> {
        let caller = call.account_id();
        let conversation_id = input.conversation.id();
        // A DM or group is in no space and nobody joins in there: it has
        // no one to list, which is an answer, not an error.
        let Some(space_id) = call.ctx.space_id else {
            return Ok(ConversationAgentSettingsListOutput {
                accounts: Vec::new(),
            });
        };
        let tx = call.tx().await?;
        match kind_of(tx, conversation_id, caller).await?.as_deref() {
            None => return Err(OpError::not_found("That conversation")),
            Some("channel" | "thread") => {}
            Some(_) => {
                return Ok(ConversationAgentSettingsListOutput {
                    accounts: Vec::new(),
                });
            }
        }
        Ok(ConversationAgentSettingsListOutput {
            accounts: settings(tx, space_id, conversation_id, None).await?,
        })
    }
}
