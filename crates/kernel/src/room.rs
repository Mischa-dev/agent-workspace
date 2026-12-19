//! A casual room: a group where a few agents join in after a person
//! speaks, instead of every agent answering every message (AWD-269).
//!
//! The room never writes for anyone and never ranks what they might say. It
//! decides one thing: who is told to look, and when. Whoever looks reads the
//! room as it stands and answers, reacts or lets it go; that part is theirs,
//! on whatever model or harness runs them. What the room promises in return
//! is a bound a person can count on:
//!
//! - Only a person starts a round, by speaking or by asking for more
//!   (`person_spoke`, `more`). Nothing an agent posts opens one.
//! - A round tells at most its mood's `wakes` accounts to look, and stops
//!   telling anyone once `posts` answers are in; each `more` grants a few of
//!   both. So one burst costs at most `wakes` model calls and brings at most
//!   that many answers, and usually no more than `posts`. An answer that was
//!   asked for is never turned away.
//! - Messages sent close together are one burst: nobody looks until the
//!   person has stopped for `SETTLE_MS`.
//! - One account composes at a time, so each sees what the one before it
//!   said. The room waits `PICKUP_MS` for a wake to be picked up and
//!   `COMPOSE_MS` for an answer, then lets the next one look.
//! - An answer may draw others in, less likely the deeper it goes and never
//!   past the mood's `depth`; whoever it names looks for sure.
//! - An account with chattiness 0 is on call: it looks only when a person
//!   names it, and the room doesn't wait for it.
//! - After `IDLE_MS` with nothing new, or once nobody is left to look, the
//!   round closes. `stop` closes it at once.
//!
//! The server keeps a `Round` with the conversation, derives each member's
//! `Turn` from its reply requests, and calls these under the conversation's
//! lock. Times are milliseconds on any one clock.

use serde::{Deserialize, Serialize};

/// How long after a person's last message the room waits before anyone
/// looks, so a burst of messages is read as one.
pub const SETTLE_MS: u64 = 5_000;
/// How long a round stays open with nothing new: no wake, no answer.
pub const IDLE_MS: u64 = 90_000;
/// How long the room waits for a wake to be picked up before the next
/// account may look.
pub const PICKUP_MS: u64 = 20_000;
/// How long the room waits for an account that picked its wake up to
/// answer before the next account may look.
pub const COMPOSE_MS: u64 = 45_000;
/// What one "anyone else?" grants: this many wakes and this many posts, if
/// the round has fewer left.
pub const MORE: u8 = 2;

/// Chance, in whole numbers: `dice.below(100) < percent`.
pub trait Dice {
    /// A number from 0 up to but not including `bound`, each as likely as
    /// the next. `bound` is at least 1.
    fn below(&mut self, bound: u32) -> u32;
}

/// How lively a room is: how many accounts a round may wake, after how
/// many answers it stops, and how readily anyone notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    Quiet,
    Normal,
    Lively,
}

/// What one round may spend, and how likely noticing is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowance {
    /// Accounts the round may tell to look.
    pub wakes: u8,
    /// Answers after which the round tells nobody else.
    pub posts: u8,
    /// How far from the person an answer may be: 1 answers the person, 2
    /// answers that answer, and so on.
    pub depth: u8,
    /// Percent by which chattiness is scaled when a burst settles.
    pub notice: u32,
    /// Percent by which chattiness is scaled when an agent's answer may
    /// draw another in. Halves with each step of depth.
    pub riff: u32,
}

impl Mood {
    pub const ALL: [Mood; 3] = [Mood::Quiet, Mood::Normal, Mood::Lively];

    pub const fn allowance(self) -> Allowance {
        match self {
            Mood::Quiet => Allowance {
                wakes: 4,
                posts: 2,
                depth: 1,
                notice: 60,
                riff: 15,
            },
            Mood::Normal => Allowance {
                wakes: 8,
                posts: 6,
                depth: 3,
                notice: 100,
                riff: 45,
            },
            Mood::Lively => Allowance {
                wakes: 12,
                posts: 9,
                depth: 4,
                notice: 140,
                riff: 70,
            },
        }
    }
}

/// What a member has done with the round so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Not told to look in this round.
    Unasked,
    /// Told to look and still to answer. `picked_up` says whether it has
    /// taken the wake; `since` is when it was told, or when it picked up.
    Waiting { since: u64, picked_up: bool },
    /// Looked and let it go, or never came.
    Passed,
    /// Answered.
    Spoke,
}

