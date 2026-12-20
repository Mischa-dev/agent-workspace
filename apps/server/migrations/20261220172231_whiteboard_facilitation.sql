-- AWD-340, part two: facilitation on a whiteboard.
--
-- 1. A voting session. Everyone who may comment on the board gets a few
--    votes to put on its elements, at most one on each. While it is open a
--    person is shown their own votes and how many people have voted, and
--    nobody else's; once it has ended the board's readers see the votes
--    each element got, and never who gave them. One session is open on a
--    board at a time; ended ones are kept.
-- 2. A timer, one a board, stored as the moment it ends: every open board
--    counts down to the same instant and nothing on the server ticks.

CREATE TABLE whiteboard_votings (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    whiteboard_id UUID NOT NULL REFERENCES whiteboards(id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK (
        char_length(title) BETWEEN 1 AND 120 AND title !~ '[[:cntrl:]]'
    ),
    votes_each INTEGER NOT NULL CHECK (votes_each BETWEEN 1 AND 20),
    started_by_actor_id UUID NOT NULL REFERENCES actors(id),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ended_at TIMESTAMPTZ,
    ended_by_actor_id UUID REFERENCES actors(id),
    CHECK ((ended_at IS NULL) = (ended_by_actor_id IS NULL))
);

CREATE UNIQUE INDEX whiteboard_votings_open
    ON whiteboard_votings (whiteboard_id) WHERE ended_at IS NULL;
CREATE INDEX whiteboard_votings_latest
    ON whiteboard_votings (whiteboard_id, started_at DESC);

CREATE TABLE whiteboard_votes (
    voting_id UUID NOT NULL REFERENCES whiteboard_votings(id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    voter_actor_id UUID NOT NULL REFERENCES actors(id),
    element_id TEXT NOT NULL CHECK (element_id ~ '^[A-Za-z0-9_-]{1,100}$'),
    cast_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (voting_id, voter_actor_id, element_id)
);

CREATE TABLE whiteboard_timers (
    whiteboard_id UUID PRIMARY KEY REFERENCES whiteboards(id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations(id),
    seconds INTEGER NOT NULL CHECK (seconds BETWEEN 1 AND 14400),
    ends_at TIMESTAMPTZ NOT NULL,
    started_by_actor_id UUID NOT NULL REFERENCES actors(id),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Set when someone stops it before it runs out.
    stopped_at TIMESTAMPTZ
);

SELECT tenancy_protect('whiteboard_votings', 'workspace_id');
SELECT tenancy_protect('whiteboard_votes', 'workspace_id');
SELECT tenancy_protect('whiteboard_timers', 'workspace_id');
