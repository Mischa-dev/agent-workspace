//! AWD-351: computers people link. The small program such a computer runs
//! (`packages/computer-link`, served by `computer_link`) enrols as a host
//! like any other, and says of each agent it finds that it hears `requests`:
//! the agent signs in as itself, hears the messages that ask it and answers
//! them. So a linked computer is handed sign-ins, not runs:
//!
//! - `GET  /api/v1/host/agents`: the agents it was given.
//! - `POST /api/v1/host/agents/credential`: a sign-in for one of them. Each
//!   replaces the one before; it is shown once and never stored whole.
//! - `POST /api/v1/host/agents/adopt`: an agent that was already signed in
//!   on that computer, proven by its own token, joins it as it is.
//!
//! What a sign-in may do is the agent's own role, checked on every call.
//! Whoever put the agent on the computer must still be allowed to run it
//! when the sign-in is taken (`may_run`).

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{HostRow, Owner, protocol::HostError};
use crate::{
    AppState,
    error::AppError,
    external_agents::{self, ManagedAgent},
    hosts::commands::{NewCommand, issue},
};

/// How a host hears its agent's work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hears {
    /// Workspace hands it a run (`commands`).
    Starts,
    /// The agent signs in and hears the messages that ask it.
    Requests,
}

impl Hears {
    pub fn key(self) -> &'static str {
        match self {
            Self::Starts => "starts",
            Self::Requests => "requests",
        }
    }

    /// What a described agent says of itself.
    pub fn of(described: &serde_json::Value) -> Self {
        if described["hears"].as_str() == Some("requests") {
            Self::Requests
        } else {
            Self::Starts
        }
    }
}

/// Tells a linked computer that its agents changed, so it looks at once.
pub const SYNC_ACTION: &str = "agents.sync";
/// Reading and changing an agent's settings on its computer.
pub const CONTROL_ACTIONS: [&str; 2] = ["controls_get", "controls_set"];

/// The agent's active connection, while `person` may run the agent: manage
/// it, and hold what it holds (ruling R60). A sign-in is made on that
/// connection. `None` for an agent they can't see or may not run.
pub(crate) async fn may_run(
    connection: &mut PgConnection,
    person: Uuid,
    account_id: Uuid,
) -> Result<Option<ManagedAgent>, AppError> {
    let connections = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM external_agent_connections \
         WHERE actor_id = $1 AND status = 'active' ORDER BY created_at, id",
    )
    .bind(account_id)
    .fetch_all(&mut *connection)
    .await?;
    for connection_id in connections {
        if let Some(managed) =
            external_agents::may_act_as(connection, person, connection_id).await?
        {
            return Ok(Some(managed));
        }
    }
    Ok(None)
}

/// Whether `person` may give agent `account_id` to a computer that will
/// sign in as it.
pub(super) async fn may_sign_in_as(
    connection: &mut PgConnection,
    person: Uuid,
    account_id: Uuid,
) -> Result<bool, AppError> {
    Ok(may_run(connection, person, account_id).await?.is_some())
}

/// The sign-in a host held for an agent stops working: the agent was taken
/// off it, or the host was unlinked (`account_id` is `None`: every agent).
pub(super) async fn end_sign_ins(
    transaction: &mut Transaction<'_, Postgres>,
    host_id: Uuid,
    account_id: Option<Uuid>,
) -> Result<(), AppError> {
    let credentials = sqlx::query_scalar::<_, Uuid>(
        "UPDATE host_agents binding SET credential_id = NULL, updated_at = now() \
         FROM host_agents held \
         WHERE held.host_id = binding.host_id AND held.account_id = binding.account_id \
           AND binding.host_id = $1 AND ($2::uuid IS NULL OR binding.account_id = $2) \
           AND held.credential_id IS NOT NULL \
         RETURNING held.credential_id",
    )
    .bind(host_id)
    .bind(account_id)
    .fetch_all(&mut **transaction)
    .await?;
    external_agents::revoke_sign_ins(transaction, &credentials).await
}

