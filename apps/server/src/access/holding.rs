//! What a caller holds in one scope (K1 §3.5 steps 1 to 6), read from the
//! memberships, roles, module switches and the credential's limits. The
//! only place that loads them to make a decision.

use sqlx::PgConnection;
use uuid::Uuid;

use agent_workspace_kernel::holding::{Sources, narrowed, permissions};

use super::{Caller, Holding, Reach, Scope, Tier};
use crate::{
    error::AppError,
    policy::{MembershipRole, PermissionSet, RoleGrant},
};

/// What a run delegates to its agent in the run's space when the agent
/// holds only a worker membership there (the built-in host's agents, A1.16):
/// seeing the space, reporting on the run and asking people through it.
pub use agent_workspace_kernel::holding::RUN_DELEGATION;

#[derive(sqlx::FromRow)]
struct RoleRow {
    workspace_id: Uuid,
    role: String,
    role_permissions: Option<Vec<String>>,
    act_within_requester: bool,
}

/// Whether the membership's role is held to its requester (K1.25).
const WITHIN_REQUESTER: &str = "COALESCE((SELECT held.act_within_requester FROM workspace_roles held \
     WHERE held.id = membership.role_id), false) AS act_within_requester";

/// In a space: its membership's role is held to its requester, or the
/// workspace role is, which holds in every space of the workspace too (so
/// adding such an account to a space with a plain role doesn't free it).
const WITHIN_REQUESTER_IN_SPACE: &str = "(COALESCE((SELECT held.act_within_requester FROM workspace_roles held \
     WHERE held.id = membership.role_id), false) \
     OR COALESCE((SELECT held.act_within_requester FROM workspace_roles held \
     WHERE held.id = workspace_membership.role_id), false)) AS act_within_requester";

/// The caller's holding in `scope`, or `None` when they can't act there at
/// all (no enabled membership, an inactive account, an archived space, or
/// a space their credential doesn't reach). `lock` takes the membership rows
/// `FOR SHARE`, for checks inside a write transaction.
pub async fn load(
    connection: &mut PgConnection,
    caller: &Caller,
    scope: Scope,
    lock: bool,
) -> Result<Option<Holding>, AppError> {
    load_with(connection, caller, scope, lock, false, false).await
}

/// What the account's own seat holds in `scope`, whichever credential it
/// signs in with: its role and its groups' roles there, with every
/// narrowing `caller` carries. Unlike [`load`] it doesn't ask that the
/// account can sign in (a person's sign-in, an agent's connection): for a
/// check on an account that isn't the one calling, and for code that is
/// handed an account's id after the edge has checked its credential.
pub async fn load_seat(
    connection: &mut PgConnection,
    caller: &Caller,
    scope: Scope,
) -> Result<Option<Holding>, AppError> {
    load_with(connection, caller, scope, false, false, true).await
}

/// [`load_seat`], also for an archived space: the seat as the archive kept
/// it. For comparing what two accounts hold in a space that may since have
/// been archived (who may run an agent whose home space was), never for
/// letting anyone act in one.
pub async fn load_seat_kept(
    connection: &mut PgConnection,
    caller: &Caller,
    space: Uuid,
) -> Result<Option<Holding>, AppError> {
    load_with(connection, caller, Scope::Space(space), false, true, true).await
}

/// [`load`], also for an archived space: what its members held there, for
/// the one thing they may do to it (bring it back, K4.7).
pub async fn load_archived(
    connection: &mut PgConnection,
    caller: &Caller,
    space: Uuid,
    lock: bool,
) -> Result<Option<Holding>, AppError> {
    load_with(connection, caller, Scope::Space(space), lock, true, false).await
}

