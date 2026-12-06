-- AWD-251 (ruling R59): several accounts through one connected app.
--
-- A person's connected app acts as that person. The person can also bind it
-- to agents they manage; a call then names which bound account it acts as,
-- and runs with that account's own roles, narrowed by what the app was
-- given. Nothing here proves which agent is behind a call: the app holds one
-- credential and names the account itself, so the audit trail records the
-- app and the account it named.
--
-- connected_app_agents: one row per agent an app may also act as. The agent
-- is named by its connection (as an app connected as one agent names it),
-- with its account beside it for the lookups that start from the account.
-- The row lives where the agent does. Removing the row, the agent's
-- connection or the grant ends it; each call reads it afresh.
--
-- backing_credential_id is an agent credential whose secret is never issued,
-- as an app connected as one agent has (mcp_oauth_grants has the same
-- column): a call as the agent carries it, so everything that asks "is this
-- one of the agent's credentials, and may it reach this conversation" gives
-- the answer it gives the agent's own token. It is revoked with the agent's
-- other credentials when the connection is disabled, rotated or removed,
-- which ends the binding until the person adds the agent again.

CREATE TABLE connected_app_agents (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    grant_id UUID NOT NULL REFERENCES mcp_oauth_grants(id) ON DELETE CASCADE,
    agent_connection_id UUID NOT NULL
        REFERENCES external_agent_connections(id) ON DELETE CASCADE,
    account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    backing_credential_id UUID NOT NULL
        REFERENCES account_credentials(id) ON DELETE CASCADE,
    bound_by_account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (grant_id, agent_connection_id),
    UNIQUE (grant_id, account_id)
);

CREATE INDEX connected_app_agents_by_agent ON connected_app_agents (agent_connection_id);
CREATE INDEX connected_app_agents_by_credential
    ON connected_app_agents (backing_credential_id);

SELECT tenancy_protect('connected_app_agents', 'workspace_id');
