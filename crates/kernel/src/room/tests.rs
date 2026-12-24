//! The room's rules three ways: each rule on a worked example with dice
//! that roll what the test says, the bounds on generated runs of a model of
//! the server, and the feel of it (how many answers, how many wakes, how
//! often someone answers without having seen the last message) over a few
//! thousand bursts with dice-roll agents.

use std::collections::VecDeque;

use proptest::prelude::*;

use super::*;

/// Dice that roll what the test wrote down, then zeros.
struct Rolls(VecDeque<u32>);

fn rolls<const N: usize>(values: [u32; N]) -> Rolls {
    Rolls(values.into_iter().collect())
}

impl Dice for Rolls {
    fn below(&mut self, bound: u32) -> u32 {
        let roll = self.0.pop_front().unwrap_or(0);
        assert!(roll < bound, "the test rolled {roll}, not below {bound}");
        roll
    }
}

/// Dice that roll by a seed (xorshift), for generated runs.
struct Seeded(u64);

impl Dice for Seeded {
    fn below(&mut self, bound: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 16) % u64::from(bound)).unwrap_or(0)
    }
}

fn member(account: u8, chattiness: u8, turn: Turn) -> Member<u8> {
    Member {
        account,
        chattiness,
        turn,
    }
}

fn unasked(account: u8, chattiness: u8) -> Member<u8> {
    member(account, chattiness, Turn::Unasked)
}

fn notice(account: u8, depth: u8, named: bool) -> Notice<u8> {
    Notice {
        account,
        depth,
        named,
    }
}

/// A round that has settled, with the mood's allowance and this queue.
fn settled(mood: Mood, queue: Vec<Notice<u8>>) -> Round<u8> {
    let mut round = person_spoke(None, mood, 0, &[]);
    round.settle_at = None;
    round.queue = queue;
    round
}

const T: u64 = 1_000_000;

#[test]
fn each_mood_has_its_allowance() {
    let quiet = Mood::Quiet.allowance();
    assert_eq!(
        (
            quiet.wakes,
            quiet.posts,
            quiet.depth,
            quiet.notice,
            quiet.riff
        ),
        (4, 2, 1, 60, 15)
    );
    let normal = Mood::Normal.allowance();
    assert_eq!(
        (
            normal.wakes,
            normal.posts,
            normal.depth,
            normal.notice,
            normal.riff
        ),
        (8, 6, 3, 100, 45)
    );
    let lively = Mood::Lively.allowance();
    assert_eq!(
        (
            lively.wakes,
            lively.posts,
            lively.depth,
            lively.notice,
            lively.riff
        ),
        (12, 9, 4, 140, 70)
    );
}

#[test]
fn a_persons_message_opens_a_round_with_the_moods_allowance() {
    let round = person_spoke(None, Mood::Normal, T, &[7u8]);
    assert_eq!(
        round,
        Round {
            number: 1,
            open: true,
            settle_at: Some(T + SETTLE_MS),
            expires_at: T + IDLE_MS,
            wakes_left: 8,
            posts_left: 6,
            answered: false,
            backup: false,
            named: vec![7],
            queue: vec![],
        }
    );
}

#[test]
fn messages_sent_close_together_are_one_burst() {
    let first = person_spoke(None, Mood::Normal, T, &[7u8]);
    let second = person_spoke(Some(first), Mood::Normal, T + 3_000, &[7, 9]);
    assert_eq!(second.number, 1);
    assert_eq!(second.settle_at, Some(T + 3_000 + SETTLE_MS));
    assert_eq!(second.expires_at, T + 3_000 + IDLE_MS);
    assert_eq!(second.named, vec![7, 9], "each name once, in order");
}

#[test]
fn a_message_after_the_burst_settled_opens_the_next_round_afresh() {
    let mut used = settled(Mood::Normal, vec![notice(1, 2, false)]);
    used.wakes_left = 1;
    used.posts_left = 0;
    used.answered = true;
    used.backup = true;
    let next = person_spoke(Some(used), Mood::Quiet, T, &[]);
    assert_eq!(next.number, 2);
    assert_eq!((next.wakes_left, next.posts_left), (4, 2));
    assert!(next.open && !next.answered && !next.backup);
    assert!(next.queue.is_empty());

    let mut closed = person_spoke(None, Mood::Normal, 0, &[3u8]);
    stop(&mut closed);
    let after = person_spoke(Some(closed), Mood::Normal, T, &[]);
    assert_eq!(after.number, 2, "a closed round is never joined");
    assert!(after.named.is_empty());
}

#[test]
fn nobody_looks_until_the_burst_settles() {
    let mut round = person_spoke(None, Mood::Normal, T, &[]);
    let members = [unasked(1, 50)];
    let early = look(
        &mut round,
        Mood::Normal,
        T + SETTLE_MS - 1,
        &members,
        &mut rolls([]),
    );
    assert_eq!(early, Look::wait(T + SETTLE_MS));
    assert!(round.queue.is_empty() && round.settle_at.is_some());

    // Chattiness 50 in a normal room notices one time in two: 49 does.
    let due = look(
        &mut round,
        Mood::Normal,
        T + SETTLE_MS,
        &members,
        &mut rolls([0, 49]),
    );
    assert_eq!(due.wake, Some(notice(1, 1, false)));
    assert_eq!(due.again_at, Some(T + SETTLE_MS + PICKUP_MS));
    assert!(!due.closed);
    assert_eq!(round.settle_at, None);
    assert_eq!(round.wakes_left, 7);
    assert_eq!(round.expires_at, T + SETTLE_MS + IDLE_MS);
}

/// Who a settled burst lines up, for these members, names and rolls.
fn planned(mood: Mood, members: &[Member<u8>], named: &[u8], dice: &mut Rolls) -> Vec<Notice<u8>> {
    let mut round = person_spoke(None, mood, 0, named);
    round.settle_at = None;
    plan(&mut round, mood, members, dice);
    assert!(round.named.is_empty(), "names are used once");
    round.queue
}