/// The workspaces a caller reaches: where they're an active member, or the
/// one their space-scoped credential is in, within its credential's limit.
pub async fn workspaces(
    connection: &mut PgConnection,
    caller: &Caller,
) -> Result<Vec<Uuid>, AppError> {
    let mut workspaces = match caller.reach() {
        Reach::Space(space) => {
            sqlx::query_scalar::<_, Uuid>("SELECT organization_id FROM projects WHERE id = $1")
                .bind(space)
                .fetch_all(&mut *connection)
                .await?
        }
        Reach::AllMemberships => {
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
            .await?
        }
    };
    // A credential's limit (a token's workspace, an app's delegation) keeps
    // the workspaces it doesn't name out: a token for one workspace reaches
    // that one, whatever else its account belongs to.
    if let Some(limits) = &caller.limits {
        workspaces.retain(|workspace| limits.organizations.contains_key(workspace));
    }
    Ok(workspaces)
}

/// The caller's holding in a DM or group (K4.17), which is in no space:
/// `None` when they can't see it; else what their roles allow there
/// (`direct_permissions`), narrowed by an app's delegation limit. A
/// credential confined to one space reaches no DM, except that a run's reads
/// the one it was asked in: its answer goes there through the run, so it
/// holds nothing there beyond seeing it.
pub async fn load_direct(
    connection: &mut PgConnection,
    caller: &Caller,
    conversation: Uuid,
) -> Result<Option<Holding>, AppError> {
    let confined = matches!(caller.reach(), Reach::Space(_));
    if confined && !asked_in(connection, caller, conversation).await? {
        return Ok(None);
    }
    let row = sqlx::query_as::<_, (Uuid, Vec<String>)>(
        "SELECT conversation.workspace_id, direct_permissions(conversation.id, $2) \
         FROM conversations conversation \
         WHERE conversation.id = $1 AND conversation.project_id IS NULL \
           AND conversation_visible_to(conversation.id, $2)",
    )
    .bind(conversation)
    .bind(caller.account_id)
    .fetch_optional(&mut *connection)
    .await?;
    let Some((workspace_id, mut keys)) = row else {
        return Ok(None);
    };
    if confined {
        keys.clear();
    }
    let limit = match &caller.limits {
        // A kept DM in a workspace the limit doesn't reach isn't reached.
        Some(limits) => match limits.in_direct(workspace_id) {
            Some(limit) => Some(limit),
            None => return Ok(None),
        },
        None => None,
    };
    let mut requester_holds = None;
    if let Some(requester) = caller.requested_by
        && requester != caller.account_id
    {
        let theirs = sqlx::query_scalar::<_, Vec<String>>(
            "SELECT direct_permissions($1, $2) WHERE conversation_visible_to($1, $2)",
        )
        .bind(conversation)
        .bind(requester)
        .fetch_optional(&mut *connection)
        .await?;
        if let Some(theirs) = theirs
            && within_requester_held(connection, caller.account_id, workspace_id).await?
        {
            requester_holds = Some(PermissionSet::from_keys(&theirs));
        }
    }
    Ok(Some(Holding {
        scope: Scope::Workspace(workspace_id),
        workspace_id,
        permissions: narrowed(PermissionSet::from_keys(&keys), limit, requester_holds),
        tier: Tier::Member,
        modules: None,
        delegated: caller.limits.is_some(),
    }))
}

/// Whether `conversation` is where the caller's own run was asked.
async fn asked_in(
    connection: &mut PgConnection,
    caller: &Caller,
    conversation: Uuid,
) -> Result<bool, AppError> {
    let Some(run) = caller.run_id.filter(|_| caller.for_run) else {
        return Ok(false);
    };
    Ok(crate::runs::store::get(&mut *connection, run)
        .await?
        .is_some_and(|run| {
            run.account_id == caller.account_id && run.conversation_id == Some(conversation)
        }))
}

/// Whether any role `account` holds in `workspace` acts only within its
/// requester (K1.25).
pub(crate) async fn within_requester_held(
    connection: &mut PgConnection,
    account: Uuid,
    workspace: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM organization_memberships membership \
         JOIN workspace_roles held ON held.id = membership.role_id \
         WHERE membership.actor_id = $1 AND membership.organization_id = $2 \
           AND held.act_within_requester)",
    )
    .bind(account)
    .bind(workspace)
    .fetch_one(&mut *connection)
    .await?)
}

