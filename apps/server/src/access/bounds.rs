//! How far a credential reaches, as one value every list and by-id read
//! binds (Lane A follow-up to K1.24).
//!
//! A credential held to some workspaces (a token, an app's delegation
//! limit, an older credential confined to one space) reaches only the
//! spaces it names, and only the DMs and groups kept in a workspace it
//! names; a personal DM (the direct scope) whenever it reaches any
//! workspace. That boundary holds whatever permission a call needs, even
//! none. `holding` decides it one scope at a time from these same bounds;
//! SQL decides it row by row with `credential_reaches(space, conversation,
//! spaces, direct)`, which reads the same two lists. Every query that maps a
//! DM to the direct scope (`direct_scope_id()`) must also bind these, so a
//! list, a count and opening one row agree, and the filter runs before
//! `LIMIT` (nothing out of reach crowds out what is in reach). The
//! `unbounded_direct_scope` structure guard counts the queries that don't
//! yet.

use uuid::Uuid;

use super::{Caller, Reach};
use crate::policy::AgentLimits;

/// The spaces and the DM workspaces a credential reaches; both `None` when
/// no credential limit applies.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Bounds {
    /// Spaces reached; `None`: no limit.
    pub spaces: Option<Vec<Uuid>>,
    /// Workspaces whose DMs and groups are reached, with the direct scope
    /// for personal ones; `None`: no limit.
    pub direct: Option<Vec<Uuid>>,
}

impl Bounds {
    /// No credential limit: the browser, or an agent's own connection
    /// (which its own SQL bounds by connection).
    pub fn unbounded() -> Self {
        Self::default()
    }

    /// The bounds of `caller`: its limits (a token's workspace and spaces,
    /// an app's memberships), narrowed to the one space an older credential
    /// was made in.
    pub fn of(caller: &Caller) -> Self {
        Self::from_parts(caller.limits.as_ref(), confined(caller))
    }

    /// The bounds of the call now acting for `account`, for hand-written
    /// queries that have no `Caller`: the limits the MCP layer and the
    /// operation dispatcher installed for this call, and the space an older
    /// credential is confined to.
    pub fn current(account: Uuid, confined_space: Option<Uuid>) -> Self {
        Self::from_parts(
            crate::policy::current_agent_limits(account).as_ref(),
            confined_space,
        )
    }

    fn from_parts(limits: Option<&AgentLimits>, confined_space: Option<Uuid>) -> Self {
        let mut bounds = match limits {
            None => Self::unbounded(),
            Some(limits) => {
                let mut spaces = limits.projects.keys().copied().collect::<Vec<_>>();
                spaces.sort();
                // A limit names everywhere it reaches; a workspace whose
                // limit lets it see spaces reaches the DMs kept there, and
                // any such workspace reaches the account's personal DMs
                // (as `policy::agent_limit_direct_workspaces` reads them).
                let mut direct = limits
                    .organizations
                    .iter()
                    .filter(|(_, allowed)| {
                        allowed.contains(crate::policy::Permission::ProjectsView)
                    })
                    .map(|(workspace, _)| *workspace)
                    .collect::<Vec<_>>();
                if !direct.is_empty() {
                    direct.push(crate::spaces::DIRECT);
                }
                direct.sort();
                direct.dedup();
                Self {
                    spaces: Some(spaces),
                    direct: Some(direct),
                }
            }
        };
        // An older credential made in one space reaches that space alone,
        // and no DM.
        if let Some(space) = confined_space {
            bounds.spaces = Some(match bounds.spaces {
                Some(spaces) if !spaces.contains(&space) => Vec::new(),
                _ => vec![space],
            });
            bounds.direct = Some(Vec::new());
        }
        bounds
    }

    /// Whether no credential limit applies.
    pub fn is_unbounded(&self) -> bool {
        self.spaces.is_none() && self.direct.is_none()
    }

    /// Whether the credential reaches `space`.
    pub fn reaches_space(&self, space: Uuid) -> bool {
        if space == crate::spaces::DIRECT {
            return self.reaches_any_direct();
        }
        match &self.spaces {
            None => self.direct.is_none(),
            Some(spaces) => spaces.contains(&space),
        }
    }

    /// Whether the credential reaches a DM or group kept in `workspace`
    /// (the direct scope for a personal one).
    pub fn reaches_direct(&self, workspace: Uuid) -> bool {
        match &self.direct {
            None => self.spaces.is_none(),
            Some(direct) => direct.contains(&workspace),
        }
    }

    /// Whether it reaches any DM or group at all: whether the direct scope
    /// belongs in a list's scope.
    pub fn reaches_any_direct(&self) -> bool {
        match &self.direct {
            None => self.spaces.is_none(),
            Some(direct) => !direct.is_empty(),
        }
    }

