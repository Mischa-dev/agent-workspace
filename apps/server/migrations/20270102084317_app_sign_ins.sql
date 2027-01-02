-- AWD-362: signing in the iPhone and iPad app. The app opens the system
-- browser, the person approves there, and the app trades a code for a
-- session of its own (auth/app.rs). This is the code on its way: taken
-- once, and only with the verifier its challenge was made from.
--
-- It is about an account, which is server-wide, so it belongs to no
-- workspace. The code itself is never stored, only its digest.
CREATE TABLE app_sign_ins (
    code_hash BYTEA PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    -- The browser session it was approved in.
    session_id UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    -- The app's PKCE challenge: the SHA-256 of a verifier only it holds.
    challenge BYTEA NOT NULL CHECK (octet_length(challenge) = 32),
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX app_sign_ins_expiry ON app_sign_ins (expires_at);
CREATE INDEX app_sign_ins_session ON app_sign_ins (session_id);
