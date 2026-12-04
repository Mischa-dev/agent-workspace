//! Request receipts: what a call that arrives with a request id may do,
//! given what is kept under the id. The server's `idempotency` module reads
//! the row and follows `standing`; `model` checks it in every order of
//! steps, and `proofs` for every row.

/// What is kept under a request id when a call arrives with it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept<Answer> {
    pub same_request: bool,
    pub answer: Option<Answer>,
    /// Unanswered for longer than any command runs.
    pub stalled: bool,
    pub lapsed: bool,
}

/// What a call that arrives with a request id may do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Standing<Answer> {
    /// Nothing is kept for the id: the call runs.
    Free,
    /// The first call with the id finished: this one gets its answer.
    Answered(Answer),
    /// The first call may still be running.
    Running,
    /// The first call stopped midway, with its write made or not.
    OutcomeUnknown,
    /// The id was used for a different request.
    Mismatch,
}

/// The one rule for a retried call, which the server's `reserve` and
/// `finished` both follow and `model` checks in every order of steps. An
/// unanswered id never becomes free before it lapses: a call that stopped
/// between its command's commit and its answer may have made its write.
pub fn standing<Answer>(kept: Option<Kept<Answer>>) -> Standing<Answer> {
    let Some(kept) = kept.filter(|kept| !kept.lapsed) else {
        return Standing::Free;
    };
    if !kept.same_request {
        return Standing::Mismatch;
    }
    match kept.answer {
        Some(answer) => Standing::Answered(answer),
        None if kept.stalled => Standing::OutcomeUnknown,
        None => Standing::Running,
    }
}

#[cfg(test)]
mod model;

#[cfg(test)]
mod tests {
    use super::{Kept, Standing, standing};

    fn kept(same_request: bool, answer: Option<u8>, stalled: bool, lapsed: bool) -> Kept<u8> {
        Kept {
            same_request,
            answer,
            stalled,
            lapsed,
        }
    }

    /// Every row a request id can have, and what a call arriving with the
    /// id gets.
    #[test]
    fn every_kept_row_has_one_standing() {
        assert_eq!(standing::<u8>(None), Standing::Free);
        for same_request in [false, true] {
            for answer in [None, Some(7)] {
                for stalled in [false, true] {
                    let live = standing(Some(kept(same_request, answer, stalled, false)));
                    let expected = match (same_request, answer, stalled) {
                        (false, _, _) => Standing::Mismatch,
                        (true, Some(answer), _) => Standing::Answered(answer),
                        (true, None, true) => Standing::OutcomeUnknown,
                        (true, None, false) => Standing::Running,
                    };
                    assert_eq!(live, expected, "{same_request} {answer:?} {stalled}");
                    // A lapsed id is free, whatever else is kept under it.
                    assert_eq!(
                        standing(Some(kept(same_request, answer, stalled, true))),
                        Standing::Free
                    );
                }
            }
        }
    }
}
