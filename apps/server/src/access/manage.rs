//! Managing an account (K1 §3.6; rulings R19, R34): one rule for every path
//! that manages an agent or app account or acts as it (the web, `agent_list`,
//! OAuth's "connect as agent", connected apps).
//!
//! A caller may manage an agent or app account when they are its owning
//! account; or hold `agents.manage_any` in its owning workspace; or are
//! named in `account_managers` for it and hold `agents.manage` in a
//! workspace the account is a member of. Holding `agents.manage` alone is
//! not enough. What they give it is within what they hold (`may_grant`).
//!
//! Managing an agent is not yet running it (holding its token, or having
//! an app act as it): that also takes holding what it holds where the two
//! stand together (`may_run_agent`, ruling R60).

use sqlx::PgConnection;
use uuid::Uuid;

use agent_workspace_kernel::{
    decide::Stands,
    holding::{Sources, permissions},
};

use super::{Caller, Denied, DenyReason, Grant, Need, Scope, Target, WriteMode};
use crate::{
    accounts::{self, Owner},
    error::AppError,
    policy::{Permission, PermissionSet, RoleGrant},
};

/// May `caller` manage the agent or app account `account_id`? People and
/// the system have no managers: `NotFound`, as for an account the caller
/// can't see.
pub async fn may_manage_account(
    connection: &mut PgConnection,
    caller: &Caller,
    account_id: Uuid,
) -> Result<Result<Grant, Denied>, AppError> {
    let Some(account) = accounts::load(connection, account_id).await? else {
        return Ok(Err(Denied::NotFound));
    };
    // A disabled agent is still managed (re-enabling it is managing it);
    // acting as one is refused where the credential is resolved.
    if !account.kind.has_owner() {
        return Ok(Err(Denied::NotFound));
    }
    let manage = Need::permission(Permission::AgentsManage).writing(true);
    // A credential that can't write manages nothing, whoever holds it.
    if let Err(denied) = super::check(connection, caller, manage, Target::Account).await? {
        return Ok(Err(denied));
    }
    let granted = Grant {
        permission: Some(Permission::AgentsManage),
        mode: WriteMode::Direct,
    };
    match account.owner {
        Some(Owner::Account(owner)) if owner == caller.account_id => return Ok(Ok(granted)),
        Some(Owner::Workspace(workspace)) => {
            let any = Need::permission(Permission::AgentsManageAny).writing(true);
            if super::check(connection, caller, any, Target::Workspace(workspace))
                .await?
                .is_ok()
            {
                return Ok(Ok(granted));
            }
        }
        _ => {}
    }
    // A named manager, in a workspace the account belongs to. The account's
    // own membership may be disabled (disabling an agent turns it off, and
    // its managers must still re-enable or remove it); the caller's holding
    // in that workspace is checked below and must be active.
    let workspaces = sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT membership.organization_id
        FROM account_managers manager
        JOIN organization_memberships membership
          ON membership.actor_id = manager.account_id
        WHERE manager.account_id = $1 AND manager.manager_account_id = $2
        ORDER BY membership.organization_id
        "#,
    )
    .bind(account_id)
    .bind(caller.account_id)
    .fetch_all(&mut *connection)
    .await?;
    let mut seen = false;
    for workspace in workspaces {
        match super::check(connection, caller, manage, Target::Workspace(workspace)).await? {
            Ok(_) => return Ok(Ok(granted)),
            Err(Denied::NotFound) => {}
            Err(_) => seen = true,
        }
    }
    // Someone who shares a workspace with the account sees it but may not
    // manage it; anyone else doesn't learn it exists.
    if seen || shares_a_workspace(connection, caller.account_id, account_id).await? {
        Ok(Err(Denied::Permission {
            permission: Some(Permission::AgentsManage),
            because: DenyReason::Role,
        }))
    } else {
        Ok(Err(Denied::NotFound))
    }
}

async fn shares_a_workspace(
    connection: &mut PgConnection,
    caller: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM organization_memberships mine
            JOIN organization_memberships theirs
              ON theirs.organization_id = mine.organization_id
             AND theirs.actor_id = $2
            WHERE mine.actor_id = $1 AND mine.enabled
        )
        "#,
    )
    .bind(caller)
    .bind(account)
    .fetch_one(&mut *connection)
    .await?)
}

/// Nobody grants more than they hold: `grants` (a role's permissions, a
/// token's scope, a delegation limit) is within the caller's holding in
/// `scope`.
pub async fn may_grant(
    connection: &mut PgConnection,
    caller: &Caller,
    scope: Scope,
    grants: PermissionSet,
) -> Result<bool, AppError> {
    if !caller.can_write {
        return Ok(false);
    }
    let held = super::holding(connection, caller, scope)
        .await?
        .map(|holding| holding.permissions);
    Ok(agent_workspace_kernel::decide::may_grant(
        held,
        grants,
        super::credential_of(caller),
    ))
}

/// The agent someone would run: where it lives, and the role it holds or
/// is being given in its home space.
#[derive(Clone, Copy, Debug)]
pub struct Running<'a> {
    pub workspace: Uuid,
    /// Its home space: the one it is managed from.
    pub home: Uuid,
    /// Its account; `None` for an agent about to be made, which gets the
    /// workspace's role for new agents and is in no group yet.
    pub agent: Option<Uuid>,
    /// A role it is being given in its home space: a built-in role's name,
    /// or the custom role by id with the role it is based on. `None` is the
    /// role it holds there now.
    pub given: Option<(&'a str, Option<Uuid>)>,
}

