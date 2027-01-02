//! Who a new message asks to answer, and why: the one decision every wake
//! of an account about a message comes from.
//!
//! A message that names nobody is heard by every account that takes part
//! where it was written, and each judges for itself whether to answer, take
//! the work or stay quiet (AWD-365). This module decides only who hears it:
//! it never picks one over another, and nobody waits for a turn. An
//! account's own settings, and a channel's, narrow that where someone wants
//! them to.
//!
//! The server reads the facts for each account that could be asked (members
//! of a DM or group, the accounts a message names, those who work in the
//! space) and calls [`decide`]. What it decides is the
//! reply request it makes, and the reason stored on it; a transport (a poll,
//! a webhook, a start call, an MCP event) only carries that request, so no
//! transport has rules of its own. "Why didn't it answer?" calls the same
//! function on the same facts and shows the [`Skip`].
//!
//! No account kind is read here. "Only people" is decided by whether the
//! sender itself takes reply requests: an account that is asked to answer
//! is an answerer, whoever runs it.

/// Where the message was written. A thread under a DM or group follows the
/// DM or group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Place {
    Dm,
    Group,
    Channel,
    /// A thread under a channel, or a task's comments.
    Thread,
}

/// When an account speaks up without being asked by name. One setting per
/// account, chosen on its page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum SpeaksUp {
    /// Part of the conversation: it hears what people write in the spaces it
    /// works in, named or not, and decides for itself.
    #[default]
    JoinsIn,
    /// Its DMs, what names it, group messages meant for everyone, and
    /// follow-ups in threads it is part of.
    WhenAsked,
    /// Only its DMs and messages that name it.
    OnlyWhenTagged,
}

impl SpeaksUp {
    pub const ALL: [Self; 3] = [Self::JoinsIn, Self::WhenAsked, Self::OnlyWhenTagged];

    pub const fn key(self) -> &'static str {
        match self {
            Self::WhenAsked => "when_asked",
            Self::JoinsIn => "joins_in",
            Self::OnlyWhenTagged => "only_when_tagged",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }
}

/// Whose messages may ask an account to answer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum WhoCanAsk {
    /// People and other agents.
    #[default]
    Anyone,
    /// Only accounts that aren't asked to answer themselves: people.
    People,
    /// Only the accounts chosen for it, with its owner and managers.
    Chosen,
    /// Only the account's owner and the people who manage it.
    Owner,
}

impl WhoCanAsk {
    pub const ALL: [Self; 4] = [Self::Anyone, Self::People, Self::Chosen, Self::Owner];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Anyone => "anyone",
            Self::People => "people",
            Self::Chosen => "chosen",
            Self::Owner => "owner",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|value| value.key() == key)
    }
}

/// What the decision reads about the message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Message {
    pub place: Place,
    /// A working note: it asks only who it addresses.
    pub note: bool,
    /// Nobody asked its author to write it (chain depth 0).
    pub fresh: bool,
    /// The chain of asks and the turn allowance still let it ask anyone.
    pub within_limits: bool,
    /// Its author takes reply requests: an answerer, not a person.
    pub author_answers: bool,
    /// Whoever asks takes reply requests: the author, or the account that
    /// pressed Continue. Who can ask is judged by them.
    pub asker_answers: bool,
    /// It names (mentions) at least one account.
    pub names_anyone: bool,
    /// Its author wrote it themselves, from their own sign-in: not an app
    /// for them, a credential or a run.
    pub by_hand: bool,
    /// Its author was asked here and answered a moment ago, so this carries
    /// that on rather than starting something.
    pub just_answered: bool,
    /// The space lets everyone hear what names nobody.
    pub everyone_hears: bool,
    /// It is about a task somebody has, so it is for them.
    pub on_a_taken_task: bool,
    /// Someone stopped the chain of cause it was written in: nothing in
    /// that chain wakes anyone until they let it go on.
    pub stopped: bool,
}

impl Message {
    /// Whether it is said to everyone who takes part here. What a person
    /// writes by hand is, wherever they write it. What an agent or an app
    /// writes is only when it starts something in a channel; in a thread it
    /// is for whoever it names or answers. So agents talking to each other
    /// don't wake the whole team with every line, and one that posts again
    /// after it answered doesn't start the round over.
    pub const fn said_to_everyone(&self) -> bool {
        self.fresh
            && !self.note
            && !self.names_anyone
            && !self.on_a_taken_task
            && ((self.by_hand && !self.author_answers)
                || (matches!(self.place, Place::Channel) && !self.just_answered))
    }
}

