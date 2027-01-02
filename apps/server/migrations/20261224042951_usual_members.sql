-- AWD-272: the accounts a workspace adds to every new project.
--
-- Someone who manages the workspace's members lists them, each with the
-- role they start with. A project made afterwards starts with them, unless
-- whoever makes it leaves them out. Projects that are already there never
-- change because of this list, and taking an account off it leaves the
-- account where it is.
CREATE TABLE usual_members (
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    account_id UUID NOT NULL REFERENCES actors (id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('member', 'viewer')),
    added_by_account_id UUID NOT NULL REFERENCES actors (id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, account_id)
);
SELECT tenancy_protect('usual_members', 'workspace_id');
