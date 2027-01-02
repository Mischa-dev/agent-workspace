//! Whether a new build of the app may replace the running one: by itself,
//! because it is a safe one, or because someone who runs the server approved
//! exactly that build. Everything else waits for them.
//!
//! The server asks twice. `may_start` decides whether the host may begin;
//! `may_switch` decides again at the last moment, with what was measured
//! after the backup was taken, so nothing that turned out worse than what
//! was approved goes out on the old approval.

use std::time::Duration;

/// The room a safe update leaves on the server's disk.
pub const SAFE_FREE_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// How old the backup behind an update may be when the switch happens. It
/// is taken by the update itself, so this only has to cover a slow one.
pub const BACKUP_COUNTS_FOR: Duration = Duration::from_secs(60 * 60);

/// How long an approval waits to be started. After that the server was out
/// of reach, and an update at some later moment would be a surprise.
pub const APPROVAL_LASTS: Duration = Duration::from_secs(60 * 60);

/// What the code host says about the build's commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checks {
    /// Every check finished and passed.
    Green,
    /// At least one failed or was stopped.
    Failed,
    /// Nobody could say.
    Unknown,
}

/// What the host measured about a build, on the server it would run on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Facts {
    pub checks: Checks,
    /// Database changes it would make.
    pub migrations: u32,
    pub free_bytes: u64,
    /// The build checked itself against the live settings and data, and
    /// found nothing that stops it.
    pub rehearsed: bool,
}

/// Why a person is asked. None set: nobody has to be.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Asks {
    pub changes_database: bool,
    pub checks_not_green: bool,
    pub little_room: bool,
    /// This server asks about every update.
    pub always: bool,
}

impl Asks {
    pub fn none(self) -> bool {
        self == Self::default()
    }

    /// Whether everything asked here was asked there too.
    pub fn within(self, accepted: Self) -> bool {
        (!self.changes_database || accepted.changes_database)
            && (!self.checks_not_green || accepted.checks_not_green)
            && (!self.little_room || accepted.little_room)
            && (!self.always || accepted.always)
    }
}

/// What someone said yes to: this build, for these reasons, this long ago.
#[derive(Clone, Copy, Debug)]
pub struct Approval<B> {
    pub build: B,
    pub accepted: Asks,
    pub age: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// A safe one: nobody is asked.
    Safe,
    Approved,
    /// It waits for someone who runs the server.
    Ask(Asks),
    /// Nobody can let this one through.
    Never(Stop),
}