/// What the decision reads about one account that could be asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Candidate {
    pub is_author: bool,
    pub active: bool,
    /// It takes reply requests at all.
    pub takes_requests: bool,
    pub can_see: bool,
    /// A member of the DM or group, or an enabled member of the space.
    pub works_here: bool,
    pub named: bool,
    /// The message answers one this account wrote: a working note replying
    /// to it, or the answer to what it asked. In a channel, also a reply to
    /// what it said there, or what the person it just answered writes next.
    pub answers_its_message: bool,
    /// It has a request open in this thread, or wrote one of its latest
    /// messages.
    pub working_in_thread: bool,
    /// The thread is a task's, and it has the task.
    pub has_the_task: bool,
    /// It said this thread isn't for it, and wasn't named or heard in it
    /// since.
    pub stepped_out: bool,
    /// What this channel or thread says about it, where someone set that:
    /// hears everything here, or only what is for it.
    pub joins_in_here: Option<bool>,
    pub speaks_up: SpeaksUp,
    pub who_can_ask: WhoCanAsk,
    /// The sender is the account's owner or one of its managers.
    pub sender_manages_it: bool,
    /// The sender is one of the accounts chosen to ask it.
    pub sender_chosen: bool,
}

/// Why an account was asked; stored on the request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Because {
    /// A DM to it.
    Direct,
    /// The message names it.
    Named,
    /// A group message meant for every member.
    Group,
    /// A follow-up in a thread it is working in.
    FollowUp,
    /// It names nobody: everyone here hears it and judges for themselves.
    JoinsIn,
    /// A working note addresses it.
    Note,
    /// A task is ready and nobody has it. This and the two below are said
    /// about a task, not decided from a message.
    Ready,
    /// Work somebody else finished could do with a second look.
    Check,
    /// Word about a task to the one account it concerns.
    Notice,
}

impl Because {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Named => "named",
            Self::Group => "group",
            Self::FollowUp => "follow_up",
            Self::JoinsIn => "joins_in",
            Self::Note => "note",
            Self::Ready => "ready",
            Self::Check => "check",
            Self::Notice => "notice",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        [
            Self::Direct,
            Self::Named,
            Self::Group,
            Self::FollowUp,
            Self::JoinsIn,
            Self::Note,
            Self::Ready,
            Self::Check,
            Self::Notice,
        ]
        .into_iter()
        .find(|value| value.key() == key)
    }
}

/// Why an account wasn't asked; "Why didn't it answer?" shows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skip {
    /// It wrote the message.
    Author,
    /// It is paused, disabled or removed.
    Inactive,
    /// It doesn't take reply requests.
    TakesNoRequests,
    /// It can't see the conversation.
    CantSee,
    /// It isn't a member here.
    NotWorkingHere,
    /// Its "who can ask" setting leaves the sender out.
    SenderNotAllowed,
    /// The chain of answers here went as far as it may; someone has to
    /// start afresh or say Continue.
    ChainLimit,
    /// The message wasn't for it: it names others, or nobody, where only
    /// naming asks.
    NotAddressed,
    /// It speaks only when named, and this message didn't name it.
    OnlyWhenTagged,
    /// It said this thread isn't for it.
    SteppedOut,
    /// Someone stopped the agents that kept waking each other here.
    Stopped,
}

impl Skip {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Author => "author",
            Self::Inactive => "inactive",
            Self::TakesNoRequests => "takes_no_requests",
            Self::CantSee => "cant_see",
            Self::NotWorkingHere => "not_working_here",
            Self::SenderNotAllowed => "sender_not_allowed",
            Self::ChainLimit => "chain_limit",
            Self::NotAddressed => "not_addressed",
            Self::OnlyWhenTagged => "only_when_tagged",
            Self::SteppedOut => "stepped_out",
            Self::Stopped => "stopped",
        }
    }
}

/// What to do about one account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Ask it. A required request is chased: its managers hear when it
    /// isn't picked up, and it waits a day before it lapses.
    Ask {
        required: bool,
        because: Because,
    },
    Skip(Skip),
}

