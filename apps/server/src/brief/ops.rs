//! The daily brief as an operation: Home draws it, and an agent or a
//! scheduled job reads the same one.

use chrono::Utc;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

use super::{Ask, DailyBrief, daily_brief};
use crate::{
    mcp::common::search_reach,
    ops::{
        DenyReason, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
    work_items::ops::reads::reader,
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<DailyBriefGet>();
}

/// The layout part that turns the brief on, on Home and for everyone who
/// reads it here.
const PART: &str = "home.brief";
const OFF: &str = "The daily brief is off in this workspace. Whoever manages it turns on \
    \"Daily brief, on Home\" under Tasks in Settings, Features.";

pub(crate) struct DailyBriefGet;

#[derive(Debug, Default, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DailyBriefGetInput {
    /// Only this space: its id, link or key. Leave it out for everything of
    /// yours in the workspace.
    #[serde(default, alias = "projectId", skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// Whose day it is, as an IANA time zone such as "America/Denver". Left
    /// out, the one on your profile, or UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// The most lines to return (default 5, at most 20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u8>,
}

impl Targeted for DailyBriefGetInput {
    fn target(&self) -> Target {
        match &self.space_id {
            Some(space) => Target::Space(space.id()),
            None => Target::Workspace(None),
        }
    }
}

impl Operation for DailyBriefGet {
    const NAME: &'static str = "daily_brief_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "tasks";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const HELD_SPACE_BY_DEFAULT: bool = true;
    const TITLE: &'static str = "Daily brief";
    const DESCRIPTION: &'static str = "The few things that matter to you today, most pressing \
        first, each with why (who waits on you, what broke, what is late or due, what holds \
        other work up) and where it opens, and what others finished for you since yesterday. \
        Worked out from your open tasks and what needs you in your inbox; from says how many it read. \
        Off until the workspace turns it on. For telling a person about their day; to decide your own next step, call briefing_get.";

    type Input = DailyBriefGetInput;
    type Output = DailyBrief;

    async fn run(call: &mut OpCall<'_>, input: DailyBriefGetInput) -> Result<DailyBrief, OpError> {
        let time_zone = input
            .time_zone
            .as_deref()
            .map(|name| {
                crate::usage::schedule::parse_time_zone(name).ok_or_else(|| {
                    OpError::invalid("timeZone", "Use an IANA time zone, such as America/Denver.")
                })
            })
            .transpose()?;
        let workspace = call.ctx.workspace_id;
        let account = call.ctx.caller.account_id;
        if !crate::layouts::turned_on(call.tx().await?, workspace, account, PART).await? {
            return Err(OpError::Denied {
                reason: DenyReason::Rule,
                message: OFF.into(),
            });
        }
        // The reads below take connections of their own. Holding this one
        // while waiting for those would let a few briefs at once starve the
        // pool.
        call.let_go().await?;
        let principal = reader(call.state, call.ctx).await?;
        let (spaces, _) = search_reach(call.state, &principal).await?;
        Ok(daily_brief(
            call.state,
            Ask {
                reader: principal.actor_id,
                spaces: &spaces,
                time_zone,
                limit: input.limit.map(usize::from),
                now: Utc::now(),
            },
        )
        .await?)
    }
}
