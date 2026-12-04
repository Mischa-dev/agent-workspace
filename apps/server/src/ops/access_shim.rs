//! The operation layer's own entry to the access rules (ruling R2): what a
//! caller holds comes from the access core (`access::holding`), in a space
//! and at workspace level alike; this file only shapes the answer for
//! operations (not found before denied, read-only credentials, the reach
//! of a confined credential). Deleted by K2.17, when its callers ask
//! `access::check` themselves.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{Caller, DenyReason, Located, OpError, Perm, Target};
use crate::policy::PermissionSet;

/// How a write may be applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteMode {
    /// The change applies.
    Direct,
    /// The change is held as a proposal for someone who may edit (C1).
    Propose,
}

/// The answer to "may this caller do this here".
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    pub mode: WriteMode,
}

/// What the caller's role grants in a space, narrowed by their agent
/// limit; `None` when they can't act there at all.
async fn space_permissions(
    connection: &mut PgConnection,
    caller: &Caller,
    space_id: Uuid,
) -> Result<Option<PermissionSet>, OpError> {
    // `access` decides what a caller holds in a space (a run credential's
    // delegation included); the module switches are this shim's own check.
    let held = crate::access::holding(connection, caller, crate::access::Scope::Space(space_id))
        .await
        .map_err(|error| OpError::logged("access", &error))?;
    Ok(held.map(|holding| holding.permissions()))
}

/// What the caller holds at workspace level. The access core answers this
/// too, so the rules that bind a credential there bind it here: a limit
/// that doesn't name the workspace holds nothing in it (not even for a call
/// that needs no permission), a credential confined to one space acts only
/// within what it holds in that space, and a role held to its requester
/// (K1.25) never exceeds the account it acts for.
async fn workspace_permissions(
    connection: &mut PgConnection,
    caller: &Caller,
    workspace_id: Uuid,
) -> Result<Option<PermissionSet>, OpError> {
    let held = crate::access::holding(
        connection,
        caller,
        crate::access::Scope::Workspace(workspace_id),
    )
    .await
    .map_err(|error| OpError::logged("access", &error))?;
    Ok(held.map(|holding| holding.permissions()))
}

/// The workspaces a caller reaches: where they're an active member, or the
/// one their space-scoped credential is in, within its credential's limit.
pub async fn reach(connection: &mut PgConnection, caller: &Caller) -> Result<Vec<Uuid>, OpError> {
    let workspaces = match caller.confined_space {
        Some(space) => {
            sqlx::query_scalar::<_, Uuid>("SELECT organization_id FROM projects WHERE id = $1")
                .bind(space)
                .fetch_all(&mut *connection)
                .await
        }
        None => {
            sqlx::query_scalar::<_, Uuid>(
                r#"
                SELECT membership.organization_id FROM organization_memberships membership
                JOIN actors actor ON actor.id = membership.actor_id AND actor.status = 'active'
                WHERE membership.actor_id = $1 AND membership.enabled
                ORDER BY membership.organization_id
                "#,
            )
            .bind(caller.account_id)
            .fetch_all(&mut *connection)
            .await
        }
    };
    let mut workspaces = workspaces.map_err(|error| OpError::logged("access", &error.into()))?;
    // A credential's limit (a token's workspace, an app's delegation) keeps
    // the workspaces it doesn't name out: a token for one workspace reaches
    // that one, whatever else its account belongs to.
    if let Some(limits) = &caller.limits {
        workspaces.retain(|workspace| limits.organizations.contains_key(workspace));
    }
    Ok(workspaces)
}

/// Check that `caller` may run an operation needing `permission` (or, with
/// none, may see the target) where it located. A target they can't reach is
/// `not_found`, never `permission_denied`, so a refusal reveals nothing.
pub async fn check(
    connection: &mut PgConnection,
    caller: &Caller,
    target: &Target,
    located: &Located,
    permission: Option<Perm>,
    writes: bool,
    op: &'static str,
) -> Result<Grant, OpError> {
    if writes && !caller.can_write {
        return Err(OpError::Denied {
            reason: DenyReason::ReadOnlyCredential,
            message: "This connection is read-only. Reconnect it with full access to make changes."
                .into(),
        });
    }
    if !writes && !caller.can_read {
        return Err(OpError::Denied {
            reason: DenyReason::ReadOnlyCredential,
            message: "This connection can't read.".into(),
        });
    }
    if matches!(target, Target::Account) {
        return Ok(Grant {
            mode: WriteMode::Direct,
        });
    }
    let not_found = || match located.space_id {
        Some(_) => OpError::not_found("That space"),
        None => OpError::not_found("That workspace"),
    };
    // An older credential tied to one space stays there.
    if let Some(confined) = caller.confined_space
        && located.space_id.is_some_and(|space| space != confined)
    {
        return Err(not_found());
    }
    let held = match located.space_id {
        Some(space) => space_permissions(connection, caller, space).await?,
        None => {
            if caller.confined_space.is_some()
                && !reach(connection, caller)
                    .await?
                    .contains(&located.workspace_id)
            {
                return Err(not_found());
            }
            workspace_permissions(connection, caller, located.workspace_id).await?
        }
    }
    .ok_or_else(not_found)?;
    if let Some(permission) = permission
        && !held.contains(permission)
    {
        return Err(OpError::Denied {
            reason: DenyReason::Role { permission },
            message: format!(
                "{op} needs \"{}\" here, which your role doesn't give you{}. Ask a workspace owner or admin.",
                permission.info().label,
                if caller.limits.is_some() {
                    " through this app"
                } else {
                    ""
                },
            )
            .into(),
        });
    }
    Ok(Grant {
        mode: WriteMode::Direct,
    })
}