impl Outcome {
    pub const fn asked(self) -> bool {
        matches!(self, Self::Ask { .. })
    }
}

/// Whether `candidate`'s "who can ask" setting lets this sender ask it.
pub const fn sender_allowed(candidate: &Candidate, message: &Message) -> bool {
    may_ask(
        candidate.who_can_ask,
        message.asker_answers,
        candidate.sender_manages_it,
        candidate.sender_chosen,
    )
}

/// Whether an account's Who can ask setting lets someone ask it: by a
/// message, or by pressing Ask again or Continue. `asker_answers` is whether
/// the asker takes reply requests itself (an answerer, not a person).
pub const fn may_ask(
    who_can_ask: WhoCanAsk,
    asker_answers: bool,
    asker_manages_it: bool,
    asker_chosen: bool,
) -> bool {
    match who_can_ask {
        WhoCanAsk::Anyone => true,
        WhoCanAsk::People => !asker_answers,
        WhoCanAsk::Chosen => asker_manages_it || asker_chosen,
        WhoCanAsk::Owner => asker_manages_it,
    }
}

/// Whether a message asks `candidate` to answer, and why.
///
/// The order is the order the reasons are shown in: who the account is and
/// whether it may be asked here come first, then the setting that left the
/// sender out, then a stop someone pressed, then the loop limits, then
/// whether the message was for it.
pub const fn decide(message: &Message, candidate: &Candidate) -> Outcome {
    if candidate.is_author {
        return Outcome::Skip(Skip::Author);
    }
    if !candidate.active {
        return Outcome::Skip(Skip::Inactive);
    }
    if !candidate.takes_requests {
        return Outcome::Skip(Skip::TakesNoRequests);
    }
    if !candidate.can_see {
        return Outcome::Skip(Skip::CantSee);
    }
    if !candidate.works_here {
        return Outcome::Skip(Skip::NotWorkingHere);
    }
    if !sender_allowed(candidate, message) {
        return Outcome::Skip(Skip::SenderNotAllowed);
    }
    // A stop holds for notes too: a note that names someone wakes it as
    // surely as a message does.
    if message.stopped {
        return Outcome::Skip(Skip::Stopped);
    }
    // A note taps nobody in front of people, so the loop limits don't
    // count it; it asks only who it addresses, and never requires an answer.
    if message.note {
        return if candidate.named || candidate.answers_its_message {
            Outcome::Ask {
                required: false,
                because: Because::Note,
            }
        } else {
            Outcome::Skip(Skip::NotAddressed)
        };
    }
    if !message.within_limits {
        return Outcome::Skip(Skip::ChainLimit);
    }
    match message.place {
        // A DM is addressed to the other member by being sent.
        Place::Dm => Outcome::Ask {
            required: message.fresh,
            because: Because::Direct,
        },
        Place::Group => {
            if candidate.named {
                Outcome::Ask {
                    required: message.fresh,
                    because: Because::Named,
                }
            } else if message.names_anyone || message.author_answers {
                // A message that names someone is for them; and an
                // answerer's message asks only who it names, so agents in a
                // group don't all answer each other.
                Outcome::Skip(Skip::NotAddressed)
            } else if matches!(candidate.speaks_up, SpeaksUp::OnlyWhenTagged) {
                Outcome::Skip(Skip::OnlyWhenTagged)
            } else {
                Outcome::Ask {
                    required: false,
                    because: Because::Group,
                }
            }
        }
        Place::Channel | Place::Thread => {
            if candidate.named {
                return Outcome::Ask {
                    required: true,
                    because: Because::Named,
                };
            }
            if message.names_anyone {
                return Outcome::Skip(Skip::NotAddressed);
            }
            if matches!(candidate.speaks_up, SpeaksUp::OnlyWhenTagged) {
                return Outcome::Skip(Skip::OnlyWhenTagged);
            }
            if candidate.stepped_out {
                return Outcome::Skip(Skip::SteppedOut);
            }
            // What one answerer says in a thread is for whoever it names or
            // answers: agents at work on the same task don't wake each other
            // with every comment.
            let for_it = !message.author_answers || candidate.answers_its_message;
            let part_of_it = candidate.working_in_thread || candidate.has_the_task;
            // A short answer stands in the channel itself, so what is said
            // back to it there is a follow-up as it would be in a thread.
            let said_back =
                matches!(message.place, Place::Channel) && candidate.answers_its_message;
            if said_back || (matches!(message.place, Place::Thread) && part_of_it && for_it) {
                return Outcome::Ask {
                    required: false,
                    because: Because::FollowUp,
                };
            }
            // What is set for this place counts over what is set for the
            // space and the account.
            let hears = match candidate.joins_in_here {
                Some(here) => here,
                None => message.everyone_hears && matches!(candidate.speaks_up, SpeaksUp::JoinsIn),
            };
            if hears && message.said_to_everyone() {
                return Outcome::Ask {
                    required: false,
                    because: Because::JoinsIn,
                };
            }
            Outcome::Skip(Skip::NotAddressed)
        }
    }
}

