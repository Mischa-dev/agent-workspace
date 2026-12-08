//! The pure core of a decision (K1 §3.5): what the caller holds where the
//! call acts, what the call needs, and what the credential allows in; allow
//! or deny out. No database, and no account kind: the same holding gives the
//! same answer for a person, an agent or an app (guard 4).

use crate::permissions::{Level, PERMISSIONS, Permission, PermissionSet};

/// Which modules are on in a place, for the one question a decision asks.
pub trait Switches {
    fn on(&self, module: &str) -> bool;
}

/// What a caller holds where a call acts, after every narrowing
/// (`holding::permissions`), as far as a decision reads it.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    pub permissions: PermissionSet,
    /// The holding was narrowed by a delegation limit (an app acting for
    /// the account), which a refusal names.
    pub delegated: bool,
    /// The modules on there for this caller; `None` when the place has no
    /// module set of its own.
    pub modules: Option<&'a dyn Switches>,
}

/// What the credential a call came through allows, apart from the role.
#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Credential {
    pub reads: bool,
    pub writes: bool,
}

impl Credential {
    pub const FULL: Self = Self {
        reads: true,
        writes: true,
    };
}

/// What a call needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Need {
    /// The permission; `None` means "may see the target".
    pub permission: Option<Permission>,
    /// The module that must be on where it acts.
    pub module: Option<&'static str>,
    /// Whether the call changes anything.
    pub writes: bool,
}

impl Need {
    pub const SEE: Self = Self {
        permission: None,
        module: None,
        writes: false,
    };

    pub const fn permission(permission: Permission) -> Self {
        Self {
            permission: Some(permission),
            module: None,
            writes: false,
        }
    }

    pub const fn maybe(permission: Option<Permission>) -> Self {
        Self {
            permission,
            module: None,
            writes: false,
        }
    }

    #[must_use]
    pub const fn writes(mut self) -> Self {
        self.writes = true;
        self
    }

    #[must_use]
    pub const fn writing(mut self, writes: bool) -> Self {
        self.writes = writes;
        self
    }

    #[must_use]
    pub const fn in_module(mut self, module: &'static str) -> Self {
        self.module = Some(module);
        self
    }
}

/// How a write may be applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteMode {
    Direct,
    /// Held as a proposal for someone who may edit (C1).
    Propose,
}

/// Proof that a check passed.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    pub permission: Option<Permission>,
    pub mode: WriteMode,
}

/// Why a permission was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DenyReason {
    Role,
    Delegation,
    ReadOnlyCredential,
    CredentialCannotRead,
}

/// A refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Denied {
    /// The caller can't see the thing: answer 404.
    NotFound,
    /// Visible, but the role, a delegation limit or the credential leaves
    /// this out.
    Permission {
        permission: Option<Permission>,
        because: DenyReason,
    },
    ModuleOff {
        module: &'static str,
    },
}

impl Denied {
    /// A short key for logs and records.
    pub fn key(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Permission {
                because: DenyReason::Role,
                ..
            } => "role",
            Self::Permission {
                because: DenyReason::Delegation,
                ..
            } => "delegation",
            Self::Permission {
                because: DenyReason::ReadOnlyCredential,
                ..
            } => "read_only_credential",
            Self::Permission {
                because: DenyReason::CredentialCannotRead,
                ..
            } => "credential_cannot_read",
            Self::ModuleOff { .. } => "module_off",
        }
    }
}

