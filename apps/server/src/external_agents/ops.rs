//! Making an agent at workspace level (K1.6). An agent is an account of the
//! workspace, like a person: it holds a workspace role, is first added to
//! the workspace's own space, and joins further spaces the way anyone does
//! (`space_member_add`). Its creator is named as one of its managers, and
//! the workspace owns it unless an owner is named. What it may do is decided
//! by its role, never by its kind.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::teammates;
use crate::{
    access::Scope,
    accounts::{NewAgent, Owner, create_agent},
    error::AppError,
    invitations::engine,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
};

pub fn register_ops(registry: &mut crate::ops::Registry) {
    registry
        .add::<AgentCreate>()
        .add::<super::teammates::TeammateList>()
        .add::<super::check::AgentConnectionGet>()
        .add::<super::hello::AgentHelloAsk>()
        .add::<super::history::AgentHistoryList>()
        .add::<super::setup::AgentPlaceSet>()
        .add::<super::scope::AgentScopeGet>();
}

/// Make an agent account in this workspace, with its first credential.
pub struct AgentCreate;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentCreateInput {
    /// Its name here.
    pub display_name: String,
    /// Its handle here, for mentions. Left out: a free one made from its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// Its credential's label. Defaults to its handle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_name: Option<String>,
    /// Its role here. Default: the workspace's default role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_id: Option<IdRef>,
    /// Credential scopes, with `read`. Default: read, write, events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<String>>,
    /// Its owner's account. Default: the workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_account_id: Option<IdRef>,
    /// Make it one of the ready-made teammates (teammate_list), by id: it
    /// starts with that one's job and the line on its profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teammate: Option<String>,
    /// What it should keep in mind whenever it is asked, up to 1500
    /// characters. With `teammate`, used instead of that one's own. Change
    /// it later with agent_settings_set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Where it runs, set up in the same step; the answer then has no
    /// credential. Left out: you get its credential and connect it yourself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<super::setup::AgentSetup>,
    /// Projects it joins at once, as a member. Takes managing their members.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<IdRef>,
}

/// The most projects an agent joins as it is made.
pub(crate) const MAX_JOINS: usize = 100;

impl Targeted for AgentCreateInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentCreateView {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    #[schemars(with = "String")]
    pub connection_id: Uuid,
    /// The workspace's own space.
    #[schemars(with = "String")]
    pub space_id: Uuid,
    /// The bearer credential, shown only in the answer that made the agent;
    /// absent when a retry found the agent already made. A lost credential
    /// can't be shown again: rotate it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_expires_at: Option<String>,
    /// With a setup in an app: the link to paste there, in the answer that
    /// made the agent only. agent_place_set makes another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<super::setup::SetupLink>,
}