impl Turn {
    fn waiting(self) -> bool {
        matches!(self, Turn::Waiting { .. })
    }

    /// Until when the room holds the floor for this member.
    fn held_until(self) -> Option<u64> {
        match self {
            Turn::Waiting { since, picked_up } => {
                Some(since.saturating_add(if picked_up { COMPOSE_MS } else { PICKUP_MS }))
            }
            _ => None,
        }
    }
}

/// One account the room can wake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member<A> {
    pub account: A,
    /// 0 to 100: how readily it notices. 0 is on call: only when a person
    /// names it.
    pub chattiness: u8,
    pub turn: Turn,
}

/// One account about to be told to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice<A> {
    pub account: A,
    /// How far from the person its answer would be.
    pub depth: u8,
    /// Someone named it, so the question is put to it.
    pub named: bool,
}

/// What a person's burst set going, until it runs out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round<A> {
    /// Counts up with each new round in the room.
    pub number: u32,
    pub open: bool,
    /// Set while the person may still be writing: nobody looks before it.
    pub settle_at: Option<u64>,
    /// When the round closes unless something happens first.
    pub expires_at: u64,
    pub wakes_left: u8,
    pub posts_left: u8,
    /// Someone has answered in this round.
    pub answered: bool,
    /// The one extra look a round gets when nobody has answered was used.
    pub backup: bool,
    /// Whom the person named in the burst, until it settles.
    pub named: Vec<A>,
    /// Who looks next, in order.
    pub queue: Vec<Notice<A>>,
}

/// What `look` found to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look<A> {
    /// Tell this account to look, now.
    pub wake: Option<Notice<A>>,
    /// Look again at this time, if nothing happens in the room sooner.
    /// Always later than the `now` it was worked out for.
    pub again_at: Option<u64>,
    /// This look closed the round.
    pub closed: bool,
}

impl<A> Look<A> {
    fn wait(until: u64) -> Self {
        Look {
            wake: None,
            again_at: Some(until),
            closed: false,
        }
    }
}

/// A person wrote in the room. A message that follows another before the
/// burst settled joins its round; any other opens a new one, with the
/// mood's allowance. Whoever is named is asked first when it settles.
pub fn person_spoke<A: Copy + Eq>(
    last: Option<Round<A>>,
    mood: Mood,
    now: u64,
    named: &[A],
) -> Round<A> {
    let mut round = match last {
        Some(round) if round.open && round.settle_at.is_some() => round,
        last => {
            let allowance = mood.allowance();
            Round {
                number: last.map_or(1, |round| round.number.saturating_add(1)),
                open: true,
                settle_at: None,
                expires_at: 0,
                wakes_left: allowance.wakes,
                posts_left: allowance.posts,
                answered: false,
                backup: false,
                named: Vec::new(),
                queue: Vec::new(),
            }
        }
    };
    round.settle_at = Some(now.saturating_add(SETTLE_MS));
    round.expires_at = now.saturating_add(IDLE_MS);
    for &account in named {
        if !round.named.contains(&account) {
            round.named.push(account);
        }
    }
    round
}