/// The agent leaves the linked computers it is on, except `staying`: it is
/// being set up elsewhere. Whoever asks manages the agent, not always the
/// computer.
pub(crate) async fn take_off(
    transaction: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    staying: Option<Uuid>,
    workspace_id: Uuid,
) -> Result<(), AppError> {
    let left = sqlx::query_scalar::<_, Uuid>(
        "SELECT host_id FROM host_agents WHERE account_id = $1 AND hears = 'requests' \
           AND host_id IS DISTINCT FROM $2 ORDER BY host_id FOR UPDATE",
    )
    .bind(account_id)
    .bind(staying)
    .fetch_all(&mut **transaction)
    .await?;
    for host_id in left {
        end_sign_ins(transaction, host_id, Some(account_id)).await?;
        sqlx::query("DELETE FROM host_agents WHERE host_id = $1 AND account_id = $2")
            .bind(host_id)
            .bind(account_id)
            .execute(&mut **transaction)
            .await?;
        if let Some(host) = super::get(transaction, host_id).await? {
            tell(transaction, &host, workspace_id).await?;
        }
    }
    Ok(())
}

/// Ask a linked computer to look at its agents now. Other hosts hear of
/// their agents by the runs they are handed, so they aren't asked.
pub(crate) async fn tell(
    transaction: &mut Transaction<'_, Postgres>,
    host: &HostRow,
    workspace_id: Uuid,
) -> Result<(), AppError> {
    let listens = host.capabilities["linkedComputer"].as_bool() == Some(true);
    if !listens || host.status == "revoked" {
        return Ok(());
    }
    issue(
        transaction,
        NewCommand {
            workspace_id,
            host_id: host.id,
            run_id: None,
            request_id: None,
            kind: agent_workspace_host_protocol::CommandKind::Action,
            start_key: None,
            body: serde_json::json!({ "action": SYNC_ACTION }),
        },
    )
    .await?;
    Ok(())
}

// ------------------------------------------------------- the computer's calls

/// An agent the computer was given.
#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct GivenAgent {
    pub account_id: Uuid,
    pub host_agent_ref: String,
    /// active, paused or gone.
    pub status: String,
    /// starts or requests.
    pub hears: String,
    pub name: Option<String>,
    pub handle: Option<String>,
    /// Whether the computer has taken a sign-in for it that still works.
    pub signed_in: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GivenAgents {
    pub agents: Vec<GivenAgent>,
}