#[test]
fn noticing_follows_chattiness_scaled_by_the_mood() {
    // Two members: the first roll orders them (weights 65 and 65), the
    // second orders the one left, then one roll each for noticing.
    let two = [unasked(1, 50), unasked(2, 50)];
    // Normal: 50 in 100. 49 notices, 50 doesn't.
    assert_eq!(
        planned(Mood::Normal, &two, &[], &mut rolls([0, 0, 49, 50])),
        vec![notice(1, 1, false)]
    );
    // Quiet: 30 in 100.
    assert_eq!(
        planned(Mood::Quiet, &two, &[], &mut rolls([0, 0, 29, 30])),
        vec![notice(1, 1, false)]
    );
    // Lively: 70 in 100.
    assert_eq!(
        planned(Mood::Lively, &two, &[], &mut rolls([0, 0, 69, 70])),
        vec![notice(1, 1, false)]
    );
    // The order drawn is the order they look in.
    assert_eq!(
        planned(Mood::Normal, &two, &[], &mut rolls([65, 0, 0, 0])),
        vec![notice(2, 1, false), notice(1, 1, false)]
    );
}

#[test]
fn someone_always_notices_when_nobody_was_named() {
    let two = [unasked(1, 50), unasked(2, 50)];
    // Neither roll notices: the first in the order drawn looks anyway.
    assert_eq!(
        planned(Mood::Normal, &two, &[], &mut rolls([65, 0, 99, 99])),
        vec![notice(2, 1, false)]
    );
    // With someone named, the rest may all miss it.
    assert_eq!(
        planned(Mood::Normal, &two, &[1], &mut rolls([0, 99])),
        vec![notice(1, 1, true)]
    );
}

#[test]
fn whoever_the_person_names_looks_first_and_the_rest_half_as_readily() {
    let three = [unasked(1, 50), unasked(2, 0), unasked(3, 50)];
    // 2 is on call and named; 3 was named too. 1 notices 25 times in 100.
    assert_eq!(
        planned(Mood::Normal, &three, &[3, 2], &mut rolls([0, 24])),
        vec![notice(3, 1, true), notice(2, 1, true), notice(1, 1, false)]
    );
    assert_eq!(
        planned(Mood::Normal, &three, &[3, 2], &mut rolls([0, 25])),
        vec![notice(3, 1, true), notice(2, 1, true)]
    );
    // A name that isn't a member is dropped.
    assert_eq!(
        planned(Mood::Normal, &[unasked(1, 50)], &[9], &mut rolls([0, 0])),
        vec![notice(1, 1, false)]
    );
}

#[test]
fn an_on_call_member_never_notices_by_itself() {
    let members = [unasked(1, 0), unasked(2, 0)];
    assert!(planned(Mood::Lively, &members, &[], &mut rolls([])).is_empty());
    // Nor is it the extra look, nor lined up by "anyone else?".
    let mut round = settled(Mood::Normal, vec![]);
    let quiet = look(&mut round, Mood::Normal, T, &members, &mut rolls([]));
    assert!(quiet.closed && quiet.wake.is_none());
    let again = more(Some(round), T, &members, &mut rolls([]));
    assert!(again.queue.is_empty());
}

#[test]
fn a_burst_that_settles_keeps_what_an_answer_already_lined_up() {
    // An answer carried over from the round before drew 2 in while the
    // burst was still settling. 1 is named: it goes first, once.
    let mut round = person_spoke(None, Mood::Normal, 0, &[1u8]);
    round.queue = vec![notice(2, 2, false), notice(1, 2, false)];
    round.settle_at = None;
    let members = [unasked(1, 50), unasked(2, 50), unasked(3, 50)];
    plan(&mut round, Mood::Normal, &members, &mut rolls([0, 0]));
    assert_eq!(
        round.queue,
        vec![notice(1, 1, true), notice(2, 2, false), notice(3, 1, false)]
    );
}

#[test]
fn the_round_closes_when_it_runs_out_of_time() {
    let mut round = settled(Mood::Normal, vec![notice(1, 1, false)]);
    round.expires_at = T;
    let members = [unasked(1, 50)];
    let before = look(&mut round, Mood::Normal, T - 1, &members, &mut rolls([]));
    assert_eq!(before.wake, Some(notice(1, 1, false)));
    round.queue = vec![notice(1, 1, false)];
    round.expires_at = T;
    let at = look(&mut round, Mood::Normal, T, &members, &mut rolls([]));
    assert_eq!(
        at,
        Look {
            wake: None,
            again_at: None,
            closed: true
        }
    );
    assert!(!round.open && round.queue.is_empty());
    // A closed round does nothing, and says so only once.
    let after = look(&mut round, Mood::Normal, T + 1, &members, &mut rolls([]));
    assert_eq!(
        after,
        Look {
            wake: None,
            again_at: None,
            closed: false
        }
    );
}

#[test]
fn one_composes_at_a_time() {
    let waiting = |since, picked_up| {
        [
            member(1, 50, Turn::Waiting { since, picked_up }),
            unasked(2, 50),
        ]
    };
    // Told at T and not picked up: the next one waits PICKUP_MS.
    let mut round = settled(Mood::Normal, vec![notice(2, 1, false)]);
    round.expires_at = T + IDLE_MS;
    let held = look(
        &mut round,
        Mood::Normal,
        T + PICKUP_MS - 1,
        &waiting(T, false),
        &mut rolls([]),
    );
    assert_eq!(held, Look::wait(T + PICKUP_MS));
    assert_eq!(round.wakes_left, 8);
    let free = look(
        &mut round,
        Mood::Normal,
        T + PICKUP_MS,
        &waiting(T, false),
        &mut rolls([]),
    );
    assert_eq!(free.wake, Some(notice(2, 1, false)));

    // Picked up at T: the next one waits COMPOSE_MS.
    let mut round = settled(Mood::Normal, vec![notice(2, 1, false)]);
    round.expires_at = T + IDLE_MS;
    let held = look(
        &mut round,
        Mood::Normal,
        T + COMPOSE_MS - 1,
        &waiting(T, true),
        &mut rolls([]),
    );
    assert_eq!(held, Look::wait(T + COMPOSE_MS));
    let free = look(
        &mut round,
        Mood::Normal,
        T + COMPOSE_MS,
        &waiting(T, true),
        &mut rolls([]),
    );
    assert_eq!(free.wake, Some(notice(2, 1, false)));

    // Nobody waits for a member on call.
    let mut round = settled(Mood::Normal, vec![notice(2, 1, false)]);
    round.expires_at = T + IDLE_MS;
    let on_call = [
        member(
            1,
            0,
            Turn::Waiting {
                since: T,
                picked_up: true,
            },
        ),
        unasked(2, 50),
    ];
    let free = look(&mut round, Mood::Normal, T, &on_call, &mut rolls([]));
    assert_eq!(free.wake, Some(notice(2, 1, false)));

    // The wait never runs past the round.
    let mut round = settled(Mood::Normal, vec![notice(2, 1, false)]);
    round.expires_at = T + 5;
    let held = look(
        &mut round,
        Mood::Normal,
        T,
        &waiting(T, true),
        &mut rolls([]),
    );
    assert_eq!(held, Look::wait(T + 5));
}

