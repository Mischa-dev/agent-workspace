//! Who a connected app works as (AWD-351).
//!
//! An app someone connects gets an agent of its own unless they choose
//! otherwise: what it writes is signed by it, not by them, and it reaches
//! what that agent was let into. Working as the person who connected it, or
//! as an agent they already have, is a choice they make on the approval
//! screen (`mcp::oauth`) and can change later here.
//!
//! Changing it is a new connection for the same app, which keeps the
//! sign-in it holds: the old one ends, with everything it had set up as who
//! it was, as if it had been disconnected and connected again.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::agents;
use crate::{
    access::{self, Caller, Need},
    error::AppError,
    ops::{
        DenyReason, Edge, Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted,
        refs::IdRef,
    },
    spaces::SpaceKind,
};

/// What a new agent for an app could be let into, for the approval screen.
#[derive(Clone, Debug)]
pub(crate) struct Offer {
    pub workspace_id: Uuid,
    /// The projects whose members this person manages, by name.
    pub projects: Vec<(Uuid, String)>,
}

/// Whether `caller` can give an app an agent of its own, in the workspace
/// they use by default. None when they can't make agents there.
pub(crate) async fn offer(
    connection: &mut PgConnection,
    caller: &Caller,
) -> Result<Option<Offer>, AppError> {
    let Some((workspace_id, _)) =
        crate::workspace::default_workspace(&mut *connection, caller.account_id).await?
    else {
        return Ok(None);
    };
    let need = Need::maybe(Some(Perm::AgentsCreate))
        .writing(true)
        .in_module("agents");
    if access::check(
        connection,
        caller,
        need,
        access::Target::Workspace(workspace_id),
    )
    .await?
    .is_err()
    {
        return Ok(None);
    }
    // A project that takes its people from the one above it follows by
    // itself.
    let mine = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT space.id, space.name, space.kind FROM spaces space \
         JOIN project_memberships seat ON seat.project_id = space.id \
          AND seat.actor_id = $1 AND seat.enabled \
         WHERE space.workspace_id = $2 AND space.archived_at IS NULL \
           AND NOT space.people_from_parent \
         ORDER BY lower(space.name), space.id LIMIT 200",
    )
    .bind(caller.account_id)
    .bind(workspace_id)
    .fetch_all(&mut *connection)
    .await?;
    let mut projects = Vec::new();
    for (space, name, kind) in mine {
        if !matches!(
            SpaceKind::from_stored(&kind),
            Some(SpaceKind::Project | SpaceKind::Team)
        ) || projects.len() == crate::external_agents::ops::MAX_JOINS
        {
            continue;
        }
        let need = Need::maybe(Some(Perm::MembersManage)).writing(true);
        if access::check(connection, caller, need, access::Target::Space(space))
            .await?
            .is_ok()
        {
            projects.push((space, name));
        }
    }
    Ok(Some(Offer {
        workspace_id,
        projects,
    }))
}

/// Who one of your connected apps works as.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectedAppAccountSetInput {
    /// The connected app, by its id (Account settings, Connected apps).
    pub app_id: IdRef,
    /// The agent's connection, as agent_create or connected_app_agent_list
    /// gives it. Left out: the app works as you.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_connection_id: Option<IdRef>,
}

