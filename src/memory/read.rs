use std::collections::HashMap;

use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::FromRow;

use super::{Memory, MemoryResult, node_path, resolve};

#[derive(Serialize, JsonSchema)]
pub struct Memories {
    memories: Vec<Body>,
}

#[derive(Serialize, JsonSchema)]
struct Body {
    path: String,
    #[schemars(schema_with = "super::nullable_string")]
    content: Option<String>,
}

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
        if paths.is_empty() {
            return Err("Provide at least one memory path".into());
        }
        let paths = paths
            .iter()
            .map(|p| node_path(p))
            .collect::<Result<Vec<_>, _>>()?;
        let rows = sqlx::query_as::<_, (String, Option<i64>, Option<String>)>(
            "SELECT p.path, m.id, m.content
             FROM unnest($1::text[]) WITH ORDINALITY AS p(path, position)
             LEFT JOIN memory m ON m.id = memory_id(p.path)
             ORDER BY p.position",
        )
        .bind(paths)
        .fetch_all(&self.pool)
        .await?;

        let mut memories = Vec::with_capacity(rows.len());
        for (path, id, content) in rows {
            if id.is_none() {
                return Err(format!("Memory not found: {path}").into());
            }
            memories.push(Body { path, content });
        }
        Ok(Memories { memories })
    }

    pub async fn list(&self, path: &str, depth: i32) -> MemoryResult<Value> {
        if depth < 1 {
            return Err("depth must be positive".into());
        }
        let mut db = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await?;
        let root = match path {
            "/" => None,
            _ => Some(resolve(&mut db, node_path(path)?).await?),
        };
        let entries = sqlx::query_as::<_, Entry>(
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
        .fetch_all(&mut *db)
        .await?;
        db.commit().await?;
        Ok(directory(root, entries))
    }
}

// Children arrive before their parents. At the depth boundary a branch still
// gets brackets, even though none of its children are included in this result.
fn directory(root: Option<i64>, entries: Vec<Entry>) -> Value {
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
    Value::Object(children.remove(&root).unwrap_or_default())
}
