//! The operations a person manages their app's agents with (AWD-251,
//! ruling R59): which agents an app they connected as themselves may also
//! act as. The rule itself is in `agents`.
//!
//! Adding one widens what the app can do, so only the person does it,
//! signed in: an app can't add agents to itself, or to another app, through
//! its own connection. Removing one narrows it, and reading tells the app
//! nothing it can't already use, so those work from anywhere the person's
//! account is acting.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::agents;
use crate::{
    error::AppError,
    ops::{
        DenyReason, Edge, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target,
        Targeted, refs::IdRef,
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<ConnectedAppAgentList>()
        .add::<ConnectedAppAgentAdd>()
        .add::<ConnectedAppAgentRemove>()
        .add::<super::acts_as::ConnectedAppAccountSet>();
}

/// One of your connected apps.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectedAppRef {
    /// The connected app, by its id (Account settings, Connected apps).
    pub app_id: IdRef,
}

impl Targeted for ConnectedAppRef {
    fn target(&self) -> Target {
        Target::Account
    }
}

/// An agent and one of your connected apps.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectedAppAgentInput {
    /// The connected app, by its id (Account settings, Connected apps).
    pub app_id: IdRef,
    /// The agent's connection, as connected_app_agent_list gives it.
    pub agent_connection_id: IdRef,
}

impl Targeted for ConnectedAppAgentInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

/// An agent an app acts as, or could.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppAgent {
    #[schemars(with = "String")]
    pub agent_connection_id: Uuid,
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    /// Its handle where it lives.
    pub handle: String,
    /// What a call names it by: `actAs` takes this. The handle, or the
    /// account id when another agent the app acts as has the same handle.
    pub act_as: String,
    /// true while the app can't act as it: you no longer manage it, or
    /// its role holds more than yours. It serves again when that changes,
    /// unless you remove it.
    pub paused: bool,
}

/// Who an app may act as besides you.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAppAgents {
    #[schemars(with = "String")]
    pub app_id: Uuid,
    /// The agents added to it. It acts as those that aren't paused.
    pub agents: Vec<AppAgent>,
    /// Agents you manage that it doesn't act as yet.
    pub available: Vec<AppAgent>,
}

/// The caller's own app `grant`, connected as themselves; anyone else's, an
/// app connected as an agent, or none, is not found.
async fn own_app(call: &mut OpCall<'_>, grant: Uuid) -> Result<(), OpError> {
    let person = call.account_id();
    let tx = call.tx().await?;
    if agents::person_of(tx, grant).await? == Some(person) {
        Ok(())
    } else {
        Err(OpError::not_found("That connected app"))
    }
}

/// The same, or one the caller connected that works as an agent now.
async fn app_i_connected(call: &mut OpCall<'_>, grant: Uuid) -> Result<(), OpError> {
    let person = call.account_id();
    let tx = call.tx().await?;
    let mine = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM mcp_oauth_grants \
         WHERE id = $1 AND revoked_at IS NULL \
           AND external_agent_connection_id IS NOT NULL AND approved_by_account_id = $2)",
    )
    .bind(grant)
    .bind(person)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if mine {
        return Ok(());
    }
    own_app(call, grant).await
}

async fn shown(call: &mut OpCall<'_>, grant: Uuid) -> Result<ConnectedAppAgents, OpError> {
    let person = call.account_id();
    let tx = call.tx().await?;
    let mut bound = Vec::new();
    let listed = agents::list(tx, grant).await?;
    // One the app can't act as now stays listed, so the person can still
    // take it off: left alone, it serves again once they may act as it.
    for agent in &listed {
        let paused = crate::external_agents::may_act_as(tx, person, agent.connection_id)
            .await?
            .is_none();
        bound.push(AppAgent {
            agent_connection_id: agent.connection_id,
            account_id: agent.account_id,
            name: agent.display_name.clone(),
            handle: agent.handle.clone(),
            act_as: agents::name_among(agent, &listed),
            paused,
        });
    }
    // The agents the person could add: those they are a named manager of
    // and those in spaces they belong to, each then decided by the one
    // rule (`external_agents::may_act_as`). Named ones come first, so the
    // cap on a long list drops the least likely.
    let candidates = sqlx::query_as::<_, (Uuid, Uuid, String, String)>(
        r#"
        SELECT connection.id, connection.actor_id, membership.display_name, membership.handle
        FROM external_agent_connections connection
        JOIN projects space ON space.id = connection.project_id AND space.archived_at IS NULL
        JOIN project_memberships membership
          ON membership.project_id = connection.project_id
         AND membership.actor_id = connection.actor_id AND membership.enabled
        CROSS JOIN LATERAL (
            SELECT EXISTS (
                SELECT 1 FROM account_managers manager
                WHERE manager.account_id = connection.actor_id
                  AND manager.manager_account_id = $1
            ) AS named
        ) mine
        WHERE connection.status = 'active'
          AND (mine.named OR EXISTS (
                SELECT 1 FROM project_memberships seat
                WHERE seat.project_id = connection.project_id
                  AND seat.actor_id = $1 AND seat.enabled))
        ORDER BY mine.named DESC, lower(membership.display_name), connection.id
        LIMIT 200
        "#,
    )
    .bind(person)
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let mut available = Vec::new();
    for (connection_id, account_id, name, handle) in candidates {
        if bound.iter().any(|agent| {
            agent.account_id == account_id || agent.agent_connection_id == connection_id
        }) || available
            .iter()
            .any(|agent: &AppAgent| agent.account_id == account_id)
        {
            continue;
        }
        if crate::external_agents::may_act_as(tx, person, connection_id)
            .await?
            .is_some()
        {
            available.push(AppAgent {
                agent_connection_id: connection_id,
                account_id,
                name,
                act_as: handle.clone(),
                handle,
                paused: false,
            });
        }
    }
    available.sort_by_cached_key(|agent| (agent.name.to_lowercase(), agent.agent_connection_id));
    Ok(ConnectedAppAgents {
        app_id: grant,
        agents: bound,
        available,
    })
}