impl Targeted for ConnectedAppAccountSetInput {
    fn target(&self) -> Target {
        Target::Account
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedAppAccountSetView {
    /// The app's id from now on.
    #[schemars(with = "String")]
    pub app_id: Uuid,
    /// The agent it works as; none when it works as you.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub account_id: Option<Uuid>,
}

/// Change who one of your apps works as.
pub struct ConnectedAppAccountSet;

#[derive(sqlx::FromRow)]
struct Connected {
    client_id: Uuid,
    scopes: Vec<String>,
    client_name: String,
    account_wide: bool,
    external_agent_connection_id: Option<Uuid>,
    backing_credential_id: Option<Uuid>,
}

impl Operation for ConnectedAppAccountSet {
    const NAME: &'static str = "connected_app_account_set";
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
    const TITLE: &'static str = "Change who an app works as";
    const DESCRIPTION: &'static str = "Have an app you connected work as an agent you manage, \
        or as you. It keeps its sign-in and its next call is as them. What it had set up as \
        who it was (webhooks, scheduled messages, automations) stops. Done signed in, in \
        Account settings under Connected apps: a call through an app is refused.";

    type Input = ConnectedAppAccountSetInput;
    type Output = ConnectedAppAccountSetView;

    async fn run(
        call: &mut OpCall<'_>,
        input: ConnectedAppAccountSetInput,
    ) -> Result<ConnectedAppAccountSetView, OpError> {
        // An app doesn't choose who it is.
        if !matches!(call.ctx.edge, Edge::Web { .. }) {
            return Err(OpError::Denied {
                reason: DenyReason::Rule,
                message: "Who an app works as is changed signed in, in Account settings under \
                          Connected apps, not through an app."
                    .into(),
            });
        }
        let old = input.app_id.id();
        let person = call.account_id();
        let tx = call.tx().await?;
        let app = sqlx::query_as::<_, Connected>(
            "SELECT app.client_id, client.client_name, app.scopes, app.account_wide, \
                    app.external_agent_connection_id, app.backing_credential_id \
             FROM mcp_oauth_grants app JOIN mcp_oauth_clients client ON client.id = app.client_id \
             WHERE app.id = $1 AND app.revoked_at IS NULL AND app.approved_by_account_id = $2 \
             FOR UPDATE OF app",
        )
        .bind(old)
        .bind(person)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?
        .ok_or_else(|| OpError::not_found("That connected app"))?;
        if app.external_agent_connection_id.is_none() && !app.account_wide {
            return Err(OpError::invalid(
                "appId",
                "This app was connected for one project only. Connect it again to choose who \
                 it works as.",
            ));
        }
        let agent = input.agent_connection_id.map(|connection| connection.id());
        // Who it works as now, where that lives, and the agent credential
        // that stands behind it.
        let (account, space, workspace, credential) = match agent {
            Some(connection) => {
                let managed = crate::external_agents::may_act_as(tx, person, connection)
                    .await?
                    .ok_or_else(|| OpError::not_found("That agent"))?;
                if app.external_agent_connection_id == Some(connection) {
                    return Ok(ConnectedAppAccountSetView {
                        app_id: old,
                        account_id: Some(managed.agent_actor_id),
                    });
                }
                let scopes = sqlx::query_scalar::<_, Vec<String>>(
                    "SELECT scopes FROM external_agent_connections \
                     WHERE id = $1 AND status = 'active' FOR SHARE",
                )
                .bind(connection)
                .fetch_optional(&mut **tx)
                .await
                .map_err(AppError::from)?
                .ok_or_else(|| OpError::not_found("That agent"))?;
                let credential = crate::mcp::agent_backing_credential(
                    tx,
                    managed.project_id,
                    managed.agent_actor_id,
                    connection,
                    &scopes,
                )
                .await?;
                (
                    managed.agent_actor_id,
                    managed.project_id,
                    managed.organization_id,
                    Some(credential),
                )
            }
            None => {
                if app.external_agent_connection_id.is_none() {
                    return Ok(ConnectedAppAccountSetView {
                        app_id: old,
                        account_id: None,
                    });
                }
                let (space, workspace) = home(tx, person).await?;
                (person, space, workspace, None)
            }
        };
        // "via" says which app wrote something, which an agent named after
        // the app already does.
        let show_via = agent.is_none()
            || !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM project_memberships WHERE project_id = $1 \
                 AND actor_id = $2 AND lower(display_name) = lower($3))",
            )
            .bind(space)
            .bind(account)
            .bind(&app.client_name)
            .fetch_one(&mut **tx)
            .await
            .map_err(AppError::from)?;
        let new = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO mcp_oauth_grants (id, client_id, project_id, actor_id, scopes, \
                 external_agent_connection_id, backing_credential_id, show_via, account_wide, \
                 approved_by_account_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(new)
        .bind(app.client_id)
        .bind(space)
        .bind(account)
        .bind(&app.scopes)
        .bind(agent)
        .bind(credential)
        .bind(show_via)
        .bind(agent.is_none())
        .bind(person)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        // The app keeps the tokens it holds, live and spent alike, so a
        // spent one used again still gives the thief away.
        for table in ["mcp_oauth_access_tokens", "mcp_oauth_refresh_tokens"] {
            sqlx::query(&format!(
                "UPDATE {table} SET grant_id = $2, workspace_id = $3 WHERE grant_id = $1"
            ))
            .bind(old)
            .bind(new)
            .bind(workspace)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        }
        sqlx::query("UPDATE mcp_oauth_grants SET revoked_at = now() WHERE id = $1")
            .bind(old)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        agents::release(tx, old).await?;
        if let Some(credential) = app.backing_credential_id {
            agents::retire(tx, &[credential]).await?;
        }
        agents::changed(tx, new, person, workspace).await?;
        call.audit_target(
            "mcp_oauth_grant",
            new,
            json!({ "was": old, "agentConnectionId": agent }),
        );
        Ok(ConnectedAppAccountSetView {
            app_id: new,
            account_id: agent.map(|_| account),
        })
    }
}

/// Where an app that works as `person` is anchored: the own space of the
/// workspace they use by default, which every member belongs to. Each call
/// is checked against their memberships as they are then.
pub(crate) async fn home(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    person: Uuid,
) -> Result<(Uuid, Uuid), AppError> {
    let (workspace, _) = crate::workspace::default_workspace(&mut **transaction, person)
        .await?
        .ok_or(AppError::NotFound("organization"))?;
    let space = crate::spaces::workspace::join(transaction, workspace, person)
        .await?
        .ok_or(AppError::NotFound("organization"))?;
    Ok((space, workspace))
}
