//! Every order of steps for one cluster lease and two server instances,
//! checked against the promise the lease makes: only one instance works
//! under it at a time, and a holder has stopped a third of the lease's life
//! before anyone else could take it.
//!
//! Time moves in thirds of the lease, the smallest span the code uses, and
//! the model keeps how long ago each thing happened rather than when, up to
//! a whole lease. Older than that is "a whole lease ago or longer", and a
//! statement that old is allowed everything any such age would allow, so
//! the model has no last moment: it covers a run of any length.
//!
//! Each instance is two tasks, as in the server. Its worker asks for the
//! lease, works while it holds it, and lets it go (`while_held`,
//! `try_acquire` and `release` in the server's `cluster` module). Its
//! heartbeat renews what the worker holds and lets go of a lease that was
//! renewed after the worker gave it up (`beat`). A holder gives its lease up
//! the moment `still_sure` says it can't count on it.
//!
//! Every statement is slow in every way: it reaches the database at any
//! moment after it was sent or never, its answer arrives at any moment after
//! that or is lost, and the lease's life is counted from any moment between
//! sending and running (a statement dates it from when its transaction
//! began). A renewal is sent at any moment, since no promise may depend on
//! how often the heartbeat runs.
//!
//! Assumed, as the code assumes: an instance's clock and the database's run
//! at the same rate, a holder wakes on time to give a lease up, cancelled
//! work stops at once, a statement whose call failed doesn't run later, and
//! one instance asks for a lease one call at a time (`try_acquire` refuses a
//! second call while one is under way). Not in the model: `fence`, the
//! second check a write under a lease makes in its own transaction, and more
//! than one lease (leases share nothing but the heartbeat).
//! `.claude/skills/cluster-leases/SKILL.md` says how to read a failure.

use std::{fmt, sync::LazyLock, time::Duration};

use super::{renew_every, still_sure, sure_for};
use crate::model_check::{Explored, Model, Path, explore, find, never};

const LEASE: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_secs(5);
const LEASE_TICKS: u8 = 3;
const _: () = assert!(TICK.as_secs() * LEASE_TICKS as u64 == LEASE.as_secs());
/// Ages stop counting here: "a whole lease ago, or longer".
const OLDEST: u8 = LEASE_TICKS;

fn ticks(span: Duration) -> u8 {
    assert!(
        span.as_nanos().is_multiple_of(TICK.as_nanos()),
        "{span:?} isn't a whole number of ticks: make TICK divide every timing the code uses"
    );
    u8::try_from(span.as_secs() / TICK.as_secs()).expect("a span of a few ticks")
}

fn span(ticks: u8) -> Duration {
    TICK * u32::from(ticks)
}

#[derive(Clone, Copy, Debug)]
struct Cluster {
    /// A take whose answer comes back too late to be sure of is let go.
    /// Before AWD-245 any answer started the work.
    refuses_a_late_take: bool,
    /// A lease is sure from the statement that last set its own life.
    /// Before AWD-245 every lease was trusted from the start of the last
    /// good heartbeat, even one that heartbeat never renewed.
    dates_each_lease: bool,
    /// Every take gets a token nobody has held. Before AWD-245 an instance
    /// that took its own unexpired lease again kept its token.
    new_token_each_take: bool,
    /// A renewal renews the tokens it names. Before AWD-245 it renewed by
    /// name, whatever token the lease had by then.
    renews_by_token: bool,
    /// When a holder stops counting on its lease: `still_sure`.
    sure: fn(Duration, Duration) -> bool,
    /// The lease is taken this many times at most.
    last_token: u8,
    /// How many thirds of a lease `World::elapsed` counts, for the tests
    /// that ask how long something took. None of the steps read it.
    counts_to: u8,
}

/// The lease's row, as the database has it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Row {
    holder: usize,
    token: u8,
    /// Thirds of a lease until it runs out; at zero or below it has, that
    /// long ago (at `-OLDEST`, that long ago or longer).
    left: i8,
}