/// The permissions of each role a group of `account` holds in `space`.
pub(super) async fn group_grants(
    connection: &mut PgConnection,
    account: Uuid,
    space: Uuid,
) -> Result<Vec<Vec<String>>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<Vec<String>>>(
        "SELECT workspace_role_permissions(grant_row.role_id) FROM role_grants grant_row \
         JOIN account_groups grp ON grp.id = grant_row.group_id AND grp.archived_at IS NULL \
         JOIN account_group_members member \
           ON member.group_id = grant_row.group_id AND member.account_id = $1 \
         WHERE grant_row.space_id = $2",
    )
    .bind(account)
    .bind(space)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .flatten()
    .collect())
}

async fn load_with(
    connection: &mut PgConnection,
    caller: &Caller,
    scope: Scope,
    lock: bool,
    archived: bool,
    seat: bool,
) -> Result<Option<Holding>, AppError> {
    let lock_clause = if lock { "FOR SHARE OF membership" } else { "" };
    let row = match scope {
        Scope::Space(space) => {
            if let Reach::Space(confined) = caller.reach()
                && confined != space
            {
                return Ok(None);
            }
            // A run's agent on the built-in host is a member of the run's
            // space only (a worker membership); acting for its run, it needs
            // no workspace membership, but a disabled one still stops it.
            // (Its credential was checked against the run, its binding and
            // this space when it signed in.)
            let (workspace_membership, reaches) = if caller.for_run {
                (
                    "LEFT JOIN organization_memberships workspace_membership
                  ON workspace_membership.organization_id = project.organization_id
                 AND workspace_membership.actor_id = $1",
                    "($3::uuid IS NULL OR TRUE)",
                )
            } else {
                (
                    "JOIN organization_memberships workspace_membership
                  ON workspace_membership.organization_id = project.organization_id
                 AND workspace_membership.actor_id = $1
                 AND workspace_membership.enabled",
                    // The seat alone: an enabled membership of an active
                    // account, in the space and its workspace (joined
                    // above), whatever it signs in with.
                    if seat {
                        "($3::uuid IS NULL OR TRUE)"
                    } else {
                        "actor_can_access_project($1, $3, $2)"
                    },
                )
            };
            sqlx::query_as::<_, RoleRow>(&format!(
                r#"
                SELECT project.organization_id AS workspace_id, membership.role,
                       workspace_role_permissions(membership.role_id) AS role_permissions,
                       {WITHIN_REQUESTER_IN_SPACE}
                FROM project_memberships membership
                JOIN projects project ON project.id = membership.project_id
                {workspace_membership}
                JOIN actors actor ON actor.id = $1 AND actor.status = 'active'
                WHERE membership.project_id = $2 AND membership.actor_id = $1 AND membership.enabled
                  AND (project.archived_at IS NULL OR $4)
                  AND workspace_membership.enabled IS DISTINCT FROM false
                  AND (
                      {reaches}
                      -- An archived space, for bringing it back: its members
                      -- with an active sign-in, as they were.
                      OR ($4 AND project.archived_at IS NOT NULL
                          AND NOT EXISTS (
                              SELECT 1 FROM users user_account
                              WHERE user_account.actor_id = $1
                                AND user_account.status <> 'active')
                          AND ($3::uuid IS NULL OR EXISTS (
                              SELECT 1 FROM external_agent_connections agent_connection
                              WHERE agent_connection.id = $3
                                AND agent_connection.status = 'active'
                                AND agent_connection.workspace_id = project.organization_id)))
                  )
                {lock_clause}
                "#
            ))
            .bind(caller.account_id)
            .bind(space)
            .bind(caller.connection_id)
            .bind(archived)
            .fetch_optional(&mut *connection)
            .await?
        }
        Scope::Workspace(workspace) => {
            if let Reach::Space(confined) = caller.reach() {
                let reached = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND organization_id = $2)",
                )
                .bind(confined)
                .bind(workspace)
                .fetch_one(&mut *connection)
                .await?;
                if !reached {
                    return Ok(None);
                }
            }
            sqlx::query_as::<_, RoleRow>(&format!(
                r#"
                SELECT membership.organization_id AS workspace_id, membership.role,
                       workspace_role_permissions(membership.role_id) AS role_permissions,
                       {WITHIN_REQUESTER}
                FROM organization_memberships membership
                JOIN actors actor ON actor.id = membership.actor_id AND actor.status = 'active'
                WHERE membership.organization_id = $2 AND membership.actor_id = $1
                  AND membership.enabled
                {lock_clause}
                "#
            ))
            .bind(caller.account_id)
            .bind(workspace)
            .fetch_optional(&mut *connection)
            .await?
        }
    };
    let Some(row) = row else {
        return Ok(None);
    };
    // A credential's limits name everywhere it reaches (a token: its
    // workspace and its spaces; an app: the account's memberships).
    // Anywhere else it holds nothing, not even for a call that needs no
    // permission.
    if let Some(limits) = &caller.limits {
        let reached = match scope {
            Scope::Space(space) => limits.projects.contains_key(&space),
            Scope::Workspace(workspace) => limits.organizations.contains_key(&workspace),
        };
        if !reached {
            return Ok(None);
        }
    }
    let grant = RoleGrant::stored(&row.role, row.role_permissions.as_deref())?;
    // K1.27: whatever the roles given to their groups in this space allow.
    // (A worker membership takes nothing from them; the kernel leaves them
    // out, and there is no need to read them.)
    let mut groups = PermissionSet::EMPTY;
    if let Scope::Space(space) = scope
        && grant.role() != MembershipRole::Worker
    {
        for keys in group_grants(connection, caller.account_id, space).await? {
            groups = groups.union(PermissionSet::from_keys(&keys));
        }
    }
    // A credential confined to one space acts at workspace level only
    // within what it holds in that space.
    let confined_to = match (scope, caller.reach()) {
        (Scope::Workspace(_), Reach::Space(confined)) => Some(
            Box::pin(load(connection, caller, Scope::Space(confined), lock))
                .await?
                .map_or(PermissionSet::EMPTY, |holding| holding.permissions),
        ),
        _ => None,
    };
    let limit = caller.limits.as_ref().map(|limits| {
        match scope {
            Scope::Space(space) => limits.projects.get(&space),
            Scope::Workspace(workspace) => limits.organizations.get(&workspace),
        }
        .copied()
        .unwrap_or(PermissionSet::EMPTY)
    });
    // K1 §3.5 step 7: a role held to its requester acts, on someone's
    // request, only within what that account holds here too.
    let mut requester_holds = None;
    if row.act_within_requester
        && let Some(requester) = caller.requested_by
        && requester != caller.account_id
    {
        let as_requester = Caller::person(requester, caller.kind);
        requester_holds = Some(
            Box::pin(load_with(
                connection,
                &as_requester,
                scope,
                lock,
                archived,
                seat,
            ))
            .await?
            .map_or(PermissionSet::EMPTY, |holding| holding.permissions),
        );
    }
    // The one rule for putting these together is the kernel's, where it is
    // proved that nothing after the role and the groups adds a permission.
    let permissions = permissions(Sources {
        role: grant,
        for_run_here: caller.for_run && matches!(scope, Scope::Space(_)),
        groups,
        confined_to,
        limit,
        requester: requester_holds,
    });
    let delegated = caller.limits.is_some();
    let modules = match scope {
        Scope::Space(space) => {
            crate::modules::state::for_project(connection, space, caller.account_id).await?
        }
        Scope::Workspace(workspace) => {
            Some(crate::modules::state::for_member(connection, workspace, caller.account_id).await?)
        }
    };
    Ok(Some(Holding {
        scope,
        workspace_id: row.workspace_id,
        permissions,
        tier: Tier::from(grant.role()),
        modules,
        delegated,
    }))
}
