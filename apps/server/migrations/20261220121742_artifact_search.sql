-- Artifacts are found in search by their title and summary (AWD-340).
ALTER TABLE artifacts
    ADD COLUMN search_vector TSVECTOR GENERATED ALWAYS AS (
        setweight(to_tsvector('simple', title), 'A')
        || setweight(to_tsvector('simple', coalesce(summary, '')), 'B')
    ) STORED;
CREATE INDEX artifacts_search ON artifacts USING GIN (search_vector);
