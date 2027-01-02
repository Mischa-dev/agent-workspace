//! The wake decision on generated inputs: the same rules `proofs::wakes`
//! proves, checked with every ordinary test run.

use agent_workspace_kernel::wakes::{
    Because, Candidate, Message, Outcome, Place, SpeaksUp, TURNS_SHOWN, WhoCanAsk, decide,
    going_in_circles, sender_allowed,
};
use proptest::prelude::*;

fn place() -> impl Strategy<Value = Place> {
    prop_oneof![
        Just(Place::Dm),
        Just(Place::Group),
        Just(Place::Channel),
        Just(Place::Thread)
    ]
}

fn message() -> impl Strategy<Value = Message> {
    (place(), any::<[bool; 10]>()).prop_map(|(place, b)| Message {
        place,
        note: b[0],
        fresh: b[1],
        within_limits: b[2],
        author_answers: b[3],
        asker_answers: b[3],
        names_anyone: b[4],
        by_hand: b[5],
        just_answered: b[6],
        everyone_hears: b[7],
        on_a_taken_task: b[8],
        stopped: b[9],
    })
}

fn candidate() -> impl Strategy<Value = Candidate> {
    (
        any::<[bool; 12]>(),
        any::<Option<bool>>(),
        prop::sample::select(SpeaksUp::ALL.to_vec()),
        prop::sample::select(WhoCanAsk::ALL.to_vec()),
    )
        .prop_map(|(b, joins_in_here, speaks_up, who_can_ask)| Candidate {
            is_author: b[0],
            active: b[1],
            takes_requests: b[2],
            can_see: b[3],
            works_here: b[4],
            named: b[5],
            answers_its_message: b[6],
            working_in_thread: b[7],
            has_the_task: b[8],
            stepped_out: b[9],
            joins_in_here,
            speaks_up,
            who_can_ask,
            sender_manages_it: b[10],
            sender_chosen: b[11],
        })
}

proptest! {
    #[test]
    fn nobody_is_asked_who_may_not_be(message in message(), candidate in candidate()) {
        if decide(&message, &candidate).asked() {
            prop_assert!(!candidate.is_author);
            prop_assert!(candidate.active && candidate.takes_requests);
            prop_assert!(candidate.can_see && candidate.works_here);
            prop_assert!(sender_allowed(&candidate, &message));
            prop_assert!(message.note || message.within_limits);
            prop_assert!(!message.stopped);
        }
    }

    #[test]
    fn required_only_for_a_fresh_dm_or_a_name(message in message(), candidate in candidate()) {
        if let Outcome::Ask { required: true, .. } = decide(&message, &candidate) {
            prop_assert!(!message.note);
            prop_assert!(candidate.named || (message.place == Place::Dm && message.fresh));
        }
    }

    #[test]
    fn quiet_accounts_are_asked_only_by_a_dm_or_a_name(
        message in message(),
        candidate in candidate(),
    ) {
        if candidate.speaks_up == SpeaksUp::OnlyWhenTagged && decide(&message, &candidate).asked() {
            prop_assert!(
                candidate.named || candidate.answers_its_message || message.place == Place::Dm
            );
        }
    }

    #[test]
    fn an_answerer_in_a_group_asks_only_who_it_names(
        message in message(),
        candidate in candidate(),
    ) {
        if message.author_answers && message.place == Place::Group && !message.note
            && decide(&message, &candidate).asked()
        {
            prop_assert!(candidate.named);
        }
    }

    #[test]
    fn who_hears_a_message_never_depends_on_anyone_else(
        message in message(),
        candidate in candidate(),
    ) {
        // Said to everyone: each that takes part hears it, whoever else does.
        let takes_part = !candidate.is_author && candidate.active && candidate.takes_requests
            && candidate.can_see && candidate.works_here && !candidate.stepped_out
            && candidate.speaks_up == SpeaksUp::JoinsIn && candidate.joins_in_here != Some(false)
            && sender_allowed(&candidate, &message);
        if takes_part && message.within_limits && !message.stopped && message.everyone_hears
            && message.said_to_everyone()
            && matches!(message.place, Place::Channel | Place::Thread)
        {
            prop_assert!(decide(&message, &candidate).asked());
        }
    }

    #[test]
    fn answerers_wake_the_team_only_by_starting_something(
        message in message(),
        candidate in candidate(),
    ) {
        if message.author_answers
            && let Outcome::Ask { because: Because::JoinsIn, .. } = decide(&message, &candidate)
        {
            prop_assert!(message.place == Place::Channel);
            prop_assert!(message.fresh && !message.just_answered);
        }
    }

    #[test]
    fn circles_need_two_accounts_and_more_turns_never_hide_them(
        turns in prop::collection::vec(0u32..8, 0..6),
        which in any::<prop::sample::Index>(),
    ) {
        let many = turns.iter().filter(|turns| **turns >= TURNS_SHOWN).count();
        prop_assert_eq!(going_in_circles(&turns), many >= 2);
        if !turns.is_empty() && going_in_circles(&turns) {
            let mut later = turns.clone();
            later[which.index(turns.len())] += 1;
            prop_assert!(going_in_circles(&later));
        }
    }
}
