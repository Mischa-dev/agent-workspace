//! A small explicit-state model checker for the server's own protocols.
//!
//! A model is a set of starting states and the steps that can follow each
//! state. `explore` visits every state the steps can reach, breadth first,
//! so the path it reports to a state is a shortest one. A property is then a
//! question about the reachable states: one that must hold in all of them
//! (`breaks`), or one that some state must reach (`reaches`).
//!
//! A model that uses it (`receipts/model.rs`, `leases/model.rs`,
//! `cluster/model.rs`) calls the same
//! pure decision functions the server runs, so a change to one of those is
//! checked against every order of steps, not only the orders someone wrote a
//! test for.

use std::{
    collections::{HashMap, VecDeque},
    fmt::{self, Debug, Display},
    hash::Hash,
};

pub trait Model {
    type State: Clone + Eq + Hash + Debug;
    type Step: Clone + Display;

    fn start(&self) -> Self::State;

    /// Every step that can happen next, with the state it leads to.
    fn steps(&self, state: &Self::State) -> Vec<(Self::Step, Self::State)>;
}

/// The state and step a state was first reached by; none for the start.
type ReachedBy<M> = Option<(<M as Model>::State, <M as Model>::Step)>;

pub struct Explored<M: Model> {
    reached: HashMap<M::State, ReachedBy<M>>,
    order: Vec<M::State>,
}

/// The steps that lead to a state, in the model's own words.
pub struct Path<M: Model> {
    pub steps: Vec<M::Step>,
    pub end: M::State,
}

impl<M: Model> Display for Path<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, step) in self.steps.iter().enumerate() {
            writeln!(formatter, "  {}. {step}", index + 1)?;
        }
        write!(formatter, "  ends in {:?}", self.end)
    }
}

impl<M: Model> Debug for Path<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

/// Visits every reachable state. A model whose states don't stop within
/// `limit` is a mistake in the model, so it panics rather than reporting on
/// part of it.
pub fn explore<M: Model>(model: &M, limit: usize) -> Explored<M> {
    search(model, limit, |_| false).0
}

/// A shortest path to a state where `wanted` is true, the same one
/// `explore` followed by `reaches` gives, without visiting the states after
/// it: for a model too big to explore whole that is expected to go wrong
/// early.
pub fn find<M: Model>(
    model: &M,
    limit: usize,
    wanted: impl Fn(&M::State) -> bool,
) -> Option<Path<M>> {
    let (explored, end) = search(model, limit, wanted);
    end.map(|end| explored.path_to(&end))
}

/// Breadth first from the start, until a state where `stop` is true is
/// reached or there are no more states.
fn search<M: Model>(
    model: &M,
    limit: usize,
    stop: impl Fn(&M::State) -> bool,
) -> (Explored<M>, Option<M::State>) {
    let start = model.start();
    let mut explored = Explored {
        reached: HashMap::from([(start.clone(), None)]),
        order: vec![start.clone()],
    };
    if stop(&start) {
        return (explored, Some(start));
    }
    let mut queue = VecDeque::from([start]);
    while let Some(state) = queue.pop_front() {
        for (step, next) in model.steps(&state) {
            if explored.reached.contains_key(&next) {
                continue;
            }
            assert!(
                explored.reached.len() < limit,
                "the model has more than {limit} states: bound it"
            );
            explored
                .reached
                .insert(next.clone(), Some((state.clone(), step)));
            explored.order.push(next.clone());
            if stop(&next) {
                return (explored, Some(next));
            }
            queue.push_back(next);
        }
    }
    (explored, None)
}

/// Fails a test with the steps that lead to a state that must not be
/// reached, one to a line.
#[track_caller]
pub fn never<M: Model>(found: Option<Path<M>>) {
    if let Some(path) = found {
        panic!("reached by:\n{path}");
    }
}

impl<M: Model> Explored<M> {
    pub fn states(&self) -> usize {
        self.order.len()
    }

    /// A shortest path to a state where `holds` is false, if there is one.
    pub fn breaks(&self, holds: impl Fn(&M::State) -> bool) -> Option<Path<M>> {
        self.reaches(|state| !holds(state))
    }

    /// A shortest path to a state where `wanted` is true, if there is one.
    pub fn reaches(&self, wanted: impl Fn(&M::State) -> bool) -> Option<Path<M>> {
        let end = self.order.iter().find(|state| wanted(state))?;
        Some(self.path_to(end))
    }