/// The task that works under the lease.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Worker {
    Idle,
    /// A take sent `sent` thirds ago. `ran`: the token it took or that the
    /// lease was someone else's, once it has reached the database.
    Taking {
        sent: u8,
        ran: Option<Option<u8>>,
    },
    /// At work under a lease whose life was last set by a statement sent
    /// `sure_since` thirds ago.
    Working {
        token: u8,
        sure_since: u8,
    },
    /// Its work has stopped and its release is on the way.
    LettingGo {
        token: u8,
    },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Heartbeat {
    Resting,
    /// A renewal sent `sent` thirds ago for the token the worker held then.
    /// `ran`: the token it renewed, or that it renewed nothing.
    Renewing {
        sent: u8,
        asked: Option<u8>,
        ran: Option<Option<u8>>,
    },
    /// Releasing a lease that was renewed after the worker gave it up.
    LettingGo {
        token: u8,
    },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Instance {
    worker: Worker,
    heartbeat: Heartbeat,
    /// How long ago the last good heartbeat started: what the rule before
    /// AWD-245 counted from. Unused, and left at zero, by today's.
    last_good: u8,
}

impl Instance {
    fn works_under(&self) -> Option<u8> {
        match self.worker {
            Worker::Working { token, .. } => Some(token),
            Worker::Idle | Worker::Taking { .. } | Worker::LettingGo { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct World {
    row: Option<Row>,
    instances: [Instance; 2],
    /// Thirds of a lease since the start, up to `counts_to`.
    elapsed: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    AsksForTheLease(usize),
    TakeRuns {
        instance: usize,
        /// The token it took and the thirds of a lease it has left.
        took: Option<(u8, i8)>,
    },
    HearsItHasTheLease {
        instance: usize,
        in_time: bool,
    },
    HearsTheLeaseIsTaken(usize),
    TakeFails(usize),
    FinishesItsWork(usize),
    GivesUp(usize),
    SendsRenewal(usize),
    RenewalRuns {
        instance: usize,
        /// The thirds of a lease the renewed lease has left.
        renewed: Option<i8>,
    },
    HearsOfItsRenewal {
        instance: usize,
        kept: bool,
        lost: bool,
        lets_go: bool,
    },
    RenewalFails(usize),
    ReleaseRuns(usize),
    ReleaseLost(usize),
    TimePasses,
}

/// How much of a lease's life a statement left it, in words.
struct Left(i8);

impl fmt::Display for Left {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 > 0 {
            write!(
                formatter,
                "with {} of its {LEASE_TICKS} thirds left",
                self.0
            )
        } else {
            formatter.write_str("and has run out already")
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |index: &usize| index + 1;
        match self {
            Self::AsksForTheLease(index) => {
                write!(formatter, "instance {} asks for the lease", name(index))
            }
            Self::TakeRuns {
                instance,
                took: Some((token, left)),
            } => write!(
                formatter,
                "instance {}'s take reaches the database: the lease is its own under token \
                 {token}, {}",
                name(instance),
                Left(*left)
            ),
            Self::TakeRuns {
                instance,
                took: None,
            } => write!(
                formatter,
                "instance {}'s take reaches the database: the lease is someone else's",
                name(instance)
            ),
            Self::HearsItHasTheLease { instance, in_time } => write!(
                formatter,
                "instance {} hears it has the lease{}",
                name(instance),
                if *in_time {
                    " and starts work"
                } else {
                    " too late to be sure of it, and lets it go"
                }
            ),
            Self::HearsTheLeaseIsTaken(index) => {
                write!(
                    formatter,
                    "instance {} hears the lease is taken",
                    name(index)
                )
            }
            Self::TakeFails(index) => write!(formatter, "instance {}'s take fails", name(index)),
            Self::FinishesItsWork(index) => write!(
                formatter,
                "instance {} finishes its work and lets the lease go",
                name(index)
            ),
            Self::GivesUp(index) => write!(
                formatter,
                "instance {} can't be sure of its lease any longer and stops work",
                name(index)
            ),
            Self::SendsRenewal(index) => {
                write!(formatter, "instance {} sends a renewal", name(index))
            }
            Self::RenewalRuns { instance, renewed } => {
                write!(
                    formatter,
                    "instance {}'s renewal reaches the database: ",
                    name(instance)
                )?;
                match renewed {
                    Some(left) => write!(formatter, "the lease is renewed, {}", Left(*left)),
                    None => formatter.write_str("nothing of its own to renew"),
                }
            }
            Self::HearsOfItsRenewal {
                instance,
                kept,
                lost,
                lets_go,
            } => {
                write!(formatter, "instance {} hears ", name(instance))?;
                formatter.write_str(match (kept, lost, lets_go) {
                    (true, ..) => "its lease was renewed",
                    (false, true, true) => {
                        "its lease wasn't renewed and stops work; one it no longer holds was, \
                         and it lets that go"
                    }
                    (false, true, false) => "its lease wasn't renewed and stops work",
                    (false, false, true) => {
                        "a lease it no longer holds was renewed, and lets it go"
                    }
                    (false, false, false) => "there was nothing to renew",
                })
            }
            Self::RenewalFails(index) => {
                write!(formatter, "instance {}'s renewal fails", name(index))
            }
            Self::ReleaseRuns(index) => write!(
                formatter,
                "instance {}'s release reaches the database",
                name(index)
            ),
            Self::ReleaseLost(index) => write!(
                formatter,
                "instance {}'s release never reaches the database",
                name(index)
            ),
            Self::TimePasses => formatter.write_str("a third of a lease passes"),
        }
    }
}

/// How much of its life a lease dated `dated` thirds ago has left.
fn left_from(dated: u8) -> i8 {
    (LEASE_TICKS.cast_signed() - dated.cast_signed()).max(-OLDEST.cast_signed())
}

/// How long ago a statement sent `sent` thirds ago may date a lease from:
/// any moment since it was sent. One sent a whole lease ago or longer, where
/// ages stop counting, may date it from as long ago as changes anything.
fn datings(sent: u8) -> std::ops::RangeInclusive<u8> {
    0..=if sent == OLDEST { 2 * OLDEST } else { sent }
}

impl Cluster {
    /// `try_acquire`'s statement, with the lease's life counted from `dated`
    /// thirds ago (when its transaction began): the row it leaves, or None
    /// while the lease is someone else's.
    fn take(&self, row: Option<Row>, holder: usize, dated: u8) -> Option<Row> {
        // Whether the lease had run out by the moment the take is dated. One
        // that ran out a whole lease ago or longer had, whatever the moment.
        let ran_out =
            |row: Row| row.left <= -dated.cast_signed() || row.left == -OLDEST.cast_signed();
        let token = match row {
            None => 1,
            Some(row) if row.holder == holder => {
                let keeps = !self.new_token_each_take && !ran_out(row);
                if keeps { row.token } else { row.token + 1 }
            }
            Some(row) if ran_out(row) => row.token + 1,
            Some(_) => return None,
        };
        Some(Row {
            holder,
            token,
            left: left_from(dated),
        })
    }

    /// `renew`'s statement, now: the token it renews, if any.
    fn renew(&self, row: Option<Row>, holder: usize, asked: Option<u8>) -> Option<u8> {
        let (row, asked) = (row?, asked?);
        let named = !self.renews_by_token || row.token == asked;
        (row.holder == holder && row.left > 0 && named).then_some(row.token)
    }

    /// `release`'s statement, now.
    fn release(row: Option<Row>, holder: usize, token: u8) -> Option<Row> {
        row.map(|row| {
            let held = row.holder == holder && row.token == token && row.left > 0;
            Row {
                left: if held { 0 } else { row.left },
                ..row
            }
        })
    }

    /// Whether `instance` must give its lease up now.
    fn must_give_up(&self, instance: &Instance) -> bool {
        let Worker::Working { sure_since, .. } = instance.worker else {
            return false;
        };
        let since = if self.dates_each_lease {
            sure_since
        } else {
            instance.last_good
        };
        !(self.sure)(span(since), LEASE)
    }

    /// A third of a lease later.
    fn later(&self, world: &World) -> World {
        let older = |age: u8| (age + 1).min(OLDEST);
        let mut next = world.clone();
        if let Some(row) = &mut next.row {
            row.left = (row.left - 1).max(-OLDEST.cast_signed());
        }
        for instance in &mut next.instances {
            match &mut instance.worker {
                Worker::Taking { sent, .. } => *sent = older(*sent),
                Worker::Working { sure_since, .. } => *sure_since = older(*sure_since),
                Worker::Idle | Worker::LettingGo { .. } => {}
            }
            if let Heartbeat::Renewing { sent, .. } = &mut instance.heartbeat {
                *sent = older(*sent);
            }
            if !self.dates_each_lease {
                instance.last_good = older(instance.last_good);
            }
        }
        next.elapsed = (world.elapsed + 1).min(self.counts_to);
        next
    }
}

impl Model for Cluster {
    type State = World;
    type Step = Step;

    fn start(&self) -> World {
        World {
            row: None,
            instances: [Instance {
                worker: Worker::Idle,
                heartbeat: Heartbeat::Resting,
                last_good: 0,
            }; 2],
            elapsed: 0,
        }
    }

    fn steps(&self, world: &World) -> Vec<(Step, World)> {
        let mut steps = Vec::new();
        let mut then = |step: Step, change: &dyn Fn(&mut World)| {
            let mut next = world.clone();
            change(&mut next);
            steps.push((step, next));
        };

        for (index, instance) in world.instances.iter().enumerate() {
            match instance.worker {
                Worker::Idle => {
                    if world.row.is_none_or(|row| row.token < self.last_token) {
                        then(Step::AsksForTheLease(index), &|next| {
                            next.instances[index].worker = Worker::Taking { sent: 0, ran: None };
                        });
                    }
                }
                Worker::Taking { sent, ran: None } => {
                    for dated in datings(sent) {
                        let taken = self.take(world.row, index, dated);
                        then(
                            Step::TakeRuns {
                                instance: index,
                                took: taken.map(|row| (row.token, row.left)),
                            },
                            &|next| {
                                if taken.is_some() {
                                    next.row = taken;
                                }
                                next.instances[index].worker = Worker::Taking {
                                    sent,
                                    ran: Some(taken.map(|row| row.token)),
                                };
                            },
                        );
                    }
                    then(Step::TakeFails(index), &|next| {
                        next.instances[index].worker = Worker::Idle;
                    });
                }
                Worker::Taking {
                    sent,
                    ran: Some(took),
                } => {
                    match took {
                        Some(token) => {
                            let in_time =
                                !self.refuses_a_late_take || (self.sure)(span(sent), LEASE);
                            then(
                                Step::HearsItHasTheLease {
                                    instance: index,
                                    in_time,
                                },
                                &|next| {
                                    next.instances[index].worker = if in_time {
                                        Worker::Working {
                                            token,
                                            sure_since: sent,
                                        }
                                    } else {
                                        Worker::LettingGo { token }
                                    };
                                },
                            );
                        }
                        None => then(Step::HearsTheLeaseIsTaken(index), &|next| {
                            next.instances[index].worker = Worker::Idle;
                        }),
                    }
                    then(Step::TakeFails(index), &|next| {
                        next.instances[index].worker = Worker::Idle;
                    });
                }
                Worker::Working { token, .. } => {
                    if self.must_give_up(instance) {
                        then(Step::GivesUp(index), &|next| {
                            next.instances[index].worker = Worker::LettingGo { token };
                        });
                    }
                    then(Step::FinishesItsWork(index), &|next| {
                        next.instances[index].worker = Worker::LettingGo { token };
                    });
                }
                Worker::LettingGo { token } => {
                    then(Step::ReleaseRuns(index), &|next| {
                        next.row = Self::release(world.row, index, token);
                        next.instances[index].worker = Worker::Idle;
                    });
                    then(Step::ReleaseLost(index), &|next| {
                        next.instances[index].worker = Worker::Idle;
                    });
                }
            }

            match instance.heartbeat {
                Heartbeat::Resting => {
                    let asked = instance.works_under();
                    // A renewal with nothing to renew matters only to the
                    // rule that counted from the last good heartbeat.
                    if asked.is_some() || !self.dates_each_lease {
                        then(Step::SendsRenewal(index), &|next| {
                            next.instances[index].heartbeat = Heartbeat::Renewing {
                                sent: 0,
                                asked,
                                ran: None,
                            };
                        });
                    }
                }
                Heartbeat::Renewing {
                    sent,
                    asked,
                    ran: None,
                } => {
                    let renewed = self.renew(world.row, index, asked);
                    // What a renewal that renews nothing is dated from
                    // changes nothing.
                    let datings = if renewed.is_some() {
                        datings(sent)
                    } else {
                        0..=0
                    };
                    for dated in datings {
                        then(
                            Step::RenewalRuns {
                                instance: index,
                                renewed: renewed.map(|_| left_from(dated)),
                            },
                            &|next| {
                                if renewed.is_some()
                                    && let Some(row) = &mut next.row
                                {
                                    row.left = left_from(dated);
                                }
                                next.instances[index].heartbeat = Heartbeat::Renewing {
                                    sent,
                                    asked,
                                    ran: Some(renewed),
                                };
                            },
                        );
                    }
                    then(Step::RenewalFails(index), &|next| {
                        next.instances[index].heartbeat = Heartbeat::Resting;
                    });
                }
                Heartbeat::Renewing {
                    sent,
                    asked,
                    ran: Some(renewed),
                } => {
                    // `beat`, once `renew` has answered.
                    let held = instance.works_under();
                    let kept = held.is_some() && held == renewed;
                    let lost = held.is_some() && held == asked && !kept;
                    let lets_go = renewed.filter(|_| !kept);
                    then(
                        Step::HearsOfItsRenewal {
                            instance: index,
                            kept,
                            lost,
                            lets_go: lets_go.is_some(),
                        },
                        &|next| {
                            let me = &mut next.instances[index];
                            if !self.dates_each_lease {
                                me.last_good = sent;
                            }
                            if let Worker::Working { token, sure_since } = me.worker {
                                if kept {
                                    me.worker = Worker::Working {
                                        token,
                                        sure_since: sure_since.min(sent),
                                    };
                                } else if lost {
                                    me.worker = Worker::LettingGo { token };
                                }
                            }
                            me.heartbeat = match lets_go {
                                Some(token) => Heartbeat::LettingGo { token },
                                None => Heartbeat::Resting,
                            };
                        },
                    );
                    then(Step::RenewalFails(index), &|next| {
                        next.instances[index].heartbeat = Heartbeat::Resting;
                    });
                }
                Heartbeat::LettingGo { token } => {
                    then(Step::ReleaseRuns(index), &|next| {
                        next.row = Self::release(world.row, index, token);
                        next.instances[index].heartbeat = Heartbeat::Resting;
                    });
                    then(Step::ReleaseLost(index), &|next| {
                        next.instances[index].heartbeat = Heartbeat::Resting;
                    });
                }
            }
        }

        // A holder wakes on time to give its lease up: time can't pass it.
        let due = world
            .instances
            .iter()
            .any(|instance| self.must_give_up(instance));
        if !due {
            let later = self.later(world);
            then(Step::TimePasses, &|next| *next = later.clone());
        }
        steps
    }
}

const STATE_LIMIT: usize = 2_000_000;

const TODAY: Cluster = Cluster {
    refuses_a_late_take: true,
    dates_each_lease: true,
    new_token_each_take: true,
    renews_by_token: true,
    sure: still_sure,
    last_token: 4,
    counts_to: 0,
};

/// Today's rules, explored once for every test that asks about them.
static EXPLORED: LazyLock<Explored<Cluster>> = LazyLock::new(|| explore(&TODAY, STATE_LIMIT));

fn two_at_work(world: &World) -> bool {
    world
        .instances
        .iter()
        .all(|instance| instance.works_under().is_some())
}

/// An instance at work whose lease isn't its own in the database for
/// another third of a lease: the time its work has to stop in.
fn works_without_room(world: &World) -> bool {
    let room = ticks(LEASE - sure_for(LEASE)).cast_signed();
    world.instances.iter().enumerate().any(|(index, instance)| {
        instance.works_under().is_some_and(|token| {
            !world
                .row
                .is_some_and(|row| row.holder == index && row.token == token && row.left >= room)
        })
    })
}

fn told<M: Model<Step = Step>>(path: &Path<M>) -> Vec<String> {
    path.steps.iter().map(ToString::to_string).collect()
}

#[test]
fn the_timings_are_whole_thirds() {
    assert_eq!(ticks(renew_every(LEASE)), 1);
    assert_eq!(ticks(sure_for(LEASE)), 2);
    assert_eq!(span(LEASE_TICKS), LEASE);
}

#[test]
fn only_one_instance_works_under_the_lease_with_a_third_of_it_to_spare() {
    never(EXPLORED.reaches(two_at_work));
    never(EXPLORED.reaches(works_without_room));
}

/// A holder whose renewals come back keeps its lease: three leases on it is
/// still at work under the token it first took.
#[test]
fn a_holder_that_keeps_renewing_keeps_its_lease() {
    let long = Cluster {
        last_token: 1,
        counts_to: 3 * LEASE_TICKS,
        ..TODAY
    };
    let kept = explore(&long, STATE_LIMIT).reaches(|world| {
        world.elapsed == long.counts_to && world.instances[0].works_under() == Some(1)
    });
    assert!(kept.is_some(), "a renewed lease was lost anyway");
}

/// The same steps from a state already reached, with or without the
/// releases that reach the database.
struct After {
    rules: Cluster,
    from: World,
    releases_arrive: bool,
}

impl Model for After {
    type State = World;
    type Step = Step;

    fn start(&self) -> World {
        self.from.clone()
    }

    fn steps(&self, world: &World) -> Vec<(Step, World)> {
        let mut steps = self.rules.steps(world);
        steps.retain(|(step, _)| self.releases_arrive || !matches!(step, Step::ReleaseRuns(_)));
        steps
    }
}

/// A lease let go is taken at once, without waiting for it to run out; one
/// that isn't let go is taken once it has run out, and not before.
#[test]
fn a_released_lease_is_taken_at_once_and_a_lost_one_when_it_runs_out() {
    let rules = Cluster {
        last_token: 2,
        counts_to: LEASE_TICKS + 1,
        ..TODAY
    };
    let first_at_work = find(&rules, STATE_LIMIT, |world| {
        world.instances[0].works_under() == Some(1)
    })
    .expect("the first instance takes the lease")
    .end;
    let second_at_work = |world: &World| world.instances[1].works_under() == Some(2);

    let released = After {
        rules,
        from: first_at_work.clone(),
        releases_arrive: true,
    };
    let at_once = find(&released, STATE_LIMIT, |world| {
        world.elapsed == 0 && second_at_work(world)
    })
    .expect("a released lease is taken at once");
    assert!(
        told(&at_once).contains(&"instance 1's release reaches the database".to_owned()),
        "{at_once}"
    );

    let unreleased = explore(
        &After {
            rules,
            from: first_at_work,
            releases_arrive: false,
        },
        STATE_LIMIT,
    );
    never(unreleased.reaches(|world| world.elapsed < LEASE_TICKS && second_at_work(world)));
    assert!(
        unreleased
            .reaches(|world| world.elapsed == LEASE_TICKS && second_at_work(world))
            .is_some(),
        "a lease that ran out was never taken over"
    );
}

/// The lease goes back and forth: the first holder can have it a second
/// time, under a token of its own.
#[test]
fn a_lease_taken_over_can_come_back() {
    let back = EXPLORED.reaches(|world| world.instances[0].works_under() == Some(3));
    assert!(back.is_some(), "the first holder never got the lease back");
}

/// A take answered two thirds of a lease after it was sent is let go, not
/// worked under.
#[test]
fn a_take_answered_too_late_is_let_go() {
    let answers = |sent: u8| {
        let mut world = TODAY.start();
        world.row = Some(Row {
            holder: 0,
            token: 1,
            left: left_from(sent),
        });
        world.instances[0].worker = Worker::Taking {
            sent,
            ran: Some(Some(1)),
        };
        TODAY
            .steps(&world)
            .into_iter()
            .map(|(step, _)| step.to_string())
            .collect::<Vec<_>>()
    };
    let in_time = "instance 1 hears it has the lease and starts work".to_owned();
    let late =
        "instance 1 hears it has the lease too late to be sure of it, and lets it go".to_owned();
    assert!(answers(1).contains(&in_time));
    assert!(!answers(1).contains(&late));
    assert!(answers(2).contains(&late));
    assert!(!answers(2).contains(&in_time));
}

/// What AWD-245 fixed first: an answer to a take was trusted however late
/// it came. The lease ran out on the way, the other instance took it, and
/// then the answer started a second holder.
#[test]
fn a_late_answer_to_a_take_started_a_second_holder() {
    let before = Cluster {
        refuses_a_late_take: false,
        ..TODAY
    };
    let path =
        find(&before, STATE_LIMIT, two_at_work).expect("a late answer starts a second holder");
    assert_eq!(
        told(&path),
        [
            "instance 1 asks for the lease",
            "instance 1's take reaches the database: the lease is its own under token 1, with 3 \
             of its 3 thirds left",
            "instance 2 asks for the lease",
            "a third of a lease passes",
            "a third of a lease passes",
            "a third of a lease passes",
            "instance 1 hears it has the lease and starts work",
            "instance 2's take reaches the database: the lease is its own under token 2, with 3 \
             of its 3 thirds left",
            "instance 2 hears it has the lease and starts work",
        ]
    );
}

/// The rule before AWD-245 trusted every lease from the start of the last
/// good heartbeat. A lease taken while that heartbeat ran wasn't renewed by
/// it, so it was trusted for longer than it had.
#[test]
fn a_heartbeat_that_never_renewed_a_lease_vouched_for_it() {
    let before = Cluster {
        dates_each_lease: false,
        ..TODAY
    };
    assert!(find(&before, STATE_LIMIT, works_without_room).is_some());
    assert!(find(&before, STATE_LIMIT, two_at_work).is_some());
}

/// Before AWD-245 an instance that took its own unexpired lease again kept
/// the token, so a release still on its way for the holding it had given up
/// ended the new one in the database while its work went on.
#[test]
fn a_release_for_an_old_holding_ended_a_new_one_under_the_same_token() {
    let before = Cluster {
        new_token_each_take: false,
        ..TODAY
    };
    assert!(find(&before, STATE_LIMIT, works_without_room).is_some());
    assert!(find(&before, STATE_LIMIT, two_at_work).is_some());
}

/// Before AWD-245 a renewal renewed by name. One sent for a holding since
/// let go could renew the lease taken again after it, find nobody held that
/// yet, and release it just before the take's answer started work. Nothing
/// has to fail for it: a slow renewal is enough.
#[test]
fn a_renewal_by_name_let_go_of_a_lease_being_taken() {
    let before = Cluster {
        renews_by_token: false,
        ..TODAY
    };
    let path = find(&before, STATE_LIMIT, works_without_room)
        .expect("a slow renewal lets go of the lease being taken");
    assert_eq!(
        told(&path),
        [
            "instance 1 asks for the lease",
            "instance 1's take reaches the database: the lease is its own under token 1, with 3 \
             of its 3 thirds left",
            "instance 1 hears it has the lease and starts work",
            "instance 1 sends a renewal",
            "instance 1 finishes its work and lets the lease go",
            "instance 1's release reaches the database",
            "instance 1 asks for the lease",
            "instance 1's take reaches the database: the lease is its own under token 2, with 3 \
             of its 3 thirds left",
            "instance 1's renewal reaches the database: the lease is renewed, with 3 of its 3 \
             thirds left",
            "instance 1 hears a lease it no longer holds was renewed, and lets it go",
            "instance 1 hears it has the lease and starts work",
            "instance 1's release reaches the database",
        ]
    );
    assert!(find(&before, STATE_LIMIT, two_at_work).is_some());
}

/// A wrong timing: a holder that counts on its lease for its whole life
/// is still at work at the moment another instance may take it.
#[test]
fn a_holder_sure_for_the_whole_lease_works_beside_its_successor() {
    let wrong = Cluster {
        sure: |since_sent, lease| since_sent < lease,
        ..TODAY
    };
    assert!(find(&wrong, STATE_LIMIT, works_without_room).is_some());
    assert!(find(&wrong, STATE_LIMIT, two_at_work).is_some());
}

/// Main as it was before AWD-245, all four at once.
#[test]
fn the_rules_before_awd_245_let_two_instances_work_at_once() {
    let before = Cluster {
        refuses_a_late_take: false,
        dates_each_lease: false,
        new_token_each_take: false,
        renews_by_token: false,
        ..TODAY
    };
    assert!(find(&before, STATE_LIMIT, two_at_work).is_some());
}
