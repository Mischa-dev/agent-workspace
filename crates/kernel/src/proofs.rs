//! Proofs, checked by the Kani verifier for every input the types allow:
//!
//! ```text
//! cargo kani -p agent-workspace-kernel
//! ```
//!
//! A test tries the inputs someone thought of. A proof here says the rule
//! holds for every permission set (all 2^128 bit patterns, more than the
//! server can build), every role, every need, every credential, every run
//! state and event. When one fails, Kani prints the input that breaks it.
//!
//! What is proved, in the words the rest of the code relies on:
//!
//! - Permission sets are sets (`sets`).
//! - Holding a level holds every lower level on the same kind, and asking
//!   twice changes nothing (`levels`).
//! - A custom role never holds more than its base, and storing less never
//!   gives more (`roles`).
//! - After the role and the groups, nothing adds a permission: a holding is
//!   within its delegation limit, within what its requester holds, within
//!   the space it is confined to, and tightening any of them never widens it
//!   (`holdings`).
//! - A need is allowed exactly when the holding contains it, the credential
//!   may do it and its module is on; a refusal names the first of those that
//!   failed; nobody grants more than they hold (`decisions`).
//! - A retried call runs again only when its id is free, and an unanswered
//!   id is never free before it lapses (`receipts`).
//! - A lease that "still holds" has room for one more wait and one more
//!   renewal (`leases`).
//! - A finished run stays finished, an explicit move follows the table, and
//!   nothing returns a run to the queue (`runs`).
//! - A message never asks its author, an account that can't see it or isn't
//!   a member, or one whose "who can ask" leaves the sender out; a request
//!   is required only for a fresh DM or a name; "only when tagged" is asked
//!   only by a DM or a name; what an answerer writes wakes everyone only when
//!   it starts something in a channel (`wakes`).
//! - A build replaces the running one only with a fresh backup and a passed
//!   rehearsal, and only when it is safe or someone approved that very build
//!   for every reason it asks (`updates`).

use crate::permissions::{Permission, PermissionSet};

mod sets {
    use super::*;

    #[kani::proof]
    fn adding_and_removing_change_exactly_one_permission() {
        let set: PermissionSet = kani::any();
        let changed: Permission = kani::any();
        let other: Permission = kani::any();
        assert!(set.with(changed).contains(changed));
        assert!(!set.without(changed).contains(changed));
        if other != changed {
            assert!(set.with(changed).contains(other) == set.contains(other));
            assert!(set.without(changed).contains(other) == set.contains(other));
        }
        assert!(!PermissionSet::EMPTY.contains(changed));
    }

    #[kani::proof]
    fn union_intersection_and_difference_mean_what_they_say() {
        let left: PermissionSet = kani::any();
        let right: PermissionSet = kani::any();
        let asked: Permission = kani::any();
        assert!(
            left.union(right).contains(asked) == (left.contains(asked) || right.contains(asked))
        );
        assert!(
            left.intersect(right).contains(asked)
                == (left.contains(asked) && right.contains(asked))
        );
        assert!(
            left.without_all(right).contains(asked)
                == (left.contains(asked) && !right.contains(asked))
        );
    }

    #[kani::proof]
    fn a_subset_holds_nothing_the_other_lacks() {
        let inner: PermissionSet = kani::any();
        let outer: PermissionSet = kani::any();
        let asked: Permission = kani::any();
        if inner.is_subset_of(outer) && inner.contains(asked) {
            assert!(outer.contains(asked));
        }
        assert!(inner.intersect(outer).is_subset_of(inner));
        assert!(inner.intersect(outer).is_subset_of(outer));
        assert!(inner.is_subset_of(inner.union(outer)));
        assert!(inner.without_all(outer).is_subset_of(inner));
        assert!(PermissionSet::EMPTY.is_subset_of(inner));
        assert!(inner.is_subset_of(inner));
    }

    #[kani::proof]
    fn subsets_chain() {
        let small: PermissionSet = kani::any();
        let middle: PermissionSet = kani::any();
        let large: PermissionSet = kani::any();
        if small.is_subset_of(middle) && middle.is_subset_of(large) {
            assert!(small.is_subset_of(large));
        }
        if small.is_subset_of(middle) && middle.is_subset_of(small) {
            assert!(small == middle);
        }
    }
}

