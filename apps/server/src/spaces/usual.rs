//! The accounts a workspace adds to every new project (AWD-272):
//! `usual_member_list`, `usual_member_set` and `usual_member_remove`, and
//! what `space_create` does with them.
//!
//! The list is only read when a project is made. It never touches a project
//! that is already there, so someone taken out of one stays out. Whoever
//! makes the project adds them, by the rules of `space_member_add`: someone
//! who may not add members makes a project without them.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    events::{Audience, NewEvent, catalog::SETTING_CHANGED},
    memberships,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted},
};

pub fn register_ops(registry: &mut Registry) {
    registry.add::<UsualMemberList>();
    registry.add::<UsualMemberSet>();
    registry.add::<UsualMemberRemove>();
}

/// How many accounts one workspace may list.
const MOST: usize = 50;

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UsualRole {
    Member,
    Viewer,
}

impl UsualRole {
    const fn stored(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Viewer => "viewer",
        }
    }
}

/// An account every new project starts with.
#[derive(Clone, Debug, JsonSchema, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct UsualMemberView {
    #[schemars(with = "String")]
    pub account_id: Uuid,
    pub name: String,
    pub handle: String,
    /// What sort of account it is, for showing it.
    pub kind: String,
    /// The role it starts with: `member` or `viewer`.
    pub role: String,
}

#[derive(Debug, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsualMemberListing {
    pub members: Vec<UsualMemberView>,
}

/// The workspace's list, without anyone who has left the workspace since.
async fn listed(
    connection: &mut PgConnection,
    workspace: Uuid,
) -> Result<Vec<UsualMemberView>, AppError> {
    Ok(sqlx::query_as::<_, UsualMemberView>(
        "SELECT usual.account_id, profile.display_name AS name, profile.handle, account.kind, \
                usual.role \
         FROM usual_members usual \
         JOIN organization_memberships seat ON seat.organization_id = usual.workspace_id \
          AND seat.actor_id = usual.account_id AND seat.enabled \
         JOIN organization_actor_profiles profile \
           ON profile.organization_id = usual.workspace_id \
          AND profile.actor_id = usual.account_id \
         JOIN actors account ON account.id = usual.account_id AND account.status = 'active' \
         WHERE usual.workspace_id = $1 \
         ORDER BY lower(profile.display_name), usual.account_id",
    )
    .bind(workspace)
    .fetch_all(&mut *connection)
    .await?)
}

/// The account `text` names among the workspace's members: its id or
/// @handle.
async fn account_named(
    connection: &mut PgConnection,
    workspace: Uuid,
    text: &str,
) -> Result<Uuid, OpError> {
    let text = text.trim();
    sqlx::query_scalar::<_, Uuid>(
        "SELECT profile.actor_id FROM organization_actor_profiles profile \
         JOIN organization_memberships seat ON seat.organization_id = profile.organization_id \
          AND seat.actor_id = profile.actor_id AND seat.enabled \
         WHERE profile.organization_id = $1 \
           AND (profile.actor_id::text = $2 OR lower(profile.handle) = lower($3)) \
         LIMIT 1",
    )
    .bind(workspace)
    .bind(text)
    .bind(text.trim_start_matches('@'))
    .fetch_optional(&mut *connection)
    .await
    .map_err(AppError::from)?
    .ok_or_else(|| OpError::not_found("That account in this workspace"))
}

/// Which of the list a new project takes: everyone on it, or those named.
/// A name that isn't on the list is refused rather than passed over.
fn chosen(
    listed: Vec<UsualMemberView>,
    named: Option<&[String]>,
) -> Result<Vec<UsualMemberView>, OpError> {
    let Some(named) = named else {
        return Ok(listed);
    };
    let is = |member: &UsualMemberView, text: &str| {
        let text = text.trim();
        member.account_id.to_string() == text.to_lowercase()
            || member.handle.to_lowercase() == text.trim_start_matches('@').to_lowercase()
    };
    if let Some(unknown) = named
        .iter()
        .find(|text| !listed.iter().any(|member| is(member, text)))
    {
        return Err(OpError::Invalid {
            field: "usualMembers".into(),
            message: format!(
                "\"{}\" isn't one of the accounts new projects start with (usual_member_list). \
                 Add anyone else with space_member_add.",
                unknown.chars().take(80).collect::<String>()
            )
            .into(),
        });
    }
    Ok(listed
        .into_iter()
        .filter(|member| named.iter().any(|text| is(member, text)))
        .collect())
}

/// Adds the usual accounts to the project `creator` just made, and answers
/// with those it added. Someone who may not add members gets a project of
/// their own instead of an error, unless they named the accounts.
pub(super) async fn welcome(
    tx: &mut Transaction<'_, Postgres>,
    creator: Uuid,
    workspace: Uuid,
    space: Uuid,
    named: Option<&[String]>,
) -> Result<Vec<UsualMemberView>, OpError> {
    let mut added = Vec::new();
    for member in chosen(listed(tx, workspace).await?, named)? {
        if member.account_id == creator {
            continue;
        }
        match memberships::add_member(tx, creator, space, member.account_id, &member.role, None)
            .await
        {
            Ok(_) => added.push(member),
            // To someone who may not add members there the space isn't
            // found; here they just made it.
            Err(AppError::Forbidden | AppError::NotFound("project")) => {
                if named.is_some() {
                    return Err(super::members::refused(AppError::Forbidden));
                }
            }
            Err(error) => return Err(super::members::refused(error)),
        }
    }
    Ok(added)
}