impl Operation for AgentCreate {
    const NAME: &'static str = "agent_create";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = Some(Perm::AgentsCreate);
    // The answer carries the credential, which must not be stored for a
    // replay: the connection keeps the request id itself.
    const IDEMPOTENCY: Idempotency = Idempotency::Command;
    const EMITS: &'static [&'static str] = &["space.member.changed"];
    const TITLE: &'static str = "Make an agent in this workspace";
    const DESCRIPTION: &'static str = "Make an agent in this workspace with a role within \
        yours. It starts in the workspace's own space and joins projects like anyone. You \
        manage it. Returns its credential once.";

    type Input = AgentCreateInput;
    type Output = AgentCreateView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentCreateInput,
    ) -> Result<AgentCreateView, OpError> {
        let display_name = input.display_name.trim().to_owned();
        if display_name.is_empty()
            || display_name.chars().count() > 80
            || display_name.chars().any(char::is_control)
        {
            return Err(OpError::invalid(
                "displayName",
                "Give a name of 1 to 80 characters on one line.",
            ));
        }
        let handle = input
            .handle
            .as_deref()
            .map(crate::workspace::normalize_handle)
            .transpose()
            .map_err(|_| {
                OpError::invalid(
                    "handle",
                    "Use 2 to 32 lowercase letters, digits, - or _, starting with a letter or digit.",
                )
            })?;
        let connection_name = input
            .connection_name
            .as_deref()
            .map(|name| name.trim().to_owned());
        if connection_name.as_deref().is_some_and(|name| {
            name.is_empty()
                || name.chars().count() > 80
                || !name.chars().enumerate().all(|(index, character)| {
                    character.is_ascii_alphanumeric()
                        || (index > 0 && matches!(character, '.' | '_' | '-' | ' '))
                })
        }) {
            return Err(OpError::invalid(
                "connectionName",
                "Use 1 to 80 letters, digits, spaces, ., _ or -, starting with a letter or digit.",
            ));
        }
        let scopes = super::normalize_scopes(
            input
                .scopes
                .unwrap_or_else(|| ["read", "write", "events"].map(str::to_owned).to_vec()),
        )
        .map_err(|_| {
            OpError::invalid(
                "scopes",
                "Include read, and only read, write, events or worker_request.",
            )
        })?;
        let start = teammates::start(input.teammate.as_deref(), input.instructions.as_deref())?;
        if input.joins.len() > MAX_JOINS {
            return Err(OpError::invalid(
                "joins",
                "Name at most 100 projects, and add it to the others after.",
            ));
        }
        let workspace_id = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let request_id = call.ctx.request_id.clone();
        let state = call.state;
        let tx = call.tx().await?;
        if let Some(request_id) = request_id.as_deref() {
            let made = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
                "SELECT id, actor_id, project_id FROM external_agent_connections \
                 WHERE workspace_id = $1 AND created_by_actor_id = $2 AND request_id = $3",
            )
            .bind(workspace_id)
            .bind(caller.account_id)
            .bind(request_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?;
            if let Some((connection_id, account_id, space_id)) = made {
                call.mark_replayed(true);
                call.audit_target("account", account_id, json!({ "replayed": true }));
                return Ok(AgentCreateView {
                    account_id,
                    connection_id,
                    space_id,
                    credential: None,
                    credential_expires_at: None,
                    link: None,
                });
            }
        }
        let (role, role_id) = engine::agent_role(tx, workspace_id, input.role_id.map(IdRef::id))
            .await?
            .ok_or_else(|| OpError::not_found("That role"))?;
        if engine::is_ownership(&role) {
            return Err(OpError::invalid(
                "roleId",
                "Ownership is handed over with Transfer ownership, not given on arrival.",
            ));
        }
        if !engine::issuer_may_grant(tx, &caller, Scope::Workspace(workspace_id), &role, role_id)
            .await?
        {
            return Err(OpError::invalid(
                "roleId",
                "You can only give a role within what you hold yourself.",
            ));
        }
        let owner = match input.owner_account_id {
            None => Owner::Workspace(workspace_id),
            Some(owner) => {
                // The owner is someone here: an enabled member of this
                // workspace with an active account.
                let member = sqlx::query_scalar::<_, bool>(
                    r#"
                    SELECT EXISTS (
                        SELECT 1 FROM organization_memberships membership
                        JOIN actors account ON account.id = membership.actor_id
                          AND account.status = 'active'
                        WHERE membership.organization_id = $1 AND membership.actor_id = $2
                          AND membership.enabled
                    )
                    "#,
                )
                .bind(workspace_id)
                .bind(owner.id())
                .fetch_one(&mut **tx)
                .await
                .map_err(AppError::from)?;
                if !member {
                    return Err(OpError::not_found("That owner"));
                }
                Owner::Account(owner.id())
            }
        };
        let handle = match handle {
            Some(handle) => handle,
            None => free_handle(tx, workspace_id, &display_name).await?,
        };
        let taken = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM organization_actor_profiles \
             WHERE organization_id = $1 AND lower(handle) = lower($2))",
        )
        .bind(workspace_id)
        .bind(&handle)
        .fetch_one(&mut **tx)
        .await
        .map_err(AppError::from)?;
        if taken {
            return Err(OpError::invalid(
                "handle",
                "Someone here already has that handle. Choose another.",
            ));
        }
        let account_id = create_agent(
            tx,
            NewAgent {
                workspace_id,
                role: &role,
                role_id,
                owner,
                created_by: caller.account_id,
            },
        )
        .await
        .map_err(AppError::from)?;
        sqlx::query(
            "INSERT INTO organization_actor_profiles (organization_id, actor_id, display_name, handle) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(workspace_id)
        .bind(account_id)
        .bind(&display_name)
        .bind(&handle)
        .execute(&mut **tx)
        .await
        .map_err(super::map_database_error)?;
        teammates::give(tx, account_id, &start).await?;
        let space_id = engine::join_workspace_space(tx, workspace_id, account_id).await?;
        for space in &input.joins {
            crate::spaces::members::add_new(tx, caller.account_id, space.id(), account_id).await?;
        }
        let connection_name = match connection_name {
            Some(name) => name,
            None => free_label(tx, space_id, &handle).await?,
        };
        let (connection_id, credential) = super::connect(
            tx,
            workspace_id,
            space_id,
            account_id,
            caller.account_id,
            &connection_name,
            &scopes,
        )
        .await?;
        if let Some(request_id) = request_id.as_deref() {
            sqlx::query("UPDATE external_agent_connections SET request_id = $2 WHERE id = $1")
                .bind(connection_id)
                .bind(request_id)
                .execute(&mut **tx)
                .await
                .map_err(AppError::from)?;
        }
        let link = match &input.setup {
            None => None,
            Some(setup) => {
                if setup.computer.is_some() {
                    on_ones_own_computer(tx, setup, account_id).await?;
                }
                super::setup::apply(
                    tx,
                    state,
                    caller.account_id,
                    workspace_id,
                    account_id,
                    setup,
                )
                .await?
            }
        };
        // Signed in by its setup: the first credential went with it.
        let credential = input.setup.is_none().then_some(credential);
        call.audit_target(
            "account",
            account_id,
            json!({
                "role": role,
                "roleId": role_id,
                "connectionId": connection_id,
                "scopes": scopes,
                "teammate": input.teammate,
                "joins": input.joins.iter().map(|space| space.id()).collect::<Vec<_>>(),
            }),
        );
        Ok(AgentCreateView {
            account_id,
            connection_id,
            space_id,
            credential_expires_at: credential
                .as_ref()
                .map(|credential| credential.expires_at.clone()),
            credential: credential.map(|credential| credential.token),
            link,
        })
    }
}