/// How many times two accounts must each have been woken, and done something
/// about it, in one chain before people are shown that they keep waking each
/// other. Two rounds are an ordinary question and its answer.
pub const TURNS_SHOWN: u32 = 3;

/// Whether the accounts in a chain keep waking each other, from how many
/// turns each took since a person last set it going: two or more of them
/// took `TURNS_SHOWN`. It decides what people are shown and never what an
/// account may do.
pub fn going_in_circles(turns: &[u32]) -> bool {
    turns.iter().filter(|turns| **turns >= TURNS_SHOWN).count() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_accounts_three_turns_each_are_shown_as_going_in_circles() {
        assert!(!going_in_circles(&[]));
        assert!(!going_in_circles(&[9]));
        assert!(!going_in_circles(&[9, 2]));
        assert!(!going_in_circles(&[2, 2, 2, 2]));
        assert!(going_in_circles(&[3, 3]));
        assert!(going_in_circles(&[1, 4, 3]));
    }

    #[test]
    fn in_a_stopped_chain_nobody_is_asked_by_any_kind_of_message() {
        for place in [Place::Dm, Place::Group, Place::Channel, Place::Thread] {
            for note in [false, true] {
                let stopped = Message {
                    note,
                    names_anyone: true,
                    stopped: true,
                    ..from_an_agent(place)
                };
                let named = Candidate {
                    named: true,
                    ..member()
                };
                assert_eq!(decide(&stopped, &named), Outcome::Skip(Skip::Stopped));
                let going = Message {
                    stopped: false,
                    ..stopped
                };
                assert!(decide(&going, &named).asked());
            }
        }
    }

    fn message(place: Place) -> Message {
        Message {
            place,
            note: false,
            fresh: true,
            within_limits: true,
            author_answers: false,
            asker_answers: false,
            names_anyone: false,
            by_hand: true,
            just_answered: false,
            everyone_hears: true,
            on_a_taken_task: false,
            stopped: false,
        }
    }

    fn from_an_agent(place: Place) -> Message {
        Message {
            author_answers: true,
            asker_answers: true,
            by_hand: false,
            ..message(place)
        }
    }

    const HEARS: Outcome = Outcome::Ask {
        required: false,
        because: Because::JoinsIn,
    };

    fn member() -> Candidate {
        Candidate {
            is_author: false,
            active: true,
            takes_requests: true,
            can_see: true,
            works_here: true,
            named: false,
            answers_its_message: false,
            working_in_thread: false,
            has_the_task: false,
            stepped_out: false,
            joins_in_here: None,
            speaks_up: SpeaksUp::JoinsIn,
            who_can_ask: WhoCanAsk::Anyone,
            sender_manages_it: false,
            sender_chosen: false,
        }
    }

    #[test]
    fn agents_in_a_thread_hear_people_and_answers_to_them_but_not_each_other() {
        let working = Candidate {
            working_in_thread: true,
            ..member()
        };
        let follow_up = Outcome::Ask {
            required: false,
            because: Because::FollowUp,
        };
        let from_a_person = message(Place::Thread);
        assert_eq!(decide(&from_a_person, &working), follow_up);
        let from_an_agent = Message {
            author_answers: true,
            asker_answers: true,
            ..from_a_person
        };
        assert_eq!(
            decide(&from_an_agent, &working),
            Outcome::Skip(Skip::NotAddressed)
        );
        assert_eq!(
            decide(
                &from_an_agent,
                &Candidate {
                    answers_its_message: true,
                    ..working
                }
            ),
            follow_up
        );
    }

    #[test]
    fn what_is_said_back_to_an_answer_in_a_channel_reaches_who_gave_it() {
        let answered = Candidate {
            answers_its_message: true,
            speaks_up: SpeaksUp::WhenAsked,
            ..member()
        };
        let follow_up = Outcome::Ask {
            required: false,
            because: Because::FollowUp,
        };
        let channel = message(Place::Channel);
        assert_eq!(decide(&channel, &answered), follow_up);
        assert_eq!(decide(&from_an_agent(Place::Channel), &answered), follow_up);
        // Naming someone else is for them, and a setting still counts.
        let naming = Message {
            names_anyone: true,
            ..channel
        };
        assert_eq!(
            decide(&naming, &answered),
            Outcome::Skip(Skip::NotAddressed)
        );
        let quiet = Candidate {
            speaks_up: SpeaksUp::OnlyWhenTagged,
            ..answered
        };
        assert_eq!(
            decide(&channel, &quiet),
            Outcome::Skip(Skip::OnlyWhenTagged)
        );
        let over = Message {
            within_limits: false,
            ..channel
        };
        assert_eq!(decide(&over, &answered), Outcome::Skip(Skip::ChainLimit));
    }

    #[test]
    fn a_dm_asks_for_a_required_answer() {
        assert_eq!(
            decide(&message(Place::Dm), &member()),
            Outcome::Ask {
                required: true,
                because: Because::Direct
            }
        );
    }

    #[test]
    fn a_person_in_a_group_asks_every_agent_but_naming_narrows_it() {
        let group = message(Place::Group);
        assert_eq!(
            decide(&group, &member()),
            Outcome::Ask {
                required: false,
                because: Because::Group
            }
        );
        let naming = Message {
            names_anyone: true,
            ..group
        };
        assert_eq!(
            decide(&naming, &member()),
            Outcome::Skip(Skip::NotAddressed)
        );
        let named = Candidate {
            named: true,
            ..member()
        };
        assert_eq!(
            decide(&naming, &named),
            Outcome::Ask {
                required: true,
                because: Because::Named
            }
        );
    }

    #[test]
    fn an_agent_in_a_group_asks_only_who_it_names() {
        let from_agent = Message {
            author_answers: true,
            asker_answers: true,
            ..message(Place::Group)
        };
        assert_eq!(
            decide(&from_agent, &member()),
            Outcome::Skip(Skip::NotAddressed)
        );
        let named = Candidate {
            named: true,
            ..member()
        };
        assert!(decide(&from_agent, &named).asked());
    }

    #[test]
    fn who_can_ask_is_kept() {
        let owner_only = Candidate {
            who_can_ask: WhoCanAsk::Owner,
            ..member()
        };
        assert_eq!(
            decide(&message(Place::Dm), &owner_only),
            Outcome::Skip(Skip::SenderNotAllowed)
        );
        let managed = Candidate {
            sender_manages_it: true,
            ..owner_only
        };
        assert!(decide(&message(Place::Dm), &managed).asked());
        // Being chosen counts only where choosing does.
        let chosen = Candidate {
            sender_chosen: true,
            ..owner_only
        };
        assert!(!decide(&message(Place::Dm), &chosen).asked());
        let chosen_only = Candidate {
            who_can_ask: WhoCanAsk::Chosen,
            ..chosen
        };
        assert!(decide(&message(Place::Dm), &chosen_only).asked());
        let not_chosen = Candidate {
            sender_chosen: false,
            ..chosen_only
        };
        assert_eq!(
            decide(&message(Place::Dm), &not_chosen),
            Outcome::Skip(Skip::SenderNotAllowed)
        );
        let people_only = Candidate {
            who_can_ask: WhoCanAsk::People,
            named: true,
            ..member()
        };
        let from_agent = Message {
            author_answers: true,
            asker_answers: true,
            ..message(Place::Channel)
        };
        assert_eq!(
            decide(&from_agent, &people_only),
            Outcome::Skip(Skip::SenderNotAllowed)
        );
        assert!(decide(&message(Place::Channel), &people_only).asked());
    }

    #[test]
    fn only_when_tagged_skips_follow_ups_and_group_messages() {
        let quiet = Candidate {
            speaks_up: SpeaksUp::OnlyWhenTagged,
            working_in_thread: true,
            ..member()
        };
        assert_eq!(
            decide(&message(Place::Thread), &quiet),
            Outcome::Skip(Skip::OnlyWhenTagged)
        );
        assert_eq!(
            decide(&message(Place::Group), &quiet),
            Outcome::Skip(Skip::OnlyWhenTagged)
        );
        assert!(decide(&message(Place::Dm), &quiet).asked());
    }

    #[test]
    fn everyone_hears_what_a_person_writes_and_names_nobody() {
        for place in [Place::Channel, Place::Thread] {
            assert_eq!(decide(&message(place), &member()), HEARS);
            let naming = Message {
                names_anyone: true,
                ..message(place)
            };
            assert_eq!(
                decide(&naming, &member()),
                Outcome::Skip(Skip::NotAddressed)
            );
        }
        // On a task somebody has it is for them.
        let on_a_task = Message {
            on_a_taken_task: true,
            ..message(Place::Thread)
        };
        assert_eq!(
            decide(&on_a_task, &member()),
            Outcome::Skip(Skip::NotAddressed)
        );
        let holder = Candidate {
            has_the_task: true,
            ..member()
        };
        assert_eq!(
            decide(&on_a_task, &holder),
            Outcome::Ask {
                required: false,
                because: Because::FollowUp
            }
        );
    }

    #[test]
    fn an_agent_is_heard_by_everyone_only_when_it_starts_something_in_a_channel() {
        assert_eq!(decide(&from_an_agent(Place::Channel), &member()), HEARS);
        for quiet in [
            from_an_agent(Place::Thread),
            Message {
                just_answered: true,
                ..from_an_agent(Place::Channel)
            },
            Message {
                fresh: false,
                ..from_an_agent(Place::Channel)
            },
            // An app a person connected is no different.
            Message {
                by_hand: false,
                ..message(Place::Thread)
            },
        ] {
            assert_eq!(decide(&quiet, &member()), Outcome::Skip(Skip::NotAddressed));
        }
    }

    #[test]
    fn the_settings_narrow_who_hears() {
        let when_asked = Candidate {
            speaks_up: SpeaksUp::WhenAsked,
            ..member()
        };
        let channel = message(Place::Channel);
        assert_eq!(
            decide(&channel, &when_asked),
            Outcome::Skip(Skip::NotAddressed)
        );
        // A channel's own setting counts over the account's and the space's.
        let listed = Candidate {
            joins_in_here: Some(true),
            ..when_asked
        };
        let off = Message {
            everyone_hears: false,
            ..channel
        };
        assert_eq!(decide(&off, &listed), HEARS);
        assert_eq!(decide(&off, &member()), Outcome::Skip(Skip::NotAddressed));
        let not_here = Candidate {
            joins_in_here: Some(false),
            ..member()
        };
        assert_eq!(
            decide(&channel, &not_here),
            Outcome::Skip(Skip::NotAddressed)
        );
    }

    #[test]
    fn one_that_stepped_out_of_a_thread_hears_only_its_name() {
        let out = Candidate {
            stepped_out: true,
            working_in_thread: true,
            ..member()
        };
        let thread = message(Place::Thread);
        assert_eq!(decide(&thread, &out), Outcome::Skip(Skip::SteppedOut));
        let named = Candidate { named: true, ..out };
        let naming = Message {
            names_anyone: true,
            ..thread
        };
        assert!(decide(&naming, &named).asked());
    }

    #[test]
    fn notes_ask_only_who_they_address_whatever_the_limits() {
        let note = Message {
            note: true,
            within_limits: false,
            ..message(Place::Group)
        };
        assert_eq!(decide(&note, &member()), Outcome::Skip(Skip::NotAddressed));
        let answered = Candidate {
            answers_its_message: true,
            ..member()
        };
        assert_eq!(
            decide(&note, &answered),
            Outcome::Ask {
                required: false,
                because: Because::Note
            }
        );
    }

    #[test]
    fn past_the_limits_nobody_is_asked() {
        let deep = Message {
            within_limits: false,
            ..message(Place::Dm)
        };
        assert_eq!(decide(&deep, &member()), Outcome::Skip(Skip::ChainLimit));
    }

    #[test]
    fn keys_read_back() {
        for value in SpeaksUp::ALL {
            assert_eq!(SpeaksUp::parse(value.key()), Some(value));
        }
        for value in WhoCanAsk::ALL {
            assert_eq!(WhoCanAsk::parse(value.key()), Some(value));
        }
    }
}