#[test]
fn someone_named_while_still_answering_is_told_once_the_answer_is_in() {
    let late = Turn::Waiting {
        since: 0,
        picked_up: true,
    };
    let mut round = settled(Mood::Normal, vec![notice(1, 1, true), notice(2, 1, false)]);
    round.expires_at = T + IDLE_MS;
    // 1 is still answering (and late, so it holds nobody up): 2 goes.
    let first = look(
        &mut round,
        Mood::Normal,
        T,
        &[member(1, 50, late), unasked(2, 50)],
        &mut rolls([]),
    );
    assert_eq!(first.wake, Some(notice(2, 1, false)));
    assert_eq!(round.queue, vec![notice(1, 1, true)]);
    // Only 1 is lined up and it is still answering: wait for it.
    let wait = look(
        &mut round,
        Mood::Normal,
        T + 1,
        &[member(1, 50, late), member(2, 50, Turn::Passed)],
        &mut rolls([]),
    );
    assert_eq!(wait, Look::wait(round.expires_at));
    let then = look(
        &mut round,
        Mood::Normal,
        T + 2,
        &[member(1, 50, Turn::Spoke), member(2, 50, Turn::Passed)],
        &mut rolls([]),
    );
    assert_eq!(then.wake, Some(notice(1, 1, true)));
}

#[test]
fn a_member_who_left_is_not_told() {
    let mut round = settled(Mood::Normal, vec![notice(9, 1, true), notice(1, 1, false)]);
    round.expires_at = T + IDLE_MS;
    let went = look(
        &mut round,
        Mood::Normal,
        T,
        &[unasked(1, 50)],
        &mut rolls([]),
    );
    assert_eq!(went.wake, Some(notice(1, 1, false)));
    assert!(round.queue.is_empty());
}

#[test]
fn nobody_is_told_once_the_wakes_or_the_posts_are_spent() {
    let members = [unasked(1, 50), member(2, 50, Turn::Spoke)];
    for (wakes_left, posts_left) in [(0, 3), (3, 0)] {
        let mut round = settled(Mood::Normal, vec![notice(1, 2, false)]);
        round.expires_at = T + IDLE_MS;
        round.answered = true;
        round.wakes_left = wakes_left;
        round.posts_left = posts_left;
        let spent = look(&mut round, Mood::Normal, T, &members, &mut rolls([]));
        assert!(spent.wake.is_none() && spent.closed);
    }
    // With one of each left, it goes out.
    let mut round = settled(Mood::Normal, vec![notice(1, 2, false)]);
    round.expires_at = T + IDLE_MS;
    round.wakes_left = 1;
    round.posts_left = 1;
    let last = look(&mut round, Mood::Normal, T, &members, &mut rolls([]));
    assert_eq!(last.wake, Some(notice(1, 2, false)));
    assert_eq!(round.wakes_left, 0);
}

#[test]
fn when_nobody_has_answered_one_more_gets_a_look() {
    let passed = [
        member(1, 50, Turn::Passed),
        unasked(2, 50),
        unasked(3, 0),
        unasked(4, 50),
    ];
    let mut round = settled(Mood::Normal, vec![]);
    round.expires_at = T + IDLE_MS;
    // Weights 65 and 65 for 2 and 4 (3 is on call): 65 draws 4.
    let extra = look(&mut round, Mood::Normal, T, &passed, &mut rolls([65]));
    assert_eq!(extra.wake, Some(notice(4, 1, false)));
    assert!(round.backup);
    // Only once.
    let passed_too = [
        member(1, 50, Turn::Passed),
        unasked(2, 50),
        member(4, 50, Turn::Passed),
    ];
    let done = look(&mut round, Mood::Normal, T + 1, &passed_too, &mut rolls([]));
    assert!(done.closed && done.wake.is_none());

    // Not when someone answered.
    let mut round = settled(Mood::Normal, vec![]);
    round.expires_at = T + IDLE_MS;
    round.answered = true;
    let done = look(&mut round, Mood::Normal, T, &passed, &mut rolls([]));
    assert!(done.closed && !round.backup);

    // Not while the one who was told may still pick it up.
    let mut round = settled(Mood::Normal, vec![]);
    round.expires_at = T + IDLE_MS;
    let fresh = [
        member(
            1,
            50,
            Turn::Waiting {
                since: T,
                picked_up: false,
            },
        ),
        unasked(2, 50),
    ];
    let hold = look(&mut round, Mood::Normal, T + 1, &fresh, &mut rolls([]));
    assert_eq!(hold, Look::wait(T + PICKUP_MS));
    assert!(!round.backup);
    // Once it is late, the extra look goes out.
    let late = look(
        &mut round,
        Mood::Normal,
        T + PICKUP_MS,
        &fresh,
        &mut rolls([0]),
    );
    assert_eq!(late.wake, Some(notice(2, 1, false)));

    // Nor while it writes, having picked its wake up; the room looks again
    // when its time to answer is over, and if it stalled the extra look
    // goes out then, not at the end of the round.
    let mut round = settled(Mood::Normal, vec![]);
    round.expires_at = T + IDLE_MS;
    let writing = [
        member(
            1,
            50,
            Turn::Waiting {
                since: T + 10,
                picked_up: true,
            },
        ),
        unasked(2, 50),
    ];
    let hold = look(
        &mut round,
        Mood::Normal,
        T + PICKUP_MS,
        &writing,
        &mut rolls([]),
    );
    assert_eq!(hold, Look::wait(T + 10 + COMPOSE_MS));
    assert!(!round.backup);
    let stalled = look(
        &mut round,
        Mood::Normal,
        T + 10 + COMPOSE_MS,
        &writing,
        &mut rolls([0]),
    );
    assert_eq!(stalled.wake, Some(notice(2, 1, false)));
    // With nobody left who could be given the look, it waits out the round.
    let rest = look(
        &mut round,
        Mood::Normal,
        T + 10 + COMPOSE_MS + 1,
        &[writing[0], member(2, 50, Turn::Passed)],
        &mut rolls([]),
    );
    assert_eq!(rest, Look::wait(round.expires_at));
}

