//! Which few things a daily brief says, in what order, and why: no database
//! and no clock, so the order can be checked by itself.

use chrono::NaiveDate;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

/// Why a line is in the brief, most pressing first: the order here is the
/// order they are said in.
#[derive(
    Clone, Copy, Debug, Deserialize, Eq, JsonSchema, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "BriefWhy")]
pub enum Why {
    /// Somebody can't go on until you answer.
    Waiting,
    /// Something broke and needs looking at.
    Failed,
    /// Past its due date.
    Overdue,
    DueToday,
    /// Other open work can't start before it.
    HoldsUp,
    /// In review, and yours.
    Review,
    /// Somebody wrote to you.
    Message,
    DueTomorrow,
    /// Given to you, and not looked at yet.
    Assigned,
    /// You are in the middle of it.
    Started,
    /// Due, but something else has to happen first.
    Stuck,
}

/// What is known of one of your open tasks.
#[derive(Clone, Debug, Default)]
pub struct TaskFacts {
    pub due: Option<NaiveDate>,
    /// Marked blocked, or an unfinished task blocks it.
    pub blocked: bool,
    pub in_review: bool,
    /// You hold a claim on it.
    pub started: bool,
    /// Who gave it to you, in a notice you haven't read.
    pub given_by: Option<String>,
    /// How many open tasks you can see wait on it.
    pub holds: i64,
    /// One of them.
    pub holds_first: Option<String>,
}

/// Why a task belongs in today's brief, and the words for it. None when
/// nothing about it is pressing today.
pub fn task_reason(facts: &TaskFacts, today: NaiveDate) -> Option<(Why, String)> {
    let late = facts.due.map(|due| (today - due).num_days());
    let due = match late {
        Some(1) => Some((Why::Overdue, "Due yesterday".to_owned())),
        Some(days) if days > 1 => Some((Why::Overdue, format!("{days} days late"))),
        Some(0) => Some((Why::DueToday, "Due today".to_owned())),
        Some(-1) => Some((Why::DueTomorrow, "Due tomorrow".to_owned())),
        _ => None,
    };
    if facts.blocked {
        // It can't be the next thing to do, so only a date brings it up.
        let (_, when) = due.filter(|(why, _)| *why != Why::DueTomorrow)?;
        return Some((Why::Stuck, format!("{when}, and waiting on something else")));
    }
    let holds = holds_words(facts);
    let (why, words) = if let Some((why, when)) = due {
        // Something others wait on is worth starting today, not tomorrow.
        let why = if why == Why::DueTomorrow && holds.is_some() {
            Why::HoldsUp
        } else {
            why
        };
        (why, when)
    } else if let Some(holds) = holds {
        return Some((Why::HoldsUp, holds));
    } else if facts.in_review {
        (Why::Review, "In review, and assigned to you".to_owned())
    } else if let Some(who) = &facts.given_by {
        (Why::Assigned, format!("{who} gave you this"))
    } else if facts.started {
        (Why::Started, "You started on this".to_owned())
    } else {
        return None;
    };
    Some((
        why,
        match holds {
            Some(holds) => format!("{words}. {holds}"),
            None => words,
        },
    ))
}

fn holds_words(facts: &TaskFacts) -> Option<String> {
    let first = facts.holds_first.as_deref()?;
    match facts.holds {
        ..=0 => None,
        1 => Some(format!("\u{201c}{first}\u{201d} waits on it")),
        2 => Some(format!("\u{201c}{first}\u{201d} and 1 other wait on it")),
        more => Some(format!(
            "\u{201c}{first}\u{201d} and {} others wait on it",
            more - 1
        )),
    }
}

/// The most lines of one kind while another kind is still unsaid, so ten
/// questions don't hide the one task that is late.
const OF_ONE_KIND: usize = 2;

/// The `limit` lines to say, in order: the most pressing first, no more
/// than two of a kind until every kind has had its turn. `key` gives each
/// line's reason and its place among lines with the same one, smaller first.
pub fn pick<T>(mut lines: Vec<T>, limit: usize, key: impl Fn(&T) -> (Why, i64)) -> Vec<T> {
    lines.sort_by_key(|line| key(line));
    let mut kind = None;
    let mut of_kind = 0;
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for line in lines {
        let (why, _) = key(&line);
        if kind != Some(why) {
            kind = Some(why);
            of_kind = 0;
        }
        of_kind += 1;
        if of_kind <= OF_ONE_KIND {
            first.push(line);
        } else {
            rest.push(line);
        }
    }
    first.truncate(limit);
    let room = limit - first.len();
    first.extend(rest.into_iter().take(room));
    first.sort_by_key(|line| key(line));
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2027, 1, day).expect("a day")
    }

    fn said(facts: &TaskFacts) -> Option<(Why, String)> {
        task_reason(facts, day(10))
    }

    #[test]
    fn a_task_says_why_it_matters_today() {
        let due = |date| TaskFacts {
            due: Some(day(date)),
            ..TaskFacts::default()
        };
        assert_eq!(said(&due(7)), Some((Why::Overdue, "3 days late".into())));
        assert_eq!(said(&due(9)), Some((Why::Overdue, "Due yesterday".into())));
        assert_eq!(said(&due(10)), Some((Why::DueToday, "Due today".into())));
        assert_eq!(
            said(&due(11)),
            Some((Why::DueTomorrow, "Due tomorrow".into()))
        );
        assert_eq!(said(&due(12)), None);
        assert_eq!(said(&TaskFacts::default()), None);
    }

    #[test]
    fn work_others_wait_on_is_said_with_what_waits() {
        let mut facts = TaskFacts {
            holds: 1,
            holds_first: Some("Ship it".into()),
            ..TaskFacts::default()
        };
        assert_eq!(
            said(&facts),
            Some((Why::HoldsUp, "“Ship it” waits on it".into()))
        );
        facts.holds = 3;
        facts.due = Some(day(11));
        assert_eq!(
            said(&facts),
            Some((
                Why::HoldsUp,
                "Due tomorrow. “Ship it” and 2 others wait on it".into()
            ))
        );
        // Finished or out of sight, nothing waits.
        facts.holds = 0;
        assert_eq!(said(&facts).expect("due").0, Why::DueTomorrow);
    }

    #[test]
    fn what_is_blocked_is_never_the_first_thing_to_do() {
        let mut facts = TaskFacts {
            blocked: true,
            started: true,
            holds: 2,
            holds_first: Some("Ship it".into()),
            ..TaskFacts::default()
        };
        assert_eq!(said(&facts), None);
        facts.due = Some(day(8));
        let (why, words) = said(&facts).expect("late");
        assert_eq!(why, Why::Stuck);
        assert_eq!(words, "2 days late, and waiting on something else");
    }

    #[test]
    fn many_of_one_kind_leave_room_for_the_rest() {
        let lines = vec![
            (Why::Overdue, 0),
            (Why::Waiting, 3),
            (Why::Waiting, 1),
            (Why::Waiting, 2),
            (Why::Waiting, 0),
        ];
        assert_eq!(
            pick(lines.clone(), 3, |line| *line),
            vec![(Why::Waiting, 0), (Why::Waiting, 1), (Why::Overdue, 0)]
        );
        // With room left, the rest of a kind is said after all, in order.
        assert_eq!(
            pick(lines, 4, |line| *line),
            vec![
                (Why::Waiting, 0),
                (Why::Waiting, 1),
                (Why::Waiting, 2),
                (Why::Overdue, 0)
            ]
        );
    }
}
