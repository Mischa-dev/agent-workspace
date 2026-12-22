-- AWD-353 A project's status says how old it is, and someone, usually an
-- agent, can offer the next update for a person to post.

-- When the health was last said: an update, or a change to it by hand.
-- Changing the target date or the lead doesn't make it newer.
ALTER TABLE space_statuses ADD COLUMN health_at TIMESTAMPTZ;
UPDATE space_statuses SET health_at = COALESCE(latest_update_at, updated_at)
WHERE health IS NOT NULL;

-- An update written for someone else to post, change or turn down. A space
-- has one open at a time: a newer one takes its place.
CREATE TABLE space_update_offers (
    id UUID PRIMARY KEY,
    space_id UUID NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    health TEXT NOT NULL CHECK (health IN ('on_track', 'at_risk', 'off_track')),
    body TEXT NOT NULL CHECK (char_length(body) BETWEEN 1 AND 20000),
    offered_by_account_id UUID NOT NULL REFERENCES actors (id),
    offered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- posted, declined or replaced; NULL while it is open.
    outcome TEXT CHECK (outcome IN ('posted', 'declined', 'replaced')),
    settled_at TIMESTAMPTZ,
    settled_by_account_id UUID REFERENCES actors (id),
    CHECK ((outcome IS NULL) = (settled_at IS NULL)),
    CHECK ((outcome IS NULL) = (settled_by_account_id IS NULL))
);
CREATE UNIQUE INDEX space_update_offers_open ON space_update_offers (space_id)
    WHERE outcome IS NULL;
CREATE INDEX space_update_offers_space ON space_update_offers (space_id, offered_at DESC);
CREATE INDEX space_update_offers_workspace ON space_update_offers (workspace_id);
SELECT tenancy_protect('space_update_offers', 'workspace_id');

-- Standing jobs are listed for a whole workspace.
CREATE INDEX automation_rules_schedules ON automation_rules (organization_id)
    WHERE trigger_kind = 'schedule';
