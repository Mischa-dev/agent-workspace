-- Agent home, Machine view: what an agent reports about the machine it runs
-- on. One row per agent and machine name in a workspace, holding the latest
-- report only (it is replaced, never appended): resources, what runs there,
-- recent changes and problems, in the machine-report format the agent sends.
-- Read by the agent itself and the people who manage it (machine_list).
CREATE TABLE agent_machines (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100 AND name !~ '[[:cntrl:]]'),
    report JSONB NOT NULL CHECK (jsonb_typeof(report) = 'object' AND pg_column_size(report) <= 262144),
    reported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX agent_machines_one ON agent_machines (workspace_id, account_id, lower(name));
SELECT tenancy_protect('agent_machines', 'workspace_id');
