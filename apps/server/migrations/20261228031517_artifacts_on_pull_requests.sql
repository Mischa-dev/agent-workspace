-- AWD-371: an artifact can be put on a pull request on its code host, as a
-- snapshot of one design.
--
-- `artifact_pull_requests`: one row per artifact and pull request. `name` is
-- what the code host knows it by, kept so publishing again is a new version
-- of the same one after a rename here. `revision` is the design it shows,
-- `commit_sha` the commit it is tied to there, `external_number` and `url`
-- where it opens. The pull request is named by its repository and number,
-- because a space needn't have read it yet. The rows go when the artifact
-- or the repository's connection does; what is on the code host stays.

CREATE TABLE artifact_pull_requests (
    artifact_id UUID NOT NULL,
    workspace_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    space_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    repository_id UUID NOT NULL REFERENCES repositories(id) ON DELETE CASCADE,
    pull_request_number BIGINT NOT NULL CHECK (pull_request_number > 0),
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 231 AND name !~ '[[:cntrl:]]'),
    revision INTEGER NOT NULL CHECK (revision >= 1),
    commit_sha TEXT CHECK (commit_sha ~ '^[0-9a-f]{40,64}$'),
    external_number BIGINT NOT NULL CHECK (external_number > 0),
    url TEXT NOT NULL CHECK (char_length(url) BETWEEN 1 AND 2048 AND url ~ '^https://'),
    published_by_actor_id UUID NOT NULL REFERENCES actors(id),
    published_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (artifact_id, repository_id, pull_request_number),
    CONSTRAINT artifact_pull_requests_space
        FOREIGN KEY (space_id, artifact_id) REFERENCES artifacts(space_id, id)
            ON UPDATE CASCADE ON DELETE CASCADE
);
CREATE INDEX artifact_pull_requests_by_pull_request
    ON artifact_pull_requests (repository_id, pull_request_number);
SELECT tenancy_protect('artifact_pull_requests', 'workspace_id');