/// Who one of your apps may act as.
pub struct ConnectedAppAgentList;

impl Operation for ConnectedAppAgentList {
    const NAME: &'static str = "connected_app_agent_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    // The app and the agent may each live in another workspace of the
    // person's than the one the call came in.
    const ACROSS_WORKSPACES: bool = true;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List the agents an app acts as";
    const DESCRIPTION: &'static str = "For an app you connected: the agents it may also act \
        as beside you (a call names one with actAs and its handle), and the agents you \
        manage that it could.";

    type Input = ConnectedAppRef;
    type Output = ConnectedAppAgents;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectedAppRef,
    ) -> Result<ConnectedAppAgents, OpError> {
        let grant = input.app_id.id();
        app_i_connected(call, grant).await?;
        shown(call, grant).await
    }
}

/// Let one of your apps act as an agent you manage.
pub struct ConnectedAppAgentAdd;

impl Operation for ConnectedAppAgentAdd {
    const NAME: &'static str = "connected_app_agent_add";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    // The app and the agent may each live in another workspace of the
    // person's than the one the call came in.
    const ACROSS_WORKSPACES: bool = true;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["connected_app.agents_changed"];
    // Only a signed-in person does this, so an automation isn't offered it.
    const AUTOMATION: bool = false;
    const TITLE: &'static str = "Let an app act as an agent";
    const DESCRIPTION: &'static str = "Let an app you connected as yourself also act as an \
        agent you manage. Its calls then say who they act as (actAs: \"me\" or the agent's \
        handle); as the agent it has the agent's own access, within what you gave the app, \
        and what it writes is the agent's. Done signed in, in Account settings under \
        Connected apps: a call through an app is refused.";

    type Input = ConnectedAppAgentInput;
    type Output = ConnectedAppAgents;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectedAppAgentInput,
    ) -> Result<ConnectedAppAgents, OpError> {
        // A call from the web is the person; any other edge is an app, and
        // an app doesn't widen what an app may do.
        if !matches!(call.ctx.edge, Edge::Web { .. }) {
            return Err(OpError::Denied {
                reason: DenyReason::Rule,
                message: "Who an app may act as is changed signed in, in Account settings \
                          under Connected apps, not through an app."
                    .into(),
            });
        }
        let grant = input.app_id.id();
        let agent_connection = input.agent_connection_id.id();
        let person = call.account_id();
        own_app(call, grant).await?;
        let tx = call.tx().await?;
        let workspace = match agents::add(tx, grant, person, agent_connection).await? {
            Ok(workspace) => workspace,
            Err("handle_taken") => {
                return Err(OpError::invalid(
                    "agentConnectionId",
                    "This app already acts as an account with that handle. A call names an \
                     agent by its handle, so two can't share one.",
                ));
            }
            Err("too_many") => {
                return Err(OpError::invalid(
                    "agentConnectionId",
                    "This app already acts as as many agents as one app may. Remove one first.",
                ));
            }
            Err(_) => return Err(OpError::not_found("That agent")),
        };
        agents::changed(tx, grant, person, workspace).await?;
        call.audit_target(
            "mcp_oauth_grant",
            grant,
            json!({ "agentConnectionId": agent_connection, "added": true }),
        );
        shown(call, grant).await
    }
}

/// Stop one of your apps acting as an agent.
pub struct ConnectedAppAgentRemove;

impl Operation for ConnectedAppAgentRemove {
    const NAME: &'static str = "connected_app_agent_remove";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    // The app and the agent may each live in another workspace of the
    // person's than the one the call came in.
    const ACROSS_WORKSPACES: bool = true;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["connected_app.agents_changed"];
    const TITLE: &'static str = "Stop an app acting as an agent";
    const DESCRIPTION: &'static str = "Stop an app you connected as yourself from acting as \
        an agent. Its next call as that agent is refused, and what it subscribed to for the \
        agent stops. The app still acts as you.";

    type Input = ConnectedAppAgentInput;
    type Output = ConnectedAppAgents;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectedAppAgentInput,
    ) -> Result<ConnectedAppAgents, OpError> {
        let grant = input.app_id.id();
        let agent_connection = input.agent_connection_id.id();
        let person = call.account_id();
        own_app(call, grant).await?;
        let tx = call.tx().await?;
        let removed = agents::remove(tx, grant, agent_connection).await?;
        if let Some(workspace) = removed {
            agents::changed(tx, grant, person, workspace).await?;
        }
        call.audit_target(
            "mcp_oauth_grant",
            grant,
            json!({ "agentConnectionId": agent_connection, "removed": removed.is_some() }),
        );
        shown(call, grant).await
    }
}
