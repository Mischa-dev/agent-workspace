-- AWD-301: what is wrong with the server itself, told in the app instead of
-- only in its log (src/server_problems).
--
-- One row is one stretch of one problem, from when it was first seen to when
-- it cleared. `key` says what kind (a job failing, a backup that didn't
-- run), `subject` which one (the job's kind). At most one stretch of the
-- same problem is open at a time.
CREATE TABLE server_problems (
    id UUID PRIMARY KEY,
    key TEXT NOT NULL CHECK (key ~ '^[a-z][a-z0-9_]{0,63}$'),
    subject TEXT NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 200),
    -- The server's own words about it: job kinds, counts and error
    -- categories, for the operator. Never anyone's content.
    detail TEXT NOT NULL CHECK (char_length(detail) BETWEEN 1 AND 1000),
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    cleared_at TIMESTAMPTZ,
    -- An operator said not to be told about this stretch of it.
    hidden_at TIMESTAMPTZ,
    hidden_by_account_id UUID REFERENCES actors(id),
    -- The account asked to look first, who asked it (they get its answer),
    -- and the message that asked.
    -- No foreign key: the message belongs to a DM and may be removed.
    asked_account_id UUID REFERENCES actors(id),
    asked_by_account_id UUID REFERENCES actors(id),
    asked_at TIMESTAMPTZ,
    asked_message_id UUID,
    answered_at TIMESTAMPTZ,
    -- When the operators were told.
    told_at TIMESTAMPTZ,
    CHECK (last_seen_at >= first_seen_at),
    CHECK (hidden_by_account_id IS NULL OR hidden_at IS NOT NULL)
);

CREATE UNIQUE INDEX server_problems_open ON server_problems (key, subject)
    WHERE cleared_at IS NULL;
CREATE INDEX server_problems_cleared ON server_problems (cleared_at)
    WHERE cleared_at IS NOT NULL;

-- Who looks at a new problem before the operators are told: one row, or
-- none when nobody does. It is asked by whoever set it, in their DM.
CREATE TABLE server_first_look (
    only_row BOOLEAN PRIMARY KEY DEFAULT true CHECK (only_row),
    account_id UUID REFERENCES actors(id),
    set_by_account_id UUID REFERENCES actors(id),
    set_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
