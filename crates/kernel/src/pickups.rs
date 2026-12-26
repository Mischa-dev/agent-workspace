//! Work that names nobody: who is asked to look at it, one account at a
//! time (AWD-365).
//!
//! A message that tags nobody, a task that is ready with nobody on it and a
//! finished task that wants a second pair of eyes all wait to be picked up.
//! Asking every agent at once costs a wake each and gets several of them
//! working on the same thing; asking nobody leaves the person to choose.
//! So it is put to one account, and to the next only when that one let it
//! go or didn't come for it.
//!
//! What is asked is an ordinary optional reply request, so any agent takes
//! part with the tools it has. This module decides, from what became of
//! those requests, whether to wait, ask the next one or stop. Who is next
//! is an order over plain facts ([`Standing`]); what a message means is
//! read by whoever looks at it, never here.

use crate::wakes::{Candidate, Message, sender_allowed};

/// What waits to be picked up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Kind {
    /// A message that names nobody.
    Message,
    /// A task that can start, with nobody on it.
    Task,
    /// A finished task, for someone who didn't do it to check.
    Check,
    /// Something one account in particular should know.
    Notice,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Message, Self::Task, Self::Check, Self::Notice];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Task => "task",
            Self::Check => "check",
            Self::Notice => "notice",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// How long an account has to come for what it was asked, in seconds. One
/// that is in touch hears at once; one that has to be started needs longer.
pub const ONLINE_WAIT: u64 = 60;
pub const ASLEEP_WAIT: u64 = 180;

/// How long a message rests before anyone is asked, so the few lines
/// someone sends one after the other are read as one, and in seconds how
/// long a task does, so whoever made it can still give it to someone.
pub const MESSAGE_SETTLE: u64 = 5;
pub const TASK_SETTLE: u64 = 20;

/// How many accounts look at a message and let it go before nobody else is
/// asked. A task or a check is put to everyone who could take it.
pub const MESSAGE_LOOKS: usize = 3;

/// How often finished work goes back and forth between the one who did it
/// and those who check it before it is a person's to look at.
pub const CHECK_ROUNDS: i64 = 3;

/// What an account did with being asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Turn {
    /// It was told and hasn't come yet; `until` is when it is passed over.
    Waiting { until: u64 },
    /// It came and is reading or working.
    Looking,
    /// It answered.
    Answered,
    /// It looked and let it go.
    LetGo,
    /// It looked and says nobody is needed.
    NobodyNeeded,
    /// It never came, stopped checking in, or was stopped.
    Missed,
}

/// What to do now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Next {
    /// Look again at this time.
    WaitUntil(u64),
    /// Someone is on it; look again when that ends.
    WaitForThem,
    /// Ask the next account.
    Ask,
    /// Someone has it.
    Taken,
    /// Those who looked had nothing to add.
    Quiet,
    /// Nobody who could take it did.
    Nobody,
}

/// What to do about something waiting to be picked up, given what became of
/// everyone asked so far. `taken` is whether the thing itself says someone
/// has it now (a task is held, a checked task has moved on), and
/// `more` whether anyone is left to ask.
///
/// At most one account that was asked is ever waited for: another is asked
/// only when nobody is waiting or looking.
pub fn next(kind: Kind, now: u64, turns: &[Turn], taken: bool, more: bool) -> Next {
    if taken {
        return Next::Taken;
    }
    // An answer is a message's end, a check's result and all that a notice
    // asks for. A task needs holding, not only a word about it.
    if !matches!(kind, Kind::Task) && turns.contains(&Turn::Answered) {
        return Next::Taken;
    }
    if turns.contains(&Turn::Looking) {
        return Next::WaitForThem;
    }
    let latest = turns.iter().filter_map(|turn| match turn {
        Turn::Waiting { until } if *until > now => Some(*until),
        _ => None,
    });
    if let Some(until) = latest.max() {
        return Next::WaitUntil(until);
    }
    let looked = turns
        .iter()
        .filter(|turn| matches!(turn, Turn::LetGo | Turn::Answered))
        .count();
    match kind {
        Kind::Message => {
            // Only an account can say that nothing was wanted. Where they
            // passed without saying so, whoever wrote it is told that none
            // of them took it.
            if turns.contains(&Turn::NobodyNeeded) {
                Next::Quiet
            } else if more && looked < MESSAGE_LOOKS {
                Next::Ask
            } else {
                Next::Nobody
            }
        }
        // Whoever it is for has seen it, or can't be reached; nobody else
        // is told in their place.
        Kind::Notice => {
            if looked > 0 || turns.contains(&Turn::NobodyNeeded) {
                Next::Quiet
            } else if more {
                Next::Ask
            } else {
                Next::Nobody
            }
        }
        Kind::Task | Kind::Check => {
            if more {
                Next::Ask
            } else {
                Next::Nobody
            }
        }
    }
}