#[test]
fn a_round_with_nobody_left_to_look_closes_unless_someone_is_still_answering() {
    let mut round = settled(Mood::Normal, vec![]);
    round.expires_at = T + IDLE_MS;
    round.answered = true;
    let late = [member(
        1,
        50,
        Turn::Waiting {
            since: 0,
            picked_up: true,
        },
    )];
    let wait = look(&mut round, Mood::Normal, T, &late, &mut rolls([]));
    assert_eq!(wait, Look::wait(T + IDLE_MS));
    assert!(round.open);
    let done = look(
        &mut round,
        Mood::Normal,
        T,
        &[member(1, 50, Turn::Spoke)],
        &mut rolls([]),
    );
    assert!(done.closed && !round.open);
}

/// The queue after 1 answers at `depth`, naming `addressed`.
fn after_answer(
    mood: Mood,
    depth: u8,
    addressed: &[u8],
    members: &[Member<u8>],
    queue: Vec<Notice<u8>>,
    dice: &mut Rolls,
) -> Round<u8> {
    let mut round = settled(mood, queue);
    agent_posted(&mut round, mood, T, 1, depth, addressed, members, dice);
    round
}

#[test]
fn an_answer_uses_a_post_and_keeps_the_round_going() {
    let round = after_answer(
        Mood::Normal,
        3,
        &[],
        &[unasked(2, 100)],
        vec![],
        &mut rolls([]),
    );
    assert_eq!(round.posts_left, 5);
    assert!(round.answered);
    assert_eq!(round.expires_at, T + IDLE_MS);
    assert!(round.queue.is_empty(), "nobody past the mood's depth");
}

#[test]
fn an_answer_draws_others_in_by_chattiness_less_with_each_step() {
    let author = member(
        1,
        80,
        Turn::Waiting {
            since: 0,
            picked_up: true,
        },
    );
    let others = |turn| [author, member(2, 80, turn)];
    let drawn = |depth, turn, roll| {
        after_answer(
            Mood::Normal,
            depth,
            &[],
            &others(turn),
            vec![],
            &mut rolls([roll]),
        )
        .queue
    };
    // Chattiness 80 with a riff of 45: 36 in 100 after a first answer.
    assert_eq!(drawn(1, Turn::Unasked, 35), vec![notice(2, 2, false)]);
    assert!(drawn(1, Turn::Unasked, 36).is_empty());
    // Half that one step further: 18 in 100.
    assert_eq!(drawn(2, Turn::Unasked, 17), vec![notice(2, 3, false)]);
    assert!(drawn(2, Turn::Unasked, 18).is_empty());
    // Half again for one who already answered.
    assert_eq!(drawn(1, Turn::Spoke, 17), vec![notice(2, 2, false)]);
    assert!(drawn(1, Turn::Spoke, 18).is_empty());
    // Never one who let it go, or is still answering.
    assert!(drawn(1, Turn::Passed, 0).is_empty());
    assert!(
        drawn(
            1,
            Turn::Waiting {
                since: 0,
                picked_up: false
            },
            0
        )
        .is_empty()
    );
    // Lively goes a step deeper, and readier: 80 * 70 / 100 / 4 = 14.
    let lively = |roll| {
        after_answer(
            Mood::Lively,
            3,
            &[],
            &others(Turn::Unasked),
            vec![],
            &mut rolls([roll]),
        )
        .queue
    };
    assert_eq!(lively(13), vec![notice(2, 4, false)]);
    assert!(lively(14).is_empty());
    // A quiet room answers the person and stops there.
    let quiet = after_answer(
        Mood::Quiet,
        1,
        &[2],
        &others(Turn::Unasked),
        vec![],
        &mut rolls([0]),
    );
    assert!(quiet.queue.is_empty());
}

#[test]
fn an_answer_never_draws_in_its_author_or_someone_on_call() {
    let members = [unasked(1, 100), unasked(2, 0)];
    let round = after_answer(
        Mood::Lively,
        1,
        &[1, 2],
        &members,
        vec![],
        &mut rolls([0, 0]),
    );
    assert!(round.queue.is_empty());
}

#[test]
fn whoever_an_answer_names_goes_ahead_of_the_rest() {
    let members = [
        unasked(1, 50),
        member(2, 50, Turn::Passed),
        unasked(3, 50),
        member(
            4,
            50,
            Turn::Waiting {
                since: 0,
                picked_up: true,
            },
        ),
    ];
    // 3 was lined up already at depth 1 and stays there; 2 let it go but is
    // named, 4 is named while still answering.
    let round = after_answer(
        Mood::Normal,
        1,
        &[2, 4],
        &members,
        vec![notice(3, 1, false), notice(2, 1, false)],
        &mut rolls([]),
    );
    assert_eq!(
        round.queue,
        vec![notice(2, 2, true), notice(4, 2, true), notice(3, 1, false)]
    );
}

#[test]
fn an_answer_after_the_round_closed_changes_nothing() {
    let mut round = settled(Mood::Normal, vec![]);
    stop(&mut round);
    let before = round.clone();
    agent_posted(
        &mut round,
        Mood::Normal,
        T,
        1,
        1,
        &[2],
        &[unasked(2, 100)],
        &mut rolls([0]),
    );
    assert_eq!(round, before);
}

#[test]
fn stop_closes_the_round_and_clears_who_was_lined_up() {
    let mut round = person_spoke(None, Mood::Normal, T, &[1u8]);
    round.queue = vec![notice(2, 1, false)];
    stop(&mut round);
    assert!(!round.open);
    assert_eq!(round.settle_at, None);
    assert!(round.named.is_empty() && round.queue.is_empty());
    let nothing = look(
        &mut round,
        Mood::Normal,
        T,
        &[unasked(1, 50)],
        &mut rolls([]),
    );
    assert_eq!(nothing.wake, None);
    assert_eq!(nothing.again_at, None);
}

