//! The kernel's rules on generated inputs, with every ordinary test run.
//!
//! `src/proofs.rs` proves the set maths for every input, but only the Kani
//! verifier runs it, and a bounded proof can't reach stored keys or a long
//! log of run events. These check the same rules through the public
//! functions the server calls, each against a second, slower way of working
//! the answer out one permission at a time.

use std::time::Duration;

use agent_workspace_kernel::{
    cluster::{renew_every, still_sure, sure_for},
    decide::{
        Credential, Denied, DenyReason, Held, Need, Stands, Switches, WriteMode, decide, may_grant,
        may_run, scopes_through,
    },
    holding::{RUN_DELEGATION, Sources, narrowed, permissions},
    leases::{lease_still_held, renewal_patience, renewal_wait},
    permissions::{Level, PERMISSIONS, Permission, PermissionScope, PermissionSet},
    roles::{MembershipRole, Reach, RoleGrant},
    runs::{ActivityEffect, Liveness, Outcome, RunEvent, RunState, reduce, replay},
    sign_in::{self, Arrival, LinkedBy, Refused},
    updates::{self, Approval, Asks, Checks, Facts, Verdict},
};
use proptest::prelude::*;

fn permission() -> impl Strategy<Value = Permission> {
    (0..PERMISSIONS.len()).prop_map(|index| PERMISSIONS[index].permission)
}

/// Any set of catalogue permissions, each in or out.
fn set() -> impl Strategy<Value = PermissionSet> {
    proptest::collection::vec(any::<bool>(), PERMISSIONS.len()).prop_map(|held| {
        PERMISSIONS
            .iter()
            .zip(held)
            .filter(|(_, held)| *held)
            .fold(PermissionSet::EMPTY, |set, (info, _)| {
                set.with(info.permission)
            })
    })
}

/// Sets that are often empty, full or one role's, where the edges are.
fn likely_set() -> impl Strategy<Value = PermissionSet> {
    prop_oneof![
        4 => set(),
        1 => Just(PermissionSet::EMPTY),
        1 => Just(PermissionSet::all()),
        1 => role().prop_map(PermissionSet::built_in),
    ]
}

fn role() -> impl Strategy<Value = MembershipRole> {
    proptest::sample::select(MembershipRole::ALL.to_vec())
}

fn grant() -> impl Strategy<Value = RoleGrant> {
    (role(), proptest::option::of(set()), likely_set()).prop_map(|(role, custom, groups)| {
        match custom {
            Some(stored) => RoleGrant::custom(role, stored),
            None => RoleGrant::built_in(role),
        }
        .with_groups(groups)
    })
}

/// A role's reach: its permissions, its limit on apps (often none, so
/// everything), the modules it turns off and whether it holds agents to who
/// asked.
fn reach() -> impl Strategy<Value = (PermissionSet, PermissionSet, Vec<String>, bool)> {
    (
        likely_set(),
        prop_oneof![1 => Just(PermissionSet::all()), 2 => likely_set()],
        proptest::sample::subsequence(MODULES.to_vec(), 0..=MODULES.len()),
        any::<bool>(),
    )
        .prop_map(|(permissions, app_limit, modules, within_requester)| {
            (
                permissions,
                app_limit,
                modules.into_iter().map(str::to_owned).collect(),
                within_requester,
            )
        })
}

fn sources() -> impl Strategy<Value = Sources> {
    (
        grant(),
        any::<bool>(),
        likely_set(),
        proptest::option::of(likely_set()),
        proptest::option::of(likely_set()),
        proptest::option::of(likely_set()),
    )
        .prop_map(
            |(role, for_run_here, groups, confined_to, limit, requester)| Sources {
                role,
                for_run_here,
                groups,
                confined_to,
                limit,
                requester,
            },
        )
}

fn credential() -> impl Strategy<Value = Credential> {
    (any::<bool>(), any::<bool>()).prop_map(|(reads, writes)| Credential { reads, writes })
}

const MODULES: [&str; 4] = ["tasks", "pages", "channels", "sheets"];