/// Ruling R60, the one rule for running an agent: taking a token for it
/// (making it, rotating, bringing it back), handing its sign-in to an
/// outside identity, connecting an app as it, and letting one's own app act
/// as it. Running an agent is being it, so `manager` must hold what it
/// holds where the two always stand together: its workspace role within
/// theirs, and its role in its home space (with what its groups' roles give
/// it there) within their workspace role and their holding in that space.
/// Whether they manage it at all is `may_manage_account`'s question, asked
/// first.
///
/// What the agent was given anywhere else comes with it and is not
/// compared: a membership of another space was given by someone who held
/// it there (`memberships::require_grantable`), to an account whose
/// managers they could see, and its own conversations are its own. A rule
/// that asked the manager to hold those too would have anyone who adds the
/// agent to a space lock its managers out of it, and would stop nobody who
/// already holds its token.
///
/// The agent's seats are read as stored, on or off, so bringing back a
/// disabled agent is held to the same bound; an archived home space is
/// compared as the archive kept it, on both sides. An invalid `given` role is a
/// validation error.
pub async fn may_run_agent(
    connection: &mut PgConnection,
    manager: Uuid,
    running: Running<'_>,
) -> Result<bool, AppError> {
    // What the agent holds in its home space: the role given or held, and
    // the roles of its groups there.
    let (role, role_permissions) = match running.given {
        Some((role, role_id)) => (
            role.to_owned(),
            match role_id {
                Some(role_id) => {
                    sqlx::query_scalar::<_, Option<Vec<String>>>(
                        "SELECT workspace_role_permissions($1)",
                    )
                    .bind(role_id)
                    .fetch_one(&mut *connection)
                    .await?
                }
                None => None,
            },
        ),
        None => {
            let held = match running.agent {
                Some(agent) => {
                    sqlx::query_as::<_, (String, Option<Vec<String>>)>(
                        "SELECT role, workspace_role_permissions(role_id) \
                         FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
                    )
                    .bind(running.home)
                    .bind(agent)
                    .fetch_optional(&mut *connection)
                    .await?
                }
                None => None,
            };
            // An agent with no seat in its home space is run by nobody.
            let Some(held) = held else {
                return Ok(false);
            };
            held
        }
    };
    let role = match RoleGrant::stored(&role, role_permissions.as_deref()) {
        Ok(role) => role,
        Err(_) if running.given.is_some() => return Err(AppError::Validation("agent role")),
        Err(unknown) => return Err(unknown.into()),
    };
    let mut groups = PermissionSet::EMPTY;
    if let Some(agent) = running.agent {
        for keys in super::holding::group_grants(connection, agent, running.home).await? {
            groups = groups.union(PermissionSet::from_keys(&keys));
        }
    }
    let home = permissions(Sources {
        role,
        for_run_here: false,
        groups,
        confined_to: None,
        limit: None,
        requester: None,
    });
    // Its workspace role: the one it holds, or the one a new agent gets.
    let workspace_role = match running.agent {
        Some(agent) => {
            sqlx::query_as::<_, (String, Option<Vec<String>>)>(
                "SELECT role, workspace_role_permissions(role_id) \
                 FROM organization_memberships WHERE organization_id = $1 AND actor_id = $2",
            )
            .bind(running.workspace)
            .bind(agent)
            .fetch_optional(&mut *connection)
            .await?
        }
        None => {
            let (role, role_id) =
                crate::invitations::engine::agent_role(connection, running.workspace, None)
                    .await?
                    .unwrap_or_else(|| ("member".to_owned(), None));
            // A starting role is stored by its key alone, but an admin may
            // have edited it: read what its row holds now, as the check on
            // making the agent does (`issuer_may_grant`).
            let role_id = match role_id {
                Some(role_id) => Some(role_id),
                None => {
                    crate::invitations::engine::starting_role_id(
                        connection,
                        running.workspace,
                        &role,
                    )
                    .await?
                }
            };
            let stored = match role_id {
                Some(role_id) => {
                    sqlx::query_scalar::<_, Option<Vec<String>>>(
                        "SELECT workspace_role_permissions($1)",
                    )
                    .bind(role_id)
                    .fetch_one(&mut *connection)
                    .await?
                }
                None => None,
            };
            Some((role, stored))
        }
    };
    let workspace = match workspace_role {
        Some((role, stored)) => RoleGrant::stored(&role, stored.as_deref())?.permissions(),
        None => PermissionSet::EMPTY,
    };
    // What the manager holds in the same two places, now.
    let manager_workspace =
        match crate::roles::standing(connection, running.workspace, manager).await {
            Ok(standing) => Some(standing.permissions),
            Err(AppError::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
    // An archived home space is compared as the archive kept it, like the
    // agent's own seat there: the agent goes on working in its other
    // spaces, so its managers must still be able to rotate its token.
    let manager_home = super::holding_kept_of(connection, manager, running.home)
        .await?
        .map(|held| held.permissions());
    Ok(agent_workspace_kernel::decide::may_run(
        manager_workspace,
        manager_home,
        Stands { workspace, home },
    ))
}

/// The accounts in `candidates` the caller may manage, for lists (the
/// consent screen, connected apps, `agent_list`).
pub async fn manageable(
    connection: &mut PgConnection,
    caller: &Caller,
    candidates: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    let mut managed = Vec::new();
    for account in candidates {
        if may_manage_account(connection, caller, *account)
            .await?
            .is_ok()
        {
            managed.push(*account);
        }
    }
    Ok(managed)
}
