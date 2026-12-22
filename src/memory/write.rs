use sqlx::{PgConnection, Postgres, Transaction};

use super::{Memory, MemoryResult, node_path, resolve};
use crate::types::memory::MemoryEdit;

fn apply_edits(mut body: String, edits: &[MemoryEdit]) -> MemoryResult<String> {
    for (index, edit) in edits.iter().enumerate() {
        if edit.old.is_empty() {
            return Err(format!("edits[{index}].old must not be empty").into());
        }
        let Some(start) = body.find(&edit.old) else {
            return Err(format!("edits[{index}].old not found; reread the memory").into());
        };
        if edit.replace_all {
            body = body.replace(&edit.old, &edit.new);
            continue;
        }
        // Comparing first and last positions catches overlapping matches too.
        if body.rfind(&edit.old) != Some(start) {
            return Err(
                format!("edits[{index}].old matches more than once; include more context").into(),
            );
        }
        body.replace_range(start..start + edit.old.len(), &edit.new);
    }
    Ok(body)
}

async fn destination<'a>(
    db: &mut PgConnection,
    path: &'a str,
) -> MemoryResult<(Option<i64>, &'a str)> {
    match path.rsplit_once('/') {
        Some((parent, name)) => Ok((Some(resolve(db, parent).await?), name)),
        None => Ok((None, path)),
    }
}

fn write_error(error: sqlx::Error, path: &str) -> Box<dyn std::error::Error + Send + Sync> {
    if error
        .as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        return format!("Memory already exists: {path}").into();
    }
    error.into()
}

pub async fn insert_node(
    db: &mut PgConnection,
    path: &str,
    summary: Option<&str>,
    content: Option<&str>,
) -> MemoryResult<i64> {
    let (parent, name) = destination(db, path).await?;
    sqlx::query_scalar(
        "INSERT INTO memory (parent_id, name, summary, content) VALUES ($1, $2, $3, $4)
         RETURNING id",
    )
    .bind(parent)
    .bind(name)
    .bind(summary)
    .bind(content)
    .fetch_one(db)
    .await
    .map_err(|e| write_error(e, path))
}

pub fn validate_move(path: &str, target: &str) -> MemoryResult<()> {
    if target == path
        || target
            .strip_prefix(path)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return Err("Cannot move a memory onto itself or into its own subtree".into());
    }
    Ok(())
}

