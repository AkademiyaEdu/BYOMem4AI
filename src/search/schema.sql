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

CREATE INDEX IF NOT EXISTS search_chunk_hash ON search_chunk (hash);

CREATE TEMP TABLE stage (LIKE search_chunk, input text NOT NULL);