#[test]
fn anyone_else_opens_the_round_again_for_two_more() {
    let mut spent = settled(Mood::Normal, vec![]);
    spent.number = 4;
    spent.wakes_left = 0;
    spent.posts_left = 1;
    stop(&mut spent);
    let members = [
        member(1, 50, Turn::Spoke),
        member(2, 50, Turn::Passed),
        unasked(3, 50),
        unasked(4, 0),
        member(
            5,
            50,
            Turn::Waiting {
                since: 0,
                picked_up: true,
            },
        ),
    ];
    let round = more(Some(spent), T, &members, &mut rolls([]));
    assert_eq!(round.number, 4, "the same round goes on");
    assert!(round.open && round.backup);
    assert_eq!(round.expires_at, T + IDLE_MS);
    assert_eq!((round.wakes_left, round.posts_left), (MORE, MORE));
    // Who hasn't looked, then who let it go; never more than two, never
    // one on call or still answering.
    assert_eq!(round.queue, vec![notice(3, 1, false), notice(2, 1, false)]);

    // What is left of a larger allowance stays.
    let mut going = settled(Mood::Lively, vec![notice(3, 2, false)]);
    going.wakes_left = 7;
    going.posts_left = 5;
    let round = more(Some(going), T, &members, &mut rolls([]));
    assert_eq!((round.wakes_left, round.posts_left), (7, 5));
    // 3 is lined up already: the two added are who let it go, then who answered.
    assert_eq!(
        round.queue,
        vec![
            notice(3, 2, false),
            notice(2, 1, false),
            notice(1, 1, false)
        ]
    );
}

#[test]
fn anyone_else_in_a_room_that_never_had_a_round_starts_one() {
    let members = [unasked(1, 85), unasked(2, 35), unasked(3, 50)];
    // Weights 100, 50 and 65: a roll of 100 draws 2, then 0 draws 1.
    let round = more(None, T, &members, &mut rolls([100, 0]));
    assert_eq!(round.number, 1);
    assert!(round.open);
    assert_eq!((round.wakes_left, round.posts_left), (MORE, MORE));
    assert_eq!(round.queue, vec![notice(2, 1, false), notice(1, 1, false)]);
}

#[test]
fn anyone_else_changes_nothing_while_a_burst_is_settling() {
    let settling = person_spoke(None, Mood::Quiet, T, &[]);
    let round = more(
        Some(settling.clone()),
        T + 1,
        &[unasked(1, 50)],
        &mut rolls([]),
    );
    assert_eq!(round, settling);
}

#[test]
fn the_chattier_are_likelier_to_go_first() {
    // Weights: 85 + 15 = 100, 35 + 15 = 50, and at most 100 + 15.
    let order = |roll| {
        in_weighted_order(vec![(1u8, 85), (2, 35), (3, 255)], &mut rolls([roll, 0]))
            .iter()
            .map(|(account, _)| *account)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(99), vec![1, 2, 3]);
    assert_eq!(order(100), vec![2, 1, 3]);
    assert_eq!(order(149), vec![2, 1, 3]);
    assert_eq!(order(150), vec![3, 1, 2]);
    assert_eq!(order(264), vec![3, 1, 2]);
}

// ---------------------------------------------------------------------
// A model of the server around the room: it keeps the round, hands out the
// wakes `look` returns, and withdraws them as the server does. The
// properties and the simulation both drive it.

#[derive(Clone, Copy, Debug)]
struct Wake {
    account: usize,
    depth: u8,
    since: u64,
    picked_up: bool,
    named: bool,
    /// How many agent answers were in the room when it picked up.
    seen: u32,
}

struct World {
    mood: Mood,
    chattiness: Vec<u8>,
    round: Option<Round<usize>>,
    /// What each member did with the current round, when not waiting.
    done: Vec<Turn>,
    waiting: Vec<Wake>,
    now: u64,
    dice: Seeded,
    /// Since the current round opened: wakes handed out, answers in, and
    /// what the round may spend.
    woken: u32,
    answers: u32,
    may_wake: u32,
    stop_after: u32,
    /// Whom the person named in the current round.
    named_by_person: Vec<usize>,
    /// Since the room was made.
    all_wakes: u32,
    all_answers: u32,
    blind: u32,
    last_answer_at: u64,
}

impl World {
    fn new(mood: Mood, chattiness: Vec<u8>, seed: u64) -> Self {
        World {
            mood,
            done: vec![Turn::Unasked; chattiness.len()],
            chattiness,
            round: None,
            waiting: Vec::new(),
            now: 1_000,
            dice: Seeded(seed | 1),
            woken: 0,
            answers: 0,
            may_wake: 0,
            stop_after: 0,
            named_by_person: Vec::new(),
            all_wakes: 0,
            all_answers: 0,
            blind: 0,
            last_answer_at: 0,
        }
    }

    fn members(&self) -> Vec<Member<usize>> {
        (0..self.chattiness.len())
            .map(|account| Member {
                account,
                chattiness: self.chattiness[account],
                turn: self
                    .waiting
                    .iter()
                    .find(|wake| wake.account == account)
                    .map_or(self.done[account], |wake| Turn::Waiting {
                        since: wake.since,
                        picked_up: wake.picked_up,
                    }),
            })
            .collect()
    }

    /// Wakes nobody picked up are taken back, unless the account was named:
    /// when a new round opens, and when one closes.
    fn withdraw_unclaimed(&mut self) {
        for wake in &self.waiting {
            if !wake.picked_up && !wake.named {
                self.done[wake.account] = Turn::Passed;
            }
        }
        self.waiting.retain(|wake| wake.picked_up || wake.named);
    }

    fn person(&mut self, named: &[usize]) {
        let before = self.round.as_ref().map(|round| round.number);
        let round = person_spoke(self.round.take(), self.mood, self.now, named);
        if Some(round.number) != before {
            self.withdraw_unclaimed();
            self.done.fill(Turn::Unasked);
            let allowance = self.mood.allowance();
            self.woken = 0;
            self.answers = 0;
            self.may_wake = u32::from(allowance.wakes);
            // Answers still owed from before come on top.
            self.stop_after = u32::from(allowance.posts);
            self.named_by_person.clear();
        }
        self.named_by_person.extend_from_slice(named);
        self.round = Some(round);
    }

    fn anyone_else(&mut self) {
        let members = self.members();
        let fresh = self.round.is_none();
        let settling = self
            .round
            .as_ref()
            .is_some_and(|round| round.open && round.settle_at.is_some());
        self.round = Some(more(self.round.take(), self.now, &members, &mut self.dice));
        if fresh {
            self.may_wake = 0;
            self.stop_after = 0;
        }
        if !settling {
            self.may_wake += u32::from(MORE);
            // Answers owed from an earlier round may already have gone past
            // where this one stops: asking for more counts from there.
            self.stop_after = self.stop_after.max(self.answers) + u32::from(MORE);
        }
    }

