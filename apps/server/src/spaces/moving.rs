//! Putting something in another space (AWD-340): who can open what is in
//! a space, to show before and after a move, and the check that the caller
//! may put a thing of some kind there. Artifacts and the Docs tree share
//! both, so a move reads the same whatever is moved.

use std::borrow::Cow;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use uuid::Uuid;

use super::SpaceKind;
use crate::{
    error::AppError,
    ops::{OpCall, OpError, Perm},
};

/// Who can open what is in a space: whoever reads the space.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "SpaceAudience")]
pub struct Audience {
    #[schemars(with = "String")]
    pub space_id: Uuid,
    pub space_name: String,
    pub space_kind: SpaceKind,
    /// It is someone's own space: only they can open what is in it.
    pub private: bool,
    /// How many accounts are members of the space.
    pub members: i64,
    /// Anyone in the workspace who can browse its spaces can open it too.
    pub open_to_workspace: bool,
}

/// The audience of `space_id`.
pub async fn audience_of(
    connection: &mut sqlx::PgConnection,
    space_id: Uuid,
) -> Result<Audience, AppError> {
    let (name, kind, open, members) = sqlx::query_as::<_, (String, String, bool, i64)>(
        "SELECT space.name, space.kind, space.visibility = 'workspace', \
                (SELECT count(*) FROM project_memberships member \
                 WHERE member.project_id = space.id AND member.enabled) \
         FROM projects space WHERE space.id = $1",
    )
    .bind(space_id)
    .fetch_one(&mut *connection)
    .await?;
    let space_kind = SpaceKind::from_stored(&kind).unwrap_or(SpaceKind::Project);
    Ok(Audience {
        space_id,
        space_name: name,
        space_kind,
        private: space_kind == SpaceKind::Personal,
        members,
        open_to_workspace: open && matches!(space_kind, SpaceKind::Project | SpaceKind::Team),
    })
}

/// Checks the caller may put a thing in another space of this workspace:
/// the space is one they can read and isn't archived, their role there
/// holds `permission`, and `module` is on there. A space they can't see, or
/// one of another workspace, isn't found. `doing` names the operation, as
/// its refusal reads.
pub async fn may_put_in(
    call: &mut OpCall<'_>,
    space_id: Uuid,
    permission: Perm,
    module: &str,
    doing: &str,
) -> Result<(), OpError> {
    let caller = &call.ctx.caller;
    let workspace_id = call.ctx.workspace_id;
    let account = call.account_id();
    let tx = call.tx().await?;
    let there = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM projects space \
                        WHERE space.id = $1 AND space.organization_id = $2 \
                          AND space.archived_at IS NULL AND space_readable_by(space.id, $3))",
    )
    .bind(space_id)
    .bind(workspace_id)
    .bind(account)
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)?;
    if !there {
        return Err(OpError::not_found("That space"));
    }
    crate::ops::also_needs(
        tx,
        caller,
        crate::access::Target::Space(space_id),
        permission,
        doing,
    )
    .await?;
    let on = crate::modules::state::for_project(tx, space_id, account)
        .await?
        .is_some_and(|modules| modules.contains(module));
    if on {
        return Ok(());
    }
    let name = crate::modules::manifest::core()
        .iter()
        .find(|manifest| manifest.id == module)
        .map_or(module, |manifest| manifest.name.as_str());
    Err(OpError::Invalid {
        field: Cow::Borrowed("toSpaceId"),
        message: Cow::Owned(format!(
            "{name} is turned off in that space. Turn it on there, or pick another space."
        )),
    })
}