/// The modules that are on in a place.
#[derive(Clone, Debug)]
struct On(Vec<&'static str>);

impl Switches for On {
    fn on(&self, module: &str) -> bool {
        self.0.contains(&module)
    }
}

/// A scope name: the ones connections hold, and now and then one nobody
/// has heard of.
fn scope() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => proptest::sample::select(vec!["read", "write", "events", "worker_request"])
            .prop_map(str::to_owned),
        1 => "[a-z_]{1,12}",
    ]
}

fn need() -> impl Strategy<Value = Need> {
    (
        proptest::option::of(permission()),
        proptest::option::of(proptest::sample::select(MODULES.to_vec())),
        any::<bool>(),
    )
        .prop_map(|(permission, module, writes)| Need {
            permission,
            module,
            writes,
        })
}

fn run_state() -> impl Strategy<Value = RunState> {
    proptest::sample::select(RunState::ALL.to_vec())
}

fn outcome() -> impl Strategy<Value = Outcome> {
    prop_oneof![
        Just(Outcome::Done),
        Just(Outcome::Failed),
        Just(Outcome::Cancelled)
    ]
}

fn effect() -> impl Strategy<Value = ActivityEffect> {
    prop_oneof![
        4 => Just(ActivityEffect::Report),
        1 => outcome().prop_map(ActivityEffect::Finished),
        2 => Just(ActivityEffect::Interrupt),
        2 => (-1_i64..3).prop_map(|still_open| ActivityEffect::Resolved { still_open }),
    ]
}

fn event() -> impl Strategy<Value = RunEvent> {
    prop_oneof![
        6 => effect().prop_map(RunEvent::Activity),
        2 => Just(RunEvent::RequestOpened),
        2 => (-1_i64..3).prop_map(|still_open| RunEvent::RequestClosed { still_open }),
        1 => any::<bool>().prop_map(|has_runner| RunEvent::CancelRequested { has_runner }),
        3 => run_state().prop_map(RunEvent::Update),
        1 => Just(RunEvent::HostLost),
    ]
}