/// Look at the room: settle the burst, close the round if it has run out,
/// and tell at most one account to look. Safe to call at any time and any
/// number of times; it only does what is due.
pub fn look<A: Copy + Eq, D: Dice>(
    round: &mut Round<A>,
    mood: Mood,
    now: u64,
    members: &[Member<A>],
    dice: &mut D,
) -> Look<A> {
    if !round.open {
        return Look {
            wake: None,
            again_at: None,
            closed: false,
        };
    }
    if now >= round.expires_at {
        return close(round);
    }
    if let Some(settle_at) = round.settle_at {
        if now < settle_at {
            return Look::wait(settle_at);
        }
        round.settle_at = None;
        plan(round, mood, members, dice);
    }
    // Whoever left the room isn't told.
    round.queue.retain(|notice| {
        members
            .iter()
            .any(|member| member.account == notice.account)
    });
    // Nobody waits for a member on call: it was sent off to do something.
    let held_until = members
        .iter()
        .filter(|member| member.chattiness > 0)
        .filter_map(|member| member.turn.held_until())
        .filter(|until| *until > now)
        .min();
    if round.wakes_left == 0 || round.posts_left == 0 {
        round.queue.clear();
    } else if round.queue.is_empty() && !round.answered && !round.backup && held_until.is_none() {
        // Nobody yet: one who hasn't looked gets the chance.
        let unasked = members
            .iter()
            .filter(|member| member.turn == Turn::Unasked && member.chattiness > 0)
            .map(|member| (member.account, member.chattiness))
            .collect();
        if let Some((account, _)) = in_weighted_order(unasked, dice).first() {
            round.backup = true;
            round.queue.push(Notice {
                account: *account,
                depth: 1,
                named: false,
            });
        }
    }
    let waiting = members
        .iter()
        .filter(|member| member.turn.waiting())
        .count();
    if round.queue.is_empty() {
        if waiting == 0 {
            return close(round);
        }
        // Whoever is still to answer has until the round runs out. The
        // room looks again once the floor is free: if that one stalls, one
        // who hasn't looked may still be owed the chance.
        return Look::wait(
            held_until.map_or(round.expires_at, |until| until.min(round.expires_at)),
        );
    }
    if let Some(until) = held_until {
        // One composes at a time.
        return Look::wait(until.min(round.expires_at));
    }
    // Someone named while still answering an earlier wake is told once
    // that answer is in.
    let Some(next) = round.queue.iter().position(|notice| {
        members
            .iter()
            .any(|member| member.account == notice.account && !member.turn.waiting())
    }) else {
        return Look::wait(round.expires_at);
    };
    let notice = round.queue.remove(next);
    round.wakes_left -= 1;
    round.expires_at = now.saturating_add(IDLE_MS);
    Look {
        wake: Some(notice),
        again_at: Some(now.saturating_add(PICKUP_MS)),
        closed: false,
    }
}

/// An account answered a wake of this round, at `depth`. The answer uses a
/// post and may draw others in: whoever it names for sure, the rest by
/// their chattiness, less with each step of depth, and nobody past the
/// mood's depth. An answer that arrives after the round closed changes
/// nothing: it is in the room, and nobody is told.
#[allow(clippy::too_many_arguments)]
pub fn agent_posted<A: Copy + Eq, D: Dice>(
    round: &mut Round<A>,
    mood: Mood,
    now: u64,
    author: A,
    depth: u8,
    addressed: &[A],
    members: &[Member<A>],
    dice: &mut D,
) {
    if !round.open {
        return;
    }
    round.posts_left = round.posts_left.saturating_sub(1);
    round.answered = true;
    round.expires_at = now.saturating_add(IDLE_MS);
    let allowance = mood.allowance();
    if depth >= allowance.depth {
        return;
    }
    let next = depth.saturating_add(1);
    let fade = u32::from(depth.saturating_sub(1)).min(31);
    let mut put_to = Vec::new();
    for member in members {
        if member.account == author || member.chattiness == 0 {
            continue;
        }
        if addressed.contains(&member.account) {
            // The question is put to it: it goes ahead of the rest.
            round
                .queue
                .retain(|notice| notice.account != member.account);
            put_to.push(Notice {
                account: member.account,
                depth: next,
                named: true,
            });
            continue;
        }
        let queued = round
            .queue
            .iter()
            .any(|notice| notice.account == member.account);
        let base = (u32::from(member.chattiness.min(100)) * allowance.riff / 100) >> fade;
        let percent = match member.turn {
            Turn::Unasked => base,
            Turn::Spoke => base / 2,
            // It already said it has nothing, or is still answering.
            Turn::Passed | Turn::Waiting { .. } => 0,
        };
        if !queued && dice.below(100) < percent {
            round.queue.push(Notice {
                account: member.account,
                depth: next,
                named: false,
            });
        }
    }
    round.queue.splice(0..0, put_to);
}

/// A person stopped the room: the round closes and nobody else is told.
pub fn stop<A>(round: &mut Round<A>) {
    round.open = false;
    round.settle_at = None;
    round.named.clear();
    round.queue.clear();
}