/// Decide one need against what the caller holds where it acts (`None`:
/// not a member there, or the account or membership is disabled, which
/// answers `NotFound` so a refusal reveals nothing).
///
/// `proofs` checks, for every holding, need and credential: an allowed need
/// is one the holding contains, through a credential that may do it, in a
/// module that is on; and holding more never turns an allow into a refusal.
pub fn decide(
    held: Option<Held<'_>>,
    need: &Need,
    credential: Credential,
) -> Result<Grant, Denied> {
    if need.writes && !credential.writes {
        return Err(Denied::Permission {
            permission: need.permission,
            because: DenyReason::ReadOnlyCredential,
        });
    }
    if !need.writes && !credential.reads {
        return Err(Denied::Permission {
            permission: need.permission,
            because: DenyReason::CredentialCannotRead,
        });
    }
    let Some(held) = held else {
        return Err(Denied::NotFound);
    };
    if let (Some(module), Some(modules)) = (need.module, held.modules)
        && !modules.on(module)
    {
        return Err(Denied::ModuleOff { module });
    }
    if let Some(permission) = need.permission
        && !held.permissions.contains(permission)
    {
        return Err(Denied::Permission {
            permission: Some(permission),
            because: if held.delegated {
                DenyReason::Delegation
            } else {
                DenyReason::Role
            },
        });
    }
    Ok(Grant {
        permission: need.permission,
        mode: WriteMode::Direct,
    })
}

/// The permission for `level` on things of `kind` (`"page"`), from the
/// catalogue.
pub fn level_permission(kind: &str, level: Level) -> Option<Permission> {
    PERMISSIONS
        .iter()
        .find(|info| info.level == Some((kind, level)))
        .map(|info| info.permission)
}

/// The three-way answer for a write on a kind with levels: `Direct` with
/// the kind's edit level, or its edit-own level on the caller's own thing
/// (`own`); `Propose` with only its suggest level; otherwise the refusal
/// for edit.
pub fn decide_write_mode(
    held: Option<Held<'_>>,
    kind: &str,
    own: bool,
    module: Option<&'static str>,
    credential: Credential,
) -> Result<Grant, Denied> {
    let need = |level| Need {
        permission: level_permission(kind, level),
        module,
        writes: true,
    };
    let edit = decide(held, &need(Level::Edit), credential);
    if edit.is_ok() {
        return edit;
    }
    if own {
        let edit_own = decide(held, &need(Level::EditOwn), credential);
        if edit_own.is_ok() {
            return edit_own;
        }
    }
    match decide(held, &need(Level::Suggest), credential) {
        Ok(grant) => Ok(Grant {
            mode: WriteMode::Propose,
            ..grant
        }),
        Err(_) => edit,
    }
}

/// Nobody grants more than they hold: whether `grants` (a role's
/// permissions, a token's scope, a delegation limit) is within what the
/// granter holds, through a credential that may write.
pub fn may_grant(
    held: Option<PermissionSet>,
    grants: PermissionSet,
    credential: Credential,
) -> bool {
    credential.writes && held.is_some_and(|held| grants.is_subset_of(held))
}

/// What an account holds in the two places it shares with everyone who
/// manages it: its workspace, and its home space (the one it is managed
/// from).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stands {
    /// Its role in the workspace.
    pub workspace: PermissionSet,
    /// Its role in its home space, with what its groups' roles there give.
    pub home: PermissionSet,
}

/// Running an agent is being it (ruling R60): whoever holds its token, or
/// lets an app act as it, does what it may do. So nobody runs an agent that
/// holds more than they do where the two always stand together. `agent`'s
/// workspace role is within `manager_workspace`, the manager's own; and
/// what it holds in its home space is within the manager's workspace role
/// and, for what a space checks, within `manager_home`, what the manager
/// holds in that space. `None` is a manager who isn't in the workspace, or
/// in the home space, and so runs nothing there.
///
/// What the agent was given anywhere else (a membership of another space,
/// its own conversations) is not compared: it was given by someone who
/// held it there, to an account whose managers they could see, and it
/// comes with the agent. The rule limits the people who run an agent,
/// never what the agent itself may be given.
pub fn may_run(
    manager_workspace: Option<PermissionSet>,
    manager_home: Option<PermissionSet>,
    agent: Stands,
) -> bool {
    let (Some(workspace), Some(home)) = (manager_workspace, manager_home) else {
        return false;
    };
    agent.workspace.is_subset_of(workspace)
        && agent.home.is_subset_of(workspace)
        && agent
            .home
            .without_all(PermissionSet::workspace_only())
            .is_subset_of(home)
}