/// What is known of an account that could be asked. The order it is asked
/// in follows from these alone.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Standing {
    /// It didn't come for the last thing it was asked.
    pub missed_last: bool,
    /// The message answers one of its own.
    pub answered: bool,
    /// It manages this space.
    pub manages: bool,
    /// It has already said something where this is.
    pub was_here: bool,
    /// Its setting is to join in.
    pub joins_in: bool,
    /// It is in touch now, rather than having to be started.
    pub online: bool,
    /// How many things it is working on.
    pub busy_with: u32,
    /// When it was last asked for something nobody was named for, in
    /// seconds; 0 for never. Whoever waited longest goes first.
    pub last_asked: u64,
}

/// Where an account comes, most telling first.
pub type Place = (bool, bool, bool, bool, bool, bool, u32, u64);

/// Where an account comes in the order: the smallest is asked first.
///
/// One that didn't come last time goes behind everyone who did, whatever
/// else is true of it, so an agent that has gone quiet costs one wait and
/// not one every time. A space's manager sees messages first, to answer
/// or to pass on, and work last: it is there to keep others going.
pub fn place(kind: Kind, standing: &Standing) -> Place {
    let work = matches!(kind, Kind::Task | Kind::Check);
    (
        standing.missed_last,
        !standing.answered,
        standing.manages == work,
        !standing.was_here,
        !standing.joins_in,
        !standing.online,
        standing.busy_with,
        standing.last_asked,
    )
}

/// What is known of a new message when it is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Written {
    /// In a channel, a thread under one or a thing's comments. DMs and
    /// groups ask their members already.
    pub in_the_open: bool,
    /// A working note.
    pub note: bool,
    /// Nobody asked its author to write it.
    pub fresh: bool,
    /// Its author sent it from their own sign-in, not an app or a rule.
    pub by_hand: bool,
    /// Its author takes requests: an answerer, not a person.
    pub author_answers: bool,
    pub names_anyone: bool,
    /// It asked someone already: those working in the thread.
    pub asked_someone: bool,
    /// It answers someone else's message, or people are talking to each
    /// other here right now: it is for them.
    pub between_people: bool,
}

/// Whether a new message waits to be picked up. Only what a person says
/// themselves does, so nothing an agent posts sets another going unless it
/// names it.
pub const fn waits(message: &Written) -> bool {
    message.in_the_open
        && message.fresh
        && message.by_hand
        && !message.note
        && !message.author_answers
        && !message.names_anyone
        && !message.asked_someone
        && !message.between_people
}

