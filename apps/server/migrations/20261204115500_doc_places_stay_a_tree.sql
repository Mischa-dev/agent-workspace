-- AWD-243: where docs sit stays a tree, whoever writes the row.
--
-- The Docs rule is read two ways: `doc_open_to` walks up from one thing,
-- and `doc_hidden` (which the row rules use) walks down from the top. On a
-- tree they agree. On a loop they don't: walking up meets a restricted
-- place and answers from who is named there, while walking down never
-- reaches the loop at all and hides everything on it. The same happens
-- below the depth both stop at. The visibility oracle found this by
-- writing rows the app's own moves refuse (they take the tree's lock and
-- check first). Nobody saw more than they were named for, but the two
-- rules are meant to be one rule, so the rows themselves now refuse the
-- states where they aren't:
--
-- * a place never sits under itself, however far up; and
-- * a chain of places is at most 32 long, top to bottom. The app's own
--   limits (folders eight deep, pages ten deep inside one) stay well under
--   that, and both rules read 64.
--
-- A write that changes neither the thing nor its parent is let through
-- without a look, so restricting a thing or moving a page to another space
-- costs nothing.

CREATE FUNCTION doc_place_stays_in_a_tree() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    above UUID := NEW.parent_id;
    -- Places from the top down to this one, counting this one.
    down_to_here INT := 1;
    below INT;
BEGIN
    IF TG_OP = 'UPDATE'
       AND NEW.thing_id = OLD.thing_id
       AND NEW.parent_id IS NOT DISTINCT FROM OLD.parent_id THEN
        RETURN NEW;
    END IF;
    WHILE above IS NOT NULL LOOP
        IF above = NEW.thing_id THEN
            RAISE EXCEPTION 'a doc can''t sit inside itself or anything it holds'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'doc_places_tree';
        END IF;
        down_to_here := down_to_here + 1;
        IF down_to_here > 32 THEN
            RAISE EXCEPTION 'docs sit at most 32 deep'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'doc_places_depth';
        END IF;
        -- A parent with no place of its own is the top: no row, NULL.
        above := (SELECT place.parent_id FROM doc_places place WHERE place.thing_id = above);
    END LOOP;
    -- What already sits under this thing comes along. Nothing under it can
    -- loop (each of those rows passed this check), and the walk stops at
    -- the limit either way.
    WITH RECURSIVE under(thing_id, depth) AS (
        SELECT NEW.thing_id, 0
        UNION ALL
        SELECT place.thing_id, under.depth + 1
        FROM under JOIN doc_places place ON place.parent_id = under.thing_id
        WHERE under.depth < 32
    )
    SELECT max(depth) INTO below FROM under;
    IF down_to_here + below > 32 THEN
        RAISE EXCEPTION 'docs sit at most 32 deep'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'doc_places_depth';
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER doc_place_stays_in_a_tree
    BEFORE INSERT OR UPDATE OF thing_id, parent_id ON doc_places
    FOR EACH ROW EXECUTE FUNCTION doc_place_stays_in_a_tree();
