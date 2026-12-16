use super::{Memory, MemoryResult};

#[derive(sqlx::FromRow)]
pub struct IndexedNode {
    pub id: i64,
    pub path: String,
    pub created_at: String,
    pub summary: Option<String>,
    pub content: Option<String>,
}

impl Memory {
    pub async fn live_nodes(&self, ids: Option<&[i64]>) -> MemoryResult<Vec<IndexedNode>> {
        Ok(sqlx::query_as(
            "WITH RECURSIVE tree(id, path) AS (
                SELECT id, name FROM memory WHERE parent_id IS NULL AND deleted_at IS NULL
                UNION ALL
                SELECT m.id, t.path || '/' || m.name FROM tree t
                JOIN memory m ON m.parent_id = t.id WHERE m.deleted_at IS NULL
             )
             SELECT t.id, t.path, m.summary, m.content,
                    to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at
              FROM tree t JOIN memory m ON m.id = t.id
              WHERE $1::bigint[] IS NULL OR t.id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?)
    }
}
