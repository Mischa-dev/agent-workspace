//! A background job's lease: how often a worker renews it, how long it waits
//! for one renewal, and when a worker that can't renew must stop. The
//! server's `jobs` module follows these; `model` checks them in every order
//! of steps for one job and two workers.

use std::time::Duration;

/// How long a worker waits between renewals of a lease. A sixth, as long
/// as one renewal may take, so a renewal that fails slowly after one that
/// succeeded slowly still leaves room for a second try before the handler
/// has to stop (AWD-225; `model` checks the pair).
pub fn renewal_wait(lease: Duration) -> Duration {
    lease / 6
}

/// How long a worker waits for one renewal before giving it up.
pub fn renewal_patience(lease: Duration) -> Duration {
    lease / 6
}

/// Whether a lease last renewed `since_renewed` ago is sure to still hold
/// through one more wait and one more renewal.
pub fn lease_still_held(since_renewed: Duration, lease: Duration) -> bool {
    since_renewed
        .checked_add(renewal_wait(lease))
        .and_then(|waited| waited.checked_add(renewal_patience(lease)))
        .is_some_and(|needed| needed < lease)
}

#[cfg(test)]
mod model;

#[cfg(test)]
mod tests {
    use super::*;

    const LEASE: Duration = Duration::from_secs(60);

    #[test]
    fn a_worker_renews_and_gives_up_in_sixths_of_the_lease() {
        assert_eq!(renewal_wait(LEASE), Duration::from_secs(10));
        assert_eq!(renewal_patience(LEASE), Duration::from_secs(10));
    }

    #[test]
    fn a_lease_holds_while_one_more_wait_and_renewal_fit_inside_it() {
        assert!(lease_still_held(Duration::ZERO, LEASE));
        assert!(lease_still_held(Duration::from_secs(39), LEASE));
        assert!(lease_still_held(
            Duration::from_secs(40) - Duration::from_nanos(1),
            LEASE
        ));
        // At two thirds, one more wait and renewal would end exactly as the
        // lease does: no longer sure.
        assert!(!lease_still_held(Duration::from_secs(40), LEASE));
        assert!(!lease_still_held(Duration::from_secs(60), LEASE));
        assert!(!lease_still_held(Duration::ZERO, Duration::ZERO));
    }

    #[test]
    fn a_span_too_long_to_add_up_is_not_held() {
        assert!(!lease_still_held(Duration::MAX, LEASE));
        assert!(!lease_still_held(Duration::MAX, Duration::MAX));
    }
}