    /// The SQL condition for a row placed in `space_expr` (NULL or the
    /// direct scope for a DM's row) or, without one, in the conversation
    /// `conversation_expr`, with the two lists bound at `$first` and
    /// `$first + 1` (bind them with [`Bounds::bind`]).
    pub fn sql(space_expr: &str, conversation_expr: &str, first: usize) -> String {
        format!(
            "credential_reaches({space_expr}, {conversation_expr}, ${first}::uuid[], ${}::uuid[])",
            first + 1
        )
    }

    /// Bind the two lists, in the order [`Bounds::sql`] reads them.
    pub fn bind<'q, O>(
        self,
        query: sqlx::query::QueryAs<'q, sqlx::Postgres, O, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryAs<'q, sqlx::Postgres, O, sqlx::postgres::PgArguments> {
        query.bind(self.spaces).bind(self.direct)
    }

    /// [`Bounds::bind`] for a scalar query.
    pub fn bind_scalar<'q, O>(
        self,
        query: sqlx::query::QueryScalar<'q, sqlx::Postgres, O, sqlx::postgres::PgArguments>,
    ) -> sqlx::query::QueryScalar<'q, sqlx::Postgres, O, sqlx::postgres::PgArguments> {
        query.bind(self.spaces).bind(self.direct)
    }
}

fn confined(caller: &Caller) -> Option<Uuid> {
    match caller.reach() {
        Reach::Space(space) => Some(space),
        Reach::AllMemberships => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{ActorKind, PermissionSet};

    fn limits(workspaces: &[Uuid], spaces: &[Uuid]) -> AgentLimits {
        AgentLimits {
            actor_id: Uuid::now_v7(),
            organizations: workspaces
                .iter()
                .map(|workspace| {
                    (
                        *workspace,
                        PermissionSet::EMPTY.with(crate::policy::Permission::ProjectsView),
                    )
                })
                .collect(),
            projects: spaces
                .iter()
                .map(|space| (*space, PermissionSet::EMPTY))
                .collect(),
        }
    }

    #[test]
    fn no_limit_reaches_everything() {
        let bounds = Bounds::of(&Caller::person(Uuid::now_v7(), ActorKind::Human));
        assert!(bounds.is_unbounded());
        assert!(bounds.reaches_space(Uuid::now_v7()));
        assert!(bounds.reaches_direct(Uuid::now_v7()));
        assert!(bounds.reaches_any_direct());
    }

    #[test]
    fn a_token_reaches_its_workspace_and_personal_dms_and_nothing_kept_elsewhere() {
        let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
        let (in_a, in_b) = (Uuid::now_v7(), Uuid::now_v7());
        let mut caller = Caller::person(Uuid::now_v7(), ActorKind::Human);
        // Even a limit that allows nothing in A keeps A's boundary.
        caller.limits = Some(limits(&[a], &[in_a]));
        let bounds = Bounds::of(&caller);
        assert!(bounds.reaches_space(in_a));
        assert!(!bounds.reaches_space(in_b));
        assert!(bounds.reaches_direct(a));
        assert!(bounds.reaches_direct(crate::spaces::DIRECT));
        assert!(!bounds.reaches_direct(b));
        assert!(bounds.reaches_space(crate::spaces::DIRECT));
    }

    #[test]
    fn a_limit_naming_no_workspace_reaches_no_dm() {
        let mut caller = Caller::person(Uuid::now_v7(), ActorKind::Human);
        caller.limits = Some(AgentLimits::default());
        let bounds = Bounds::of(&caller);
        assert!(!bounds.is_unbounded());
        assert!(!bounds.reaches_any_direct());
        assert!(!bounds.reaches_direct(crate::spaces::DIRECT));
        assert!(!bounds.reaches_space(Uuid::now_v7()));
    }

    #[test]
    fn a_confined_credential_reaches_its_space_alone_and_no_dm() {
        let space = Uuid::now_v7();
        let bounds = Bounds::current(Uuid::now_v7(), Some(space));
        assert!(bounds.reaches_space(space));
        assert!(!bounds.reaches_space(Uuid::now_v7()));
        assert!(!bounds.reaches_any_direct());
        assert!(!bounds.reaches_direct(crate::spaces::DIRECT));
    }

    #[test]
    fn a_confined_space_outside_the_limit_reaches_nothing() {
        let workspace = Uuid::now_v7();
        let confined = Uuid::now_v7();
        let bounds = Bounds::from_parts(
            Some(&limits(&[workspace], &[Uuid::now_v7()])),
            Some(confined),
        );
        assert!(!bounds.reaches_space(confined));
    }

    #[test]
    fn the_sql_names_both_lists() {
        assert_eq!(
            Bounds::sql("file.project_id", "file.conversation_id", 6),
            "credential_reaches(file.project_id, file.conversation_id, $6::uuid[], $7::uuid[])"
        );
    }
}