/// A handle for `name` nobody in the workspace has.
async fn free_handle(
    connection: &mut sqlx::PgConnection,
    workspace_id: Uuid,
    name: &str,
) -> Result<String, AppError> {
    let base = crate::agent_profiles::handle_from(name);
    let taken = sqlx::query_scalar::<_, String>(
        "SELECT lower(handle) FROM organization_actor_profiles \
         WHERE organization_id = $1 AND starts_with(lower(handle), $2)",
    )
    .bind(workspace_id)
    .bind(&base)
    .fetch_all(connection)
    .await?;
    // One more than the handles that start like it is always enough to try.
    Ok(std::iter::once(base.clone())
        .chain((2..).map(|number| format!("{base}-{number}")))
        .take(taken.len() + 1)
        .find(|handle| !taken.contains(handle))
        .unwrap_or(base))
}

/// A label for the credential nothing in the space has: the handle, or,
/// where an agent that had it before was renamed or removed, the handle with
/// something after it.
async fn free_label(
    connection: &mut sqlx::PgConnection,
    space_id: Uuid,
    handle: &str,
) -> Result<String, AppError> {
    let taken = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM external_agent_connections \
         WHERE project_id = $1 AND connection_name = $2)",
    )
    .bind(space_id)
    .bind(handle)
    .fetch_one(connection)
    .await?;
    Ok(if taken {
        format!("{handle}-{}", Uuid::now_v7().simple())
    } else {
        handle.to_owned()
    })
}

/// An agent on somebody's own computer works with that person's files, so
/// to begin with only its managers can ask it. Who can ask is on its page.
async fn on_ones_own_computer(
    connection: &mut sqlx::PgConnection,
    setup: &super::setup::AgentSetup,
    account_id: Uuid,
) -> Result<(), AppError> {
    let host = setup
        .computer
        .as_ref()
        .map(|computer| computer.host_id.id());
    sqlx::query(
        "UPDATE actors SET who_can_ask = 'owner', settings_version = settings_version + 1 \
         WHERE id = $1 AND EXISTS (SELECT 1 FROM hosts \
             WHERE id = $2 AND owner_account_id IS NOT NULL)",
    )
    .bind(account_id)
    .bind(host)
    .execute(connection)
    .await?;
    Ok(())
}