mod levels {
    use super::*;
    use crate::permissions::Level;

    #[kani::proof]
    fn implying_lower_levels_only_adds() {
        let set: PermissionSet = kani::any();
        assert!(set.is_subset_of(set.implied()));
    }

    #[kani::proof]
    fn implying_twice_changes_nothing() {
        let set: PermissionSet = kani::any();
        assert!(set.implied().implied() == set.implied());
    }

    /// What a set implies is what each of its permissions implies, so the
    /// test that checks each permission alone against the catalogue's
    /// definition checks every set.
    #[kani::proof]
    fn a_set_implies_what_its_parts_imply() {
        let left: PermissionSet = kani::any();
        let right: PermissionSet = kani::any();
        assert!(left.union(right).implied() == left.implied().union(right.implied()));
    }

    #[kani::proof]
    fn holding_more_implies_more() {
        let less: PermissionSet = kani::any();
        let more: PermissionSet = kani::any();
        kani::assume(less.is_subset_of(more));
        assert!(less.implied().is_subset_of(more.implied()));
    }

    #[kani::proof]
    fn a_limits_lesser_writes_never_add_seeing() {
        let limit: PermissionSet = kani::any();
        let widened = limit.implied_writes();
        assert!(limit.is_subset_of(widened));
        assert!(widened.is_subset_of(limit.implied()));
        let asked: Permission = kani::any();
        let sees_a_level = matches!(asked.info().level, Some((_, Level::See)));
        if sees_a_level && widened.contains(asked) {
            assert!(limit.contains(asked));
        }
    }
}

mod roles {
    use super::*;
    use crate::roles::{MembershipRole, RoleGrant};

    #[kani::proof]
    fn a_custom_role_never_holds_more_than_its_base() {
        let role: MembershipRole = kani::any();
        let stored: PermissionSet = kani::any();
        let grant = RoleGrant::custom(role, stored);
        assert!(grant.role() == role);
        assert!(
            grant
                .permissions()
                .is_subset_of(PermissionSet::built_in(role))
        );
    }

    #[kani::proof]
    fn storing_less_never_gives_more() {
        let role: MembershipRole = kani::any();
        let less: PermissionSet = kani::any();
        let more: PermissionSet = kani::any();
        kani::assume(less.is_subset_of(more));
        assert!(
            RoleGrant::custom(role, less)
                .permissions()
                .is_subset_of(RoleGrant::custom(role, more).permissions())
        );
    }

    #[kani::proof]
    fn every_role_but_a_workers_keeps_what_every_role_holds() {
        let role: MembershipRole = kani::any();
        let stored: PermissionSet = kani::any();
        let held = RoleGrant::custom(role, stored).permissions();
        if role == MembershipRole::Worker {
            assert!(held == PermissionSet::EMPTY);
        } else {
            assert!(PermissionSet::required().is_subset_of(held));
        }
        if role == MembershipRole::Owner {
            assert!(held == PermissionSet::all());
        }
    }

    #[kani::proof]
    fn groups_add_only_what_they_are_given_and_nothing_to_a_worker() {
        let grant: RoleGrant = kani::any();
        let groups: PermissionSet = kani::any();
        let with = grant.with_groups(groups);
        assert!(with.role() == grant.role());
        assert!(
            with.permissions()
                .is_subset_of(grant.permissions().union(groups))
        );
        assert!(grant.permissions().is_subset_of(with.permissions()));
        if grant.role() == MembershipRole::Worker {
            assert!(with == grant);
        }
    }
}

mod holdings {
    use super::*;
    use crate::{
        holding::{RUN_DELEGATION, Sources, narrowed, permissions},
        roles::MembershipRole,
    };

    fn any_sources() -> Sources {
        Sources {
            role: kani::any(),
            for_run_here: kani::any(),
            groups: kani::any(),
            confined_to: kani::any(),
            limit: kani::any(),
            requester: kani::any(),
        }
    }

    #[kani::proof]
    fn a_holding_is_within_everything_that_narrows_it() {
        let sources = any_sources();
        let held = permissions(sources);
        if let Some(limit) = sources.limit {
            assert!(held.is_subset_of(limit));
        }
        if let Some(theirs) = sources.requester {
            assert!(held.is_subset_of(theirs));
        }
        if let Some(in_space) = sources.confined_to {
            assert!(held.is_subset_of(in_space));
            assert!(held.intersect(PermissionSet::workspace_only()) == PermissionSet::EMPTY);
        }
    }

