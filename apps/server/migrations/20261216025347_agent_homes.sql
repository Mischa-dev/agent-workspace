-- Agent homes in Messages: an agent pinned by a person opens as its own
-- place (its chat, side chats, Activity and the views it declares).
--
-- agent_home_pins: which agents a person keeps pinned in a workspace, in
-- their order. Only that person reads or changes their own pins.
-- agent_home_views: the views an agent declares for its home in a
-- workspace, set by the agent or by whoever manages it. Each view is a
-- link to something in the workspace or a panel of a connected module;
-- the reader's own access decides what it shows.

CREATE TABLE agent_home_pins (
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    account_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    agent_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0 CHECK (position BETWEEN 0 AND 999),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, account_id, agent_id),
    CHECK (account_id <> agent_id)
);

CREATE INDEX agent_home_pins_by_agent ON agent_home_pins (agent_id);
SELECT tenancy_protect('agent_home_pins', 'workspace_id');

CREATE TABLE agent_home_views (
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    agent_id UUID NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    views JSONB NOT NULL DEFAULT '[]'::jsonb CHECK (
        jsonb_typeof(views) = 'array'
        AND jsonb_array_length(views) <= 20
        AND octet_length(views::text) <= 16384
    ),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0),
    updated_by_account_id UUID REFERENCES actors(id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, agent_id)
);

CREATE INDEX agent_home_views_by_agent ON agent_home_views (agent_id);
SELECT tenancy_protect('agent_home_views', 'workspace_id');

-- Off until someone turns it on in Settings, Features: a switch that was
-- never set counts as on, so every workspace there is gets one set to off.
-- New workspaces start from a shape, and the shapes leave it off.
INSERT INTO module_installs (id, workspace_id, module_key, state)
SELECT gen_random_uuid(), workspace.id, 'agent_home', 'off'
FROM organizations workspace
ON CONFLICT DO NOTHING;
