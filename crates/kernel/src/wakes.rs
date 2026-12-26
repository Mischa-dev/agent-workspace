//! Who a new message asks to answer, and why: the one decision every wake
//! of an account about a message comes from.
//!
//! The server reads the facts for each account that could be asked (members
//! of a DM or group, the accounts a message names, those working in a
//! thread, those who join in) and calls [`decide`]. What it decides is the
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
    /// Answers its DMs, what names it, group messages meant for everyone,
    /// and follow-ups in threads it is working in.
    #[default]
    WhenAsked,
    /// All of that, and it may also join in on new posts in the channels of
    /// the spaces it works in.
    JoinsIn,
    /// Only its DMs and messages that name it.
    OnlyWhenTagged,
}

impl SpeaksUp {
    pub const ALL: [Self; 3] = [Self::WhenAsked, Self::JoinsIn, Self::OnlyWhenTagged];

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
    /// to it, or the answer to what it asked.
    pub answers_its_message: bool,
    /// It has a request open in this thread, or wrote one of its latest
    /// messages.
    pub working_in_thread: bool,
    /// This channel lists it as joining in, or its setting says so.
    pub joins_in_here: bool,
    /// It was asked or answered here a moment ago, so a join-in invite
    /// waits.
    pub cooling_down: bool,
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
    /// It joins in on new posts here.
    JoinsIn,
    /// A working note addresses it.
    Note,
    /// Nobody was named, and it was this account's turn to look
    /// (`crate::pickups`). Never decided here: the turn is.
    Offered,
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
            Self::Offered => "offered",
        }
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
    /// It joins in here, but was asked or answered a moment ago.
    CoolingDown,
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
            Self::CoolingDown => "cooling_down",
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
/// sender out, then the loop limits, then whether the message was for it.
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
                return if candidate.working_in_thread || candidate.joins_in_here {
                    Outcome::Skip(Skip::OnlyWhenTagged)
                } else {
                    Outcome::Skip(Skip::NotAddressed)
                };
            }
            // What one answerer says in a thread is for whoever it names or
            // answers: agents at work on the same task don't wake each other
            // with every comment.
            let for_it = !message.author_answers || candidate.answers_its_message;
            if matches!(message.place, Place::Thread) && candidate.working_in_thread && for_it {
                return Outcome::Ask {
                    required: false,
                    because: Because::FollowUp,
                };
            }
            let joins_in =
                candidate.joins_in_here || matches!(candidate.speaks_up, SpeaksUp::JoinsIn);
            if joins_in && message.fresh {
                return if candidate.cooling_down {
                    Outcome::Skip(Skip::CoolingDown)
                } else {
                    Outcome::Ask {
                        required: false,
                        because: Because::JoinsIn,
                    }
                };
            }
            Outcome::Skip(Skip::NotAddressed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(place: Place) -> Message {
        Message {
            place,
            note: false,
            fresh: true,
            within_limits: true,
            author_answers: false,
            asker_answers: false,
            names_anyone: false,
        }
    }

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
            joins_in_here: false,
            cooling_down: false,
            speaks_up: SpeaksUp::WhenAsked,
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
    fn joining_in_needs_a_fresh_post_and_waits_while_cooling_down() {
        let joiner = Candidate {
            speaks_up: SpeaksUp::JoinsIn,
            ..member()
        };
        assert_eq!(
            decide(&message(Place::Channel), &joiner),
            Outcome::Ask {
                required: false,
                because: Because::JoinsIn
            }
        );
        let answer = Message {
            fresh: false,
            ..message(Place::Channel)
        };
        assert_eq!(decide(&answer, &joiner), Outcome::Skip(Skip::NotAddressed));
        let cooling = Candidate {
            cooling_down: true,
            ..joiner
        };
        assert_eq!(
            decide(&message(Place::Channel), &cooling),
            Outcome::Skip(Skip::CoolingDown)
        );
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