    #[kani::proof]
    fn a_holding_gives_only_what_the_role_and_the_groups_give() {
        let sources = any_sources();
        let held = permissions(sources);
        if sources.role.role() == MembershipRole::Worker {
            assert!(held.is_subset_of(RUN_DELEGATION));
            if !sources.for_run_here {
                assert!(held == PermissionSet::EMPTY);
            }
        } else {
            assert!(held.is_subset_of(sources.role.permissions().union(sources.groups)));
        }
    }

    #[kani::proof]
    fn with_nothing_narrowing_it_a_holding_is_all_that_was_given() {
        let mut sources = any_sources();
        sources.confined_to = None;
        sources.limit = None;
        sources.requester = None;
        kani::assume(sources.role.role() != MembershipRole::Worker);
        assert!(permissions(sources) == sources.role.permissions().union(sources.groups));
    }

    #[kani::proof]
    fn tightening_a_limit_never_widens_a_holding() {
        let loose = any_sources();
        let mut tight = loose;
        tight.limit = Some(kani::any());
        if let (Some(loose), Some(tight)) = (loose.limit, tight.limit) {
            kani::assume(tight.is_subset_of(loose));
        }
        assert!(permissions(tight).is_subset_of(permissions(loose)));
    }

    #[kani::proof]
    fn a_requester_who_holds_less_never_widens_a_holding() {
        let loose = any_sources();
        let mut tight = loose;
        tight.requester = Some(kani::any());
        if let (Some(loose), Some(tight)) = (loose.requester, tight.requester) {
            kani::assume(tight.is_subset_of(loose));
        }
        assert!(permissions(tight).is_subset_of(permissions(loose)));
    }

    #[kani::proof]
    fn confining_a_credential_never_widens_a_holding() {
        let free = any_sources();
        let mut confined = free;
        confined.confined_to = Some(kani::any());
        if let (Some(free), Some(confined)) = (free.confined_to, confined.confined_to) {
            kani::assume(confined.is_subset_of(free));
        }
        assert!(permissions(confined).is_subset_of(permissions(free)));
    }

    #[kani::proof]
    fn narrowing_takes_the_part_within_both() {
        let held: PermissionSet = kani::any();
        let limit: Option<PermissionSet> = kani::any();
        let requester: Option<PermissionSet> = kani::any();
        let asked: Permission = kani::any();
        let kept = narrowed(held, limit, requester).contains(asked);
        let allowed = held.contains(asked)
            && limit.is_none_or(|limit| limit.contains(asked))
            && requester.is_none_or(|theirs| theirs.contains(asked));
        assert!(kept == allowed);
    }
}

mod decisions {
    use super::*;
    use crate::decide::{
        Credential, Denied, DenyReason, Held, Need, Stands, Switches, WriteMode, decide,
        decide_write_mode, may_grant, may_run,
    };

    /// A place where every module is on, or every module is off.
    struct Every(bool);

    impl Switches for Every {
        fn on(&self, _module: &str) -> bool {
            self.0
        }
    }

    fn any_need() -> Need {
        Need {
            permission: kani::any(),
            module: if kani::any() { Some("pages") } else { None },
            writes: kani::any(),
        }
    }

