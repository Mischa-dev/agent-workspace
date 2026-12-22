-- AWD-350: what an agent is doing, seen as it happens, and questions
-- answered with a button wherever people talk to it.
--
-- 1. A request can be raised in a DM or a group, for the people in it.
-- 2. The steps of the work behind an answer, and the answer as it is
--    being written.
-- 3. What a person wants of a message sent while an agent works.

-- ---------------------------------------------------------------- 1
-- A request in a DM or group has no space. Like everything else in the
-- direct scope it is there for the conversation's members only.
ALTER TABLE requests
    ADD CONSTRAINT requests_conversation_fkey
        FOREIGN KEY (conversation_id) REFERENCES conversations (id),
    ADD CONSTRAINT requests_direct_in_conversation CHECK (
        workspace_id <> '00000000-0000-7000-8000-00000000d1ec'::uuid
        OR (conversation_id IS NOT NULL AND space_id IS NULL));

CREATE INDEX requests_by_conversation ON requests (conversation_id, created_at)
    WHERE conversation_id IS NOT NULL;

SELECT tenancy_protect_direct('requests', 'workspace_id', 'conversation_id', true);

-- Who sees a request. One raised in a DM or a group is its members' alone:
-- its raiser too, once out of the conversation, no longer reads it.
CREATE OR REPLACE FUNCTION request_visible_to(target uuid, viewer uuid) RETURNS boolean
    LANGUAGE plpgsql STABLE
    AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1 FROM requests request
        WHERE request.id = target
          AND CASE WHEN request.space_id IS NULL AND request.conversation_id IS NOT NULL
              THEN conversation_visible_to(request.conversation_id, viewer)
              ELSE (
              request.raised_by_account_id = viewer
              OR (request.space_id IS NOT NULL
                  AND EXISTS (
                      SELECT 1 FROM project_memberships membership
                      WHERE membership.project_id = request.space_id
                        AND membership.actor_id = viewer AND membership.enabled)
                  AND (request.conversation_id IS NULL
                       OR conversation_visible_to(request.conversation_id, viewer))
                  AND (request.run_id IS NULL OR run_visible_to(request.run_id, viewer)))
              OR (request.space_id IS NULL
                  AND EXISTS (
                      SELECT 1 FROM organization_memberships membership
                      WHERE membership.organization_id = request.workspace_id
                        AND membership.actor_id = viewer AND membership.enabled
                        AND (viewer = ANY(request.addressed_account_ids)
                             OR membership.role = ANY(request.addressed_role_keys)))))
              END
    )
    );
END$$;

-- Who a raised request is for. In a DM or a group: those it names.
CREATE OR REPLACE FUNCTION request_answerable_by(target uuid, viewer uuid) RETURNS boolean
    LANGUAGE plpgsql STABLE
    AS $$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1 FROM requests request
        JOIN project_memberships membership
          ON membership.project_id = request.space_id
         AND membership.actor_id = viewer AND membership.enabled
        LEFT JOIN workspace_roles custom ON custom.id = membership.role_id
        WHERE request.id = target
          AND request.status = 'open'
          AND request.raised_by_account_id <> viewer
          AND request_visible_to(request.id, viewer)
          AND (viewer = ANY(request.addressed_account_ids)
               OR (cardinality(request.addressed_role_keys) > 0
                   AND (membership.role = ANY(request.addressed_role_keys)
                        OR custom.key = ANY(request.addressed_role_keys))
                   AND role_allows(membership.role, membership.role_id, request.answer_permission))
               OR (cardinality(request.addressed_account_ids) = 0
                   AND cardinality(request.addressed_role_keys) = 0
                   AND role_allows(membership.role, membership.role_id, request.answer_permission)))
    ) OR EXISTS (
        SELECT 1 FROM requests request
        WHERE request.id = target
          AND request.space_id IS NULL AND request.conversation_id IS NOT NULL
          AND request.status = 'open'
          AND request.raised_by_account_id <> viewer
          AND viewer = ANY(request.addressed_account_ids)
          AND request_visible_to(request.id, viewer)
    )
    );
END$$;

-- ---------------------------------------------------------------- 2
-- When the work on a reply request started and ended.
ALTER TABLE reply_requests
    ADD COLUMN claimed_at TIMESTAMPTZ,
    ADD COLUMN settled_at TIMESTAMPTZ,
    -- 3: what the asker chose for a message sent while the agent worked:
    -- take it into the work now, or answer it once that is done. NULL
    -- leaves it to the agent.
    ADD COLUMN while_working TEXT CHECK (while_working IN ('steer', 'queue'));

CREATE INDEX reply_requests_by_reply ON reply_requests (reply_message_id)
    WHERE reply_message_id IS NOT NULL;

-- The steps an agent took to answer: a file read, a command run, a page
-- searched. They belong to the reply request, and are seen by whoever sees
-- its conversation.
CREATE TABLE reply_work (
    request_id UUID PRIMARY KEY REFERENCES reply_requests (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id),
    conversation_id UUID NOT NULL REFERENCES conversations (id),
    generation INTEGER NOT NULL CHECK (generation >= 0),
    -- The latest steps, oldest first: {id, title, detail?, kind?, state,
    -- at, endedAt?}.
    steps JSONB NOT NULL DEFAULT '[]'::jsonb
        CHECK (jsonb_typeof(steps) = 'array' AND jsonb_array_length(steps) <= 200
               AND octet_length(steps::text) <= 1048576),
    -- Every step there was, those no longer kept included.
    step_count INTEGER NOT NULL DEFAULT 0 CHECK (step_count >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX reply_work_workspace ON reply_work (workspace_id);
CREATE INDEX reply_work_conversation ON reply_work (conversation_id);
SELECT tenancy_protect('reply_work', 'workspace_id', 'conversation_id');

-- The answer as far as it is written, for whoever opens the conversation
-- meanwhile. It lives as long as the claim. Unlogged: it changes several
-- times a second, and the message that follows is what is kept.
CREATE UNLOGGED TABLE reply_drafts (
    request_id UUID PRIMARY KEY REFERENCES reply_requests (id) ON DELETE CASCADE,
    workspace_id UUID NOT NULL REFERENCES organizations (id),
    conversation_id UUID NOT NULL REFERENCES conversations (id),
    generation INTEGER NOT NULL CHECK (generation >= 0),
    body TEXT NOT NULL CHECK (char_length(body) <= 20000),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX reply_drafts_workspace ON reply_drafts (workspace_id);
CREATE INDEX reply_drafts_conversation ON reply_drafts (conversation_id);
SELECT tenancy_protect('reply_drafts', 'workspace_id', 'conversation_id');

-- A claim starts and ends in many places (answered, passed, given back,
-- stopped, lapsed, withdrawn); here is the one that notes when, and lets
-- the draft go with it.
CREATE FUNCTION reply_requests_claim_times() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF NEW.status = 'claimed' AND OLD.status <> 'claimed' THEN
        NEW.claimed_at := now();
        NEW.settled_at := NULL;
    ELSIF OLD.status = 'claimed' AND NEW.status <> 'claimed' THEN
        NEW.settled_at := now();
        DELETE FROM reply_drafts WHERE request_id = NEW.id;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER reply_requests_claim_times BEFORE UPDATE OF status ON reply_requests
    FOR EACH ROW EXECUTE FUNCTION reply_requests_claim_times();
