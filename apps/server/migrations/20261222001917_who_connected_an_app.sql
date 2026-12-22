-- AWD-351: an app someone connects works as an agent of its own unless they
-- choose otherwise, and they can change that later. So a connection keeps who
-- approved it beside who it acts as.
--
-- For an app that acts as a person, that person approved it. For one that
-- acts as an agent nobody wrote it down until now: it stays empty, and such
-- an app goes on being listed for whoever manages the agent.

ALTER TABLE mcp_oauth_authorization_codes
    ADD COLUMN approved_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL;

ALTER TABLE mcp_oauth_grants
    ADD COLUMN approved_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL;

UPDATE mcp_oauth_grants SET approved_by_account_id = actor_id
WHERE external_agent_connection_id IS NULL;

CREATE INDEX mcp_oauth_codes_approved_by
    ON mcp_oauth_authorization_codes (approved_by_account_id)
    WHERE approved_by_account_id IS NOT NULL;
CREATE INDEX mcp_oauth_grants_approved_by ON mcp_oauth_grants (approved_by_account_id)
    WHERE approved_by_account_id IS NOT NULL;
