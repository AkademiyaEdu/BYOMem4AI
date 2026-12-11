CREATE TABLE memory (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    parent_id BIGINT REFERENCES memory(id),
    name TEXT NOT NULL,
    summary TEXT,
    content TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at TIMESTAMPTZ
);

-- Root nodes share a NULL parent. Deleted names can be reused.
CREATE UNIQUE INDEX memory_live_name ON memory (parent_id, name)
    NULLS NOT DISTINCT WHERE deleted_at IS NULL;

-- Resolve a slash-separated path without loading any Markdown bodies.
CREATE FUNCTION memory_id(path TEXT) RETURNS BIGINT
LANGUAGE SQL STABLE STRICT AS $$
    WITH RECURSIVE walk(id, depth, parts) AS (
        SELECT id, 1, string_to_array(path, '/')
        FROM memory
        WHERE parent_id IS NULL AND name = split_part(path, '/', 1)
          AND deleted_at IS NULL
        UNION ALL
        SELECT m.id, w.depth + 1, w.parts
        FROM walk w JOIN memory m ON m.parent_id = w.id
        WHERE m.name = w.parts[w.depth + 1] AND m.deleted_at IS NULL
    )
    SELECT id FROM walk WHERE depth = cardinality(parts)
$$;
