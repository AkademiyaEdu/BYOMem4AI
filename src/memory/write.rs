use sqlx::{PgConnection, Postgres, Transaction};

use super::{Memory, MemoryResult, node_path, resolve};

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

impl Memory {
    // Keep path resolution and changes to the tree atomic, including across
    // multiple server processes pointing at the same database.
    async fn begin_write(&self) -> MemoryResult<Transaction<'static, Postgres>> {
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
        let (parent, name) = destination(&mut db, path).await?;
        sqlx::query(
            "INSERT INTO memory (parent_id, name, summary, content) VALUES ($1, $2, $3, $4)",
        )
        .bind(parent)
        .bind(name)
        .bind(summary)
        .bind(content)
        .execute(&mut *db)
        .await
        .map_err(|e| write_error(e, path))?;
        db.commit().await?;
        Ok(())
    }

    // The outer Option indicates whether the field was supplied. Explicit
    // JSON null clears it; an omitted field keeps its current value.
    pub async fn update(
        &self,
        path: &str,
        summary: Option<Option<String>>,
        content: Option<Option<String>>,
    ) -> MemoryResult<()> {
        let path = node_path(path)?;
        if summary.is_none() && content.is_none() {
            return Err("Provide summary or content to update".into());
        }
        let mut db = self.begin_write().await?;
        let result = sqlx::query(
            "UPDATE memory SET summary = CASE WHEN $2 THEN $3 ELSE summary END,
                               content = CASE WHEN $4 THEN $5 ELSE content END,
                               updated_at = now()
             WHERE id = memory_id($1) AND deleted_at IS NULL",
        )
        .bind(path)
        .bind(summary.is_some())
        .bind(summary.flatten())
        .bind(content.is_some())
        .bind(content.flatten())
        .execute(&mut *db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(format!("Memory not found: {path}").into());
        }
        db.commit().await?;
        Ok(())
    }

    pub async fn move_node(&self, path: &str, target: &str) -> MemoryResult<()> {
        let path = node_path(path)?;
        let target = node_path(target)?;
        if target == path
            || target
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return Err("Cannot move a memory onto itself or into its own subtree".into());
        }
        let mut db = self.begin_write().await?;
        let id = resolve(&mut db, path).await?;
        let (parent, name) = destination(&mut db, target).await?;
        sqlx::query(
            "UPDATE memory SET parent_id = $2, name = $3, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(parent)
        .bind(name)
        .execute(&mut *db)
        .await
        .map_err(|e| write_error(e, target))?;
        db.commit().await?;
        Ok(())
    }

    pub async fn delete(&self, path: &str, recursive: bool) -> MemoryResult<u64> {
        let path = node_path(path)?;
        let mut db = self.begin_write().await?;
        let id = resolve(&mut db, path).await?;
        let result = sqlx::query(
            "WITH RECURSIVE subtree(id) AS (
                SELECT $1::bigint
                UNION ALL
                SELECT m.id FROM memory m JOIN subtree s ON m.parent_id = s.id
                WHERE m.deleted_at IS NULL
             )
             UPDATE memory SET deleted_at = now(), updated_at = now()
             WHERE id IN (SELECT id FROM subtree)
               AND ($2 OR NOT EXISTS (SELECT 1 FROM subtree WHERE id <> $1))",
        )
        .bind(id)
        .bind(recursive)
        .execute(&mut *db)
        .await?;
        if result.rows_affected() == 0 {
            return Err(format!(
                "{path} has children; set recursive to true to delete the subtree"
            )
            .into());
        }
        db.commit().await?;
        Ok(result.rows_affected())
    }
}
