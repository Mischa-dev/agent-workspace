use axum::{Json, Router, extract::State, routing::get};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    AppState,
    auth::AuthenticatedActor,
    error::{ApiPath, AppError},
    events::notice::{self, Notice, ProjectMembershipUpdatedPayload},
    policy::{Action, RoleGrant},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/projects/{project_id}/members", get(list_members))
        .route(
            "/api/v1/projects/{project_id}/member-candidates",
            get(member_candidates),
        )
}

#[derive(Debug, FromRow)]
struct AccessRow {
    project_archived: bool,
    organization_role: String,
    organization_role_permissions: Option<Vec<String>>,
    organization_enabled: bool,
    project_role: String,
    project_role_permissions: Option<Vec<String>>,
    /// What the caller's groups are given in the project (K1.27).
    project_group_permissions: Option<Vec<String>>,
    project_enabled: bool,
}

impl AccessRow {
    fn organization_grant(&self) -> Result<RoleGrant, AppError> {
        Ok(RoleGrant::stored(
            &self.organization_role,
            self.organization_role_permissions.as_deref(),
        )?)
    }
}

#[derive(Clone, Debug, FromRow)]
pub(crate) struct MemberRow {
    pub(crate) id: Uuid,
    pub(crate) project_id: Uuid,
    pub(crate) organization_id: Uuid,
    pub(crate) actor_id: Uuid,
    pub(crate) organization_role: String,
    pub(crate) actor_kind: String,
    pub(crate) role: String,
    /// The custom role they hold here (AWD-74), if any.
    pub(crate) role_id: Option<Uuid>,
    pub(crate) display_name: String,
    pub(crate) handle: String,
    pub(crate) enabled: bool,
    pub(crate) version: i64,
    pub(crate) invited_by_actor_id: Option<Uuid>,
    pub(crate) invited_by_display_name: Option<String>,
    pub(crate) accepted_invitation_id: Option<Uuid>,
    pub(crate) accepted_at: Option<String>,
    pub(crate) disabled_by_actor_id: Option<Uuid>,
    pub(crate) disabled_at: Option<String>,
    pub(crate) created_at: String,
    pub(crate) profile_readiness: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MembersResponse {
    members: Vec<MemberView>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MemberView {
    id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    actor_kind: String,
    role: String,
    role_id: Option<Uuid>,
    display_name: String,
    handle: String,
    enabled: bool,
    version: i64,
    invited_by: Option<MemberProvenance>,
    accepted_invitation_id: Option<Uuid>,
    accepted_at: Option<String>,
    disabled_by_actor_id: Option<Uuid>,
    disabled_at: Option<String>,
    created_at: String,
    execution_profile_readiness: String,
    capabilities: MemberCapabilities,
    /// W1.37: the roles you could give them, as the role picker's values (a
    /// built-in role's key or a custom role's ID); empty when you can't
    /// change their role. The same for people and agents: what decides is
    /// what you hold yourself (`require_grantable`).
    #[serde(default)]
    assignable_roles: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MemberProvenance {
    actor_id: Uuid,
    display_name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MemberCapabilities {
    change_role: bool,
    disable: bool,
    enable: bool,
}

async fn list_members(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
) -> Result<Json<MembersResponse>, AppError> {
    let access = load_access(&state, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    let authority = manage_authority(principal.actor_id, &access, project_id).ok();
    // A space's own owner or admin sees its members to restrict them, though
    // they don't see the workspace's member list (AWD-100).
    if authority.is_none() {
        authorize_access(
            principal.actor_id,
            &access,
            project_id,
            Action::MembershipView,
        )?;
    }
    let rows = sqlx::query_as::<_, MemberRow>(member_list_sql())
        .bind(project_id)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
    let grantable = grantable_roles(&state, principal.actor_id, project_id).await?;
    let mut members = Vec::with_capacity(rows.len());
    for row in rows {
        let held =
            (authority == Some(ManageAuthority::Project)).then(|| (row.role.clone(), row.role_id));
        let mut view = member_view(row, &principal, &access, authority);
        if view.capabilities.change_role {
            view.assignable_roles = grantable
                .iter()
                .filter(|role| role.grantable)
                .filter(|role| {
                    // The space's own owners and admins only restrict:
                    // roles holding nothing the member's doesn't.
                    held.as_ref().is_none_or(|(held_role, held_id)| {
                        let current = grantable_role_reach(&grantable, held_role, *held_id);
                        current.is_some_and(|current| role.reach.within(current))
                    })
                })
                .map(|role| role.value.clone())
                .collect();
        }
        members.push(view);
    }
    Ok(Json(MembersResponse { members }))
}

/// A role `grantable_roles` found: its picker value and what it holds in a
/// project.
#[derive(Clone, Debug)]
struct GrantableRole {
    value: String,
    reach: RoleReach,
    /// Every role of the workspace is listed, so a member's own is found
    /// even when the caller couldn't give it.
    grantable: bool,
}

/// What the member's current role holds in a project, from the roles
/// `grantable_roles` read.
fn grantable_role_reach<'a>(
    roles: &'a [GrantableRole],
    role: &str,
    role_id: Option<Uuid>,
) -> Option<&'a RoleReach> {
    let value = role_id.map_or_else(|| role.to_owned(), |id| id.to_string());
    roles
        .iter()
        .find(|entry| entry.value == value)
        .map(|entry| &entry.reach)
}

/// W1.37: every role of the workspace but Owner, with whether the caller
/// could give it someone in this project, by the test `require_grantable`
/// makes.
async fn grantable_roles(
    state: &AppState,
    caller_actor_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<GrantableRole>, AppError> {
    let mut transaction = crate::db::scoped_tx(&state.pool).await?;
    let roles = sqlx::query_as::<
        _,
        (
            Uuid,
            Uuid,
            String,
            bool,
            Option<Vec<String>>,
            Option<Vec<String>>,
            Vec<String>,
            bool,
        ),
    >(
        r#"
        SELECT project.organization_id, role.id, role.base_role, role.built_in,
               workspace_role_permissions(role.id), role.agent_limit, role.modules_off,
               role.act_within_requester
        FROM projects project
        JOIN workspace_roles role ON role.organization_id = project.organization_id
        WHERE project.id = $1
        ORDER BY role.built_in DESC, role.name
        "#,
    )
    .bind(project_id)
    .fetch_all(&mut *transaction)
    .await?;
    let Some((organization_id, ..)) = roles.first() else {
        return Ok(Vec::new());
    };
    let standing = crate::roles::standing(&mut transaction, *organization_id, caller_actor_id)
        .await?
        .permissions;
    let Some(held) = crate::access::holding_of(
        &mut transaction,
        caller_actor_id,
        crate::access::Scope::Space(project_id),
    )
    .await?
    .map(|holding| holding.permissions()) else {
        return Ok(Vec::new());
    };
    transaction.commit().await?;
    Ok(roles
        .into_iter()
        // Owner is never given here, nor a custom role on it.
        .filter(|(_, _, base_role, ..)| settable_role(base_role))
        .filter_map(
            |(_, id, base_role, built_in, permissions, app_limit, modules_off, within)| {
                let custom = (!built_in).then(|| permissions.clone().unwrap_or_default());
                let grant = RoleGrant::stored(&base_role, custom.as_deref()).ok()?;
                let in_project = crate::roles::project_checked(grant.permissions());
                let reach =
                    RoleReach::stored(&base_role, (permissions, app_limit, modules_off, within))
                        .ok()?;
                Some(GrantableRole {
                    grantable: grant.permissions().is_subset_of(standing)
                        && in_project.is_subset_of(held),
                    reach,
                    value: if built_in { base_role } else { id.to_string() },
                })
            },
        )
        .collect())
}

/// Change someone's role in a Project or remove them (`enabled: false`), or
/// bring them back. Shared by the browser API and MCP; callers record their
/// own audit event.
///
/// Only organization owners and admins manage members, never their own
/// membership, and admins only manage members and viewers. A Project always
/// keeps an owner. Removing someone revokes their credentials there.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn change_member(
    transaction: &mut Transaction<'_, Postgres>,
    caller_actor_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    role: Option<&str>,
    role_id: Option<Uuid>,
    enabled: Option<bool>,
    expected_version: Option<i64>,
) -> Result<ManageAuthority, AppError> {
    if role.is_none() && role_id.is_none() && enabled.is_none() {
        return Err(AppError::Validation("project membership update"));
    }
    if role.is_some() && role_id.is_some() {
        return Err(AppError::Validation("project membership role"));
    }
    if role.is_some_and(|role| !matches!(role, "admin" | "member" | "viewer")) {
        return Err(AppError::Validation("project membership role"));
    }
    if actor_id == caller_actor_id {
        return Err(AppError::Forbidden);
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("m7-membership:{project_id}"))
        .execute(&mut **transaction)
        .await?;
    let access = load_access_for_update(transaction, caller_actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    let authority = manage_authority(caller_actor_id, &access, project_id)?;
    if access.project_archived {
        return Err(AppError::ProjectArchived);
    }

    let target = load_member_for_update(transaction, project_id, actor_id)
        .await?
        .ok_or(AppError::NotFound("project_member"))?;
    let (next_role, next_role_id) = match (role, role_id) {
        (Some(role), _) => (role.to_owned(), None),
        (None, Some(role_id)) => pick_custom_role(transaction, project_id, role_id).await?,
        (None, None) => (target.role.clone(), target.role_id),
    };
    let next_role = next_role.as_str();
    authorize_target(&access, authority, &target, next_role)?;
    let next_enabled = enabled.unwrap_or(target.enabled);
    if authority == ManageAuthority::Project {
        // AWD-100: a space's own owners and admins restrict; giving more,
        // or bringing someone back, stays with the workspace's.
        if next_enabled && !target.enabled {
            return Err(AppError::Forbidden);
        }
        if (next_role != target.role || next_role_id != target.role_id)
            && !role_within(
                transaction,
                target.organization_id,
                (next_role, next_role_id),
                (&target.role, target.role_id),
            )
            .await?
        {
            return Err(AppError::Forbidden);
        }
    }
    let (via_group, via_parent) = derived_seat(transaction, project_id, actor_id).await?;
    if via_group && target.enabled && !next_enabled {
        return Err(if via_parent {
            THROUGH_THE_PARENT
        } else {
            THROUGH_A_GROUP
        });
    }
    // Bringing someone back hands their role out again, so it has to be
    // within what the caller holds, as a role change is.
    if next_role != target.role
        || next_role_id != target.role_id
        || (next_enabled && !target.enabled)
    {
        require_grantable(
            transaction,
            caller_actor_id,
            project_id,
            next_role,
            next_role_id,
        )
        .await?;
    }
    if let Some(expected_version) = expected_version
        && target.version != expected_version
    {
        return Err(AppError::VersionConflict {
            resource: "project_membership",
            current_version: target.version,
        });
    }

    if crate::access::tier::stored_owner(&target.role)
        && (!crate::access::tier::stored_owner(next_role) || !next_enabled)
    {
        lock_and_require_other_owners(transaction, target.organization_id, project_id, actor_id)
            .await?;
    }

    if next_role == target.role && next_role_id == target.role_id && next_enabled == target.enabled
    {
        return Ok(authority);
    }

    let updated = sqlx::query_as::<_, MemberRow>(
        r#"
        UPDATE project_memberships
        SET role = $3, role_id = $7, enabled = $4,
            disabled_by_actor_id = CASE WHEN $4 THEN NULL ELSE $5 END,
            disabled_at = CASE WHEN $4 THEN NULL ELSE now() END,
            version = version + 1, updated_at = now()
        WHERE project_id = $1 AND actor_id = $2 AND version = $6
        RETURNING id, project_id,
          (SELECT organization_id FROM projects WHERE id = $1) AS organization_id,
          actor_id, (SELECT kind FROM actors WHERE id = $2) AS actor_kind,
          (SELECT role FROM organization_memberships
            WHERE organization_id = (SELECT organization_id FROM projects WHERE id = $1)
              AND actor_id = $2) AS organization_role,
          role, custom_role_id(role_id) AS role_id, display_name, handle, enabled, version,
          invited_by_actor_id,
          (SELECT display_name FROM project_memberships inviter
            WHERE inviter.project_id = $1
              AND inviter.actor_id = project_memberships.invited_by_actor_id)
            AS invited_by_display_name,
          accepted_invitation_id, accepted_at::text,
          disabled_by_actor_id, disabled_at::text, created_at::text,
          CASE
            WHEN EXISTS (SELECT 1 FROM execution_profiles profile
              WHERE profile.project_id = $1 AND profile.owner_actor_id = $2
                AND profile.status = 'available') THEN 'ready'
            WHEN EXISTS (SELECT 1 FROM execution_profiles profile
              WHERE profile.project_id = $1 AND profile.owner_actor_id = $2
                AND profile.status <> 'disabled') THEN 'setup_required'
            WHEN EXISTS (SELECT 1 FROM execution_profiles profile
              WHERE profile.project_id = $1 AND profile.owner_actor_id = $2)
              THEN 'disabled'
            ELSE 'not_configured'
          END AS profile_readiness
        "#,
    )
    .bind(project_id)
    .bind(actor_id)
    .bind(next_role)
    .bind(next_enabled)
    .bind(caller_actor_id)
    .bind(target.version)
    .bind(next_role_id)
    .fetch_optional(&mut **transaction)
    .await
    .map_err(map_membership_database_error)?
    .ok_or(AppError::VersionConflict {
        resource: "project_membership",
        current_version: target.version,
    })?;

    if via_group {
        // A role given to someone in through a group makes the seat theirs.
        sqlx::query(
            "UPDATE project_memberships SET via_group = false \
             WHERE project_id = $1 AND actor_id = $2",
        )
        .bind(project_id)
        .bind(actor_id)
        .execute(&mut **transaction)
        .await?;
    }
    if target.enabled && !next_enabled {
        revoke_project_credentials(transaction, project_id, actor_id).await?;
        // A group they're in may still give them the space (K1.27).
        sync_group_seat(transaction, project_id, actor_id).await?;
    }
    notice::send(
        transaction,
        project_id,
        Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
            project_id,
            actor_id,
            version: updated.version,
        }),
    )
    .await?;
    Ok(authority)
}

pub mod expiry;

/// Turns off a space membership whose time has passed (K1.27), as removing
/// someone does; a group they're in may still give them the space.
pub(crate) async fn expire_member(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<(), AppError> {
    let version = sqlx::query_scalar::<_, i64>(
        "UPDATE project_memberships \
         SET enabled = false, disabled_at = now(), disabled_by_actor_id = NULL, \
             version = version + 1, updated_at = now() \
         WHERE project_id = $1 AND actor_id = $2 RETURNING version",
    )
    .bind(project_id)
    .bind(actor_id)
    .fetch_one(&mut **transaction)
    .await?;
    revoke_project_credentials(transaction, project_id, actor_id).await?;
    sync_group_seat(transaction, project_id, actor_id).await?;
    notice::send(
        transaction,
        project_id,
        Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
            project_id,
            actor_id,
            version,
        }),
    )
    .await?;
    Ok(())
}

/// Refused when someone in a space through a group (K1.27) is removed or
/// leaves: the group's grant is what gives them the space.
const THROUGH_A_GROUP: AppError = AppError::Conflict(
    "project_membership",
    "they're in this space through a group: take them out of the group, or the group out of the space",
);

/// Refused when someone in a project because they are in the one it is
/// inside (AWD-221) is removed or leaves: their seat there is what gives
/// them this one.
const THROUGH_THE_PARENT: AppError = AppError::Conflict(
    "project_membership",
    "they're in this project because they're in the one it is inside: take them out there, or give this project its own people",
);

/// Whether `actor_id`'s seat in `project_id` is a derived one (a group's,
/// K1.27, or the parent space's, AWD-221), and whether the parent gave it.
async fn derived_seat(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<(bool, bool), AppError> {
    Ok(sqlx::query_as::<_, (bool, bool)>(
        "SELECT via_group, via_parent FROM project_memberships \
         WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(project_id)
    .bind(actor_id)
    .fetch_optional(&mut **transaction)
    .await?
    .unwrap_or((false, false)))
}

/// Brings `actor_id`'s group seat in `project_id` in step with the group
/// grants there (`space_group_seat_sync`).
pub(crate) async fn sync_group_seat(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT space_group_seat_sync($1, $2)")
        .bind(project_id)
        .bind(actor_id)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// Refuses a project role that would give someone a permission the caller
/// doesn't hold themselves: in the workspace (a narrowed admin can't hand
/// out a plain Member, say), and in this project, where the role is used (a
/// project role narrowed below the workspace one can't be won back by
/// giving more to someone else, such as an agent of theirs).
pub(crate) async fn require_grantable(
    transaction: &mut Transaction<'_, Postgres>,
    caller_actor_id: Uuid,
    project_id: Uuid,
    role: &str,
    role_id: Option<Uuid>,
) -> Result<(), AppError> {
    let (organization_id, permissions) = sqlx::query_as::<_, (Uuid, Option<Vec<String>>)>(
        "SELECT organization_id, workspace_role_permissions($2) FROM projects WHERE id = $1",
    )
    .bind(project_id)
    .bind(role_id)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(AppError::NotFound("project"))?;
    let grant = crate::policy::RoleGrant::stored(role, permissions.as_deref())?;
    let caller = crate::roles::standing(transaction, organization_id, caller_actor_id).await?;
    if !grant.permissions().is_subset_of(caller.permissions) {
        return Err(AppError::Forbidden);
    }
    let held = crate::access::holding_of(
        transaction,
        caller_actor_id,
        crate::access::Scope::Space(project_id),
    )
    .await?
    .ok_or(AppError::Forbidden)?
    .permissions();
    if !crate::roles::project_checked(grant.permissions()).is_subset_of(held) {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// A custom role of the project's workspace, as the built-in role it's
/// based on and its ID. A built-in role's row names just the role. Owner is
/// never picked this way.
pub(crate) async fn pick_custom_role(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    role_id: Uuid,
) -> Result<(String, Option<Uuid>), AppError> {
    let (built_in, base) = sqlx::query_as::<_, (bool, String)>(
        r#"
        SELECT role.built_in, role.base_role
        FROM workspace_roles role
        JOIN projects project ON project.organization_id = role.organization_id
        WHERE project.id = $1 AND role.id = $2
        "#,
    )
    .bind(project_id)
    .bind(role_id)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(AppError::NotFound("role"))?;
    if crate::access::tier::stored_owner(&base) {
        return Err(AppError::Validation("project membership role"));
    }
    Ok((base, (!built_in).then_some(role_id)))
}

/// The built-in roles a membership can be set to: every one but Owner.
fn settable_role(role: &str) -> bool {
    matches!(role, "admin" | "member" | "viewer")
}

fn authorize_access(
    actor_id: Uuid,
    access: &AccessRow,
    project_id: Uuid,
    action: Action,
) -> Result<(), AppError> {
    // Managing members takes the permission in the workspace as well as in
    // the project.
    if !access.organization_enabled
        || !access
            .organization_grant()?
            .permissions()
            .contains(action.permission())
    {
        return Err(AppError::NotFound("project"));
    }
    let grant = RoleGrant::stored(
        &access.project_role,
        access.project_role_permissions.as_deref(),
    )?
    .with_groups(crate::access::group_permissions(
        access.project_group_permissions.as_deref(),
    ));
    if crate::access::membership_allows(
        actor_id,
        project_id,
        grant,
        access.project_enabled,
        action.permission(),
    ) {
        Ok(())
    } else {
        Err(AppError::NotFound("project"))
    }
}

/// Where someone's say over a space's members comes from (AWD-100).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ManageAuthority {
    /// They manage members in the workspace as well as in the space: they
    /// change roles either way and bring people back, by their workspace
    /// tier.
    Workspace,
    /// The space's own owner or admin, who doesn't manage the workspace's
    /// members: in this space only, they restrict the members below them
    /// (a lesser role, or out), people and agents alike. Giving more, or
    /// bringing someone back, takes the workspace's.
    Project,
}

/// Whether the caller may manage this space's members, and by which
/// authority. Either way it takes "manage members" in the space itself
/// (their role there, cut down by an app's limit); the workspace's
/// authority also takes it in the workspace, the space's own an owner or
/// admin role in the space.
fn manage_authority(
    actor_id: Uuid,
    access: &AccessRow,
    project_id: Uuid,
) -> Result<ManageAuthority, AppError> {
    use crate::access::tier;
    let permission = Action::MembershipManage.permission();
    if !access.organization_enabled {
        return Err(AppError::NotFound("project"));
    }
    let grant = RoleGrant::stored(
        &access.project_role,
        access.project_role_permissions.as_deref(),
    )?
    .with_groups(crate::access::group_permissions(
        access.project_group_permissions.as_deref(),
    ));
    if !crate::access::membership_allows(
        actor_id,
        project_id,
        grant,
        access.project_enabled,
        permission,
    ) {
        return Err(AppError::NotFound("project"));
    }
    if access
        .organization_grant()?
        .permissions()
        .contains(permission)
    {
        Ok(ManageAuthority::Workspace)
    } else if tier::stored_high(&access.project_role) {
        Ok(ManageAuthority::Project)
    } else {
        Err(AppError::NotFound("project"))
    }
}

/// Whether the caller's tier reaches someone. By the workspace's
/// authority: an owner reaches anyone, an admin those below admin in the
/// workspace and the project. By the space's own: only those below admin
/// in the workspace, and in the space those below the caller's role there
/// (an owner reaches admins, an admin members and viewers).
fn tier_reaches(
    access: &AccessRow,
    authority: ManageAuthority,
    target_workspace_role: &str,
    target_roles: &[&str],
) -> bool {
    use crate::access::tier;
    let below_admin = |role: &str| {
        matches!(
            tier::of(role),
            Some(crate::policy::MembershipRole::Member | crate::policy::MembershipRole::Viewer)
        )
    };
    match authority {
        ManageAuthority::Workspace => {
            tier::stored_owner(&access.organization_role)
                || (tier::stored_high(&access.organization_role)
                    && below_admin(target_workspace_role)
                    && target_roles.iter().all(|role| below_admin(role)))
        }
        ManageAuthority::Project => {
            let below_caller = |role: &str| {
                if tier::stored_owner(&access.project_role) {
                    !tier::stored_owner(role)
                } else {
                    below_admin(role)
                }
            };
            below_admin(target_workspace_role) && target_roles.iter().all(|role| below_caller(role))
        }
    }
}

fn authorize_target(
    access: &AccessRow,
    authority: ManageAuthority,
    target: &MemberRow,
    next_role: &str,
) -> Result<(), AppError> {
    if tier_reaches(
        access,
        authority,
        &target.organization_role,
        &[&target.role, next_role],
    ) {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

/// What a project role lets its holder do where a project checks it, and
/// what it holds back.
#[derive(Clone, Debug)]
struct RoleReach {
    permissions: crate::policy::PermissionSet,
    /// What apps acting for its holder may do; everything when unset.
    app_limit: crate::policy::PermissionSet,
    modules_off: Vec<String>,
    within_requester: bool,
}

/// A role's row as the workspace keeps it: its permissions
/// (`workspace_role_permissions`), its limit on apps, the modules it turns
/// off, and whether its agents are held to who asked.
type StoredRole = (Option<Vec<String>>, Option<Vec<String>>, Vec<String>, bool);

impl RoleReach {
    /// A built-in role is read from its row too: a workspace may have
    /// edited it, and its stored permissions are what its holders have,
    /// not the defaults.
    fn stored(
        role: &str,
        (permissions, app_limit, modules_off, within_requester): StoredRole,
    ) -> Result<Self, AppError> {
        let grant = RoleGrant::stored(role, permissions.as_deref())?;
        Ok(Self {
            permissions: crate::roles::project_checked(grant.permissions()),
            app_limit: app_limit.map_or_else(crate::policy::PermissionSet::all, |keys| {
                crate::policy::PermissionSet::from_keys(&keys).implied_writes()
            }),
            modules_off,
            within_requester,
        })
    }

    /// Whether this role only restricts someone holding `current` in a
    /// project: the kernel's rule (`roles::Reach::restricts`).
    fn within(&self, current: &Self) -> bool {
        self.reach().restricts(&current.reach())
    }

    fn reach(&self) -> crate::policy::Reach<'_> {
        crate::policy::Reach {
            permissions: self.permissions,
            app_limit: self.app_limit,
            modules_off: &self.modules_off,
            within_requester: self.within_requester,
        }
    }
}

/// Reads a project role (a built-in one, or the custom role `role_id`) as
/// the workspace keeps it.
async fn role_reach(
    connection: &mut PgConnection,
    organization_id: Uuid,
    role: &str,
    role_id: Option<Uuid>,
) -> Result<RoleReach, AppError> {
    let stored = sqlx::query_as::<_, StoredRole>(
        "SELECT workspace_role_permissions(held.id), held.agent_limit, held.modules_off, \
                held.act_within_requester \
         FROM workspace_roles held \
         WHERE held.organization_id = $1 \
           AND CASE WHEN $2::uuid IS NULL THEN held.built_in AND held.key = $3 \
                    ELSE held.id = $2 END",
    )
    .bind(organization_id)
    .bind(role_id)
    .bind(role)
    .fetch_optional(&mut *connection)
    .await?;
    RoleReach::stored(role, stored.unwrap_or((None, None, Vec::new(), false)))
}

/// Whether the role `next` is a restriction of `current` in a project
/// (`RoleReach::within`).
async fn role_within(
    connection: &mut PgConnection,
    organization_id: Uuid,
    next: (&str, Option<Uuid>),
    current: (&str, Option<Uuid>),
) -> Result<bool, AppError> {
    let next = role_reach(connection, organization_id, next.0, next.1).await?;
    let current = role_reach(connection, organization_id, current.0, current.1).await?;
    Ok(next.within(&current))
}

fn member_view(
    row: MemberRow,
    principal: &AuthenticatedActor,
    access: &AccessRow,
    authority: Option<ManageAuthority>,
) -> MemberView {
    let manageable = row.actor_id != principal.actor_id
        && authority.is_some_and(|authority| {
            tier_reaches(access, authority, &row.organization_role, &[&row.role])
        });
    let restores = authority == Some(ManageAuthority::Workspace);
    MemberView {
        id: row.id,
        project_id: row.project_id,
        actor_id: row.actor_id,
        actor_kind: row.actor_kind,
        role: row.role,
        role_id: row.role_id,
        display_name: row.display_name,
        handle: row.handle,
        enabled: row.enabled,
        version: row.version,
        invited_by: row
            .invited_by_actor_id
            .zip(row.invited_by_display_name)
            .map(|(actor_id, display_name)| MemberProvenance {
                actor_id,
                display_name,
            }),
        accepted_invitation_id: row.accepted_invitation_id,
        accepted_at: row.accepted_at,
        disabled_by_actor_id: row.disabled_by_actor_id,
        disabled_at: row.disabled_at,
        created_at: row.created_at,
        execution_profile_readiness: row.profile_readiness,
        capabilities: MemberCapabilities {
            change_role: manageable,
            disable: manageable && row.enabled,
            enable: manageable && restores && !row.enabled,
        },
        assignable_roles: Vec::new(),
    }
}

async fn load_access(
    state: &AppState,
    actor_id: Uuid,
    project_id: Uuid,
) -> Result<Option<AccessRow>, AppError> {
    Ok(sqlx::query_as::<_, AccessRow>(access_sql(false))
        .bind(actor_id)
        .bind(project_id)
        .fetch_optional(crate::db::scoped(&state.pool))
        .await?)
}

async fn load_access_for_update(
    transaction: &mut Transaction<'_, Postgres>,
    actor_id: Uuid,
    project_id: Uuid,
) -> Result<Option<AccessRow>, AppError> {
    Ok(sqlx::query_as::<_, AccessRow>(access_sql(true))
        .bind(actor_id)
        .bind(project_id)
        .fetch_optional(&mut **transaction)
        .await?)
}

fn access_sql(lock: bool) -> &'static str {
    if lock {
        r#"
        SELECT project.archived_at IS NOT NULL AS project_archived,
               organization_membership.role AS organization_role,
               workspace_role_permissions(organization_membership.role_id)
                 AS organization_role_permissions,
               organization_membership.enabled AS organization_enabled,
               project_membership.role AS project_role,
               workspace_role_permissions(project_membership.role_id) AS project_role_permissions,
               space_group_permissions(project_membership.actor_id, project.id)
                 AS project_group_permissions,
               project_membership.enabled AS project_enabled
        FROM projects project
        JOIN organization_memberships organization_membership
          ON organization_membership.organization_id = project.organization_id
         AND organization_membership.actor_id = $1
        JOIN project_memberships project_membership
          ON project_membership.project_id = project.id
         AND project_membership.actor_id = $1
        WHERE project.id = $2
        FOR UPDATE OF project, organization_membership, project_membership
        "#
    } else {
        r#"
        SELECT project.archived_at IS NOT NULL AS project_archived,
               organization_membership.role AS organization_role,
               workspace_role_permissions(organization_membership.role_id)
                 AS organization_role_permissions,
               organization_membership.enabled AS organization_enabled,
               project_membership.role AS project_role,
               workspace_role_permissions(project_membership.role_id) AS project_role_permissions,
               space_group_permissions(project_membership.actor_id, project.id)
                 AS project_group_permissions,
               project_membership.enabled AS project_enabled
        FROM projects project
        JOIN organization_memberships organization_membership
          ON organization_membership.organization_id = project.organization_id
         AND organization_membership.actor_id = $1
        JOIN project_memberships project_membership
          ON project_membership.project_id = project.id
         AND project_membership.actor_id = $1
        WHERE project.id = $2
        "#
    }
}

async fn load_member_for_update(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<Option<MemberRow>, AppError> {
    Ok(sqlx::query_as::<_, MemberRow>(&format!(
        "{} FOR UPDATE OF membership, actor, organization_membership",
        member_query_sql()
    ))
    .bind(project_id)
    .bind(actor_id)
    .fetch_optional(&mut **transaction)
    .await?)
}

fn member_list_sql() -> &'static str {
    concat!(
        "SELECT * FROM (",
        // The reusable projection is bounded to human Users and safe metadata.
        "SELECT membership.id, membership.project_id, project.organization_id, membership.actor_id, actor.kind AS actor_kind, ",
        "organization_membership.role AS organization_role, membership.role, custom_role_id(membership.role_id) AS role_id, membership.display_name, ",
        "membership.handle, membership.enabled, membership.version, membership.invited_by_actor_id, ",
        "inviter.display_name AS invited_by_display_name, membership.accepted_invitation_id, ",
        "membership.accepted_at::text, membership.disabled_by_actor_id, membership.disabled_at::text, ",
        "membership.created_at::text, CASE ",
        "WHEN EXISTS (SELECT 1 FROM execution_profiles profile WHERE profile.project_id = membership.project_id AND profile.owner_actor_id = membership.actor_id AND profile.status = 'available') THEN 'ready' ",
        "WHEN EXISTS (SELECT 1 FROM execution_profiles profile WHERE profile.project_id = membership.project_id AND profile.owner_actor_id = membership.actor_id AND profile.status <> 'disabled') THEN 'setup_required' ",
        "WHEN EXISTS (SELECT 1 FROM execution_profiles profile WHERE profile.project_id = membership.project_id AND profile.owner_actor_id = membership.actor_id) THEN 'disabled' ",
        "ELSE 'not_configured' END AS profile_readiness ",
        "FROM project_memberships membership JOIN projects project ON project.id = membership.project_id ",
        "JOIN actors actor ON actor.id = membership.actor_id AND actor.kind IN ('human', 'external_agent', 'integration') ", // kind-check: mechanical (accounts that sign in: people, agents and apps; the system and workers aren't members to list)
        "LEFT JOIN users user_account ON user_account.actor_id = actor.id ",
        "JOIN organization_memberships organization_membership ON organization_membership.organization_id = project.organization_id AND organization_membership.actor_id = actor.id ",
        "LEFT JOIN project_memberships inviter ON inviter.project_id = membership.project_id AND inviter.actor_id = membership.invited_by_actor_id ",
        "WHERE membership.project_id = $1",
        ") bounded_members ORDER BY enabled DESC, created_at, actor_id"
    )
}

fn member_query_sql() -> &'static str {
    r#"
    SELECT membership.id, membership.project_id, project.organization_id, membership.actor_id, actor.kind AS actor_kind,
           organization_membership.role AS organization_role, membership.role,
           custom_role_id(membership.role_id) AS role_id, membership.display_name, membership.handle, membership.enabled, membership.version,
           membership.invited_by_actor_id, inviter.display_name AS invited_by_display_name,
           membership.accepted_invitation_id, membership.accepted_at::text,
           membership.disabled_by_actor_id, membership.disabled_at::text,
           membership.created_at::text,
           CASE
             WHEN EXISTS (SELECT 1 FROM execution_profiles profile
               WHERE profile.project_id = membership.project_id
                 AND profile.owner_actor_id = membership.actor_id
                 AND profile.status = 'available') THEN 'ready'
             WHEN EXISTS (SELECT 1 FROM execution_profiles profile
               WHERE profile.project_id = membership.project_id
                 AND profile.owner_actor_id = membership.actor_id
                 AND profile.status <> 'disabled') THEN 'setup_required'
             WHEN EXISTS (SELECT 1 FROM execution_profiles profile
               WHERE profile.project_id = membership.project_id
                 AND profile.owner_actor_id = membership.actor_id) THEN 'disabled'
             ELSE 'not_configured'
           END AS profile_readiness
    FROM project_memberships membership
    JOIN projects project ON project.id = membership.project_id
    JOIN actors actor ON actor.id = membership.actor_id AND actor.kind IN ('human', 'external_agent', 'integration') -- // kind-check: mechanical (accounts that sign in: people, agents and apps; the system and workers aren't members to list)
    LEFT JOIN users user_account ON user_account.actor_id = actor.id
    JOIN organization_memberships organization_membership
      ON organization_membership.organization_id = project.organization_id
     AND organization_membership.actor_id = actor.id
    LEFT JOIN project_memberships inviter
      ON inviter.project_id = membership.project_id
     AND inviter.actor_id = membership.invited_by_actor_id
    WHERE membership.project_id = $1 AND membership.actor_id = $2
    "#
}

async fn lock_and_require_other_owners(
    transaction: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<(), AppError> {
    let organization_owners = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM organization_memberships WHERE organization_id = $1 AND role = $2 AND enabled FOR UPDATE",
    )
    .bind(organization_id)
    .bind(crate::access::tier::OWNER)
    .fetch_all(&mut **transaction)
    .await?;
    let project_owners = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM project_memberships WHERE project_id = $1 AND role = $2 AND enabled AND NOT via_parent FOR UPDATE",
    )
    .bind(project_id)
    .bind(crate::access::tier::OWNER)
    .fetch_all(&mut **transaction)
    .await?;
    if !organization_owners.iter().any(|owner| *owner != actor_id)
        || !project_owners.iter().any(|owner| *owner != actor_id)
    {
        return Err(AppError::Conflict(
            "project_membership",
            "the last enabled owner cannot be changed",
        ));
    }
    Ok(())
}

async fn revoke_project_credentials(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<(), AppError> {
    // K1.6: an agent connection's credential belongs to the workspace; the
    // project it was first added to only anchors it, so leaving that project
    // closes the project (checked on every call) without signing it out.
    sqlx::query(
        "UPDATE account_credentials SET status = 'revoked', version = version + 1, revoked_at = now(), updated_at = now() WHERE project_id = $1 AND actor_id = $2 AND status = 'active' AND external_agent_connection_id IS NULL",
    )
    .bind(project_id)
    .bind(actor_id)
    .execute(&mut **transaction)
    .await?;
    sqlx::query(
        "UPDATE mcp_oauth_grants SET revoked_at = now() WHERE project_id = $1 AND actor_id = $2 AND revoked_at IS NULL",
    )
    .bind(project_id)
    .bind(actor_id)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn map_membership_database_error(error: sqlx::Error) -> AppError {
    if matches!(
        &error,
        sqlx::Error::Database(database)
            if database.constraint() == Some("project_memberships_active_handle_unique")
    ) {
        AppError::Conflict("project_membership", "handle already exists")
    } else {
        AppError::Database(error)
    }
}

#[derive(Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct MemberCandidate {
    actor_id: Uuid,
    actor_kind: String,
    display_name: String,
    handle: String,
    /// Who else manages it, by name, for an agent or app (named managers,
    /// its owner, and whoever manages every agent in the workspace that
    /// owns it): they can act as it, so adding it shares the project with
    /// them (ruling R60).
    #[sqlx(skip)]
    managed_by: Vec<String>,
    /// People outside this workspace manage it too: it belongs to another
    /// workspace, or to someone who isn't a member here. Said without
    /// naming them (AWD-261).
    managed_elsewhere: bool,
}

async fn member_candidates(
    State(state): State<AppState>,
    principal: AuthenticatedActor,
    ApiPath(project_id): ApiPath<Uuid>,
) -> Result<Json<Vec<MemberCandidate>>, AppError> {
    let access = load_access(&state, principal.actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_access(
        principal.actor_id,
        &access,
        project_id,
        Action::MembershipManage,
    )?;
    let candidates = crate::db::scoped_one(&state.pool, async |connection| {
        let mut candidates = sqlx::query_as::<_, MemberCandidate>(r#"
        SELECT profile.actor_id, actor.kind AS actor_kind, profile.display_name, profile.handle,
          COALESCE(actor.owner_workspace_id <> project.organization_id, false)
          OR (actor.owner_account_id IS NOT NULL AND NOT EXISTS (
                SELECT 1 FROM organization_memberships owner_seat
                WHERE owner_seat.organization_id = project.organization_id
                  AND owner_seat.actor_id = actor.owner_account_id AND owner_seat.enabled))
          OR EXISTS (
                SELECT 1 FROM account_managers manager
                WHERE manager.account_id = actor.id AND NOT EXISTS (
                    SELECT 1 FROM organization_memberships manager_seat
                    WHERE manager_seat.organization_id = project.organization_id
                      AND manager_seat.actor_id = manager.manager_account_id)) AS managed_elsewhere
        FROM projects project
        JOIN organization_actor_profiles profile ON profile.organization_id = project.organization_id
        JOIN actors actor ON actor.id = profile.actor_id AND actor.status = 'active'
        JOIN organization_memberships om ON om.organization_id = profile.organization_id
          AND om.actor_id = profile.actor_id AND om.enabled
        LEFT JOIN users u ON u.actor_id = actor.id
        WHERE project.id = $1 AND actor.kind IN ('human', 'external_agent', 'integration') -- // kind-check: mechanical (accounts that sign in: people, agents and apps)
          AND (actor.kind <> 'human' OR u.status = 'active') -- // kind-check: mechanical (a person signs in with an active user account)
          AND NOT EXISTS (SELECT 1 FROM project_memberships pm WHERE pm.project_id = $1 AND pm.actor_id = actor.id)
        ORDER BY profile.display_name, actor.id LIMIT 200
    "#).bind(project_id).fetch_all(&mut *connection).await?;
        let listed = candidates
            .iter()
            .map(|candidate| candidate.actor_id)
            .collect::<Vec<_>>();
        // Everyone `access::may_manage_account` lets manage it: its named
        // managers, the account that owns it, and for one a workspace owns,
        // whoever manages every agent there. Only members of this workspace
        // are named; `managed_elsewhere` stands for the rest.
        let managers = sqlx::query_as::<_, (Uuid, String)>(
            r#"
            SELECT who.account_id, profile.display_name
            FROM (
                SELECT manager.account_id, manager.manager_account_id AS manager_id
                FROM account_managers manager
                WHERE manager.account_id = ANY($2)
                UNION
                SELECT account.id, account.owner_account_id
                FROM actors account
                WHERE account.id = ANY($2) AND account.owner_account_id IS NOT NULL
                UNION
                SELECT account.id, holder.actor_id
                FROM actors account
                JOIN organization_memberships holder
                  ON holder.organization_id = account.owner_workspace_id AND holder.enabled
                 AND role_allows(holder.role, holder.role_id, 'agents.manage_any')
                WHERE account.id = ANY($2)
            ) who
            JOIN projects project ON project.id = $1
            JOIN organization_memberships here
              ON here.organization_id = project.organization_id
             AND here.actor_id = who.manager_id AND here.enabled
            JOIN organization_actor_profiles profile
              ON profile.organization_id = project.organization_id
             AND profile.actor_id = who.manager_id
            WHERE who.manager_id <> $3
            ORDER BY lower(profile.display_name), who.manager_id
            "#,
        )
        .bind(project_id)
        .bind(&listed)
        .bind(principal.actor_id)
        .fetch_all(&mut *connection)
        .await?;
        for (account, name) in managers {
            if let Some(candidate) = candidates
                .iter_mut()
                .find(|candidate| candidate.actor_id == account)
            {
                candidate.managed_by.push(name);
            }
        }
        Ok::<_, sqlx::Error>(candidates)
    })
    .await?;
    Ok(Json(candidates))
}

pub(crate) struct AddedMember {
    /// False when they were already a member with that role.
    pub(crate) inserted: bool,
}

/// Add someone from the organization to a Project as a member or viewer.
/// Shared by the browser API and MCP; callers record their own audit event.
/// Someone already in the Project with another role, or removed, is a
/// conflict: change them with `change_member` instead.
pub(crate) async fn add_member(
    tx: &mut Transaction<'_, Postgres>,
    caller_actor_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
    role: &str,
    role_id: Option<Uuid>,
) -> Result<AddedMember, AppError> {
    let (role, role_id) = match role_id {
        None => (role.to_owned(), None),
        Some(role_id) => pick_custom_role(tx, project_id, role_id).await?,
    };
    let role = role.as_str();
    if !matches!(role, "member" | "viewer") {
        return Err(AppError::Validation("membership role"));
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("m7-membership:{project_id}"))
        .execute(&mut **tx)
        .await?;
    let access = load_access_for_update(tx, caller_actor_id, project_id)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    authorize_access(
        caller_actor_id,
        &access,
        project_id,
        Action::MembershipManage,
    )?;
    require_grantable(tx, caller_actor_id, project_id, role, role_id).await?;
    if access.project_archived {
        return Err(AppError::ProjectArchived);
    }
    let candidate = sqlx::query_as::<_, (Uuid, String, String)>(r#"
        SELECT p.organization_id, profile.display_name, profile.handle
        FROM projects p
        JOIN organization_actor_profiles profile ON profile.organization_id = p.organization_id AND profile.actor_id = $2
        JOIN organization_memberships om ON om.organization_id = p.organization_id AND om.actor_id = $2 AND om.enabled
        JOIN actors a ON a.id = $2 AND a.status = 'active' AND a.kind IN ('human', 'external_agent', 'integration') -- // kind-check: mechanical (accounts that sign in: people, agents and apps)
        WHERE p.id = $1 AND (a.kind <> 'human' OR EXISTS (SELECT 1 FROM users u WHERE u.actor_id = a.id AND u.status = 'active')) -- // kind-check: mechanical (a person signs in with an active user account)
        FOR SHARE OF om, a
    "#).bind(project_id).bind(actor_id).fetch_optional(&mut **tx).await?
        .ok_or(AppError::NotFound("workspace member"))?;
    // Someone in through a group gets a seat of their own (K1.27).
    sqlx::query(
        "UPDATE project_memberships SET via_group = false, role = $3, role_id = $4, \
         version = version + 1, updated_at = now() \
         WHERE project_id = $1 AND actor_id = $2 AND via_group AND enabled",
    )
    .bind(project_id)
    .bind(actor_id)
    .bind(role)
    .bind(role_id)
    .execute(&mut **tx)
    .await?;
    let inserted = sqlx::query(r#"
        INSERT INTO project_memberships (id, project_id, actor_id, role, role_id, display_name, handle, invited_by_actor_id)
        VALUES ($1,$2,$3,$4,$8,$5,$6,$7) ON CONFLICT (project_id, actor_id) DO NOTHING
    "#).bind(Uuid::now_v7()).bind(project_id).bind(actor_id).bind(role)
        .bind(candidate.1).bind(candidate.2).bind(caller_actor_id).bind(role_id).execute(&mut **tx).await?;
    let member = load_member_for_update(tx, project_id, actor_id)
        .await?
        .ok_or(AppError::NotFound("member"))?;
    if !member.enabled || member.role != role || member.role_id != role_id {
        return Err(AppError::Conflict(
            "membership",
            "member already exists; use its current version to change access",
        ));
    }
    let inserted = inserted.rows_affected() > 0;
    if inserted {
        crate::roles::apply_arrival_defaults(tx, project_id, actor_id, caller_actor_id).await?;
        notice::send(
            tx,
            project_id,
            Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
                project_id,
                actor_id,
                version: member.version,
            }),
        )
        .await?;
    }
    Ok(AddedMember { inserted })
}

/// What joining or leaving did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SelfChange {
    /// Nothing to do: already a member (or already gone).
    Unchanged,
    Changed,
}

/// K4.8: someone joins a project or team space open to the workspace, as a
/// member (or a viewer, when their workspace role holds less than a
/// member's). A space only its members find is joined by being added. Someone
/// removed from it isn't let back in this way.
pub(crate) async fn join(
    tx: &mut Transaction<'_, Postgres>,
    account: Uuid,
    space: Uuid,
) -> Result<SelfChange, AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("m7-membership:{space}"))
        .execute(&mut **tx)
        .await?;
    let open = sqlx::query_as::<_, (Uuid, String, String)>(
        r#"
        SELECT space.workspace_id, profile.display_name, profile.handle
        FROM spaces space
        JOIN organization_actor_profiles profile
          ON profile.organization_id = space.workspace_id AND profile.actor_id = $2
        WHERE space.id = $1 AND space.archived_at IS NULL
          AND space.visibility = $3 AND space.kind = ANY($4)
          AND space_readable_by(space.id, $2)
        FOR SHARE OF space
        "#,
    )
    .bind(space)
    .bind(account)
    .bind(crate::spaces::SpaceVisibility::Workspace.stored())
    .bind([
        crate::spaces::SpaceKind::Project.stored(),
        crate::spaces::SpaceKind::Team.stored(),
    ])
    .fetch_optional(&mut **tx)
    .await?;
    let Some((workspace, display_name, handle)) = open else {
        return Err(AppError::NotFound("space"));
    };
    if let Some(enabled) = sqlx::query_scalar::<_, bool>(
        "SELECT enabled FROM project_memberships WHERE project_id = $1 AND actor_id = $2",
    )
    .bind(space)
    .bind(account)
    .fetch_optional(&mut **tx)
    .await?
    {
        return if enabled {
            Ok(SelfChange::Unchanged)
        } else {
            Err(AppError::Refused {
                field: "spaceId",
                message: "You were removed from this space. Ask someone who manages it to add you back.",
            })
        };
    }
    let held = crate::roles::standing(tx, workspace, account).await?;
    let member = RoleGrant::stored("member", None::<&[String]>)?;
    let role = if crate::roles::project_checked(member.permissions()).is_subset_of(held.permissions)
    {
        "member"
    } else {
        "viewer"
    };
    let membership = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle)
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING version
        "#,
    )
    .bind(Uuid::now_v7())
    .bind(space)
    .bind(account)
    .bind(role)
    .bind(display_name)
    .bind(handle)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_membership_database_error)?;
    crate::roles::apply_arrival_defaults(tx, space, account, account).await?;
    notice::send(
        tx,
        space,
        Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
            project_id: space,
            actor_id: account,
            version: membership,
        }),
    )
    .await?;
    Ok(SelfChange::Changed)
}

