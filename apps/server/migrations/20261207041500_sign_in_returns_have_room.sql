-- AWD-248: an app's connect screen can pass 2 KiB once its OAuth state does
-- (Devin and Gemini send long ones), and someone signed out who opens it
-- must still come back to it, state and all, however they sign in.
--
-- OpenID Connect already carries the screen in its login attempt; give it
-- the same room as the server's limit (MAX_SIGN_IN_RETURN in auth/mod.rs).
ALTER TABLE oidc_login_attempts
    DROP CONSTRAINT oidc_login_attempts_return_to_check,
    ADD CONSTRAINT oidc_login_attempts_return_to_check CHECK (
        return_to IS NULL OR (char_length(return_to) <= 8192 AND return_to LIKE '/%')
    );

-- WorkOS (and Google through it) carried the screen only in a cookie, which
-- a browser refuses past 4 KiB. The web app now hands it over when it starts
-- the sign-in, and the attempt keeps it. Only an app's connect screen.
ALTER TABLE workos_login_attempts
    ADD COLUMN return_to TEXT CHECK (
        return_to IS NULL
        OR (char_length(return_to) <= 8192 AND return_to LIKE '/oauth/authorize?%')
    );