/// The agents a host was given, by its own names for them.
pub async fn given(state: &AppState, host: &HostRow) -> Result<GivenAgents, HostError> {
    let agents = sqlx::query_as::<_, GivenAgent>(
        r#"
        SELECT binding.account_id, binding.host_agent_ref, binding.status, binding.hears,
               named.display_name AS name, named.handle,
               COALESCE(credential.status = 'active' AND credential.expires_at > now(), false)
                   AS signed_in
        FROM host_agents binding
        JOIN actors account ON account.id = binding.account_id AND account.status = 'active'
        LEFT JOIN account_credentials credential ON credential.id = binding.credential_id
        LEFT JOIN LATERAL (
            SELECT profile.display_name, profile.handle
            FROM external_agent_connections connection
            JOIN organization_actor_profiles profile
              ON profile.organization_id = connection.workspace_id
             AND profile.actor_id = connection.actor_id
            WHERE connection.actor_id = binding.account_id AND connection.status <> 'removed'
            ORDER BY (connection.status = 'active') DESC, connection.created_at
            LIMIT 1
        ) named ON true
        WHERE binding.host_id = $1 AND binding.status <> 'gone'
        ORDER BY binding.created_at, binding.account_id
        "#,
    )
    .bind(host.id)
    .fetch_all(crate::db::scoped(&state.pool))
    .await?;
    Ok(GivenAgents { agents })
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInRequest {
    pub host_agent_ref: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    pub account_id: Uuid,
    /// Where the agent signs in.
    pub mcp_url: String,
    /// Shown once; the computer keeps it where only its owner reads it.
    pub token: String,
    pub expires_at: String,
}

/// A sign-in for an agent the computer was given, replacing the one it had.
pub async fn sign_in(
    state: &AppState,
    host: &HostRow,
    request: SignInRequest,
) -> Result<SignIn, HostError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let (account_id, bound_by) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT account_id, bound_by_account_id FROM host_agents \
         WHERE host_id = $1 AND host_agent_ref = $2 AND status <> 'gone' AND hears = 'requests' \
         FOR UPDATE",
    )
    .bind(host.id)
    .bind(crate::run_log::redact(request.host_agent_ref.trim()))
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(HostError::AgentUnknown)?;
    let Some(managed) = may_run(&mut transaction, bound_by, account_id).await? else {
        return Err(HostError::Invalid {
            field: "hostAgentRef",
            message: "Whoever put this agent on the computer can't run it any more. \
                      Someone who manages it has to put it there again."
                .to_owned(),
        });
    };
    end_sign_ins(&mut transaction, host.id, Some(account_id)).await?;
    let credential = external_agents::sign_in_on(&mut transaction, managed, &host.name).await?;
    sqlx::query(
        "UPDATE host_agents SET credential_id = $3, updated_at = now() \
         WHERE host_id = $1 AND account_id = $2",
    )
    .bind(host.id)
    .bind(account_id)
    .bind(credential.id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(SignIn {
        account_id,
        mcp_url: format!("{}/api/v1/mcp", crate::events::public_origin(state)),
        token: credential.token,
        expires_at: credential.expires_at,
    })
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptAgentRequest {
    pub host_agent_ref: String,
    /// The token the agent already signs in with on that computer.
    pub token: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptedAgent {
    pub account_id: Uuid,
    pub host_agent_ref: String,
}

/// An agent already signed in on the computer joins it as it is. Its token
/// proves which agent it is; whoever linked the computer must be allowed to
/// run that agent. The token is neither kept nor changed.
pub async fn adopt_agent(
    state: &AppState,
    host: &HostRow,
    request: AdoptAgentRequest,
) -> Result<AdoptedAgent, HostError> {
    let reference = super::host_agent_ref(&request.host_agent_ref)?;
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let Some(account_id) =
        external_agents::account_of_token(&mut transaction, request.token.trim()).await?
    else {
        return Err(HostError::AgentUnknown);
    };
    let person = match host.owner() {
        Owner::Account(owner) => owner,
        Owner::Workspace(_) => host.enrolled_by_account_id,
    };
    // Someone else's agent on a shared computer: said as if it weren't there.
    if may_run(&mut transaction, person, account_id)
        .await?
        .is_none()
    {
        return Err(HostError::AgentUnknown);
    }
    let held = sqlx::query_as::<_, (String, String)>(
        "SELECT host_agent_ref, status FROM host_agents WHERE host_id = $1 AND account_id = $2",
    )
    .bind(host.id)
    .bind(account_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if held.is_none_or(|(held, status)| held != reference || status == "gone") {
        super::write_binding(&mut transaction, host, account_id, &reference, person).await?;
    }
    transaction.commit().await?;
    Ok(AdoptedAgent {
        account_id,
        host_agent_ref: reference,
    })
}

/// The computer unlinks itself, as its owner: only someone with its token,
/// kept in the owner's own files, can say so.
pub async fn leave(state: &AppState, host: &HostRow) -> Result<(), HostError> {
    let person = match host.owner() {
        Owner::Account(owner) => owner,
        Owner::Workspace(_) => host.enrolled_by_account_id,
    };
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    super::revoke(&mut transaction, host.id, person).await?;
    transaction.commit().await?;
    Ok(())
}
