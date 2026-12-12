//! The process's open-file limit. Every live connection (a socket, an event
//! stream, a request in flight) holds one open file, and a service manager
//! or a container runtime commonly starts a process with a soft limit of
//! 1,024. At the limit the server accepts nothing more: requests and health
//! checks wait without an answer while the sockets already open keep
//! working, and nothing this server writes says why. So the server raises
//! its own soft limit when it starts, as far as the hard limit allows.

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

/// As far as the soft limit is raised. Programs the server starts inherit
/// it, and some walk every descriptor they could have, so it doesn't follow
/// a hard limit into the millions.
const WANTED: u64 = 65_536;
/// What macOS allows a process whatever its hard limit says.
const WANTED_SMALL: u64 = 10_240;
/// Below this the server says so when it starts.
const LOW: u64 = 4_096;

/// The soft limit to ask for, when asking would raise it. `None` in a limit
/// means there is none.
fn target(limit: &Rlimit, wanted: u64) -> Option<u64> {
    let soft = limit.current?;
    let reach = limit.maximum.map_or(wanted, |hard| hard.min(wanted));
    (reach > soft).then_some(reach)
}

/// Raises the soft limit and returns what the process has now (`None`: no
/// limit). Never lowers it, and a refusal only leaves it where it was.
pub fn raise() -> Option<u64> {
    let limit = getrlimit(Resource::Nofile);
    for wanted in [WANTED, WANTED_SMALL] {
        let Some(soft) = target(&limit, wanted) else {
            break;
        };
        let asked = Rlimit {
            current: Some(soft),
            maximum: limit.maximum,
        };
        if setrlimit(Resource::Nofile, asked).is_ok() {
            break;
        }
    }
    let now = getrlimit(Resource::Nofile).current;
    if let Some(open_files) = now.filter(|now| *now < LOW) {
        tracing::warn!(
            open_files,
            "the open-file limit is low: each live connection holds one, and at the limit \
             the server stops accepting connections. Raise the hard limit the server is \
             started with (LimitNOFILE in a systemd unit, the nofile ulimit of a container)"
        );
    }
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(current: Option<u64>, maximum: Option<u64>) -> Rlimit {
        Rlimit { current, maximum }
    }

    #[test]
    fn the_soft_limit_goes_up_to_the_hard_limit_and_no_further_than_wanted() {
        // What a service manager gives: 1,024 of 524,288.
        assert_eq!(
            target(&limit(Some(1_024), Some(524_288)), WANTED),
            Some(WANTED)
        );
        // A hard limit below what is wanted is as far as it goes.
        assert_eq!(
            target(&limit(Some(1_024), Some(4_096)), WANTED),
            Some(4_096)
        );
        assert_eq!(target(&limit(Some(256), None), WANTED), Some(WANTED));
        // Never lowered, and nothing to do at the hard limit or without one.
        assert_eq!(target(&limit(Some(100_000), Some(524_288)), WANTED), None);
        assert_eq!(target(&limit(Some(1_024), Some(1_024)), WANTED), None);
        assert_eq!(target(&limit(None, None), WANTED), None);
    }

    #[test]
    fn raising_leaves_the_process_with_what_its_hard_limit_allows() {
        let before = getrlimit(Resource::Nofile);
        let now = raise();
        let reach = before.maximum.map_or(WANTED, |hard| hard.min(WANTED));
        match (before.current, now) {
            // It started without a limit, or with more than is wanted.
            (None, now) => assert_eq!(now, None),
            (Some(soft), Some(now)) if soft >= reach => assert_eq!(now, soft),
            // Raised to what is wanted, or to what the system allowed.
            (Some(soft), Some(now)) => {
                assert!(now == reach || (now > soft && now >= WANTED_SMALL.min(reach)))
            }
            (Some(_), None) => panic!("the limit can't have gone away"),
        }
    }
}