    fn stop(&mut self) {
        if let Some(round) = self.round.as_mut() {
            stop(round);
        }
        for wake in self.waiting.drain(..) {
            self.done[wake.account] = Turn::Passed;
        }
    }

    /// One look, with everything the room promises checked.
    fn look(&mut self) -> Result<Look<usize>, TestCaseError> {
        let members = self.members();
        let Some(round) = self.round.as_mut() else {
            return Ok(Look {
                wake: None,
                again_at: None,
                closed: false,
            });
        };
        let was_open = round.open;
        let look = look(round, self.mood, self.now, &members, &mut self.dice);
        if let Some(again_at) = look.again_at {
            prop_assert!(again_at > self.now, "look again in the past");
            prop_assert!(round.open, "a closed round asks to be looked at again");
        }
        prop_assert!(!(look.closed && round.open));
        prop_assert!(!(look.closed && look.wake.is_some()));
        if !round.open {
            prop_assert!(round.queue.is_empty() && round.settle_at.is_none());
        }
        if let Some(notice) = look.wake {
            let allowance = self.mood.allowance();
            prop_assert!(was_open, "a wake from a closed round");
            prop_assert!(round.settle_at.is_none(), "a wake before the burst settled");
            let member = members
                .iter()
                .find(|member| member.account == notice.account);
            prop_assert!(member.is_some(), "a wake for nobody in the room");
            let member = member.copied().unwrap_or(members[0]);
            prop_assert!(
                !matches!(member.turn, Turn::Waiting { .. }),
                "a wake for someone still answering"
            );
            prop_assert!(
                member.chattiness > 0 || self.named_by_person.contains(&notice.account),
                "an on-call member woken without a person naming it"
            );
            prop_assert!((1..=allowance.depth).contains(&notice.depth));
            prop_assert!(
                !members.iter().any(|other| match other.turn {
                    Turn::Waiting { since, picked_up } =>
                        other.chattiness > 0
                            && since + if picked_up { COMPOSE_MS } else { PICKUP_MS } > self.now,
                    _ => false,
                }),
                "a wake while someone has the floor"
            );
            self.woken += 1;
            self.all_wakes += 1;
            prop_assert!(
                self.woken <= self.may_wake,
                "{} wakes in a round that may make {}",
                self.woken,
                self.may_wake
            );
            prop_assert!(
                self.answers < self.stop_after,
                "a wake after {} answers, in a round that stops at {}",
                self.answers,
                self.stop_after
            );
            self.waiting.push(Wake {
                account: notice.account,
                depth: notice.depth,
                since: self.now,
                picked_up: false,
                named: notice.named,
                seen: 0,
            });
        }
        if look.closed {
            self.withdraw_unclaimed();
        }
        Ok(look)
    }

    fn pick_up(&mut self, index: usize) {
        let answers = self.all_answers;
        if let Some(wake) = self.waiting.get_mut(index)
            && !wake.picked_up
        {
            wake.picked_up = true;
            wake.since = self.now;
            wake.seen = answers;
        }
    }

    fn pass(&mut self, index: usize) {
        if index < self.waiting.len() {
            let wake = self.waiting.remove(index);
            self.done[wake.account] = Turn::Passed;
        }
    }

    fn answer(&mut self, index: usize, addressed: &[usize]) {
        if index >= self.waiting.len() {
            return;
        }
        let wake = self.waiting.remove(index);
        self.done[wake.account] = Turn::Spoke;
        self.answers += 1;
        if self.all_answers > wake.seen {
            self.blind += 1;
        }
        self.all_answers += 1;
        self.last_answer_at = self.now;
        let members = self.members();
        if let Some(round) = self.round.as_mut() {
            agent_posted(
                round,
                self.mood,
                self.now,
                wake.account,
                wake.depth,
                addressed,
                &members,
                &mut self.dice,
            );
        }
    }

    /// Nothing more from anyone: look whenever the room asks, until it
    /// stops asking.
    fn run_out(&mut self) -> Result<(), TestCaseError> {
        for _ in 0..200 {
            let look = self.look()?;
            match look.again_at {
                Some(again_at) => self.now = again_at,
                None => {
                    prop_assert!(self.round.as_ref().is_none_or(|round| !round.open));
                    return Ok(());
                }
            }
        }
        prop_assert!(false, "the room never went quiet");
        Ok(())
    }
}

#[derive(Clone, Debug)]
enum Step {
    Wait(u64),
    Person(Vec<usize>),
    Look,
    PickUp(usize),
    Pass(usize),
    Answer(usize, Vec<usize>),
    Stop,
    AnyoneElse,
}

fn step(members: usize) -> impl Strategy<Value = Step> {
    let names = || proptest::collection::vec(0..members + 1, 0..3);
    prop_oneof![
        3 => prop_oneof![0..3_000u64, 0..30_000u64, 0..200_000u64].prop_map(Step::Wait),
        2 => names().prop_map(Step::Person),
        6 => Just(Step::Look),
        3 => (0..3usize).prop_map(Step::PickUp),
        2 => (0..3usize).prop_map(Step::Pass),
        4 => ((0..3usize), names()).prop_map(|(index, named)| Step::Answer(index, named)),
        1 => Just(Step::Stop),
        1 => Just(Step::AnyoneElse),
    ]
}