/// The scope a credential needs to change anything.
pub const WRITE_SCOPE: &str = "write";

/// The scopes that change nothing: what is left of a connection's scopes
/// through a sign-in that can't write.
pub const UNCHANGING_SCOPES: [&str; 2] = ["read", "events"];

/// The scopes of a call that acts as an account through a sign-in that is
/// not the account's own (an app someone connected as an agent they
/// manage, or one that names an agent it may also act as): `own`, the
/// scopes of the account's own connection, held to `through`, what that
/// sign-in was given. Through a sign-in that can't write, only the scopes
/// that change nothing are left; through one that can, all of them. Nothing
/// is added either way, and the order is kept.
pub fn scopes_through<S: AsRef<str>, T: AsRef<str>>(
    own: impl IntoIterator<Item = S>,
    through: &[T],
) -> Vec<S> {
    let writes = through.iter().any(|scope| scope.as_ref() == WRITE_SCOPE);
    own.into_iter()
        .filter(|scope| writes || UNCHANGING_SCOPES.contains(&scope.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roles::{MembershipRole, RoleGrant};

    fn held(permissions: PermissionSet) -> Held<'static> {
        Held {
            permissions,
            delegated: false,
            modules: None,
        }
    }

    fn role(role: MembershipRole) -> Held<'static> {
        held(RoleGrant::built_in(role).permissions())
    }

    /// Only the named modules are on.
    struct Only(&'static [&'static str]);

    impl Switches for Only {
        fn on(&self, module: &str) -> bool {
            self.0.contains(&module)
        }
    }

    /// The built-in roles decide every catalogue key exactly as their
    /// defaults say, and a worker holds nothing of its own (the old core's
    /// matrix, minus the account kind).
    #[test]
    fn built_in_roles_follow_the_catalogue() {
        for (index, built_in) in [
            MembershipRole::Owner,
            MembershipRole::Admin,
            MembershipRole::Member,
            MembershipRole::Viewer,
        ]
        .into_iter()
        .enumerate()
        {
            for info in PERMISSIONS {
                let decided = decide(
                    Some(role(built_in)),
                    &Need::permission(info.permission),
                    Credential::FULL,
                );
                assert_eq!(
                    decided.is_ok(),
                    info.built_in[index],
                    "{built_in:?} {}",
                    info.key
                );
            }
        }
        for info in PERMISSIONS {
            assert!(
                decide(
                    Some(role(MembershipRole::Worker)),
                    &Need::permission(info.permission),
                    Credential::FULL
                )
                .is_err()
            );
        }
    }

    #[test]
    fn no_membership_is_not_found() {
        assert_eq!(
            decide(
                None,
                &Need::permission(Permission::TasksView),
                Credential::FULL
            ),
            Err(Denied::NotFound)
        );
        assert_eq!(
            decide(None, &Need::SEE, Credential::FULL),
            Err(Denied::NotFound)
        );
    }

    #[test]
    fn seeing_needs_only_a_holding() {
        assert_eq!(
            decide(
                Some(held(PermissionSet::EMPTY)),
                &Need::SEE,
                Credential::FULL
            ),
            Ok(Grant {
                permission: None,
                mode: WriteMode::Direct
            })
        );
    }

    #[test]
    fn a_read_only_credential_cannot_write() {
        let owner = role(MembershipRole::Owner);
        let read_only = Credential {
            reads: true,
            writes: false,
        };
        assert!(
            decide(
                Some(owner),
                &Need::permission(Permission::TasksView),
                read_only
            )
            .is_ok()
        );
        assert_eq!(
            decide(
                Some(owner),
                &Need::permission(Permission::TasksEdit).writes(),
                read_only
            ),
            Err(Denied::Permission {
                permission: Some(Permission::TasksEdit),
                because: DenyReason::ReadOnlyCredential,
            })
        );
        // The credential is read before the holding: no holding still says
        // why the write can't happen, and reveals nothing about the target.
        assert_eq!(
            decide(None, &Need::SEE.writes(), read_only),
            Err(Denied::Permission {
                permission: None,
                because: DenyReason::ReadOnlyCredential,
            })
        );
    }

    #[test]
    fn a_write_only_credential_cannot_read() {
        let owner = role(MembershipRole::Owner);
        let write_only = Credential {
            reads: false,
            writes: true,
        };
        assert_eq!(
            decide(
                Some(owner),
                &Need::permission(Permission::TasksView),
                write_only
            ),
            Err(Denied::Permission {
                permission: Some(Permission::TasksView),
                because: DenyReason::CredentialCannotRead,
            })
        );
        assert!(
            decide(
                Some(owner),
                &Need::permission(Permission::TasksEdit).writes(),
                write_only
            )
            .is_ok()
        );
    }

    #[test]
    fn a_refusal_names_the_role_or_the_delegation_limit() {
        let mut admin = role(MembershipRole::Admin);
        admin.permissions = admin.permissions.without(Permission::SettingsManage);
        let need = Need::permission(Permission::SettingsManage);
        assert_eq!(
            decide(Some(admin), &need, Credential::FULL),
            Err(Denied::Permission {
                permission: Some(Permission::SettingsManage),
                because: DenyReason::Role,
            })
        );
        admin.delegated = true;
        assert_eq!(
            decide(Some(admin), &need, Credential::FULL),
            Err(Denied::Permission {
                permission: Some(Permission::SettingsManage),
                because: DenyReason::Delegation,
            })
        );
    }

    #[test]
    fn modules_off_refuse_before_the_role() {
        let need = Need::permission(Permission::PagesEdit).in_module("pages");
        let mut viewer = role(MembershipRole::Viewer);
        viewer.modules = Some(&Only(&["tasks"]));
        assert_eq!(
            decide(Some(viewer), &need, Credential::FULL),
            Err(Denied::ModuleOff { module: "pages" })
        );
        viewer.modules = Some(&Only(&["pages"]));
        assert_eq!(
            decide(Some(viewer), &need, Credential::FULL),
            Err(Denied::Permission {
                permission: Some(Permission::PagesEdit),
                because: DenyReason::Role,
            })
        );
        let mut owner = role(MembershipRole::Owner);
        owner.modules = Some(&Only(&["pages"]));
        assert!(decide(Some(owner), &need, Credential::FULL).is_ok());
        // A place with no module set of its own has every module.
        owner.modules = None;
        assert!(decide(Some(owner), &need, Credential::FULL).is_ok());
        // A need that names no module doesn't ask.
        owner.modules = Some(&Only(&[]));
        assert!(
            decide(
                Some(owner),
                &Need::permission(Permission::PagesEdit),
                Credential::FULL
            )
            .is_ok()
        );
    }

    #[test]
    fn refusals_have_stable_keys() {
        let permission = |because| Denied::Permission {
            permission: None,
            because,
        };
        assert_eq!(Denied::NotFound.key(), "not_found");
        assert_eq!(permission(DenyReason::Role).key(), "role");
        assert_eq!(permission(DenyReason::Delegation).key(), "delegation");
        assert_eq!(
            permission(DenyReason::ReadOnlyCredential).key(),
            "read_only_credential"
        );
        assert_eq!(
            permission(DenyReason::CredentialCannotRead).key(),
            "credential_cannot_read"
        );
        assert_eq!(Denied::ModuleOff { module: "pages" }.key(), "module_off");
    }

    /// K1.12: edit is direct anywhere, edit-own is direct on one's own page
    /// and a suggestion elsewhere, suggest alone is always a suggestion,
    /// and see alone is refused; the same holding answers the same for any
    /// account.
    #[test]
    fn write_mode_has_three_answers() {
        let member = held(
            RoleGrant::built_in(MembershipRole::Member)
                .permissions()
                .implied(),
        );
        let suggests = held(
            RoleGrant::built_in(MembershipRole::Member)
                .permissions()
                .without(Permission::PagesEdit)
                .with(Permission::PagesSuggest)
                .with(Permission::PagesEditOwn)
                .implied(),
        );
        let suggest_only = held(
            PermissionSet::required()
                .with(Permission::PagesSuggest)
                .without(Permission::PagesEdit)
                .implied(),
        );
        let viewer = held(
            RoleGrant::built_in(MembershipRole::Viewer)
                .permissions()
                .implied(),
        );
        let mode = |held: Held<'static>, own: bool| {
            decide_write_mode(Some(held), "page", own, None, Credential::FULL)
                .map(|grant| grant.mode)
        };
        assert_eq!(mode(member, false), Ok(WriteMode::Direct));
        assert_eq!(mode(suggests, true), Ok(WriteMode::Direct));
        assert_eq!(mode(suggests, false), Ok(WriteMode::Propose));
        assert_eq!(mode(suggest_only, true), Ok(WriteMode::Propose));
        assert_eq!(
            mode(viewer, false),
            Err(Denied::Permission {
                permission: Some(Permission::PagesEdit),
                because: DenyReason::Role,
            })
        );
        assert_eq!(
            decide_write_mode(None, "page", false, None, Credential::FULL),
            Err(Denied::NotFound)
        );
        assert_eq!(
            level_permission("page", Level::Suggest),
            Some(Permission::PagesSuggest)
        );
        assert_eq!(level_permission("nothing", Level::Edit), None);
    }

    #[test]
    fn nobody_runs_an_agent_that_holds_more_than_they_do() {
        let admin = PermissionSet::built_in(MembershipRole::Admin);
        let member = PermissionSet::built_in(MembershipRole::Member);
        let viewer = PermissionSet::built_in(MembershipRole::Viewer);
        let stands = |workspace, home| Stands { workspace, home };
        // An equal, and anyone who holds less, is run.
        assert!(may_run(Some(admin), Some(admin), stands(admin, admin)));
        assert!(may_run(Some(admin), Some(member), stands(member, viewer)));
        // More in the workspace, or more in its home space, is not.
        assert!(!may_run(Some(member), Some(admin), stands(admin, viewer)));
        assert!(!may_run(Some(admin), Some(viewer), stands(member, member)));
        // Its home role is within the manager's workspace role too, so a
        // narrowed workspace role isn't won back through a wide space role.
        assert!(!may_run(Some(member), Some(admin), stands(member, admin)));
        // What only a workspace checks is asked of the workspace role alone.
        let creates = viewer.with(Permission::AgentsCreate);
        assert!(may_run(Some(admin), Some(viewer), stands(viewer, creates)));
        assert!(!may_run(Some(member), Some(admin), stands(viewer, creates)));
        // A manager who isn't there runs nothing, not even an agent that
        // holds nothing.
        let nothing = stands(PermissionSet::EMPTY, PermissionSet::EMPTY);
        assert!(!may_run(None, Some(admin), nothing));
        assert!(!may_run(Some(admin), None, nothing));
        assert!(may_run(
            Some(PermissionSet::EMPTY),
            Some(PermissionSet::EMPTY),
            nothing
        ));
    }

    #[test]
    fn nobody_grants_more_than_they_hold() {
        let member = RoleGrant::built_in(MembershipRole::Member).permissions();
        let within = PermissionSet::EMPTY.with(Permission::TasksEdit);
        let beyond = within.with(Permission::SettingsManage);
        assert!(may_grant(Some(member), within, Credential::FULL));
        assert!(may_grant(Some(member), member, Credential::FULL));
        assert!(may_grant(
            Some(member),
            PermissionSet::EMPTY,
            Credential::FULL
        ));
        assert!(!may_grant(Some(member), beyond, Credential::FULL));
        assert!(!may_grant(None, within, Credential::FULL));
        assert!(!may_grant(None, PermissionSet::EMPTY, Credential::FULL));
        let read_only = Credential {
            reads: true,
            writes: false,
        };
        assert!(!may_grant(Some(member), within, read_only));
    }
}