pub async fn relocate(db: &mut PgConnection, id: i64, target: &str) -> MemoryResult<()> {
    let (parent, name) = destination(db, target).await?;
    sqlx::query("UPDATE memory SET parent_id = $2, name = $3, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(parent)
        .bind(name)
        .execute(db)
        .await
        .map_err(|e| write_error(e, target))?;
    Ok(())
}

impl Memory {
    // Keep path resolution and changes to the tree atomic, including across
    // multiple server processes pointing at the same database.
    pub async fn begin_write(&self) -> MemoryResult<Transaction<'static, Postgres>> {
        let mut db = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await?;
        // Lock in a separate statement so path lookups see the previous writer's commit.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('byomem4ai:memory', 0))")
            .execute(&mut *db)
            .await?;
        Ok(db)
    }

    pub async fn create(
        &self,
        path: &str,
        summary: Option<String>,
        content: Option<String>,
    ) -> MemoryResult<()> {
        let path = node_path(path)?;
        let mut db = self.begin_write().await?;
        let id = insert_node(&mut db, path, summary.as_deref(), content.as_deref()).await?;
        db.commit().await?;
        self.mark_dirty([id]);
        Ok(())
    }

    // The outer Option indicates whether the field was supplied. Explicit
    // JSON null clears it; an omitted field keeps its current value.
    pub async fn update(
        &self,
        path: &str,
        summary: Option<Option<String>>,
        mut content: Option<Option<String>>,
        append: Option<String>,
        edits: Option<Vec<MemoryEdit>>,
    ) -> MemoryResult<()> {
        let path = node_path(path)?;
        let operations = [content.is_some(), append.is_some(), edits.is_some()];
        match operations.into_iter().filter(|&set| set).count() {
            0 if summary.is_none() => {
                return Err("Provide summary, content, append or edits to update".into());
            }
            0 | 1 => {}
            _ => return Err("Supply only one of content, append or edits".into()),
        }
        if append.as_deref() == Some("") {
            return Err("append must not be empty".into());
        }
        if edits.as_ref().is_some_and(Vec::is_empty) {
            return Err("edits must not be empty".into());
        }
        let mut db = self.begin_write().await?;
        if let Some(edits) = edits {
            let body = sqlx::query_scalar::<_, Option<String>>(
                "SELECT content FROM memory WHERE id = memory_id($1) AND deleted_at IS NULL FOR UPDATE",
            )
            .bind(path)
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(|| format!("Memory not found: {path}"))?
            .ok_or_else(|| format!("Memory has no body to edit: {path}"))?;
            content = Some(Some(apply_edits(body, &edits)?));
        }
        let id = sqlx::query_scalar(
            "UPDATE memory SET
                summary = CASE WHEN $2 THEN $3 ELSE summary END,
                content = CASE
                    WHEN $4 THEN $5
                    WHEN $6::text IS NULL THEN content
                    WHEN content IS NULL OR content = '' THEN $6
                    WHEN right(content, 2) = E'\\n\\n' THEN content || $6
                    WHEN right(content, 1) = E'\\n' THEN content || E'\\n' || $6
                    ELSE content || E'\\n\\n' || $6
                END,
                updated_at = now()
             WHERE id = memory_id($1) AND deleted_at IS NULL RETURNING id",
        )
        .bind(path)
        .bind(summary.is_some())
        .bind(summary.flatten())
        .bind(content.is_some())
        .bind(content.flatten())
        .bind(append)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| format!("Memory not found: {path}"))?;
        db.commit().await?;
        self.mark_dirty([id]);
        Ok(())
    }

    pub async fn move_node(&self, path: &str, target: &str) -> MemoryResult<()> {
        let path = node_path(path)?;
        let target = node_path(target)?;
        validate_move(path, target)?;
        let mut db = self.begin_write().await?;
        let id = resolve(&mut db, path).await?;
        relocate(&mut db, id, target).await?;
        // Every descendant's indexed path changes, even if its body did not.
        let ids = if self.dirty.is_some() {
            sqlx::query_scalar(
                "WITH RECURSIVE subtree(id) AS (
                    SELECT $1::bigint
                    UNION ALL
                    SELECT m.id FROM memory m JOIN subtree s ON m.parent_id = s.id
                    WHERE m.deleted_at IS NULL
                 ) SELECT id FROM subtree",
            )
            .bind(id)
            .fetch_all(&mut *db)
            .await?
        } else {
            Vec::new()
        };
        db.commit().await?;
        self.mark_dirty(ids);
        Ok(())
    }

    pub async fn delete(&self, path: &str, recursive: bool) -> MemoryResult<u64> {
        let path = node_path(path)?;
        let mut db = self.begin_write().await?;
        let id = resolve(&mut db, path).await?;
        let ids = sqlx::query_scalar(
            "WITH RECURSIVE subtree(id) AS (
                SELECT $1::bigint
                UNION ALL
                SELECT m.id FROM memory m JOIN subtree s ON m.parent_id = s.id
                WHERE m.deleted_at IS NULL
             )
             UPDATE memory SET deleted_at = now(), updated_at = now()
             WHERE id IN (SELECT id FROM subtree)
               AND ($2 OR NOT EXISTS (SELECT 1 FROM subtree WHERE id <> $1))
             RETURNING id",
        )
        .bind(id)
        .bind(recursive)
        .fetch_all(&mut *db)
        .await?;
        if ids.is_empty() {
            return Err(format!(
                "{path} has children; set recursive to true to delete the subtree"
            )
            .into());
        }
        db.commit().await?;
        let count = ids.len() as u64;
        self.mark_dirty(ids);
        Ok(count)
    }
}
