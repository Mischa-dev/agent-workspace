//! Asking someone to plan a project with you: `space_plan_ask`. A new
//! project starts with a chat; this puts the first message in it, from the
//! person who asks, to an agent (or anyone else here) who then says hello,
//! asks what it needs to know and suggests the first tasks.
//!
//! It is an ordinary message in the project's channel, sent through the
//! send pipeline like any other, so who is told and how they answer follow
//! the usual rules. Someone who isn't in the project yet is added first, if
//! the caller may do that.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::members::{account_in, managed_space, refused};
use crate::{
    access::{self, Need},
    conversations::{AppendExtras, NewChannel, append_message_command_with, insert_channel},
    error::AppError,
    idempotency::IdempotencyKey,
    ops::{
        DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<SpacePlanAsk>();
}

/// The longest "what it's about" a request carries.
const MAX_ABOUT: usize = 2_000;
/// The channel made when a space has none to talk in.
const FIRST_CHANNEL: &str = "general";

pub struct SpacePlanAsk;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpacePlanAskInput {
    /// The project or team space: its id, link or key.
    pub space_id: IdRef,
    /// Who to plan it with: an account's id or @handle in this workspace,
    /// such as an agent. Added to the space as a member if they aren't in it.
    pub account: String,
    /// What it is about, in a few sentences, up to 2,000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

impl Targeted for SpacePlanAskInput {
    fn target(&self) -> Target {
        Target::Space(self.space_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpacePlanAsked {
    /// The channel the message is in, where they answer.
    #[schemars(with = "String")]
    pub conversation_id: Uuid,
    #[schemars(with = "String")]
    pub message_id: Uuid,
    /// True when they were added to the space for this.
    pub added: bool,
}

/// What the message says after the name of who it is to.
fn words(about: Option<&str>) -> String {
    let about = about.map_or_else(String::new, |about| format!("\n\nWhat it's about: {about}"));
    format!(
        " could you help me plan this project?{about}\n\nAsk me what you need to know first. Then \
         suggest a few tasks to start with, and add them once I say yes."
    )
}

/// Adds `account` to the space as a member when they aren't in it, and says
/// whether it did. Someone who was removed stays out: bringing them back is
/// its own decision.
async fn bring_in(
    tx: &mut Transaction<'_, Postgres>,
    caller: &access::Caller,
    space: Uuid,
    account: Uuid,
) -> Result<bool, OpError> {
    let seat = sqlx::query_scalar::<_, bool>(
        "SELECT enabled FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(space)
    .bind(account)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    match seat {
        Some(true) => return Ok(false),
        Some(false) => {
            return Err(OpError::invalid(
                "account",
                "They were removed from this project. Add them back with space_member_add, then \
                 ask again.",
            ));
        }
        None => {}
    }
    managed_space(tx, space).await?;
    let need = Need::permission(Perm::MembersManage).writes();
    if access::check_locked(tx, caller, need, access::Target::Space(space))
        .await?
        .is_err()
    {
        return Err(OpError::Denied {
            reason: DenyReason::Role {
                permission: Perm::MembersManage,
            },
            message: "They aren't in this project, and adding someone needs \"Manage members\" \
                there. Ask someone who runs it to add them."
                .into(),
        });
    }
    crate::memberships::add_member(tx, caller.account_id, space, account, "member", None)
        .await
        .map_err(refused)?;
    Ok(true)
}

/// The channel to talk in: the space's oldest one everyone in it reads, or
/// a new #general when it has none.
async fn channel(
    tx: &mut Transaction<'_, Postgres>,
    caller: &access::Caller,
    space: Uuid,
) -> Result<Uuid, OpError> {
    let first = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT channel.id FROM conversations channel
        WHERE channel.project_id = $1 AND channel.kind = 'channel'
          AND channel.archived_at IS NULL AND channel.visibility = 'project'
          AND conversation_visible_to(channel.id, $2)
        ORDER BY channel.created_at, channel.id
        LIMIT 1
        "#,
    )
    .bind(space)
    .bind(caller.account_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if let Some(channel) = first {
        return Ok(channel);
    }
    let need = Need::permission(Perm::ChannelsCreate)
        .writes()
        .in_module("channels");
    if access::check_locked(tx, caller, need, access::Target::Space(space))
        .await?
        .is_err()
    {
        return Err(OpError::Denied {
            reason: DenyReason::Role {
                permission: Perm::ChannelsCreate,
            },
            message: "This project has no channel you can post in, and you can't make one there."
                .into(),
        });
    }
    Ok(insert_channel(
        tx,
        space,
        caller.account_id,
        FIRST_CHANNEL,
        NewChannel::EVERYONE,
    )
    .await?)
}

impl Operation for SpacePlanAsk {
    const NAME: &'static str = "space_plan_ask";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "channels";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Command;
    const EMITS: &'static [&'static str] = &["message.created"];
    const TITLE: &'static str = "Ask someone to plan a project";
    const DESCRIPTION: &'static str = "Ask someone in the workspace, such as an agent, to plan a \
        project with you: adds them to it if they aren't in it, and posts your message to them \
        in its first channel, asking for questions and a few tasks to start with. They answer \
        there.";

    type Input = SpacePlanAskInput;
    type Output = SpacePlanAsked;

    async fn run(
        call: &mut OpCall<'_>,
        input: SpacePlanAskInput,
    ) -> Result<SpacePlanAsked, OpError> {
        let space = input.space_id.id();
        let about = input
            .about
            .as_deref()
            .map(str::trim)
            .filter(|about| !about.is_empty());
        if about.is_some_and(|about| about.chars().count() > MAX_ABOUT) {
            return Err(OpError::invalid(
                "about",
                "Say what it's about in up to 2,000 characters.",
            ));
        }
        let key = match call.ctx.request_id.as_deref() {
            Some(key) => IdempotencyKey::parse(key),
            None => IdempotencyKey::parse(&Uuid::now_v7().to_string()),
        }
        .map_err(|_| OpError::invalid("clientRequestId", "Pass a short request id."))?;
        let state = call.state;
        let caller = call.ctx.caller.clone();
        // Who and where, saved before the message, which the send pipeline
        // writes in its own transaction. A retry finds what this made.
        let mut tx = crate::db::scoped_tx(&state.pool)
            .await
            .map_err(AppError::from)?;
        let account = account_in(&mut tx, space, &input.account).await?;
        if account == caller.account_id {
            return Err(OpError::invalid(
                "account",
                "Pick someone else to plan it with.",
            ));
        }
        let added = bring_in(&mut tx, &caller, space, account).await?;
        let channel = channel(&mut tx, &caller, space).await?;
        tx.commit().await.map_err(AppError::from)?;
        let posted = append_message_command_with(
            state,
            call.ctx.into(),
            channel,
            Some("channel"),
            key,
            json!({
                "version": 1,
                "nodes": [
                    {"type": "mention", "actorId": account},
                    {"type": "text", "text": words(about)},
                ],
            }),
            &[],
            None,
            AppendExtras::default(),
        )
        .await?;
        if call.ctx.request_id.is_some() {
            call.key_honoured();
        }
        call.mark_replayed(posted.idempotent_replay);
        call.audit_target(
            "message",
            posted.body.message.id,
            json!({ "space": space, "account": account, "added": added }),
        );
        Ok(SpacePlanAsked {
            conversation_id: channel,
            message_id: posted.body.message.id,
            added,
        })
    }
}