fn mood() -> impl Strategy<Value = Mood> {
    proptest::sample::select(Mood::ALL.to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// Whatever people and agents do, in whatever order: a round wakes no
    /// more than it may, tells nobody once enough answers are in, never
    /// wakes someone on call unless a person named it, never two at once,
    /// nobody after Stop, and it always goes quiet.
    #[test]
    fn the_room_keeps_its_bounds(
        mood in mood(),
        chattiness in proptest::collection::vec(prop_oneof![Just(0u8), 1..=100u8], 1..7),
        seed in any::<u64>(),
        steps in proptest::collection::vec(step(6), 0..80),
    ) {
        let members = chattiness.len();
        let mut world = World::new(mood, chattiness, seed);
        let mut stopped = false;
        for step in steps {
            match step {
                Step::Wait(by) => world.now += by,
                Step::Person(named) => {
                    stopped = false;
                    world.person(&named);
                }
                Step::Look => {
                    let look = world.look()?;
                    prop_assert!(!(stopped && look.wake.is_some()), "a wake after Stop");
                }
                Step::PickUp(index) => world.pick_up(index),
                Step::Pass(index) => world.pass(index),
                Step::Answer(index, named) => world.answer(index, &named),
                Step::Stop => {
                    stopped = true;
                    world.stop();
                    prop_assert!(world.waiting.is_empty());
                }
                Step::AnyoneElse => {
                    stopped = false;
                    world.anyone_else();
                }
            }
            prop_assert!(world.waiting.len() <= members);
        }
        world.run_out()?;
    }

    /// With no person in it, nothing agents do wakes anyone: answers that
    /// arrive after a round closed are in the room and that is all.
    #[test]
    fn nothing_an_agent_does_opens_a_round(
        mood in mood(),
        seed in any::<u64>(),
        late in proptest::collection::vec((0..4usize, proptest::collection::vec(0..4usize, 0..3)), 1..6),
    ) {
        let mut world = World::new(mood, vec![80, 60, 40, 100], seed);
        world.person(&[]);
        world.now += SETTLE_MS;
        // Everyone the round wakes picks up and then sits on it.
        for _ in 0..40 {
            let look = world.look()?;
            let last = world.waiting.len().saturating_sub(1);
            world.pick_up(last);
            match look.again_at {
                Some(again_at) => world.now = again_at,
                None => break,
            }
        }
        prop_assert!(world.round.as_ref().is_some_and(|round| !round.open));
        let woken = world.all_wakes;
        for (index, named) in late {
            world.answer(index, &named);
            world.now += 1_000;
            let look = world.look()?;
            prop_assert!(look.wake.is_none() && look.again_at.is_none());
        }
        prop_assert_eq!(world.all_wakes, woken);
    }
}

// ---------------------------------------------------------------------
// The feel of it. The agents are not models: each is how chatty the room
// thinks it is, how fast it picks up and answers, how often it never
// comes, and a temperament: how likely it is to speak given how many
// answers it can already see. "Measured" speaks less the more was said;
// "eager" nearly always speaks, which is what models do untrained.

struct Agent {
    chattiness: u8,
    /// Milliseconds to answer once picked up, from and to.
    compose: (u64, u64),
    /// Percent of wakes it never picks up.
    no_show: u32,
}

const CAST: [Agent; 6] = [
    Agent {
        chattiness: 80,
        compose: (3_000, 7_000),
        no_show: 0,
    },
    Agent {
        chattiness: 50,
        compose: (4_000, 9_000),
        no_show: 0,
    },
    Agent {
        chattiness: 70,
        compose: (2_000, 5_000),
        no_show: 0,
    },
    // A slow runner.
    Agent {
        chattiness: 30,
        compose: (25_000, 60_000),
        no_show: 0,
    },
    // Drops one wake in five.
    Agent {
        chattiness: 50,
        compose: (4_000, 9_000),
        no_show: 20,
    },
    // A project's worker, on call.
    Agent {
        chattiness: 0,
        compose: (30_000, 60_000),
        no_show: 0,
    },
];

#[derive(Clone, Copy)]
struct Temperament {
    /// Percent chance to speak when nothing was said yet, and what is
    /// left of it (percent) for each answer already in the room.
    base: u32,
    fall: u32,
    /// Percent chance an answer names someone.
    address: u32,
}

const MEASURED: Temperament = Temperament {
    base: 85,
    fall: 50,
    address: 30,
};
const EAGER: Temperament = Temperament {
    base: 97,
    fall: 90,
    address: 50,
};

#[derive(Clone, Copy)]
struct Scenario {
    messages: u32,
    named: Option<usize>,
    stop_after: Option<u64>,
}

#[derive(Default)]
struct Tally {
    bursts: u32,
    answered: u32,
    answers: u32,
    most_answers: u32,
    wakes: u32,
    most_wakes: u32,
    blind: u32,
    first_ms: u64,
    last_ms: u64,
    on_call_spoke: u32,
}

impl Tally {
    fn per_burst(&self, total: u32) -> f64 {
        f64::from(total) / f64::from(self.bursts)
    }
}

enum Due {
    PickUp(usize),
    Send {
        account: usize,
        speak: bool,
        named: Vec<usize>,
    },
    Stop,
}

/// One burst from a person in a fresh room, run until the room is quiet.
fn burst(mood: Mood, temper: Temperament, scenario: Scenario, seed: u64, tally: &mut Tally) {
    let mut world = World::new(
        mood,
        CAST.iter().map(|agent| agent.chattiness).collect(),
        seed,
    );
    let mut dice = Seeded(seed.wrapping_mul(7_919).wrapping_add(13) | 1);
    let mut due: Vec<(u64, Due)> = Vec::new();
    let start = world.now;
    let mut spoke_at = start;
    for index in 0..scenario.messages {
        spoke_at = start + u64::from(index) * 1_500;
        world.now = spoke_at;
        let named: Vec<usize> = scenario.named.filter(|_| index == 0).into_iter().collect();
        world.person(&named);
    }
    if let Some(after) = scenario.stop_after {
        due.push((spoke_at + after, Due::Stop));
    }
    let mut first = None;
    let mut look_at = Some(world.now);
    let mut stopped = false;
    for _ in 0..10_000 {
        due.sort_by_key(|(at, _)| *at);
        let next_due = due.first().map(|(at, _)| *at);
        let (at, is_look) = match (look_at, next_due) {
            (Some(look), Some(event)) if look <= event => (look, true),
            (_, Some(event)) => (event, false),
            (Some(look), None) => (look, true),
            (None, None) => break,
        };
        world.now = world.now.max(at);
        if !is_look {
            match due.remove(0).1 {
                Due::Stop => {
                    stopped = true;
                    world.stop();
                }
                Due::PickUp(account) => {
                    let Some(index) = world
                        .waiting
                        .iter()
                        .position(|wake| wake.account == account && !wake.picked_up)
                    else {
                        continue;
                    };
                    world.pick_up(index);
                    let wake = world.waiting[index];
                    let seen = world.answers;
                    let mut chance = temper.base;
                    for _ in 0..seen {
                        chance = chance * temper.fall / 100;
                    }
                    if wake.named {
                        chance = 95;
                    }
                    let speak = dice.below(100) < chance;
                    let named = if speak && dice.below(100) < temper.address {
                        let other = usize::try_from(dice.below(5)).unwrap_or(0);
                        vec![other]
                    } else {
                        Vec::new()
                    };
                    let agent = &CAST[account];
                    let (low, high) = agent.compose;
                    let took = low + u64::from(dice.below(u32::try_from(high - low).unwrap_or(1)));
                    due.push((
                        world.now + took,
                        Due::Send {
                            account,
                            speak,
                            named,
                        },
                    ));
                }
                Due::Send {
                    account,
                    speak,
                    named,
                } => {
                    let Some(index) = world
                        .waiting
                        .iter()
                        .position(|wake| wake.account == account && wake.picked_up)
                    else {
                        continue;
                    };
                    if speak {
                        assert!(!stopped, "an answer landed after Stop");
                        world.answer(index, &named);
                        first.get_or_insert(world.now);
                        if account == 5 && scenario.named != Some(5) {
                            tally.on_call_spoke += 1;
                        }
                    } else {
                        world.pass(index);
                    }
                }
            }
        }
        // The server looks when the room is due and after every answer or pass.
        let look = match world.look() {
            Ok(look) => look,
            Err(error) => panic!("{error}"),
        };
        look_at = look.again_at;
        if let Some(notice) = look.wake {
            let agent = &CAST[notice.account];
            if dice.below(100) >= agent.no_show {
                due.push((
                    world.now + 1_000 + u64::from(dice.below(2_000)),
                    Due::PickUp(notice.account),
                ));
            }
        }
    }
    assert!(
        world.round.as_ref().is_none_or(|round| !round.open),
        "the room never went quiet"
    );
    tally.bursts += 1;
    tally.answered += u32::from(world.all_answers > 0);
    tally.answers += world.all_answers;
    tally.most_answers = tally.most_answers.max(world.all_answers);
    tally.wakes += world.all_wakes;
    tally.most_wakes = tally.most_wakes.max(world.all_wakes);
    tally.blind += world.blind;
    if let Some(first) = first {
        tally.first_ms += first - spoke_at;
        tally.last_ms += world.last_answer_at - spoke_at;
    }
}

fn simulate(mood: Mood, temper: Temperament, scenario: Scenario) -> Tally {
    let mut tally = Tally::default();
    for seed in 1..=4_000u64 {
        burst(
            mood,
            temper,
            scenario,
            seed.wrapping_mul(0x9E37_79B9_7F4A_7C15),
            &mut tally,
        );
    }
    tally
}

const QUICK_THREE: Scenario = Scenario {
    messages: 3,
    named: None,
    stop_after: None,
};

/// Run with `--nocapture` to print the table the pull request quotes.
#[test]
fn a_few_join_in_and_the_room_goes_quiet() {
    println!(
        "mood    agents    scenario             answered  answers (most)  wakes (most)  unseen  first  last"
    );
    let report = |mood: Mood, name: &str, temper: Temperament, what: &str, scenario: Scenario| {
        let tally = simulate(mood, temper, scenario);
        println!(
            "{:<7} {:<9} {:<20} {:>7.0}%  {:>7.1} ({:>2})    {:>5.1} ({:>2})   {:>4.0}%  {:>4.0}s {:>4.0}s",
            format!("{mood:?}"),
            name,
            what,
            100.0 * tally.per_burst(tally.answered),
            tally.per_burst(tally.answers),
            tally.most_answers,
            tally.per_burst(tally.wakes),
            tally.most_wakes,
            100.0 * f64::from(tally.blind) / f64::from(tally.answers.max(1)),
            tally.first_ms as f64 / 1_000.0 / f64::from(tally.answered.max(1)),
            tally.last_ms as f64 / 1_000.0 / f64::from(tally.answered.max(1)),
        );
        tally
    };
    for (name, temper) in [("measured", MEASURED), ("eager", EAGER)] {
        for mood in Mood::ALL {
            let allowance = mood.allowance();
            let tally = report(mood, name, temper, "three quick messages", QUICK_THREE);
            // The bounds, on every burst.
            assert!(tally.most_wakes <= u32::from(allowance.wakes));
            assert!(tally.most_answers <= u32::from(allowance.wakes));
            assert_eq!(tally.on_call_spoke, 0);
            // Nearly always someone answers, and it stays a few.
            assert!(tally.answered * 100 >= tally.bursts * 93, "{mood:?} {name}");
            assert!(tally.per_burst(tally.wakes) <= f64::from(allowance.wakes) * 0.75);
            // One at a time: an answer written without seeing the one
            // before it is rare.
            assert!(tally.blind * 100 <= tally.answers * 5, "{mood:?} {name}");
        }
        let one = report(
            Mood::Normal,
            name,
            temper,
            "one message",
            Scenario {
                messages: 1,
                ..QUICK_THREE
            },
        );
        let three = simulate(Mood::Normal, temper, QUICK_THREE);
        let five = report(
            Mood::Normal,
            name,
            temper,
            "five quick messages",
            Scenario {
                messages: 5,
                ..QUICK_THREE
            },
        );
        // A burst costs the same however many messages it is.
        for other in [&one, &five] {
            let apart = other.per_burst(other.wakes) - three.per_burst(three.wakes);
            assert!(apart.abs() < 0.3, "{name}: {apart}");
        }
        let named = report(
            Mood::Normal,
            name,
            temper,
            "names one of them",
            Scenario {
                named: Some(1),
                ..QUICK_THREE
            },
        );
        assert!(named.answered * 100 >= named.bursts * 93);
        let worker = report(
            Mood::Normal,
            name,
            temper,
            "names the worker",
            Scenario {
                named: Some(5),
                ..QUICK_THREE
            },
        );
        assert!(worker.answered * 100 >= worker.bursts * 93);
        let stopped = report(
            Mood::Normal,
            name,
            temper,
            "stop after 9 s",
            Scenario {
                stop_after: Some(9_000),
                ..QUICK_THREE
            },
        );
        assert!(stopped.per_burst(stopped.answers) < three.per_burst(three.answers));
    }
    // Eager agents are what the bounds are for: even so, a normal room
    // stays near its allowance of answers.
    let eager = simulate(Mood::Normal, EAGER, QUICK_THREE);
    assert!(eager.per_burst(eager.answers) <= 5.0);
    let measured = simulate(Mood::Normal, MEASURED, QUICK_THREE);
    assert!(measured.per_burst(measured.answers) >= 1.0);
}