/// Whether an account could be given its turn at all: it is on, takes
/// requests, can see where this is, works there, and lets whoever this
/// comes from ask it.
pub const fn may_have_a_turn(message: &Message, candidate: &Candidate) -> bool {
    candidate.active
        && candidate.takes_requests
        && candidate.can_see
        && candidate.works_here
        && sender_allowed(candidate, message)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const NOW: u64 = 1_000;

    #[test]
    fn it_is_put_to_one_account_and_then_the_next() {
        let ask = |turns: &[Turn]| next(Kind::Message, NOW, turns, false, true);
        assert_eq!(ask(&[]), Next::Ask);
        assert_eq!(
            ask(&[Turn::Waiting { until: NOW + 10 }]),
            Next::WaitUntil(NOW + 10)
        );
        assert_eq!(ask(&[Turn::Waiting { until: NOW }]), Next::Ask);
        assert_eq!(ask(&[Turn::Looking]), Next::WaitForThem);
        assert_eq!(ask(&[Turn::LetGo]), Next::Ask);
        assert_eq!(ask(&[Turn::Missed, Turn::Answered]), Next::Taken);
    }

    #[test]
    fn a_message_is_put_to_a_few_and_no_more() {
        let let_go = [Turn::LetGo; MESSAGE_LOOKS];
        assert_eq!(next(Kind::Message, NOW, &let_go, false, true), Next::Nobody);
        assert_eq!(
            next(Kind::Message, NOW, &[Turn::NobodyNeeded], false, true),
            Next::Quiet
        );
        // One who never came is not one who looked.
        assert_eq!(
            next(
                Kind::Message,
                NOW,
                &[Turn::Missed; MESSAGE_LOOKS],
                false,
                true
            ),
            Next::Ask
        );
        assert_eq!(
            next(Kind::Message, NOW, &[Turn::Missed], false, false),
            Next::Nobody
        );
        assert_eq!(
            next(Kind::Message, NOW, &[Turn::LetGo], false, false),
            Next::Nobody
        );
    }

    #[test]
    fn a_task_needs_someone_holding_it() {
        let let_go = [Turn::LetGo; 5];
        assert_eq!(next(Kind::Task, NOW, &let_go, false, true), Next::Ask);
        assert_eq!(next(Kind::Task, NOW, &let_go, false, false), Next::Nobody);
        assert_eq!(
            next(Kind::Task, NOW, &[Turn::Answered], false, true),
            Next::Ask
        );
        assert_eq!(
            next(Kind::Task, NOW, &[Turn::Answered], true, true),
            Next::Taken
        );
        assert_eq!(
            next(Kind::Check, NOW, &[Turn::Answered], false, true),
            Next::Taken
        );
    }

    #[test]
    fn whoever_went_quiet_goes_last_and_managers_leave_the_work_to_others() {
        let member = Standing {
            online: true,
            ..Standing::default()
        };
        let manager = Standing {
            manages: true,
            ..member
        };
        let quiet_manager = Standing {
            missed_last: true,
            ..manager
        };
        let before =
            |kind, first: &Standing, second: &Standing| place(kind, first) < place(kind, second);
        assert!(before(Kind::Message, &manager, &member));
        assert!(before(Kind::Message, &member, &quiet_manager));
        assert!(before(Kind::Task, &member, &manager));
        assert!(before(Kind::Check, &member, &manager));
        let asleep = Standing {
            online: false,
            ..member
        };
        assert!(before(Kind::Task, &member, &asleep));
        let was_here = Standing {
            was_here: true,
            ..asleep
        };
        assert!(before(Kind::Message, &was_here, &member));
        let answered = Standing {
            answered: true,
            ..asleep
        };
        assert!(before(Kind::Message, &answered, &manager));
    }

    #[test]
    fn only_a_persons_own_words_to_nobody_wait() {
        let open = Written {
            in_the_open: true,
            note: false,
            fresh: true,
            by_hand: true,
            author_answers: false,
            names_anyone: false,
            asked_someone: false,
            between_people: false,
        };
        assert!(waits(&open));
        for not in [
            Written {
                in_the_open: false,
                ..open
            },
            Written { note: true, ..open },
            Written {
                fresh: false,
                ..open
            },
            Written {
                by_hand: false,
                ..open
            },
            Written {
                author_answers: true,
                ..open
            },
            Written {
                names_anyone: true,
                ..open
            },
            Written {
                asked_someone: true,
                ..open
            },
            Written {
                between_people: true,
                ..open
            },
        ] {
            assert!(!waits(&not), "{not:?}");
        }
    }

    fn turn() -> impl Strategy<Value = Turn> {
        prop_oneof![
            (0..2_000_u64).prop_map(|until| Turn::Waiting { until }),
            Just(Turn::Looking),
            Just(Turn::Answered),
            Just(Turn::LetGo),
            Just(Turn::NobodyNeeded),
            Just(Turn::Missed),
        ]
    }

    fn kind() -> impl Strategy<Value = Kind> {
        prop::sample::select(Kind::ALL.to_vec())
    }

    proptest! {
        /// Nobody is asked while someone else still has their turn, and
        /// nobody is asked when there is nobody left.
        #[test]
        fn one_at_a_time(
            kind in kind(),
            turns in prop::collection::vec(turn(), 0..8),
            taken: bool,
            more: bool,
        ) {
            if next(kind, NOW, &turns, taken, more) == Next::Ask {
                prop_assert!(more && !taken);
                prop_assert!(!turns.contains(&Turn::Looking));
                let someone_waits = turns.iter().any(
                    |turn| matches!(turn, Turn::Waiting { until } if *until > NOW),
                );
                prop_assert!(!someone_waits);
            }
        }

        /// It always ends: asked one after the other, with each letting it
        /// go or never coming, everyone is asked at most once and then it
        /// is over.
        #[test]
        fn it_ends(kind in kind(), came in prop::collection::vec(any::<bool>(), 0..12)) {
            let mut turns = Vec::new();
            loop {
                let more = turns.len() < came.len();
                match next(kind, NOW, &turns, false, more) {
                    Next::Ask => turns.push(if came[turns.len()] {
                        Turn::LetGo
                    } else {
                        Turn::Missed
                    }),
                    Next::Quiet | Next::Nobody => break,
                    other => prop_assert!(false, "{other:?}"),
                }
            }
            prop_assert!(turns.len() <= came.len());
            if kind == Kind::Message {
                let looks = turns.iter().filter(|turn| **turn == Turn::LetGo).count();
                prop_assert!(looks <= MESSAGE_LOOKS);
            }
        }
    }
}
