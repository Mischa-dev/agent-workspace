//! The pure core of a decision (K1 §3.5), which lives in the kernel crate
//! (`crates/kernel/src/decide.rs`) where it is proved for every holding,
//! need and credential. This is its name in the server: it hands the
//! kernel what a `Holding` holds and nothing else, so no account kind, id
//! or tier can reach the decision.

pub use agent_workspace_kernel::decide::Credential;

use super::{Denied, Grant, Holding, Need};

/// Decide one need against what the caller holds where it acts (`None`:
/// not a member there, or the account or membership is disabled, which
/// answers `NotFound` so a refusal reveals nothing).
pub fn decide(
    holding: Option<&Holding>,
    need: &Need,
    credential: Credential,
) -> Result<Grant, Denied> {
    agent_workspace_kernel::decide::decide(holding.map(Holding::held), need, credential)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::{
        access::{Scope, Tier},
        modules::ModuleSet,
        policy::{MembershipRole, Permission, RoleGrant},
    };

    /// The kernel asks the server's own module set which modules are on.
    #[test]
    fn the_holdings_modules_reach_the_decision() {
        let mut held = Holding {
            scope: Scope::Space(Uuid::nil()),
            workspace_id: Uuid::nil(),
            permissions: RoleGrant::built_in(MembershipRole::Owner).permissions(),
            tier: Tier::Owner,
            modules: Some(ModuleSet::always_on()),
            delegated: false,
        };
        let need = Need::permission(Permission::PagesEdit).in_module("pages");
        assert_eq!(
            decide(Some(&held), &need, Credential::FULL),
            Err(Denied::ModuleOff { module: "pages" })
        );
        held.modules = Some(ModuleSet::all());
        assert!(decide(Some(&held), &need, Credential::FULL).is_ok());
        held.modules = None;
        assert!(decide(Some(&held), &need, Credential::FULL).is_ok());
    }
}
