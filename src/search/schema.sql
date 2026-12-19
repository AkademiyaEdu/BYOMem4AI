-- Only initialized when search is enabled. The DBA installs the vector extension.
-- Keep common 1024/1536-dimensional vectors inline for cosine scans. Larger
-- vectors can still use TOAST, unlike a column with STORAGE PLAIN.
CREATE TABLE IF NOT EXISTS search_embedding (
    hash text PRIMARY KEY,
    embedding vector NOT NULL
) WITH (toast_tuple_target = 8000);

CREATE TABLE IF NOT EXISTS search_chunk (
    kind text NOT NULL,
    source text NOT NULL,
    document text NOT NULL,
    ordinal integer NOT NULL,
    location jsonb NOT NULL,
    preview text NOT NULL,
    hash text NOT NULL REFERENCES search_embedding(hash),
    PRIMARY KEY (kind, source, document, ordinal)
);

-- Forks copy turns under new document IDs. Keep each copy addressable for
-- incremental updates, but group them together when serving search results.
ALTER TABLE search_chunk
    ADD COLUMN IF NOT EXISTS turn_key text,
    ADD COLUMN IF NOT EXISTS forked_at bigint;

CREATE INDEX IF NOT EXISTS search_chunk_hash ON search_chunk (hash);

CREATE INDEX IF NOT EXISTS search_chunk_session
    ON search_chunk (source, (location->>'session_id')) WHERE kind = 'conversation';

CREATE INDEX IF NOT EXISTS search_chunk_time
    ON search_chunk (kind, (location->>'time') COLLATE "C", source, document);
