-- AWD-351: a computer someone linked runs the agents installed on it.
--
-- * host_agents.hears: how the host hears its agent's work. 'starts' is what
--   every host did until now: Workspace hands it a run. 'requests' is a
--   linked computer: the agent signs in as itself, hears the messages that
--   ask it and answers them, so nothing is started for it.
-- * host_agents.credential_id: the sign-in the host was given for the agent,
--   revoked when the agent is taken off it. The agent's other sign-ins are
--   left alone. NULL while the host has asked for none, and for an agent
--   that was already signed in there.

ALTER TABLE host_agents
    ADD COLUMN hears TEXT NOT NULL DEFAULT 'starts' CHECK (hears IN ('starts', 'requests')),
    ADD COLUMN credential_id UUID REFERENCES account_credentials(id) ON DELETE SET NULL;

CREATE INDEX host_agents_credential ON host_agents (credential_id)
    WHERE credential_id IS NOT NULL;