/// A person asked whether anyone else has something. The round opens
/// again with room for at least `MORE` wakes and posts, and up to `MORE`
/// accounts are lined up: those who haven't looked first, then those who
/// let it go, then those who answered. While a burst is still settling
/// there is nothing to add: everyone is about to get their chance.
pub fn more<A: Copy + Eq, D: Dice>(
    last: Option<Round<A>>,
    now: u64,
    members: &[Member<A>],
    dice: &mut D,
) -> Round<A> {
    let mut round = last.unwrap_or(Round {
        number: 1,
        open: false,
        settle_at: None,
        expires_at: 0,
        wakes_left: 0,
        posts_left: 0,
        answered: false,
        backup: false,
        named: Vec::new(),
        queue: Vec::new(),
    });
    if round.open && round.settle_at.is_some() {
        return round;
    }
    round.open = true;
    round.expires_at = now.saturating_add(IDLE_MS);
    round.wakes_left = round.wakes_left.max(MORE);
    round.posts_left = round.posts_left.max(MORE);
    // Asking is the extra look.
    round.backup = true;
    let mut added = 0;
    for class in [Turn::Unasked, Turn::Passed, Turn::Spoke] {
        let candidates = members
            .iter()
            .filter(|member| {
                member.turn == class
                    && member.chattiness > 0
                    && !round
                        .queue
                        .iter()
                        .any(|notice| notice.account == member.account)
            })
            .map(|member| (member.account, member.chattiness))
            .collect();
        for (account, _) in in_weighted_order(candidates, dice) {
            if added == MORE {
                return round;
            }
            round.queue.push(Notice {
                account,
                depth: 1,
                named: false,
            });
            added += 1;
        }
    }
    round
}

fn close<A>(round: &mut Round<A>) -> Look<A> {
    stop(round);
    Look {
        wake: None,
        again_at: None,
        closed: true,
    }
}

/// Who notices a settled burst. Whoever the person named looks first, in
/// the order named, on call or not. Each of the others notices with its
/// chattiness scaled by the mood, half that when someone was named; when
/// nobody was named and nobody noticed, one does anyway.
fn plan<A: Copy + Eq, D: Dice>(
    round: &mut Round<A>,
    mood: Mood,
    members: &[Member<A>],
    dice: &mut D,
) {
    let allowance = mood.allowance();
    let named: Vec<Notice<A>> = std::mem::take(&mut round.named)
        .into_iter()
        .filter(|account| members.iter().any(|member| member.account == *account))
        .map(|account| Notice {
            account,
            depth: 1,
            named: true,
        })
        .collect();
    round
        .queue
        .retain(|notice| !named.iter().any(|first| first.account == notice.account));
    let scale = if named.is_empty() {
        allowance.notice
    } else {
        allowance.notice / 2
    };
    let others = members
        .iter()
        .filter(|member| {
            member.chattiness > 0
                && !member.turn.waiting()
                && !named.iter().any(|first| first.account == member.account)
                && !round
                    .queue
                    .iter()
                    .any(|notice| notice.account == member.account)
        })
        .map(|member| (member.account, member.chattiness))
        .collect();
    let order = in_weighted_order(others, dice);
    let mut noticed: Vec<A> = order
        .iter()
        .filter(|(_, chattiness)| dice.below(100) < u32::from(*chattiness) * scale / 100)
        .map(|(account, _)| *account)
        .collect();
    if named.is_empty()
        && noticed.is_empty()
        && let Some((account, _)) = order.first()
    {
        noticed.push(*account);
    }
    round.queue.splice(0..0, named);
    round
        .queue
        .extend(noticed.into_iter().map(|account| Notice {
            account,
            depth: 1,
            named: false,
        }));
}

/// The accounts in a random order that favours the chattier: each next
/// one is drawn with a weight of its chattiness plus 15, so a quiet
/// account still goes first now and then.
fn in_weighted_order<A: Copy, D: Dice>(mut from: Vec<(A, u8)>, dice: &mut D) -> Vec<(A, u8)> {
    let weight = |chattiness: u8| 15 + u32::from(chattiness.min(100));
    let mut order = Vec::with_capacity(from.len());
    while !from.is_empty() {
        let total = from.iter().map(|(_, chattiness)| weight(*chattiness)).sum();
        let mut roll = dice.below(total);
        let index = from
            .iter()
            .position(|(_, chattiness)| {
                let weight = weight(*chattiness);
                if roll < weight {
                    true
                } else {
                    roll -= weight;
                    false
                }
            })
            .unwrap_or(0);
        order.push(from.remove(index));
    }
    order
}

#[cfg(test)]
mod tests;