proptest! {
    #[test]
    fn a_set_lists_exactly_what_it_contains(held in set()) {
        let listed = held.iter().collect::<Vec<_>>();
        for info in PERMISSIONS {
            prop_assert_eq!(
                listed.contains(&info.permission),
                held.contains(info.permission),
                "{}", info.key
            );
        }
        // In catalogue order, each once.
        let mut sorted = listed.clone();
        sorted.sort_by_key(|permission| {
            PERMISSIONS.iter().position(|info| info.permission == *permission)
        });
        sorted.dedup();
        prop_assert_eq!(listed, sorted);
    }

    /// What a custom role stores is its keys: reading them back gives the
    /// same set, whatever else is stored beside them and in whatever order.
    #[test]
    fn stored_keys_read_back_as_the_same_set(
        held in set(),
        unknown in proptest::collection::vec("[a-z]{1,8}\\.[a-z_]{1,10}", 0..4),
        seed in any::<u64>(),
    ) {
        let unknown = unknown
            .into_iter()
            .filter(|key| Permission::from_key(key).is_none())
            .collect::<Vec<_>>();
        let mut keys = held.keys().into_iter().map(str::to_owned).collect::<Vec<_>>();
        prop_assert_eq!(PermissionSet::from_keys(&keys), held);
        keys.extend(unknown);
        // A cheap shuffle, and every key twice.
        let turn = usize::try_from(seed % 97).unwrap_or(0) % keys.len().max(1);
        keys.rotate_left(turn);
        keys.extend(keys.clone());
        prop_assert_eq!(PermissionSet::from_keys(&keys), held);
    }

    #[test]
    fn set_operations_agree_with_asking_one_permission_at_a_time(
        left in likely_set(),
        right in likely_set(),
    ) {
        for info in PERMISSIONS {
            let (in_left, in_right) = (left.contains(info.permission), right.contains(info.permission));
            prop_assert_eq!(left.union(right).contains(info.permission), in_left || in_right);
            prop_assert_eq!(left.intersect(right).contains(info.permission), in_left && in_right);
            prop_assert_eq!(left.without_all(right).contains(info.permission), in_left && !in_right);
            prop_assert!(left.with(info.permission).contains(info.permission));
            prop_assert!(!left.without(info.permission).contains(info.permission));
        }
        let subset = PERMISSIONS
            .iter()
            .all(|info| !left.contains(info.permission) || right.contains(info.permission));
        prop_assert_eq!(left.is_subset_of(right), subset);
    }

    /// Holding a level holds every lower level on the same kind, and
    /// nothing else is added.
    #[test]
    fn implied_levels_are_the_lower_levels_of_what_is_held_and_nothing_more(held in set()) {
        let implied = held.implied();
        for info in PERMISSIONS {
            let lower_of_something_held = info.level.is_some_and(|(kind, level)| {
                PERMISSIONS.iter().any(|above| {
                    held.contains(above.permission)
                        && above.level.is_some_and(|(other, higher)| other == kind && level < higher)
                })
            });
            prop_assert_eq!(
                implied.contains(info.permission),
                held.contains(info.permission) || lower_of_something_held,
                "{}", info.key
            );
        }
        prop_assert_eq!(implied.implied(), implied);
    }

    /// A delegation limit that names a write allows the lesser writes on
    /// the same kind, and never seeing it didn't name.
    #[test]
    fn a_limits_lesser_writes_never_add_seeing(limit in set()) {
        let widened = limit.implied_writes();
        let implied = limit.implied();
        for info in PERMISSIONS {
            let sees = matches!(info.level, Some((_, Level::See)));
            let expected = if sees {
                limit.contains(info.permission)
            } else {
                implied.contains(info.permission)
            };
            prop_assert_eq!(widened.contains(info.permission), expected, "{}", info.key);
        }
    }

    #[test]
    fn a_stored_role_is_within_its_base_whatever_was_stored(
        base in role(),
        stored in set(),
        junk in proptest::collection::vec("[a-z.]{0,12}", 0..3),
    ) {
        let mut keys = stored.keys().into_iter().map(str::to_owned).collect::<Vec<_>>();
        keys.extend(junk.into_iter().filter(|key| Permission::from_key(key).is_none()));
        let grant = RoleGrant::stored(base.key(), Some(&keys)).expect("a built-in role");
        prop_assert_eq!(grant.role(), base);
        prop_assert_eq!(grant, RoleGrant::custom(base, stored));
        let built_in = PermissionSet::built_in(base);
        prop_assert!(grant.permissions().is_subset_of(built_in));
        match base {
            MembershipRole::Owner => prop_assert_eq!(grant.permissions(), PermissionSet::all()),
            MembershipRole::Worker => prop_assert_eq!(grant.permissions(), PermissionSet::EMPTY),
            _ => {
                // Everything stored that the base holds is kept, with what
                // every role holds.
                prop_assert!(stored.intersect(built_in).is_subset_of(grant.permissions()));
                prop_assert!(PermissionSet::required().is_subset_of(grant.permissions()));
            }
        }
        prop_assert_eq!(
            RoleGrant::stored(base.key(), None::<&[String]>).expect("a built-in role"),
            RoleGrant::built_in(base)
        );
    }

    /// The restrict-only rule against the same rule asked one permission,
    /// one module and one flag at a time: a restriction gives the member,
    /// and their apps, nothing they didn't have, and lifts nothing the
    /// role they held put on them.
    #[test]
    fn a_role_restricts_another_when_it_gives_nothing_more_and_lifts_nothing(
        next in reach(),
        current in reach(),
    ) {
        let (next_modules, current_modules) = (next.2.clone(), current.2.clone());
        let next = Reach { permissions: next.0, app_limit: next.1, modules_off: &next_modules, within_requester: next.3 };
        let current = Reach { permissions: current.0, app_limit: current.1, modules_off: &current_modules, within_requester: current.3 };
        let gains = PERMISSIONS.iter().map(|info| info.permission).any(|asked| {
            let holder = next.permissions.contains(asked) && !current.permissions.contains(asked);
            let apps = next.permissions.contains(asked)
                && next.app_limit.contains(asked)
                && !(current.permissions.contains(asked) && current.app_limit.contains(asked));
            holder || apps
        });
        let lifts = MODULES
            .iter()
            .any(|module| current.modules_off.iter().any(|off| off == module) && !next.modules_off.iter().any(|off| off == module))
            || (current.within_requester && !next.within_requester);
        prop_assert_eq!(next.restricts(&current), !gains && !lifts);
        // Staying as they are is always allowed, and what apps may do is
        // never more than the holder may.
        prop_assert!(current.restricts(&current));
        prop_assert!(next.for_apps().is_subset_of(next.permissions));
    }

    /// The holding rule against the same rule worked out for one permission
    /// at a time.
    #[test]
    fn a_holding_is_what_was_given_within_everything_that_narrows_it(sources in sources()) {
        let held = permissions(sources);
        for info in PERMISSIONS {
            let asked = info.permission;
            let given = if sources.role.role() == MembershipRole::Worker {
                sources.for_run_here && RUN_DELEGATION.contains(asked)
            } else {
                sources.role.permissions().contains(asked) || sources.groups.contains(asked)
            };
            let reached = sources.confined_to.is_none_or(|in_space| {
                in_space.contains(asked) && info.scope != PermissionScope::Workspace
            });
            let within = sources.limit.is_none_or(|limit| limit.contains(asked))
                && sources.requester.is_none_or(|theirs| theirs.contains(asked));
            prop_assert_eq!(held.contains(asked), given && reached && within, "{}", info.key);
        }
        prop_assert_eq!(
            narrowed(held, sources.limit, sources.requester),
            held,
            "narrowing again changes nothing"
        );
    }

    /// `decide` against its rule in words: the credential first, then
    /// membership, then the module, then the permission.
    #[test]
    fn a_decision_follows_the_credential_the_membership_the_module_and_the_role(
        held in proptest::option::of((likely_set(), any::<bool>())),
        modules in proptest::option::of(proptest::sample::subsequence(MODULES.to_vec(), 0..=MODULES.len())),
        need in need(),
        credential in credential(),
    ) {
        let switches = modules.map(On);
        let holding = held.map(|(permissions, delegated)| Held {
            permissions,
            delegated,
            modules: switches.as_ref().map(|on| on as &dyn Switches),
        });
        let expected = if need.writes && !credential.writes {
            Err(Denied::Permission { permission: need.permission, because: DenyReason::ReadOnlyCredential })
        } else if !need.writes && !credential.reads {
            Err(Denied::Permission { permission: need.permission, because: DenyReason::CredentialCannotRead })
        } else if let Some((permissions, delegated)) = held {
            let off = need.module.filter(|module| {
                switches.as_ref().is_some_and(|on| !on.0.contains(module))
            });
            if let Some(module) = off {
                Err(Denied::ModuleOff { module })
            } else if need.permission.is_some_and(|permission| !permissions.contains(permission)) {
                Err(Denied::Permission {
                    permission: need.permission,
                    because: if delegated { DenyReason::Delegation } else { DenyReason::Role },
                })
            } else {
                Ok(())
            }
        } else {
            Err(Denied::NotFound)
        };
        let decided = decide(holding, &need, credential);
        if let Ok(grant) = decided {
            prop_assert_eq!(grant.permission, need.permission);
            prop_assert_eq!(grant.mode, WriteMode::Direct);
        }
        prop_assert_eq!(decided.map(|_| ()), expected);
    }

    /// `scopes_through` against its rule worked out one scope at a time:
    /// through a sign-in that can write a connection keeps its scopes, and
    /// through one that can't it keeps `read` and `events` and no other,
    /// whatever else either list holds. It never adds one.
    #[test]
    fn a_call_through_another_sign_in_holds_no_scope_that_sign_in_cant_use(
        own in proptest::collection::vec(scope(), 0..8),
        through in proptest::collection::vec(scope(), 0..8),
    ) {
        let kept = scopes_through(own.clone(), &through);
        let writes = through.iter().any(|scope| scope == "write");
        let mut expected = Vec::new();
        for scope in &own {
            if writes || scope == "read" || scope == "events" {
                expected.push(scope.clone());
            }
        }
        prop_assert_eq!(&kept, &expected);
        // In the words callers rely on: nothing added, and no writing
        // through a sign-in that can't write.
        prop_assert!(kept.iter().all(|scope| own.contains(scope)));
        if !writes {
            prop_assert!(!kept.iter().any(|scope| scope == "write" || scope == "worker_request"));
        }
        // Narrowing twice is narrowing once.
        prop_assert_eq!(scopes_through(kept.clone(), &through), kept);
    }

    #[test]
    fn nobody_grants_more_than_they_hold(
        held in proptest::option::of(likely_set()),
        grants in likely_set(),
        credential in credential(),
    ) {
        let within = held.is_some_and(|held| {
            PERMISSIONS
                .iter()
                .all(|info| !grants.contains(info.permission) || held.contains(info.permission))
        });
        prop_assert_eq!(may_grant(held, grants, credential), credential.writes && within);
    }

    /// Ruling R60, one permission at a time: an agent is run only by
    /// someone who holds, in its workspace, everything it holds there and
    /// in its home space, and in that space everything a space checks.
    #[test]
    fn nobody_runs_an_agent_that_holds_more_than_they_do(
        manager_workspace in proptest::option::of(likely_set()),
        manager_home in proptest::option::of(likely_set()),
        agent_workspace in likely_set(),
        agent_home in likely_set(),
    ) {
        let within = match (manager_workspace, manager_home) {
            (Some(workspace), Some(home)) => PERMISSIONS.iter().all(|info| {
                let permission = info.permission;
                (!agent_workspace.contains(permission) || workspace.contains(permission))
                    && (!agent_home.contains(permission)
                        || (workspace.contains(permission)
                            && (home.contains(permission)
                                || info.scope == PermissionScope::Workspace)))
            }),
            _ => false,
        };
        let agent = Stands { workspace: agent_workspace, home: agent_home };
        prop_assert_eq!(may_run(manager_workspace, manager_home, agent), within);
    }

    /// Whatever happens to a run, in whatever order: a finished run stays
    /// as it finished, only an explicit move can be refused, and a refused
    /// move changes nothing.
    #[test]
    fn a_runs_state_follows_its_events(
        start in run_state(),
        events in proptest::collection::vec(event(), 0..40),
    ) {
        let mut state = start;
        for event in events {
            let before = state;
            match reduce(state, event) {
                Ok(next) => {
                    if before.is_terminal() {
                        prop_assert_eq!(next, before, "{:?} after {:?}", event, before);
                    }
                    if let RunEvent::Update(to) = event {
                        prop_assert_eq!(next, to);
                        prop_assert!(to == before || before.can_move_to(to));
                    }
                    if next != before {
                        prop_assert!(before.is_active());
                        prop_assert_ne!(next, RunState::Queued);
                    }
                    state = next;
                }
                Err(refused) => {
                    prop_assert_eq!(event, RunEvent::Update(refused.to));
                    prop_assert_eq!(refused.from, before);
                    prop_assert!(!before.can_move_to(refused.to));
                }
            }
            prop_assert_eq!(state.to_string().parse::<RunState>(), Ok(state));
        }
    }

    /// Replaying a stored log of activities gives the state the same
    /// activities led to one at a time, from any point in the log.
    #[test]
    fn replaying_a_log_gives_the_state_it_led_to(
        start in run_state(),
        log in proptest::collection::vec(effect(), 0..40),
        split in 0_usize..40,
    ) {
        let step = |state, effect| reduce(state, RunEvent::Activity(effect)).expect("an activity never fails");
        let whole = log.iter().copied().fold(start, step);
        prop_assert_eq!(replay(start, log.iter().copied()), whole);
        let split = split.min(log.len());
        let (early, late) = log.split_at(split);
        prop_assert_eq!(
            replay(replay(start, early.iter().copied()), late.iter().copied()),
            whole
        );
        // A log that says the run finished ends finished, as its first
        // finish said, unless the run had already finished.
        if start.is_active()
            && let Some(first) = log.iter().find_map(|effect| match effect {
                ActivityEffect::Finished(outcome) => Some(outcome.state()),
                _ => None,
            })
        {
            prop_assert_eq!(whole, first);
        }
    }

    #[test]
    fn silence_turns_quiet_after_one_interval_and_not_responding_after_three(
        silent in any::<i64>(),
        interval in any::<i64>(),
    ) {
        let (silent_wide, interval_wide) = (i128::from(silent), i128::from(interval.max(1)));
        let expected = if silent_wide >= interval_wide * 3 {
            Liveness::NotResponding
        } else if silent_wide >= interval_wide {
            Liveness::Quiet
        } else {
            Liveness::Ok
        };
        prop_assert_eq!(Liveness::after_silence(silent, interval), expected);
    }

    #[test]
    fn a_lease_still_holds_exactly_while_one_more_wait_and_renewal_fit(
        since_renewed in any::<u64>(),
        lease in any::<u64>(),
        whole_seconds in any::<bool>(),
    ) {
        // Nanoseconds for the fine edges, seconds for the long spans.
        let unit = if whole_seconds { Duration::from_secs } else { Duration::from_nanos };
        let (since_renewed, lease) = (unit(since_renewed), unit(lease));
        let needed = since_renewed.as_nanos()
            + renewal_wait(lease).as_nanos()
            + renewal_patience(lease).as_nanos();
        prop_assert_eq!(lease_still_held(since_renewed, lease), needed < lease.as_nanos());
    }
    /// A cluster lease is counted on for two thirds of its life, worked out
    /// here in whole nanoseconds: never past that, and up to it but for
    /// the few nanoseconds dividing by three rounds away.
    #[test]
    fn a_cluster_lease_is_sure_for_two_thirds_of_its_life(
        since_sent in any::<u64>(),
        lease in any::<u64>(),
        whole_seconds in any::<bool>(),
        near_the_edge in proptest::option::of(-12_i128..12),
    ) {
        let unit = if whole_seconds { Duration::from_secs } else { Duration::from_nanos };
        let lease = unit(lease);
        let since_sent = match near_the_edge {
            // Within a few nanoseconds of two thirds, where it matters.
            Some(off) => {
                let edge = lease.as_nanos().cast_signed() * 2 / 3 + off;
                Duration::from_nanos_u128(edge.max(0).cast_unsigned())
            }
            None => unit(since_sent),
        };
        let (thirds_gone, two_thirds) = (since_sent.as_nanos() * 3, lease.as_nanos() * 2);
        if still_sure(since_sent, lease) {
            prop_assert!(thirds_gone < two_thirds);
            // A third of its life is left for the work to stop in.
            prop_assert!(since_sent + renew_every(lease) < lease);
        }
        if thirds_gone + 6 < two_thirds {
            prop_assert!(still_sure(since_sent, lease));
        }
        prop_assert_eq!(still_sure(since_sent, lease), since_sent < sure_for(lease));
        prop_assert!(sure_for(lease) + renew_every(lease) <= lease);
    }

    /// An outside sign-in, worked out a second way: every account it can
    /// reach, and the rules of `sign_in` checked against that list.
    #[test]
    fn a_sign_in_reaches_only_the_account_its_rules_allow(
        admitted in any::<bool>(),
        linked_to in proptest::option::of(0_u8..3),
        linking_for in proptest::option::of(0_u8..3),
        email_verified in any::<bool>(),
        email_owner in proptest::option::of(0_u8..3),
        trust_email in any::<bool>(),
        allow_signup in any::<bool>(),
    ) {
        let outcome = sign_in::arrive(Arrival {
            admitted, linked_to, linking_for, email_verified, email_owner, trust_email, allow_signup,
        });
        let reached = match outcome {
            sign_in::Outcome::SignIn(account) | sign_in::Outcome::Link(account, _) => Some(account),
            _ => None,
        };
        // Turned away by policy: nothing, whatever else holds.
        if !admitted {
            prop_assert_eq!(outcome, sign_in::Outcome::Refused(Refused::NotAllowed));
        }
        // A linked identity reaches its own account or none.
        if let Some(linked) = linked_to {
            prop_assert!(reached.is_none_or(|account| account == linked));
            prop_assert!(!matches!(outcome, sign_in::Outcome::Link(..) | sign_in::Outcome::SignUp));
        }
        // A link from settings reaches the account making it or none.
        if let Some(linking) = linking_for {
            prop_assert!(reached.is_none_or(|account| account == linking));
            prop_assert!(!matches!(outcome, sign_in::Outcome::SignUp));
        }
        // An email links, and an account is made, only when verified;
        // linking by email only where trusted; never a second account for
        // a held address.
        if let sign_in::Outcome::Link(account, LinkedBy::VerifiedEmail) = outcome {
            prop_assert!(email_verified && trust_email && email_owner == Some(account));
        }
        if outcome == sign_in::Outcome::SignUp {
            prop_assert!(email_verified && allow_signup && email_owner.is_none());
        }
        prop_assert!(!matches!(outcome, sign_in::Outcome::Link(_, LinkedBy::SignUp)));
        // Reaching some account is what an account it may reach allows.
        let may_reach = admitted
            && match (linked_to, linking_for) {
                (Some(linked), Some(linking)) => linked == linking,
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => email_verified && email_owner.is_some() && trust_email,
            };
        prop_assert_eq!(reached.is_some(), may_reach);
    }
}

