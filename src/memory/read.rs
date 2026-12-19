use std::collections::HashMap;

use serde_json::{Map, Value};
use sqlx::{FromRow, PgConnection};

use super::{Memory, MemoryResult, MissingMemory, node_path, resolve};
use crate::types::memory::{Body, Catalog, CatalogQuery, Catalogs, Memories};

#[derive(FromRow)]
struct Entry {
    id: i64,
    parent_id: Option<i64>,
    name: String,
    summary: Option<String>,
    no_content: bool,
    has_children: bool,
}

impl Memory {
    pub async fn read(&self, paths: &[String]) -> MemoryResult<Memories> {
        self.read_inner(paths, false).await
    }

    pub async fn read_available(&self, paths: &[String]) -> MemoryResult<Memories> {
        self.read_inner(paths, true).await
    }

    async fn read_inner(&self, paths: &[String], skip_missing: bool) -> MemoryResult<Memories> {
        if paths.is_empty() {
            return Err("Provide at least one memory path".into());
        }
        let paths = paths
            .iter()
            .map(|p| node_path(p))
            .collect::<Result<Vec<_>, _>>()?;
        let rows = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<String>)>(
            "SELECT p.path, m.content,
                    to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
                    to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
             FROM unnest($1::text[]) WITH ORDINALITY AS p(path, position)
             LEFT JOIN memory m ON m.id = memory_id(p.path)
             ORDER BY p.position",
        )
        .bind(paths)
        .fetch_all(&self.pool)
        .await?;

        let mut memories = Vec::with_capacity(rows.len());
        for (path, content, created_at, updated_at) in rows {
            let (Some(created_at), Some(updated_at)) = (created_at, updated_at) else {
                if skip_missing {
                    eprintln!("Warning: skipping missing memory node {path:?}");
                    continue;
                }
                return Err(MissingMemory(path).into());
            };
            memories.push(Body {
                path,
                content,
                created_at,
                updated_at,
            });
        }
        Ok(Memories { memories })
    }

    pub async fn list(&self, queries: &[CatalogQuery]) -> MemoryResult<Catalogs> {
        if queries.is_empty() {
            return Err("Provide at least one catalog query".into());
        }
        if queries.iter().any(|q| q.depth < 1) {
            return Err("depth must be positive".into());
        }
        let mut db = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await?;
        let mut catalogs = Vec::with_capacity(queries.len());
        for query in queries {
            let (path, root) = match query.path.as_str() {
                "/" => ("/", None),
                path => {
                    let path = node_path(path)?;
                    (path, Some(resolve(&mut db, path).await?))
                }
            };
            let entries = load_entries(&mut db, root, query.depth).await?;
            catalogs.push(Catalog {
                path: path.to_owned(),
                catalog: directory(root, entries),
            });
        }
        db.commit().await?;
        Ok(Catalogs { catalogs })
    }
}

async fn load_entries(
    db: &mut PgConnection,
    root: Option<i64>,
    depth: i32,
) -> MemoryResult<Vec<Entry>> {
    Ok(sqlx::query_as::<_, Entry>(
        "WITH RECURSIVE tree(id, depth) AS (
            SELECT id, 1 FROM memory
            WHERE parent_id IS NOT DISTINCT FROM $1 AND deleted_at IS NULL
            UNION ALL
            SELECT m.id, t.depth + 1 FROM tree t
            JOIN memory m ON m.parent_id = t.id
            WHERE t.depth < $2 AND m.deleted_at IS NULL
         )
         SELECT m.id, m.parent_id, m.name, m.summary, m.content IS NULL AS no_content,
                EXISTS (SELECT 1 FROM memory c
                        WHERE c.parent_id = m.id AND c.deleted_at IS NULL) AS has_children
         FROM tree t JOIN memory m ON m.id = t.id
         ORDER BY t.depth DESC, m.name",
    )
    .bind(root)
    .bind(depth)
    .fetch_all(db)
    .await?)
}

// Children arrive before their parents. At the depth boundary a branch still
// gets brackets, even though none of its children are included in this result.
fn directory(root: Option<i64>, entries: Vec<Entry>) -> Map<String, Value> {
    let mut children: HashMap<Option<i64>, Map<String, Value>> = HashMap::new();
    for entry in entries {
        let name = if entry.has_children {
            format!("[{}]", entry.name)
        } else {
            entry.name
        };
        let mut fields = children.remove(&Some(entry.id)).unwrap_or_default();
        if entry.no_content {
            fields.insert("__no_content__".into(), Value::Bool(true));
        }
        let value = if fields.is_empty() {
            Value::from(entry.summary)
        } else {
            if let Some(summary) = entry.summary {
                fields.insert("__summary__".into(), Value::String(summary));
            }
            Value::Object(fields)
        };
        children
            .entry(entry.parent_id)
            .or_default()
            .insert(name, value);
    }
    children.remove(&root).unwrap_or_default()
}
