//! Which account an outside sign-in reaches.
//!
//! A person signs in through a provider (an OpenID Connect issuer, WorkOS):
//! the provider vouches for an identity, its issuer and subject. An account
//! here can have several identities linked to it, and an identity is linked
//! to one account. This decides what one arrival does, from what the server
//! loaded about it; the server then does exactly that.
//!
//! The rules a mistake in would be silent and costly:
//!
//! - An identity the provider's policy turns away never gets in, linked or
//!   not, so removing someone from the allowed group or domain stops them at
//!   their next sign-in.
//! - An identity linked to one account never signs in to another, and a
//!   link started by one account never moves another account's identity.
//! - An email the provider didn't verify never links an account and never
//!   makes one; a verified one links only where the provider is trusted for
//!   that, and never makes a second account for an address someone here
//!   already has.

/// What the server knows about one arrival. `Id` is an account's id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Arrival<Id> {
    /// Whether the identity meets the provider's policy (allowed email
    /// domains, required claims) at this sign-in.
    pub admitted: bool,
    /// The account the identity is linked to already.
    pub linked_to: Option<Id>,
    /// The account a link is being made for: someone signed in linking it
    /// from their settings.
    pub linking_for: Option<Id>,
    /// Whether the provider says it verified the email it sent.
    pub email_verified: bool,
    /// The account here holding that email as a verified address, if any.
    pub email_owner: Option<Id>,
    /// Whether the operator trusts this provider's verified emails to link
    /// an identity to the account holding the address.
    pub trust_email: bool,
    /// Whether someone new may get an account through this provider.
    pub allow_signup: bool,
}

/// How an identity came to be linked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkedBy {
    /// The account's own person linked it while signed in.
    AccountSettings,
    /// The provider's verified email matched the account's, and the
    /// provider is trusted for that.
    VerifiedEmail,
    /// It made the account.
    SignUp,
}

/// Why an arrival doesn't get in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    /// The provider's policy turns this identity away.
    NotAllowed,
    /// No account here for it, and none may be made.
    Unlinked,
    /// It is linked to another account than the one linking it.
    LinkedElsewhere,
}

/// What one arrival does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome<Id> {
    /// Sign in to this account, which the identity is linked to already.
    SignIn(Id),
    /// Link the identity to this account, then sign in to it.
    Link(Id, LinkedBy),
    /// Make an account for it, link it, and sign in.
    SignUp,
    Refused(Refused),
}

/// What an arrival does: see the module's rules.
pub fn arrive<Id: Copy + Eq>(arrival: Arrival<Id>) -> Outcome<Id> {
    if !arrival.admitted {
        return Outcome::Refused(Refused::NotAllowed);
    }
    if let Some(account) = arrival.linked_to {
        return match arrival.linking_for {
            Some(other) if other != account => Outcome::Refused(Refused::LinkedElsewhere),
            _ => Outcome::SignIn(account),
        };
    }
    if let Some(account) = arrival.linking_for {
        return Outcome::Link(account, LinkedBy::AccountSettings);
    }
    if !arrival.email_verified {
        return Outcome::Refused(Refused::Unlinked);
    }
    match arrival.email_owner {
        Some(account) if arrival.trust_email => Outcome::Link(account, LinkedBy::VerifiedEmail),
        // Someone here holds the address: a second account for it would
        // split them in two. They sign in and link it themselves.
        Some(_) => Outcome::Refused(Refused::Unlinked),
        None if arrival.allow_signup => Outcome::SignUp,
        None => Outcome::Refused(Refused::Unlinked),
    }
}

/// Whether an account may lose one of its ways in. Someone taking off their
/// own sign-in keeps at least one other (a password or another identity);
/// an operator may take off the last, since they can give a way back.
pub fn may_unlink(by_operator: bool, other_ways_in: usize) -> bool {
    by_operator || other_ways_in > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arrival() -> Arrival<u8> {
        Arrival {
            admitted: true,
            linked_to: None,
            linking_for: None,
            email_verified: true,
            email_owner: None,
            trust_email: false,
            allow_signup: false,
        }
    }

    #[test]
    fn a_linked_identity_signs_in_to_its_account() {
        let linked = Arrival {
            linked_to: Some(1),
            ..arrival()
        };
        assert_eq!(arrive(linked), Outcome::SignIn(1));
        assert_eq!(
            arrive(Arrival {
                linking_for: Some(2),
                ..linked
            }),
            Outcome::Refused(Refused::LinkedElsewhere)
        );
        assert_eq!(
            arrive(Arrival {
                admitted: false,
                ..linked
            }),
            Outcome::Refused(Refused::NotAllowed)
        );
    }

    #[test]
    fn emails_link_only_when_verified_and_trusted() {
        let owned = Arrival {
            email_owner: Some(3),
            ..arrival()
        };
        assert_eq!(arrive(owned), Outcome::Refused(Refused::Unlinked));
        let trusted = Arrival {
            trust_email: true,
            ..owned
        };
        assert_eq!(arrive(trusted), Outcome::Link(3, LinkedBy::VerifiedEmail));
        assert_eq!(
            arrive(Arrival {
                email_verified: false,
                ..trusted
            }),
            Outcome::Refused(Refused::Unlinked)
        );
        // Sign-up never makes a second account for a held address.
        assert_eq!(
            arrive(Arrival {
                allow_signup: true,
                ..owned
            }),
            Outcome::Refused(Refused::Unlinked)
        );
    }

    #[test]
    fn sign_up_needs_a_verified_email_and_the_provider_allowing_it() {
        assert_eq!(arrive(arrival()), Outcome::Refused(Refused::Unlinked));
        let open = Arrival {
            allow_signup: true,
            ..arrival()
        };
        assert_eq!(arrive(open), Outcome::SignUp);
        assert_eq!(
            arrive(Arrival {
                email_verified: false,
                ..open
            }),
            Outcome::Refused(Refused::Unlinked)
        );
    }

    #[test]
    fn linking_from_settings_takes_an_unlinked_identity() {
        assert_eq!(
            arrive(Arrival {
                linking_for: Some(4),
                email_verified: false,
                ..arrival()
            }),
            Outcome::Link(4, LinkedBy::AccountSettings)
        );
    }

    #[test]
    fn the_last_way_in_stays_unless_an_operator_takes_it() {
        assert!(!may_unlink(false, 0));
        assert!(may_unlink(false, 1));
        assert!(may_unlink(true, 0));
    }
}