fn asks() -> impl Strategy<Value = Asks> {
    any::<(bool, bool, bool, bool)>().prop_map(
        |(changes_database, checks_not_green, little_room, always)| Asks {
            changes_database,
            checks_not_green,
            little_room,
            always,
        },
    )
}

fn facts() -> impl Strategy<Value = Facts> {
    (
        proptest::sample::select(vec![Checks::Green, Checks::Failed, Checks::Unknown]),
        0..3_u32,
        prop_oneof![
            Just(updates::SAFE_FREE_BYTES - 1),
            Just(updates::SAFE_FREE_BYTES),
            any::<u64>()
        ],
        proptest::bool::weighted(0.9),
    )
        .prop_map(|(checks, migrations, free_bytes, rehearsed)| Facts {
            checks,
            migrations,
            free_bytes,
            rehearsed,
        })
}

proptest! {
    /// The maintainer's rule, written out a second way: a build goes out by
    /// itself when every check is green, a backup was just taken, 20 GB is
    /// free and the database doesn't change. Anything else needs a yes to
    /// that very build, from someone shown every reason it asked.
    #[test]
    fn an_update_goes_out_only_by_the_rule(
        facts in facts(),
        rule in any::<bool>(),
        build in 0..3_u8,
        yes in proptest::option::of((0..3_u8, asks(), 0..8_000_u64)),
        backup in proptest::option::of(0..8_000_u64),
    ) {
        let approval = yes.map(|(build, accepted, age)| Approval {
            build,
            accepted,
            age: Duration::from_secs(age),
        });
        let verdict = updates::may_switch(
            &build,
            &facts,
            rule,
            approval.as_ref(),
            backup.map(Duration::from_secs),
        );
        let backed_up = backup.is_some_and(|age| age < 3_600);
        let green = facts.checks == Checks::Green;
        let same = facts.migrations == 0;
        let room = facts.free_bytes >= 20 * (1 << 30);
        let safe = rule && green && same && room;
        let agreed = yes.is_some_and(|(to, shown, _)| {
            to == build
                && (green || shown.checks_not_green)
                && (same || shown.changes_database)
                && (room || shown.little_room)
                && (rule || shown.always)
        });
        prop_assert_eq!(verdict.goes(), facts.rehearsed && backed_up && (safe || agreed));
        prop_assert_eq!(verdict == Verdict::Safe, facts.rehearsed && backed_up && safe);
        // It may start exactly when it could switch with a fresh backup,
        // but for an approval nobody acted on in time.
        let start = updates::may_start(&build, &facts, rule, approval.as_ref());
        let in_time = yes.is_some_and(|(_, _, age)| age < 3_600);
        prop_assert_eq!(start.goes(), facts.rehearsed && (safe || (agreed && in_time)));
    }
}