/// Tells the workspace its list changed; who is on it is read, not sent.
async fn changed(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    caller: Uuid,
) -> Result<(), AppError> {
    let mut event = NewEvent::thing(&SETTING_CHANGED, workspace, "", Uuid::nil())
        .audience(Audience::Workspace)
        .workspace(workspace)
        .actor(caller)
        .payload(json!({ "key": "usual_members", "scope": "workspace" }));
    event.thing = None;
    event.space_id = None;
    crate::events::emit(tx, event).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// usual_member_list

pub struct UsualMemberList;

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsualMemberListInput {}

impl Targeted for UsualMemberListInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for UsualMemberList {
    const NAME: &'static str = "usual_member_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List who new projects start with";
    const DESCRIPTION: &'static str = "The accounts this workspace adds to every new project, \
        with the role each one gets. space_create adds them unless usualMembers says otherwise; \
        projects that are already there don't change.";

    type Input = UsualMemberListInput;
    type Output = UsualMemberListing;

    async fn run(
        call: &mut OpCall<'_>,
        _input: UsualMemberListInput,
    ) -> Result<UsualMemberListing, OpError> {
        let workspace = call.ctx.workspace_id;
        let tx = call.tx().await?;
        Ok(UsualMemberListing {
            members: listed(tx, workspace).await?,
        })
    }
}

// ---------------------------------------------------------------------------
// usual_member_set

pub struct UsualMemberSet;

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsualMemberSetInput {
    /// Who: an account's id or @handle in this workspace.
    pub account: String,
    /// The role they start with in a new project: `member` or `viewer`.
    pub role: UsualRole,
}

impl Targeted for UsualMemberSetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for UsualMemberSet {
    const NAME: &'static str = "usual_member_set";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = Some(Perm::MembersManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["setting.changed"];
    const TITLE: &'static str = "Add an account to every new project";
    const DESCRIPTION: &'static str = "Have every project made from now on start with this \
        account, as a member or a viewer; call it again to change the role. Whoever makes a \
        project sees the list and can leave accounts out, and a project inside another that \
        takes that one's people keeps to those. Projects that are already there don't change: \
        use space_member_add there. Returns the whole list.";

    type Input = UsualMemberSetInput;
    type Output = UsualMemberListing;

    async fn run(
        call: &mut OpCall<'_>,
        input: UsualMemberSetInput,
    ) -> Result<UsualMemberListing, OpError> {
        let workspace = call.ctx.workspace_id;
        let caller = call.account_id();
        let tx = call.tx().await?;
        let account = account_named(tx, workspace, &input.account).await?;
        let already = listed(tx, workspace).await?;
        if already.len() >= MOST && !already.iter().any(|member| member.account_id == account) {
            return Err(OpError::Invalid {
                field: "account".into(),
                message: format!(
                    "New projects can start with up to {MOST} accounts. Take one off first."
                )
                .into(),
            });
        }
        sqlx::query(
            "INSERT INTO usual_members (workspace_id, account_id, role, added_by_account_id) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (workspace_id, account_id) DO UPDATE SET role = EXCLUDED.role",
        )
        .bind(workspace)
        .bind(account)
        .bind(input.role.stored())
        .bind(caller)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
        changed(tx, workspace, caller).await?;
        let members = listed(tx, workspace).await?;
        call.audit_target("account", account, json!({ "role": input.role }));
        Ok(UsualMemberListing { members })
    }
}

// ---------------------------------------------------------------------------
// usual_member_remove

pub struct UsualMemberRemove;

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsualMemberRemoveInput {
    /// Who: an account's id or @handle in this workspace.
    pub account: String,
}

impl Targeted for UsualMemberRemoveInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

impl Operation for UsualMemberRemove {
    const NAME: &'static str = "usual_member_remove";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<Perm> = Some(Perm::MembersManage);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const EMITS: &'static [&'static str] = &["setting.changed"];
    const TITLE: &'static str = "Stop adding an account to new projects";
    const DESCRIPTION: &'static str = "Projects made from now on no longer start with this \
        account. It stays in the projects it is in. Returns the whole list.";

    type Input = UsualMemberRemoveInput;
    type Output = UsualMemberListing;

    async fn run(
        call: &mut OpCall<'_>,
        input: UsualMemberRemoveInput,
    ) -> Result<UsualMemberListing, OpError> {
        let workspace = call.ctx.workspace_id;
        let caller = call.account_id();
        let tx = call.tx().await?;
        let account = account_named(tx, workspace, &input.account).await?;
        sqlx::query("DELETE FROM usual_members WHERE workspace_id = $1 AND account_id = $2")
            .bind(workspace)
            .bind(account)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
        changed(tx, workspace, caller).await?;
        let members = listed(tx, workspace).await?;
        call.audit_target("account", account, json!({}));
        Ok(UsualMemberListing { members })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: u128, handle: &str) -> UsualMemberView {
        UsualMemberView {
            account_id: Uuid::from_u128(id),
            name: handle.to_owned(),
            handle: handle.to_owned(),
            kind: "external_agent".to_owned(),
            role: "member".to_owned(),
        }
    }

    #[test]
    fn a_new_project_takes_everyone_nobody_or_those_named() {
        let list = vec![member(1, "ada"), member(2, "robin")];
        let handles = |named: Option<Vec<String>>| {
            chosen(list.clone(), named.as_deref())
                .map(|members| members.into_iter().map(|m| m.handle).collect::<Vec<_>>())
        };
        assert_eq!(handles(None).expect("all"), ["ada", "robin"]);
        assert!(handles(Some(vec![])).expect("none").is_empty());
        assert_eq!(
            handles(Some(vec![" @Robin ".into()])).expect("by handle"),
            ["robin"]
        );
        assert_eq!(
            handles(Some(vec![Uuid::from_u128(1).to_string()])).expect("by id"),
            ["ada"]
        );
        assert!(handles(Some(vec!["someone".into()])).is_err());
    }
}
