//! What was changed about an agent, and by whom (AWD-324): its names, its
//! settings and its connections, read from the audit trail for the people
//! who manage it. The whole trail stays with those who hold "Read the audit
//! log" (`audit_log.rs`).

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    access,
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

const LIMIT: i64 = 50;

/// What was changed about an agent, newest first.
pub struct AgentHistoryList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentHistoryListInput {
    /// The agent: its id or a link to it.
    pub agent: IdRef,
}

impl Targeted for AgentHistoryListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// An old and a new name and handle.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentRenamed {
    pub from_name: String,
    pub to_name: String,
    pub from_handle: String,
    pub to_handle: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentChange {
    #[schemars(with = "String")]
    pub id: Uuid,
    pub at: String,
    /// What was done, such as profile_update or agent_settings_set.
    pub action: String,
    /// Who did it, while they are known here.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub by: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_name: Option<String>,
    /// The names, when it was renamed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed: Option<AgentRenamed>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentHistory {
    /// The latest 50.
    pub changes: Vec<AgentChange>,
}

#[derive(FromRow)]
struct ChangeRow {
    id: Uuid,
    at: String,
    action: String,
    by: Option<Uuid>,
    by_name: Option<String>,
    renamed: Option<Value>,
}

impl Operation for AgentHistoryList {
    const NAME: &'static str = "agent_history_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See what changed about an agent";
    const DESCRIPTION: &'static str = "What was changed about an agent you manage in this \
        workspace, newest first: renames (from what, to what), its settings and its \
        connections, with who did it and when.";

    type Input = AgentHistoryListInput;
    type Output = AgentHistory;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentHistoryListInput,
    ) -> Result<AgentHistory, OpError> {
        let agent = input.agent.id();
        let workspace = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let tx = call.tx().await?;
        if caller.account_id != agent
            && access::may_manage_account(tx, &caller, agent)
                .await?
                .is_err()
        {
            return Err(OpError::not_found("That agent"));
        }
        let rows = sqlx::query_as::<_, ChangeRow>(
            r#"
            SELECT event.id,
                   to_char(event.occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS at,
                   event.action, event.actor_id AS by, profile.display_name AS by_name,
                   event.metadata->'renamed' AS renamed
            FROM audit_events event
            LEFT JOIN organization_actor_profiles profile
              ON profile.organization_id = event.organization_id
             AND profile.actor_id = event.actor_id
            WHERE event.organization_id = $1 AND event.outcome = 'succeeded'
              AND event.target_kind IN ('account', 'external_agent_connection')
              AND (event.target_id = $2
                   OR event.target_id IN (SELECT id FROM external_agent_connections
                                          WHERE actor_id = $2 AND workspace_id = $1))
            ORDER BY event.occurred_at DESC, event.id DESC
            LIMIT $3
            "#,
        )
        .bind(workspace)
        .bind(agent)
        .bind(LIMIT)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
        Ok(AgentHistory {
            changes: rows
                .into_iter()
                .map(|row| AgentChange {
                    id: row.id,
                    at: row.at,
                    action: row.action,
                    by: row.by,
                    by_name: row.by_name,
                    renamed: row
                        .renamed
                        .and_then(|renamed| serde_json::from_value(renamed).ok()),
                })
                .collect(),
        })
    }
}
