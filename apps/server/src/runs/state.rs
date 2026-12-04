//! A1: where a run is, whoever runs it (A1 3.2).
//!
//! The states, the one reducer every write to a run goes through and the
//! liveness rule live in the kernel crate (`crates/kernel/src/runs.rs`),
//! where they are proved and property-tested. This is their name in the
//! server, with the one piece that reads the built-in host's older states.

pub use agent_workspace_kernel::runs::*;

use crate::domain::RunState as LegacyRunState;

/// Today's built-in run state as a run state. `interrupted` is `cancelled`
/// when the person who asked for the run pressed Stop, which
/// `hosts::builtin::http::interrupt_run_in` records as the reason. Kept equal
/// to the SQL function `runs_state_from_legacy` (tested).
pub fn from_legacy(state: LegacyRunState, failure_reason: Option<&str>) -> RunState {
    match state {
        LegacyRunState::Created | LegacyRunState::Queued => RunState::Queued,
        LegacyRunState::Starting => RunState::Starting,
        LegacyRunState::Working | LegacyRunState::Recovering => RunState::Working,
        LegacyRunState::Blocked => RunState::Waiting,
        LegacyRunState::Completed => RunState::Done,
        LegacyRunState::Failed => RunState::Failed,
        LegacyRunState::Canceled => RunState::Cancelled,
        LegacyRunState::Interrupted if failure_reason == Some(STOPPED_BY_REQUESTER) => {
            RunState::Cancelled
        }
        LegacyRunState::Interrupted => RunState::Interrupted,
    }
}

/// The reason `hosts::builtin::http::interrupt_run_in` gives a built-in run a person stopped.
pub const STOPPED_BY_REQUESTER: &str =
    agent_workspace_builtin_host::runtime::start::STOPPED_BY_REQUESTER;

#[cfg(test)]
mod tests {
    use super::{RunState, STOPPED_BY_REQUESTER, from_legacy};
    use crate::domain::RunState as Legacy;

    #[test]
    fn legacy_states_map_as_the_plan_says() {
        let cases = [
            (Legacy::Created, None, RunState::Queued),
            (Legacy::Queued, None, RunState::Queued),
            (Legacy::Starting, None, RunState::Starting),
            (Legacy::Working, None, RunState::Working),
            (Legacy::Blocked, None, RunState::Waiting),
            (Legacy::Recovering, None, RunState::Working),
            (Legacy::Completed, None, RunState::Done),
            (Legacy::Failed, Some("boom"), RunState::Failed),
            (Legacy::Canceled, None, RunState::Cancelled),
            (Legacy::Interrupted, Some("restart"), RunState::Interrupted),
            (
                Legacy::Interrupted,
                Some(STOPPED_BY_REQUESTER),
                RunState::Cancelled,
            ),
        ];
        for (legacy, reason, expected) in cases {
            assert_eq!(from_legacy(legacy, reason), expected, "{legacy}");
        }
    }
}
