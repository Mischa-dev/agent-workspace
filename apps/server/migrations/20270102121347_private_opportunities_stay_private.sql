-- A private opportunity is read by the people in it alone, also where a
-- workspace's review guard holds a change to one, and in what delivery
-- sends.

-- A request kept to who raised it and the accounts it names, such as the
-- review of a private opportunity. The rest of its space never sees it.
ALTER TABLE requests
    ADD COLUMN only_addressed BOOLEAN NOT NULL DEFAULT false,
    ADD CONSTRAINT requests_only_addressed_names_someone CHECK (
        NOT only_addressed
        OR (space_id IS NOT NULL AND cardinality(addressed_account_ids) > 0));

-- Who sees a request. One raised in a DM or a group is its members' alone:
-- its raiser too, once out of the conversation, no longer reads it. One
-- kept to those it names is read by them and its raiser, while they are in
-- its space.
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
              WHEN request.only_addressed
              THEN (request.raised_by_account_id = viewer
                    OR viewer = ANY(request.addressed_account_ids))
                  AND EXISTS (
                      SELECT 1 FROM project_memberships membership
                      WHERE membership.project_id = request.space_id
                        AND membership.actor_id = viewer AND membership.enabled)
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

-- Delivery hears about opportunities as their list shows them: to who sees
-- the space's tasks, and a private one to its own people.
CREATE OR REPLACE FUNCTION delivery_thing_visible(thing UUID, recipient UUID)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT CASE
        WHEN EXISTS (SELECT 1 FROM conversations c WHERE c.id = thing)
            THEN conversation_visible_to(thing, recipient)
        WHEN EXISTS (SELECT 1 FROM requests r WHERE r.id = thing)
            THEN request_visible_to(thing, recipient)
        WHEN EXISTS (SELECT 1 FROM runs r WHERE r.id = thing)
            THEN run_visible_to(thing, recipient)
        WHEN EXISTS (SELECT 1 FROM whiteboards w WHERE w.id = thing)
            THEN whiteboard_visible_to(thing, recipient)
        WHEN EXISTS (SELECT 1 FROM work_items w WHERE w.id = thing)
            THEN subject_visible_to('task', thing, recipient)
        WHEN EXISTS (SELECT 1 FROM project_pages p WHERE p.id = thing)
            THEN page_visible_to(thing, recipient)
        WHEN EXISTS (SELECT 1 FROM sheets s WHERE s.id = thing)
            THEN subject_visible_to('sheet', thing, recipient)
        WHEN EXISTS (SELECT 1 FROM collection_records r WHERE r.id = thing)
            THEN subject_visible_to('record', thing, recipient)
        WHEN EXISTS (SELECT 1 FROM opportunities o WHERE o.id = thing)
            THEN EXISTS (
                SELECT 1 FROM opportunities o
                WHERE o.id = thing AND subject_sees_tasks(recipient, o.space_id)
                  AND opportunity_open_to(o, recipient))
        ELSE doc_open_to(thing, recipient)
    END
$$;
