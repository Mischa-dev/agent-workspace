//! Whether an agent has said hello (AWD-351).
//!
//! An agent that connects isn't set up yet: it may read and write and still
//! hear nothing. So the person adding it says hello to it, as a direct
//! message, and setup is done when it answers. Answering anyone counts: it
//! takes hearing a request, reading it and writing back.

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    access,
    conversations::{AppendExtras, append_message_command_with},
    error::AppError,
    idempotency::IdempotencyKey,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
    replies,
};

/// What the person adding it says when they don't choose their own words.
const HELLO: &str = "Hi! Say hello back so I know you can hear me.";
/// The longest hello, in characters.
const MAX_HELLO: usize = 2_000;

/// What is known about an account's hello.
#[derive(Clone, Copy, Debug, FromRow)]
pub struct Hello {
    /// The direct message it was asked in, while that exists.
    pub conversation_id: Option<Uuid>,
    pub message_id: Option<Uuid>,
    pub asked_by: Option<Uuid>,
    pub asked_at: Option<DateTime<Utc>>,
    /// When it first answered since it was last asked to say hello.
    pub answered_at: Option<DateTime<Utc>>,
}

/// The account's hello, or `None` when it was never asked and never
/// answered anyone. Ids and times only; the caller has checked that whoever
/// is reading may know about the account.
pub async fn of(connection: &mut PgConnection, account: Uuid) -> Result<Option<Hello>, AppError> {
    Ok(sqlx::query_as::<_, Hello>(
        "SELECT conversation_id, message_id, asked_by, asked_at, answered_at \
         FROM agent_hellos WHERE account_id = $1",
    )
    .bind(account)
    .fetch_optional(connection)
    .await?)
}

/// The account closed a reply request: it hears, reads and writes. Runs in
/// the answer's own transaction.
pub(crate) async fn answered(connection: &mut PgConnection, account: Uuid) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO agent_hellos (account_id, answered_at) VALUES ($1, now()) \
         ON CONFLICT (account_id) DO UPDATE SET answered_at = excluded.answered_at \
         WHERE agent_hellos.answered_at IS NULL",
    )
    .bind(account)
    .execute(connection)
    .await?;
    Ok(())
}

/// Say hello to an agent you added and wait for its answer.
pub struct AgentHelloAsk;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHelloAskInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
    /// What to say to it, up to 2000 characters. Left out: a plain hello
    /// that asks for one back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Targeted for AgentHelloAskInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHelloView {
    #[schemars(with = "String")]
    pub agent: Uuid,
    /// The direct message between the two of you.
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    #[schemars(with = "String")]
    pub message_id: Uuid,
}

impl Operation for AgentHelloAsk {
    const NAME: &'static str = "agent_hello_ask";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    // The message keeps the request id: a retry finds the one it sent.
    const IDEMPOTENCY: Idempotency = Idempotency::Command;
    const OWN_TRANSACTION: bool = true;
    const EMITS: &'static [&'static str] = &["message.created"];
    const TITLE: &'static str = "Say hello to an agent";
    const DESCRIPTION: &'static str = "Send an agent you manage a direct message from you that \
        asks for a hello back. Its setup is done once it answers; agent_settings_get (runsOn) \
        says whether it has. Ask again after changing how it connects.";

    type Input = AgentHelloAskInput;
    type Output = AgentHelloView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentHelloAskInput,
    ) -> Result<AgentHelloView, OpError> {
        let agent = input.agent.id();
        let text = input.text.as_deref().map_or(HELLO, str::trim).to_owned();
        if text.is_empty() || text.chars().count() > MAX_HELLO {
            return Err(OpError::invalid(
                "text",
                "Say something of up to 2000 characters, or leave it out.",
            ));
        }
        let key = match call.ctx.request_id.as_deref() {
            Some(key) => IdempotencyKey::parse(key),
            None => IdempotencyKey::parse(&Uuid::now_v7().to_string()),
        }
        .map_err(|_| OpError::invalid("clientRequestId", "Pass a short request id."))?;
        let workspace = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let state = call.state;
        let mut tx = crate::db::scoped_tx(&state.pool)
            .await
            .map_err(AppError::from)?;
        let here = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM organization_memberships \
             WHERE organization_id = $1 AND actor_id = $2 AND enabled)",
        )
        .bind(workspace)
        .bind(agent)
        .fetch_one(&mut *tx)
        .await
        .map_err(AppError::from)?;
        if !here {
            return Err(OpError::not_found("That agent"));
        }
        if access::may_manage_account(&mut tx, &caller, agent)
            .await?
            .is_err()
        {
            return Err(OpError::invalid(
                "agent",
                "You can't set this agent up. Ask its owner or one of its managers.",
            ));
        }
        let (conversation_id, _) =
            crate::direct::open_dm_in(&mut tx, caller.account_id, agent, Some(workspace)).await?;
        tx.commit().await.map_err(AppError::from)?;

        let posted = append_message_command_with(
            state,
            call.ctx.into(),
            conversation_id,
            Some("dm"),
            key,
            json!({ "version": 1, "nodes": [{ "type": "text", "text": text }] }),
            &[],
            None,
            AppendExtras::default(),
        )
        .await?;
        let message_id = posted.body.message.id;
        if call.ctx.request_id.is_some() {
            call.key_honoured();
        }
        call.mark_replayed(posted.idempotent_replay);
        call.audit_target("account", agent, json!({}));
        let tx = call.tx().await?;
        // It may have answered already: agents that are listening take less
        // than the time between the two writes.
        sqlx::query(
            r#"
            -- visibility: the message the caller sent just above
            INSERT INTO agent_hellos
                (account_id, conversation_id, message_id, asked_by, asked_at, answered_at)
            SELECT $1, $2, message.id, $4, message.created_at,
                   (SELECT request.updated_at FROM reply_requests request
                    WHERE request.message_id = message.id AND request.agent_actor_id = $1
                      AND request.status = 'replied')
            FROM messages message WHERE message.id = $3
            ON CONFLICT (account_id) DO UPDATE
            SET conversation_id = excluded.conversation_id, message_id = excluded.message_id,
                asked_by = excluded.asked_by, asked_at = excluded.asked_at,
                answered_at = excluded.answered_at
            WHERE agent_hellos.message_id IS DISTINCT FROM excluded.message_id
            "#,
        )
        .bind(agent)
        .bind(conversation_id)
        .bind(message_id)
        .bind(caller.account_id)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // A new ask wakes nobody while an earlier one here waits unread. This
        // one is asked to find out whether waking it works, often after
        // changing how, so it always does.
        let untold = sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT id, COALESCE(project_id, direct_scope_id()) FROM reply_requests \
             WHERE message_id = $1 AND agent_actor_id = $2 \
               AND status = 'pending' AND woken_at IS NULL \
             FOR UPDATE",
        )
        .bind(message_id)
        .bind(agent)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if let Some((request, scope)) = untold {
            replies::wake(
                tx,
                scope,
                conversation_id,
                agent,
                request,
                replies::Wakeup::Requested,
            )
            .await?;
        }
        Ok(AgentHelloView {
            agent,
            conversation_id,
            message_id,
        })
    }
}