    /// The steps `end` was first reached by.
    fn path_to(&self, end: &M::State) -> Path<M> {
        let mut steps = Vec::new();
        let mut at = end;
        while let Some(Some((before, step))) = self.reached.get(at) {
            steps.push(step.clone());
            at = before;
        }
        steps.reverse();
        Path {
            steps,
            end: end.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two counters that each step raises by one, up to a cap.
    struct Counters {
        cap: u8,
    }

    impl Model for Counters {
        type State = (u8, u8);
        type Step = &'static str;

        fn start(&self) -> Self::State {
            (0, 0)
        }

        fn steps(&self, &(left, right): &Self::State) -> Vec<(Self::Step, Self::State)> {
            let mut steps = Vec::new();
            if left < self.cap {
                steps.push(("left", (left + 1, right)));
            }
            if right < self.cap {
                steps.push(("right", (left, right + 1)));
            }
            steps
        }
    }

    #[test]
    fn every_state_is_visited_once_and_paths_are_shortest() {
        let explored = explore(&Counters { cap: 3 }, 100);
        assert_eq!(explored.states(), 16);
        assert!(
            explored
                .breaks(|&(left, right)| left <= 3 && right <= 3)
                .is_none()
        );
        let path = explored
            .breaks(|&(left, right)| left + right < 4)
            .expect("a state with four steps taken");
        assert_eq!(path.steps.len(), 4);
        assert!(explored.reaches(|&state| state == (3, 3)).is_some());
        assert!(explored.reaches(|&state| state == (4, 0)).is_none());
    }

    #[test]
    fn a_path_prints_its_steps_in_order_and_where_it_ends() {
        let explored = explore(&Counters { cap: 2 }, 100);
        let path = explored
            .reaches(|&state| state == (1, 2))
            .expect("a reachable state");
        let printed = path.to_string();
        let lines = printed.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 4, "{printed}");
        assert!(lines[0].starts_with("  1. "), "{printed}");
        assert!(lines[2].starts_with("  3. "), "{printed}");
        assert_eq!(lines[3], "  ends in (1, 2)");
        assert_eq!(
            lines[..3]
                .iter()
                .filter(|line| line.ends_with("left"))
                .count(),
            1
        );
        assert_eq!(
            lines[..3]
                .iter()
                .filter(|line| line.ends_with("right"))
                .count(),
            2
        );
        // A failed test shows the path the same way.
        assert_eq!(format!("{path:?}"), printed);
    }

    #[test]
    fn nothing_found_passes() {
        let explored = explore(&Counters { cap: 2 }, 100);
        never(explored.breaks(|&(left, right)| left <= 2 && right <= 2));
    }

    #[test]
    #[should_panic(expected = "reached by:\n  1. left\n  ends in (1, 0)")]
    fn a_state_that_must_not_be_reached_fails_with_its_path() {
        let explored = explore(&Counters { cap: 2 }, 100);
        never(explored.reaches(|&state| state == (1, 0)));
    }

    #[test]
    fn find_gives_the_path_exploring_would_and_stops_there() {
        let wanted = |&(left, right): &(u8, u8)| left == 1 && right == 2;
        let small = Counters { cap: 3 };
        let found = find(&small, 100, wanted).expect("a reachable state");
        let explored = explore(&small, 100)
            .reaches(wanted)
            .expect("a reachable state");
        assert_eq!(found.steps, explored.steps);
        assert_eq!(found.end, (1, 2));
        // A model far over the limit, searched only as far as the state.
        let found = find(&Counters { cap: u8::MAX }, 100, wanted).expect("found early");
        assert_eq!(found.steps, explored.steps);
        // The start itself, and a state that is never reached.
        let at_start = find(&small, 100, |&state| state == (0, 0)).expect("the start");
        assert!(at_start.steps.is_empty());
        assert!(find(&small, 100, |&state| state == (4, 0)).is_none());
    }

    #[test]
    #[should_panic(expected = "bound it")]
    fn a_search_that_never_finds_its_state_is_refused() {
        let _ = find(&Counters { cap: u8::MAX }, 100, |&(left, _)| {
            left == u8::MAX
        });
    }

    #[test]
    #[should_panic(expected = "bound it")]
    fn a_model_that_never_stops_is_refused() {
        explore(&Counters { cap: u8::MAX }, 100);
    }
}