impl Verdict {
    pub fn goes(self) -> bool {
        matches!(self, Self::Safe | Self::Approved)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// It failed its own checks on this server, or never made them.
    NotRehearsed,
    /// No backup was taken for it just now.
    NoBackup,
}

/// Why a person is asked about a build with these facts. `safe_ones_go` is
/// the host's own setting.
pub fn asks(facts: &Facts, safe_ones_go: bool) -> Asks {
    Asks {
        changes_database: facts.migrations > 0,
        checks_not_green: facts.checks != Checks::Green,
        little_room: facts.free_bytes < SAFE_FREE_BYTES,
        always: !safe_ones_go,
    }
}

/// Whether the host may start on `build` now.
pub fn may_start<B: PartialEq>(
    build: &B,
    facts: &Facts,
    safe_ones_go: bool,
    approval: Option<&Approval<B>>,
) -> Verdict {
    let waiting = approval.filter(|approval| approval.age < APPROVAL_LASTS);
    settle(build, facts, safe_ones_go, waiting)
}

/// Whether the host may put `build` in place of the running one, with the
/// facts measured again after the backup. When it started, its approval was
/// in time, so how old it is by now doesn't matter.
pub fn may_switch<B: PartialEq>(
    build: &B,
    facts: &Facts,
    safe_ones_go: bool,
    approval: Option<&Approval<B>>,
    backup_age: Option<Duration>,
) -> Verdict {
    if backup_age.is_none_or(|age| age >= BACKUP_COUNTS_FOR) {
        return Verdict::Never(Stop::NoBackup);
    }
    settle(build, facts, safe_ones_go, approval)
}

fn settle<B: PartialEq>(
    build: &B,
    facts: &Facts,
    safe_ones_go: bool,
    approval: Option<&Approval<B>>,
) -> Verdict {
    if !facts.rehearsed {
        return Verdict::Never(Stop::NotRehearsed);
    }
    let asks = asks(facts, safe_ones_go);
    if asks.none() {
        return Verdict::Safe;
    }
    match approval {
        Some(approval) if approval.build == *build && asks.within(approval.accepted) => {
            Verdict::Approved
        }
        _ => Verdict::Ask(asks),
    }
}

/// Whether the host may put the old build back by itself: only when the
/// database is still one the old build knows. Going back past a database
/// change would lose what was written since, so a person decides that.
pub fn may_go_back(migrations_the_old_build_lacks: u32) -> bool {
    migrations_the_old_build_lacks == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE: Facts = Facts {
        checks: Checks::Green,
        migrations: 0,
        free_bytes: SAFE_FREE_BYTES,
        rehearsed: true,
    };
    const JUST_NOW: Option<Duration> = Some(Duration::ZERO);

    fn yes(build: u8, accepted: Asks) -> Approval<u8> {
        Approval {
            build,
            accepted,
            age: Duration::ZERO,
        }
    }

    #[test]
    fn a_safe_update_asks_nobody_and_each_missing_part_asks() {
        assert_eq!(may_start(&1, &SAFE, true, None), Verdict::Safe);
        let cases = [
            (
                Facts {
                    migrations: 1,
                    ..SAFE
                },
                true,
                Asks {
                    changes_database: true,
                    ..Asks::default()
                },
            ),
            (
                Facts {
                    checks: Checks::Failed,
                    ..SAFE
                },
                true,
                Asks {
                    checks_not_green: true,
                    ..Asks::default()
                },
            ),
            (
                Facts {
                    checks: Checks::Unknown,
                    ..SAFE
                },
                true,
                Asks {
                    checks_not_green: true,
                    ..Asks::default()
                },
            ),
            (
                Facts {
                    free_bytes: SAFE_FREE_BYTES - 1,
                    ..SAFE
                },
                true,
                Asks {
                    little_room: true,
                    ..Asks::default()
                },
            ),
            (
                SAFE,
                false,
                Asks {
                    always: true,
                    ..Asks::default()
                },
            ),
        ];
        for (facts, rule, asked) in cases {
            assert_eq!(may_start(&1, &facts, rule, None), Verdict::Ask(asked));
            assert_eq!(
                may_switch(&1, &facts, rule, None, JUST_NOW),
                Verdict::Ask(asked)
            );
            // Someone who was shown exactly that may let it through.
            let approval = yes(1, asked);
            assert_eq!(
                may_start(&1, &facts, rule, Some(&approval)),
                Verdict::Approved
            );
            // Someone who was shown none of it didn't agree to it.
            let blind = yes(1, Asks::default());
            assert_eq!(
                may_start(&1, &facts, rule, Some(&blind)),
                Verdict::Ask(asked)
            );
            // And a yes to another build says nothing about this one.
            let other = yes(2, asked);
            assert_eq!(
                may_start(&1, &facts, rule, Some(&other)),
                Verdict::Ask(asked)
            );
        }
    }

    #[test]
    fn an_approval_runs_out_before_the_start_and_not_after() {
        let facts = Facts {
            migrations: 2,
            ..SAFE
        };
        let accepted = asks(&facts, true);
        let old = |age| Approval {
            build: 1,
            accepted,
            age,
        };
        let in_time = old(APPROVAL_LASTS - Duration::from_nanos(1));
        let late = old(APPROVAL_LASTS);
        assert_eq!(
            may_start(&1, &facts, true, Some(&in_time)),
            Verdict::Approved
        );
        assert_eq!(
            may_start(&1, &facts, true, Some(&late)),
            Verdict::Ask(accepted)
        );
        assert_eq!(
            may_switch(&1, &facts, true, Some(&late), JUST_NOW),
            Verdict::Approved
        );
    }

    #[test]
    fn nothing_switches_without_a_backup_or_a_rehearsal() {
        let stale = Some(BACKUP_COUNTS_FOR);
        let fresh = Some(BACKUP_COUNTS_FOR - Duration::from_nanos(1));
        assert_eq!(
            may_switch(&1, &SAFE, true, None, None),
            Verdict::Never(Stop::NoBackup)
        );
        assert_eq!(
            may_switch(&1, &SAFE, true, None, stale),
            Verdict::Never(Stop::NoBackup)
        );
        assert_eq!(may_switch(&1, &SAFE, true, None, fresh), Verdict::Safe);
        let untried = Facts {
            rehearsed: false,
            ..SAFE
        };
        let everything = Asks {
            changes_database: true,
            checks_not_green: true,
            little_room: true,
            always: true,
        };
        let approval = yes(1, everything);
        let never = Verdict::Never(Stop::NotRehearsed);
        assert_eq!(may_start(&1, &untried, true, Some(&approval)), never);
        assert_eq!(
            may_switch(&1, &untried, true, Some(&approval), fresh),
            never
        );
        assert!(!never.goes());
        assert!(Verdict::Safe.goes() && Verdict::Approved.goes());
        assert!(!Verdict::Ask(everything).goes());
    }

    #[test]
    fn going_back_needs_a_database_the_old_build_knows() {
        assert!(may_go_back(0));
        assert!(!may_go_back(1));
    }
}