    /// The whole of `decide`, as one table: which of its five answers each
    /// holding, need and credential gets, and that no other answer exists.
    #[kani::proof]
    fn a_need_is_allowed_exactly_when_held_through_a_credential_that_may_do_it() {
        let permissions: PermissionSet = kani::any();
        let delegated: bool = kani::any();
        let switches = Every(kani::any());
        let has_modules: bool = kani::any();
        let member: bool = kani::any();
        let held = member.then_some(Held {
            permissions,
            delegated,
            modules: if has_modules { Some(&switches) } else { None },
        });
        let need = any_need();
        let credential: Credential = kani::any();

        let credential_allows = if need.writes {
            credential.writes
        } else {
            credential.reads
        };
        let module_on = need.module.is_none() || !has_modules || switches.0;
        let holds = need
            .permission
            .is_none_or(|permission| permissions.contains(permission));

        match decide(held, &need, credential) {
            Ok(grant) => {
                assert!(credential_allows && member && module_on && holds);
                assert!(grant.permission == need.permission);
                assert!(grant.mode == WriteMode::Direct);
            }
            Err(Denied::Permission {
                permission,
                because: DenyReason::ReadOnlyCredential,
            }) => {
                assert!(need.writes && !credential.writes);
                assert!(permission == need.permission);
            }
            Err(Denied::Permission {
                permission,
                because: DenyReason::CredentialCannotRead,
            }) => {
                assert!(!need.writes && !credential.reads);
                assert!(permission == need.permission);
            }
            // Past here the credential allows it. Someone who isn't a member
            // learns nothing more than "not found".
            Err(Denied::NotFound) => assert!(credential_allows && !member),
            // (That it names the module asked for is checked on generated
            // names in `tests/properties.rs`: comparing text is slow here.)
            Err(Denied::ModuleOff { .. }) => {
                assert!(credential_allows && member && !module_on);
            }
            Err(Denied::Permission {
                permission,
                because: because @ (DenyReason::Role | DenyReason::Delegation),
            }) => {
                assert!(credential_allows && member && module_on && !holds);
                assert!(permission == need.permission && permission.is_some());
                assert!((because == DenyReason::Delegation) == delegated);
            }
        }
    }

    #[kani::proof]
    fn holding_more_never_turns_an_allow_into_a_refusal() {
        let less: PermissionSet = kani::any();
        let more: PermissionSet = kani::any();
        kani::assume(less.is_subset_of(more));
        let delegated: bool = kani::any();
        let need = any_need();
        let credential: Credential = kani::any();
        let held = |permissions| {
            Some(Held {
                permissions,
                delegated,
                modules: None,
            })
        };
        if decide(held(less), &need, credential).is_ok() {
            assert!(decide(held(more), &need, credential).is_ok());
        }
    }

    #[kani::proof]
    fn a_page_write_is_direct_with_edit_and_a_suggestion_with_only_suggest() {
        let permissions: PermissionSet = kani::any();
        let own: bool = kani::any();
        let credential: Credential = kani::any();
        let member: bool = kani::any();
        let held = member.then_some(Held {
            permissions,
            delegated: kani::any(),
            modules: None,
        });
        let edits = permissions.contains(Permission::PagesEdit)
            || (own && permissions.contains(Permission::PagesEditOwn));
        let suggests = permissions.contains(Permission::PagesSuggest);
        match decide_write_mode(held, "page", own, None, credential) {
            Ok(grant) => {
                assert!(member && credential.writes);
                match grant.mode {
                    WriteMode::Direct => assert!(edits),
                    WriteMode::Propose => assert!(suggests && !edits),
                }
            }
            Err(_) => assert!(!member || !credential.writes || (!edits && !suggests)),
        }
    }

    #[kani::proof]
    fn nobody_grants_more_than_they_hold() {
        let held: Option<PermissionSet> = kani::any();
        let grants: PermissionSet = kani::any();
        let credential: Credential = kani::any();
        let granted: Permission = kani::any();
        if may_grant(held, grants, credential) {
            assert!(credential.writes);
            let Some(held) = held else {
                unreachable!("someone who holds nothing there grants nothing");
            };
            if grants.contains(granted) {
                assert!(held.contains(granted));
            }
        }
    }

    /// Ruling R60: whoever runs an agent holds, in its workspace and in its
    /// home space, every permission it holds there.
    #[kani::proof]
    fn nobody_runs_an_agent_that_holds_more_than_they_do() {
        let manager_workspace: Option<PermissionSet> = kani::any();
        let manager_home: Option<PermissionSet> = kani::any();
        let agent = Stands {
            workspace: kani::any(),
            home: kani::any(),
        };
        let one: Permission = kani::any();
        if may_run(manager_workspace, manager_home, agent) {
            let (Some(workspace), Some(home)) = (manager_workspace, manager_home) else {
                unreachable!("someone who isn't there runs nothing");
            };
            if agent.workspace.contains(one) {
                assert!(workspace.contains(one));
            }
            if agent.home.contains(one) {
                assert!(workspace.contains(one));
                assert!(home.contains(one) || PermissionSet::workspace_only().contains(one));
            }
        }
    }
}

