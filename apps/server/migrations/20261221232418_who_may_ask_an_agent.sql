-- AWD-351: "Who can ask" can name exactly who.
--
-- * actors.who_can_ask gains `chosen`: only the accounts in account_askers,
--   with its owner and managers as always.
-- * account_askers: the people and agents chosen for an account. Accounts
--   are server-wide, so this is too, as account_managers is; it is read and
--   changed by who manages the account.

ALTER TABLE actors DROP CONSTRAINT actors_who_can_ask_check;
ALTER TABLE actors ADD CONSTRAINT actors_who_can_ask_check
    CHECK (who_can_ask IN ('anyone', 'people', 'chosen', 'owner'));

CREATE TABLE account_askers (
    account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    asker_account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    added_by UUID REFERENCES actors(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, asker_account_id)
);

CREATE INDEX account_askers_asker ON account_askers (asker_account_id);
CREATE INDEX account_askers_added_by ON account_askers (added_by) WHERE added_by IS NOT NULL;
