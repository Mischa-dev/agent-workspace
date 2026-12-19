-- AWD-336 (K1.30, the identity provider seam): sign-in providers become a
-- configured list, and an account can have several identities from them.
-- Accounts are server-wide (R19), so none of these tables belongs to a
-- workspace.

-- One table for every provider's identities, keyed the way providers key
-- them: the issuer and its subject. WorkOS's issuer is written
-- `workos:<client id>`. One identity per issuer per account.
CREATE TABLE sign_in_identities (
    issuer TEXT NOT NULL CHECK (char_length(issuer) BETWEEN 1 AND 500 AND issuer !~ '[[:cntrl:]]'),
    subject TEXT NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 255 AND subject !~ '[[:cntrl:]]'),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- The configured provider it came through, kept for when that provider
    -- is gone from the configuration and only this row remembers it.
    provider_id TEXT NOT NULL CHECK (provider_id ~ '^[a-z0-9][a-z0-9-]{0,31}$'),
    -- The email the provider sent when it was linked (for the account and
    -- operator pages), and whether the provider said it verified it.
    email TEXT CHECK (email IS NULL OR char_length(email) <= 320),
    email_verified BOOLEAN NOT NULL DEFAULT false,
    linked_by TEXT NOT NULL CHECK (
        linked_by IN ('account_settings', 'verified_email', 'sign_up', 'operator', 'migrated')
    ),
    -- The operator who linked it, when one did.
    linked_by_account_id UUID REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_sign_in_at TIMESTAMPTZ,
    PRIMARY KEY (issuer, subject),
    UNIQUE (issuer, user_id)
);
CREATE INDEX sign_in_identities_user ON sign_in_identities (user_id);

-- An operator's offer to link one account's next sign-in from an issuer by
-- its verified email, where that issuer isn't trusted for it in general.
-- Taken when the link is made.
CREATE TABLE sign_in_link_offers (
    issuer TEXT NOT NULL CHECK (char_length(issuer) BETWEEN 1 AND 500),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_by_account_id UUID NOT NULL REFERENCES actors(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (issuer, user_id)
);

-- Today's identities move over as they are.
INSERT INTO sign_in_identities
    (issuer, subject, user_id, provider_id, email, email_verified, linked_by, created_at)
SELECT DISTINCT ON (identity.issuer, identity.user_id)
    identity.issuer, identity.subject, identity.user_id, 'oidc', identity.email,
    identity.email IS NOT NULL, 'migrated', identity.created_at
FROM oidc_identities identity
ORDER BY identity.issuer, identity.user_id, identity.created_at;
INSERT INTO sign_in_identities
    (issuer, subject, user_id, provider_id, email, email_verified, linked_by, created_at)
SELECT 'workos:' || identity.client_id, identity.subject_id, identity.user_id, 'workos',
    identity.email, true, 'migrated', identity.created_at
FROM workos_identities identity;

-- A session remembers the issuer it began with, so it ends when that
-- provider is turned off, and the provider's own session reference (WorkOS's
-- session id, an OpenID Connect `sid`) for checking it and for the
-- provider's back-channel logout.
ALTER TABLE sessions RENAME COLUMN workos_session_id TO provider_session_id;
ALTER TABLE sessions RENAME COLUMN workos_checked_at TO provider_checked_at;
ALTER TABLE sessions ADD COLUMN identity_issuer TEXT
    CHECK (identity_issuer IS NULL OR char_length(identity_issuer) BETWEEN 1 AND 500);
UPDATE sessions session
SET identity_issuer = 'workos:' || identity.client_id
FROM workos_identities identity
WHERE identity.user_id = session.user_id
  AND session.provider_session_id IS NOT NULL
  AND session.revoked_at IS NULL;
UPDATE sessions session
SET identity_issuer = (
    SELECT identity.issuer FROM oidc_identities identity
    WHERE identity.user_id = session.user_id
    ORDER BY identity.created_at LIMIT 1
)
WHERE session.sign_in_method = 'oidc' AND session.revoked_at IS NULL;
CREATE INDEX sessions_provider_session
    ON sessions (identity_issuer, provider_session_id)
    WHERE provider_session_id IS NOT NULL AND revoked_at IS NULL;

DROP TABLE oidc_identities;
DROP TABLE workos_identities;

-- An OpenID Connect sign-in names the configured provider it is for: the
-- callback finds it there. Sign-ins under way when this runs start again.
DELETE FROM oidc_login_attempts;
ALTER TABLE oidc_login_attempts
    ADD COLUMN provider_id TEXT NOT NULL CHECK (provider_id ~ '^[a-z0-9][a-z0-9-]{0,31}$');