mod receipts {
    use crate::receipts::{Kept, Standing, standing};

    #[kani::proof]
    fn an_id_is_free_only_when_nothing_live_is_kept_under_it() {
        let kept: Option<Kept<u8>> = if kani::any() {
            Some(Kept {
                same_request: kani::any(),
                answer: kani::any(),
                stalled: kani::any(),
                lapsed: kani::any(),
            })
        } else {
            None
        };
        let live = kept.clone().filter(|kept| !kept.lapsed);
        match (standing(kept), live) {
            // The call runs: only with nothing kept, or after the id lapsed.
            (Standing::Free, live) => assert!(live.is_none()),
            (_, None) => unreachable!("nothing live is kept, so the id is free"),
            (Standing::Mismatch, Some(live)) => assert!(!live.same_request),
            (Standing::Answered(answer), Some(live)) => {
                assert!(live.same_request && live.answer == Some(answer));
            }
            // Unanswered: never free, however long ago it was reserved.
            (Standing::Running, Some(live)) => {
                assert!(live.same_request && live.answer.is_none() && !live.stalled);
            }
            (Standing::OutcomeUnknown, Some(live)) => {
                assert!(live.same_request && live.answer.is_none() && live.stalled);
            }
        }
    }
}

mod leases {
    use std::time::Duration;

    use crate::leases::{lease_still_held, renewal_patience, renewal_wait};

    /// Whole seconds up to a little over a century: every lease the server
    /// could be given, without asking the solver to divide 128-bit numbers.
    fn any_span() -> Duration {
        let seconds: u32 = kani::any();
        Duration::from_secs(u64::from(seconds))
    }

    #[kani::proof]
    fn a_lease_that_still_holds_has_room_for_one_more_wait_and_renewal() {
        let since_renewed = any_span();
        let lease = any_span();
        if lease_still_held(since_renewed, lease) {
            assert!(since_renewed + renewal_wait(lease) + renewal_patience(lease) < lease);
            assert!(since_renewed < lease);
        }
    }

    #[kani::proof]
    fn a_lease_holds_longer_the_more_recently_it_was_renewed() {
        let earlier = any_span();
        let later = any_span();
        let lease = any_span();
        kani::assume(earlier <= later);
        if lease_still_held(later, lease) {
            assert!(lease_still_held(earlier, lease));
        }
    }

    #[kani::proof]
    fn any_two_spans_can_be_asked_about() {
        let since_renewed = Duration::new(kani::any(), 0);
        let lease = Duration::new(kani::any(), 0);
        // No overflow, whatever the spans.
        let _ = lease_still_held(since_renewed, lease);
    }
}

mod cluster {
    use std::time::Duration;

    use crate::cluster::{renew_every, still_sure, sure_for};

    /// Whole seconds up to a little over a century, as for the job leases.
    fn any_span() -> Duration {
        let seconds: u32 = kani::any();
        Duration::from_secs(u64::from(seconds))
    }

    #[kani::proof]
    fn a_lease_still_sure_has_a_third_of_its_life_left() {
        let since_sent = any_span();
        let lease = any_span();
        if still_sure(since_sent, lease) {
            assert!(since_sent + renew_every(lease) < lease);
        }
    }

    #[kani::proof]
    fn a_lease_is_surer_the_more_recently_its_life_was_set() {
        let earlier = any_span();
        let later = any_span();
        let lease = any_span();
        kani::assume(earlier <= later);
        if still_sure(later, lease) {
            assert!(still_sure(earlier, lease));
        }
    }

    #[kani::proof]
    fn a_holder_is_sure_for_two_renewals_and_never_the_whole_lease() {
        let lease = any_span();
        assert!(sure_for(lease) == renew_every(lease) + renew_every(lease));
        assert!(sure_for(lease) + renew_every(lease) <= lease);
        assert!(!still_sure(lease, lease));
    }

    #[kani::proof]
    fn any_two_spans_can_be_asked_about() {
        let since_sent = Duration::new(kani::any(), 0);
        let lease = Duration::new(kani::any(), 0);
        // No overflow, whatever the spans.
        let _ = still_sure(since_sent, lease);
    }
}

mod runs {
    use crate::runs::{Liveness, RunEvent, RunState, reduce};

