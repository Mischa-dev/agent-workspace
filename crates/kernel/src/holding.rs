//! What a caller holds in one place, from everything that gives or narrows
//! it (K1 §3.5 steps 1 to 7). The server loads the pieces; this is the one
//! rule for putting them together.
//!
//! Giving happens first and only twice: the membership's role, and the roles
//! given to the account's groups. Everything after that only takes away, so
//! a credential is never wider than any limit placed on it, in whatever
//! order the limits were set. `proofs` checks each of these for every input.

use crate::{
    permissions::{Permission, PermissionSet},
    roles::{MembershipRole, RoleGrant},
};

/// What a run delegates to its agent in the run's space when the agent
/// holds only a worker membership there (the built-in host's agents, A1.16):
/// seeing the space, reporting on the run and asking people through it.
pub const RUN_DELEGATION: PermissionSet = PermissionSet::EMPTY
    .with(Permission::ProjectsView)
    .with(Permission::RunsReport)
    .with(Permission::RequestsRaise);

/// What gives and narrows a holding in one place.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sources {
    /// The membership's role there, as stored.
    pub role: RoleGrant,
    /// The call acts for a run, in the run's own space.
    pub for_run_here: bool,
    /// What the roles given to the account's groups there allow (K1.27).
    pub groups: PermissionSet,
    /// A credential confined to one space, acting on its workspace: what it
    /// holds in that space.
    pub confined_to: Option<PermissionSet>,
    /// The delegation limit there of an app or token acting for the account.
    pub limit: Option<PermissionSet>,
    /// For a role held to its requester (K1.25), acting on someone's
    /// request: what that account holds there.
    pub requester: Option<PermissionSet>,
}

/// The permissions of a holding.
pub fn permissions(sources: Sources) -> PermissionSet {
    // A worker membership holds nothing of its own, and takes nothing from
    // groups: it acts only within what a run delegates (the role's tier,
    // not the account's kind).
    let given = if sources.role.role() == MembershipRole::Worker {
        if sources.for_run_here {
            RUN_DELEGATION
        } else {
            PermissionSet::EMPTY
        }
    } else {
        sources.role.permissions().union(sources.groups)
    };
    // A credential confined to one space acts at workspace level only
    // within what it holds in that space, and never with a permission that
    // reaches the whole workspace (members, roles, new spaces).
    let reached = match sources.confined_to {
        Some(in_space) => given
            .intersect(in_space)
            .without_all(PermissionSet::workspace_only()),
        None => given,
    };
    narrowed(reached, sources.limit, sources.requester)
}

/// `held` within a delegation limit and within what the requester holds,
/// where either applies.
pub fn narrowed(
    held: PermissionSet,
    limit: Option<PermissionSet>,
    requester: Option<PermissionSet>,
) -> PermissionSet {
    let within_limit = match limit {
        Some(limit) => held.intersect(limit),
        None => held,
    };
    match requester {
        Some(theirs) => within_limit.intersect(theirs),
        None => within_limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(role: MembershipRole) -> Sources {
        Sources {
            role: RoleGrant::built_in(role),
            for_run_here: false,
            groups: PermissionSet::EMPTY,
            confined_to: None,
            limit: None,
            requester: None,
        }
    }

    #[test]
    fn a_plain_membership_holds_its_role() {
        for role in MembershipRole::ALL {
            assert_eq!(
                permissions(sources(role)),
                PermissionSet::built_in(role),
                "{role:?}"
            );
        }
    }

    #[test]
    fn a_worker_holds_only_what_its_run_delegates() {
        let groups = PermissionSet::EMPTY.with(Permission::TasksEdit);
        let worker = Sources {
            groups,
            ..sources(MembershipRole::Worker)
        };
        assert_eq!(permissions(worker), PermissionSet::EMPTY);
        let running = Sources {
            for_run_here: true,
            ..worker
        };
        assert_eq!(permissions(running), RUN_DELEGATION);
        // A run changes nothing for a role that holds permissions itself.
        let viewer = Sources {
            for_run_here: true,
            ..sources(MembershipRole::Viewer)
        };
        assert_eq!(
            permissions(viewer),
            PermissionSet::built_in(MembershipRole::Viewer)
        );
        // And a run's delegation is narrowed like anything else.
        let limited = Sources {
            limit: Some(PermissionSet::EMPTY.with(Permission::ProjectsView)),
            ..running
        };
        assert_eq!(
            permissions(limited),
            PermissionSet::EMPTY.with(Permission::ProjectsView)
        );
    }

    #[test]
    fn groups_add_to_the_role() {
        let viewer = Sources {
            groups: PermissionSet::EMPTY.with(Permission::TasksEdit),
            ..sources(MembershipRole::Viewer)
        };
        let held = permissions(viewer);
        assert!(held.contains(Permission::TasksEdit));
        assert!(held.contains(Permission::TasksView));
        assert!(!held.contains(Permission::SettingsManage));
    }

    #[test]
    fn a_confined_credential_never_reaches_the_whole_workspace() {
        let owner = Sources {
            confined_to: Some(PermissionSet::all()),
            ..sources(MembershipRole::Owner)
        };
        let held = permissions(owner);
        assert_eq!(
            held,
            PermissionSet::all().without_all(PermissionSet::workspace_only())
        );
        assert!(!held.contains(Permission::ProjectsCreate));
        assert!(held.contains(Permission::TasksEdit));
        let narrow = Sources {
            confined_to: Some(PermissionSet::EMPTY.with(Permission::TasksView)),
            ..sources(MembershipRole::Owner)
        };
        assert_eq!(
            permissions(narrow),
            PermissionSet::EMPTY.with(Permission::TasksView)
        );
    }

    #[test]
    fn a_limit_and_a_requester_only_take_away() {
        let limit = PermissionSet::EMPTY
            .with(Permission::TasksView)
            .with(Permission::TasksEdit)
            .with(Permission::SettingsManage);
        let requester = PermissionSet::EMPTY
            .with(Permission::TasksView)
            .with(Permission::PagesEdit);
        let member = Sources {
            limit: Some(limit),
            ..sources(MembershipRole::Member)
        };
        // The limit names settings, which a member doesn't hold.
        assert_eq!(
            permissions(member),
            PermissionSet::EMPTY
                .with(Permission::TasksView)
                .with(Permission::TasksEdit)
        );
        let asked = Sources {
            requester: Some(requester),
            ..member
        };
        assert_eq!(
            permissions(asked),
            PermissionSet::EMPTY.with(Permission::TasksView)
        );
        // A limit of nothing, or a requester who holds nothing, leaves
        // nothing; no limit leaves everything.
        assert_eq!(
            narrowed(limit, Some(PermissionSet::EMPTY), None),
            PermissionSet::EMPTY
        );
        assert_eq!(
            narrowed(limit, None, Some(PermissionSet::EMPTY)),
            PermissionSet::EMPTY
        );
        assert_eq!(narrowed(limit, None, None), limit);
    }
}
