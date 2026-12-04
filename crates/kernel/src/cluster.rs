//! A cluster lease: one server instance at a time holds it, for work that
//! must not run in two places. Its row in the database says who holds it,
//! under which token, and when it runs out; the holder renews it with its
//! heartbeat, and another instance may take it only once it has run out.
//!
//! The holder can't see the database's clock, so it counts on its own: the
//! lease is sure from the moment it sent the statement that last set when
//! the lease runs out (the take, or a renewal that came back renewed), for
//! `sure_for` of the lease's life. After that it stops the work, whatever it
//! has heard since, which leaves the last third for the work to stop in
//! before anyone else can take over. The server's `cluster` module follows
//! these; `model` checks them in every order of steps for one lease and two
//! instances.

use std::time::Duration;

/// How often a holder renews its leases, and how often a standby asks for
/// one: a third of the lease's life. Renewing more often is always safe;
/// what a holder may count on is `still_sure` alone.
pub fn renew_every(lease: Duration) -> Duration {
    lease / 3
}

/// How long a holder may count on a lease, from the moment it sent the
/// statement that last set when the lease runs out: two thirds of its life.
pub fn sure_for(lease: Duration) -> Duration {
    renew_every(lease) * 2
}

/// Whether a lease whose life was last set by a statement sent `since_sent`
/// ago is still sure to be the holder's, with a third of its life to spare.
pub fn still_sure(since_sent: Duration, lease: Duration) -> bool {
    since_sent < sure_for(lease)
}

#[cfg(test)]
mod model;

#[cfg(test)]
mod tests {
    use super::*;

    const LEASE: Duration = Duration::from_secs(15);

    #[test]
    fn a_holder_renews_every_third_and_is_sure_for_two() {
        assert_eq!(renew_every(LEASE), Duration::from_secs(5));
        assert_eq!(sure_for(LEASE), Duration::from_secs(10));
    }

    #[test]
    fn a_lease_is_sure_until_two_thirds_of_its_life_have_passed() {
        assert!(still_sure(Duration::ZERO, LEASE));
        assert!(still_sure(
            Duration::from_secs(10) - Duration::from_nanos(1),
            LEASE
        ));
        assert!(!still_sure(Duration::from_secs(10), LEASE));
        assert!(!still_sure(LEASE, LEASE));
        assert!(!still_sure(Duration::ZERO, Duration::ZERO));
    }

    #[test]
    fn any_two_spans_can_be_asked_about() {
        assert!(still_sure(Duration::ZERO, Duration::MAX));
        assert!(!still_sure(Duration::MAX, Duration::MAX));
        assert!(!still_sure(Duration::MAX, LEASE));
    }
}