    #[kani::proof]
    fn a_finished_run_stays_finished() {
        let state: RunState = kani::any();
        let event: RunEvent = kani::any();
        kani::assume(state.is_terminal());
        match reduce(state, event) {
            Ok(next) => assert!(next == state),
            Err(refused) => {
                assert!(matches!(event, RunEvent::Update(to) if to == refused.to));
                assert!(refused.from == state);
            }
        }
    }

    #[kani::proof]
    fn only_an_explicit_move_is_refused_and_an_allowed_one_follows_the_table() {
        let state: RunState = kani::any();
        let event: RunEvent = kani::any();
        match (event, reduce(state, event)) {
            (RunEvent::Update(to), Ok(next)) => {
                assert!(next == to);
                assert!(to == state || state.can_move_to(to));
            }
            (RunEvent::Update(to), Err(refused)) => {
                assert!(refused.from == state && refused.to == to);
                assert!(to != state && !state.can_move_to(to));
            }
            (_, Ok(_)) => {}
            (_, Err(_)) => unreachable!("a report, a request, a cancel or a lost host never fails"),
        }
    }

    #[kani::proof]
    fn the_table_never_leaves_a_finished_state_or_stays_put() {
        let from: RunState = kani::any();
        let to: RunState = kani::any();
        if from.can_move_to(to) {
            assert!(from.is_active());
            assert!(from != to);
            assert!(to != RunState::Queued);
        }
        assert!(from.is_active() != from.is_terminal());
        if from.expects_reports() {
            assert!(from.is_active());
        }
    }

    #[kani::proof]
    fn nothing_returns_a_run_to_the_queue_or_to_starting() {
        let state: RunState = kani::any();
        let event: RunEvent = kani::any();
        if let Ok(next) = reduce(state, event) {
            if next == RunState::Queued {
                assert!(state == RunState::Queued);
            }
            if next == RunState::Starting {
                assert!(matches!(state, RunState::Queued | RunState::Starting));
            }
        }
    }

    #[kani::proof]
    fn a_cancel_or_a_lost_host_always_ends_or_is_ending_an_active_run() {
        let state: RunState = kani::any();
        kani::assume(state.is_active());
        let has_runner: bool = kani::any();
        let cancelled = reduce(state, RunEvent::CancelRequested { has_runner });
        let expected = if state == RunState::CancelRequested {
            RunState::CancelRequested
        } else if state == RunState::Queued || !has_runner {
            // Nobody runs it who could confirm: stopped at once.
            RunState::Cancelled
        } else {
            RunState::CancelRequested
        };
        assert!(cancelled == Ok(expected));
        assert!(reduce(state, RunEvent::HostLost) == Ok(RunState::Interrupted));
    }

    #[kani::proof]
    fn silence_is_judged_for_any_numbers_and_more_silence_never_looks_livelier() {
        let interval: i64 = kani::any();
        let shorter: i64 = kani::any();
        let longer: i64 = kani::any();
        kani::assume(shorter <= longer);
        let rank = |liveness| match liveness {
            Liveness::Ok => 0,
            Liveness::Quiet => 1,
            Liveness::NotResponding => 2,
        };
        assert!(
            rank(Liveness::after_silence(shorter, interval))
                <= rank(Liveness::after_silence(longer, interval))
        );
    }
}

mod wakes {
    use crate::wakes::{
        Because, Candidate, Message, Outcome, Place, SpeaksUp, decide, sender_allowed,
    };

    #[kani::proof]
    fn nobody_is_asked_who_may_not_be() {
        let message: Message = kani::any();
        let candidate: Candidate = kani::any();
        if decide(&message, &candidate).asked() {
            assert!(!candidate.is_author);
            assert!(candidate.active && candidate.takes_requests);
            assert!(candidate.can_see && candidate.works_here);
            assert!(sender_allowed(&candidate, &message));
            assert!(message.note || message.within_limits);
        }
    }

    #[kani::proof]
    fn required_only_for_a_fresh_dm_or_a_name_and_quiet_accounts_only_when_named() {
        let message: Message = kani::any();
        let candidate: Candidate = kani::any();
        if let Outcome::Ask { required, .. } = decide(&message, &candidate) {
            if required {
                assert!(!message.note);
                assert!(candidate.named || (message.place == Place::Dm && message.fresh));
            }
            if candidate.speaks_up == SpeaksUp::OnlyWhenTagged {
                assert!(
                    candidate.named || candidate.answers_its_message || message.place == Place::Dm
                );
            }
            if message.author_answers && message.place == Place::Group && !message.note {
                assert!(candidate.named);
            }
        }
    }

