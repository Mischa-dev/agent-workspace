//! The wake decision on generated inputs: the same rules `proofs::wakes`
//! proves, checked with every ordinary test run.

use agent_workspace_kernel::wakes::{
    Candidate, Message, Outcome, Place, SpeaksUp, WhoCanAsk, decide, sender_allowed,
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
    (place(), any::<[bool; 5]>()).prop_map(|(place, b)| Message {
        place,
        note: b[0],
        fresh: b[1],
        within_limits: b[2],
        author_answers: b[3],
        asker_answers: b[3],
        names_anyone: b[4],
    })
}

fn candidate() -> impl Strategy<Value = Candidate> {
    (
        any::<[bool; 12]>(),
        prop::sample::select(SpeaksUp::ALL.to_vec()),
        prop::sample::select(WhoCanAsk::ALL.to_vec()),
    )
        .prop_map(|(b, speaks_up, who_can_ask)| Candidate {
            is_author: b[0],
            active: b[1],
            takes_requests: b[2],
            can_see: b[3],
            works_here: b[4],
            named: b[5],
            answers_its_message: b[6],
            working_in_thread: b[7],
            joins_in_here: b[8],
            cooling_down: b[9],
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
}
