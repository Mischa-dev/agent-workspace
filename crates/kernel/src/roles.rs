//! Built-in roles, and what a stored membership grants.

use crate::permissions::PermissionSet;

/// The built-in role a membership holds, or the one its custom role is based
/// on.
#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MembershipRole {
    Owner,
    Admin,
    Member,
    Viewer,
    Worker,
}

impl MembershipRole {
    pub const ALL: [Self; 5] = [
        Self::Owner,
        Self::Admin,
        Self::Member,
        Self::Viewer,
        Self::Worker,
    ];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            "viewer" => Some(Self::Viewer),
            "worker" => Some(Self::Worker),
            _ => None,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
            Self::Viewer => "viewer",
            Self::Worker => "worker",
        }
    }
}

/// The role a membership holds: its built-in role (which every check that
/// reads the plain role sees) and the permissions it grants, which a custom
/// role narrows from its base.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoleGrant {
    role: MembershipRole,
    permissions: PermissionSet,
}

/// A stored role the server doesn't know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownRole;

/// Any role with any permissions, for proofs: more than `built_in`,
/// `custom` and `with_groups` can make.
#[cfg(kani)]
impl kani::Arbitrary for RoleGrant {
    fn any() -> Self {
        Self {
            role: kani::any(),
            permissions: kani::any(),
        }
    }
}

impl RoleGrant {
    pub fn built_in(role: MembershipRole) -> Self {
        Self {
            role,
            permissions: PermissionSet::built_in(role),
        }
    }

    /// A custom role based on `role` that was stored holding `stored`. It
    /// holds what every role holds, every lower level of what it was given,
    /// and never more than its base, whatever was stored (`proofs` checks
    /// this for every base and every stored set). Owners always hold
    /// everything, so a workspace can't lock itself out.
    pub fn custom(role: MembershipRole, stored: PermissionSet) -> Self {
        let base = PermissionSet::built_in(role);
        Self {
            role,
            permissions: if role == MembershipRole::Owner {
                base
            } else {
                stored
                    .union(PermissionSet::required())
                    .implied()
                    .intersect(base)
            },
        }
    }

    /// A membership as stored: its `role`, and the custom role's permissions
    /// when it holds one (`workspace_role_permissions(role_id)`).
    pub fn stored<S: AsRef<str>>(role: &str, custom: Option<&[S]>) -> Result<Self, UnknownRole> {
        let role = MembershipRole::parse(role).ok_or(UnknownRole)?;
        Ok(match custom {
            None => Self::built_in(role),
            Some(keys) => Self::custom(role, PermissionSet::from_keys(keys)),
        })
    }

    pub const fn role(self) -> MembershipRole {
        self.role
    }

    pub const fn permissions(self) -> PermissionSet {
        self.permissions
    }

    /// The grant with what the account's groups are given in the same
    /// space added (K1.27). A worker's membership takes nothing from them:
    /// it acts only through its run.
    #[must_use]
    pub fn with_groups(self, groups: PermissionSet) -> Self {
        if self.role == MembershipRole::Worker {
            return self;
        }
        Self {
            role: self.role,
            permissions: self.permissions.union(groups),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MembershipRole, RoleGrant};
    use crate::permissions::{PERMISSIONS, Permission, PermissionSet};

    #[test]
    fn role_keys_round_trip() {
        for role in MembershipRole::ALL {
            assert_eq!(MembershipRole::parse(role.key()), Some(role));
        }
        assert_eq!(MembershipRole::parse("guest"), None);
        assert_eq!(MembershipRole::parse("Owner"), None);
    }

    #[test]
    fn a_custom_role_holds_what_it_was_given_within_its_base() {
        let reader = RoleGrant::stored("member", Some(&["tasks.view"])).expect("a known role");
        assert!(reader.permissions().contains(Permission::TasksView));
        // Opening the project comes with every role.
        assert!(reader.permissions().contains(Permission::ProjectsView));
        assert!(!reader.permissions().contains(Permission::TasksEdit));
        // Stored keys beyond the base, or unknown ones, grant nothing.
        let custom = RoleGrant::stored(
            "viewer",
            Some(&["tasks.edit", "settings.manage", "nonsense"]),
        )
        .expect("a known role");
        let viewer = PermissionSet::built_in(MembershipRole::Viewer);
        assert!(custom.permissions().is_subset_of(viewer));
        assert!(!custom.permissions().contains(Permission::TasksEdit));
        assert!(RoleGrant::stored("someone", None::<&[&str]>).is_err());
    }

    #[test]
    fn an_owner_holds_everything_whatever_was_stored() {
        let owner = RoleGrant::stored("owner", Some(&["tasks.view"])).expect("a known role");
        assert_eq!(owner.permissions(), PermissionSet::all());
        assert_eq!(
            RoleGrant::custom(MembershipRole::Owner, PermissionSet::EMPTY).permissions(),
            PermissionSet::all()
        );
    }

    #[test]
    fn a_custom_role_holds_the_lower_levels_of_what_it_was_given() {
        let editor = RoleGrant::custom(
            MembershipRole::Member,
            PermissionSet::EMPTY.with(Permission::PagesEdit),
        );
        for info in PERMISSIONS {
            if let Some(("page", level)) = info.level
                && level < crate::permissions::Level::Edit
            {
                assert!(
                    editor.permissions().contains(info.permission),
                    "{}",
                    info.key
                );
            }
        }
    }

    #[test]
    fn groups_add_to_every_role_but_a_workers() {
        let groups = PermissionSet::EMPTY.with(Permission::SettingsManage);
        let viewer = RoleGrant::built_in(MembershipRole::Viewer).with_groups(groups);
        assert!(viewer.permissions().contains(Permission::SettingsManage));
        assert_eq!(viewer.role(), MembershipRole::Viewer);
        let worker = RoleGrant::built_in(MembershipRole::Worker).with_groups(groups);
        assert_eq!(worker.permissions(), PermissionSet::EMPTY);
    }
}