    #[kani::proof]
    fn agents_at_work_on_one_thing_never_wake_each_other_with_a_comment() {
        let message: Message = kani::any();
        let candidate: Candidate = kani::any();
        if let Outcome::Ask { because, .. } = decide(&message, &candidate)
            && because == Because::FollowUp
        {
            assert!(!message.author_answers || candidate.answers_its_message);
        }
    }

    #[kani::proof]
    fn answerers_wake_the_whole_team_only_by_starting_something_in_a_channel() {
        let message: Message = kani::any();
        let candidate: Candidate = kani::any();
        if let Outcome::Ask { because, .. } = decide(&message, &candidate)
            && because == Because::JoinsIn
            && message.author_answers
        {
            assert!(message.place == Place::Channel);
            assert!(message.fresh && !message.just_answered);
        }
    }

    #[kani::proof]
    fn stepping_out_of_a_thread_leaves_only_a_name() {
        let message: Message = kani::any();
        let candidate: Candidate = kani::any();
        if message.place == Place::Thread
            && candidate.stepped_out
            && !message.note
            && decide(&message, &candidate).asked()
        {
            assert!(candidate.named);
        }
    }
}

mod updates {
    use std::time::Duration;

    use crate::updates::{
        Approval, Asks, BACKUP_COUNTS_FOR, Checks, Facts, SAFE_FREE_BYTES, Verdict, may_start,
        may_switch,
    };

    fn any_facts() -> Facts {
        Facts {
            checks: match kani::any::<u8>() % 3 {
                0 => Checks::Green,
                1 => Checks::Failed,
                _ => Checks::Unknown,
            },
            migrations: kani::any(),
            free_bytes: kani::any(),
            rehearsed: kani::any(),
        }
    }

    fn any_approval() -> Option<Approval<u8>> {
        let seconds: u32 = kani::any();
        kani::any::<bool>().then(|| Approval {
            build: kani::any(),
            accepted: Asks {
                changes_database: kani::any(),
                checks_not_green: kani::any(),
                little_room: kani::any(),
                always: kani::any(),
            },
            age: Duration::from_secs(u64::from(seconds)),
        })
    }

    #[kani::proof]
    fn a_switch_is_backed_up_rehearsed_and_either_safe_or_approved_as_it_is() {
        let build: u8 = kani::any();
        let facts = any_facts();
        let safe_ones_go: bool = kani::any();
        let approval = any_approval();
        let seconds: u32 = kani::any();
        let backup = kani::any::<bool>().then(|| Duration::from_secs(u64::from(seconds)));
        if may_switch(&build, &facts, safe_ones_go, approval.as_ref(), backup).goes() {
            assert!(backup.is_some_and(|age| age < BACKUP_COUNTS_FOR));
            assert!(facts.rehearsed);
            let safe = safe_ones_go
                && facts.checks == Checks::Green
                && facts.migrations == 0
                && facts.free_bytes >= SAFE_FREE_BYTES;
            let approved = approval.is_some_and(|yes| {
                yes.build == build
                    && (facts.migrations == 0 || yes.accepted.changes_database)
                    && (facts.checks == Checks::Green || yes.accepted.checks_not_green)
                    && (facts.free_bytes >= SAFE_FREE_BYTES || yes.accepted.little_room)
                    && (safe_ones_go || yes.accepted.always)
            });
            assert!(safe || approved);
        }
    }

    #[kani::proof]
    fn a_start_needs_a_rehearsal_and_an_approval_never_makes_a_safe_one_wait() {
        let build: u8 = kani::any();
        let facts = any_facts();
        let safe_ones_go: bool = kani::any();
        let approval = any_approval();
        let alone = may_start(&build, &facts, safe_ones_go, None);
        let with = may_start(&build, &facts, safe_ones_go, approval.as_ref());
        if with.goes() {
            assert!(facts.rehearsed);
        }
        if alone == Verdict::Safe {
            assert!(with == Verdict::Safe);
        }
    }
}