/// K4.8: someone leaves a project or team space they're in. A space always
/// keeps an enabled owner, so its last owner hands it over first. Their
/// credentials held to it stop.
pub(crate) async fn leave(
    tx: &mut Transaction<'_, Postgres>,
    account: Uuid,
    space: Uuid,
) -> Result<SelfChange, AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("m7-membership:{space}"))
        .execute(&mut **tx)
        .await?;
    let kind = sqlx::query_scalar::<_, String>("SELECT kind FROM spaces WHERE id = $1 FOR SHARE")
        .bind(space)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AppError::NotFound("space"))?;
    if !matches!(
        crate::spaces::SpaceKind::from_stored(&kind),
        Some(crate::spaces::SpaceKind::Project | crate::spaces::SpaceKind::Team)
    ) {
        return Err(AppError::Refused {
            field: "spaceId",
            message: "Only a project or team space can be left; everyone in the workspace is in its own space.",
        });
    }
    let Some((role, enabled, via_group, via_parent)) =
        sqlx::query_as::<_, (String, bool, bool, bool)>(
            "SELECT role, enabled, via_group, via_parent FROM project_memberships \
         WHERE project_id = $1 AND actor_id = $2 FOR UPDATE",
        )
        .bind(space)
        .bind(account)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(SelfChange::Unchanged);
    };
    if !enabled {
        return Ok(SelfChange::Unchanged);
    }
    if via_group {
        return Err(if via_parent {
            THROUGH_THE_PARENT
        } else {
            THROUGH_A_GROUP
        });
    }
    let owner = crate::policy::MembershipRole::Owner.key();
    // The owner tier, by its stored key: a space keeps one.
    if crate::policy::MembershipRole::parse(&role) == Some(crate::policy::MembershipRole::Owner) {
        let others = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM project_memberships \
             WHERE project_id = $1 AND role = $3 AND enabled AND NOT via_parent \
               AND actor_id <> $2",
        )
        .bind(space)
        .bind(account)
        .bind(owner)
        .fetch_one(&mut **tx)
        .await?;
        if others == 0 {
            return Err(AppError::Conflict(
                "project_membership",
                "the last enabled owner cannot leave",
            ));
        }
    }
    let version = sqlx::query_scalar::<_, i64>(
        r#"
        UPDATE project_memberships
        SET enabled = false, disabled_by_actor_id = $2, disabled_at = now(),
            version = version + 1, updated_at = now()
        WHERE project_id = $1 AND actor_id = $2
        RETURNING version
        "#,
    )
    .bind(space)
    .bind(account)
    .fetch_one(&mut **tx)
    .await?;
    revoke_project_credentials(tx, space, account).await?;
    sync_group_seat(tx, space, account).await?;
    notice::send(
        tx,
        space,
        Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
            project_id: space,
            actor_id: account,
            version,
        }),
    )
    .await?;
    Ok(SelfChange::Changed)
}
