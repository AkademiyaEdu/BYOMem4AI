use sqlx::{PgConnection, Postgres, Transaction};

use super::{Memory, MemoryResult, node_path, resolve};
use crate::types::memory::{EditMemoryArgs, MemoryEdit, WriteMemoryArgs};

pub fn diff(from: Option<&str>, to: Option<&str>, before: &str, after: &str) -> String {
    similar::udiff::unified_diff(
        similar::Algorithm::Myers,
        before,
        after,
        1,
        Some((from.unwrap_or("/dev/null"), to.unwrap_or("/dev/null"))),
    )
}

fn apply_edits(mut body: String, edits: &[MemoryEdit]) -> MemoryResult<String> {
    for (index, edit) in edits.iter().enumerate() {
        let old = &edit.old_string;
        if old.is_empty() {
            return Err(format!("edits[{index}].old_string must not be empty").into());
        }
        let Some(start) = body.find(old) else {
            return Err(format!("edits[{index}].old_string not found; reread the memory").into());
        };
        if edit.replace_all {
            body = body.replace(old, &edit.new_string);
            continue;
        }
        // Comparing first and last positions catches overlapping matches too.
        if body.rfind(old) != Some(start) {
            return Err(format!(
                "edits[{index}].old_string matches more than once; include more context"
            )
            .into());
        }
        body.replace_range(start..start + old.len(), &edit.new_string);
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

    pub async fn write(&self, args: WriteMemoryArgs) -> MemoryResult<String> {
        if args.content.is_some() && args.append.is_some() {
            return Err("Supply only one of content or append".into());
        }
        if args.append.as_deref() == Some("") {
            return Err("append must not be empty".into());
        }
        self.save(&args.path, args.summary, |_, before| {
            if let Some(append) = args.append {
                let mut body = before.unwrap_or_default().to_owned();
                if !body.is_empty() && !body.ends_with("\n\n") {
                    if !body.ends_with('\n') {
                        body.push('\n');
                    }
                    body.push('\n');
                }
                body.push_str(&append);
                return Ok(Some(body));
            }
            Ok(args.content.unwrap_or_else(|| before.map(str::to_owned)))
        })
        .await
    }

    pub async fn edit(&self, args: EditMemoryArgs) -> MemoryResult<String> {
        if args.edits.is_empty() {
            return Err("edits must not be empty".into());
        }
        self.save(&args.path, args.summary, |exists, before| {
            if !exists {
                return Err(super::MissingMemory(args.path.clone()).into());
            }
            let body =
                before.ok_or_else(|| format!("Memory has no body to edit: {}", args.path))?;
            apply_edits(body.to_owned(), &args.edits).map(Some)
        })
        .await
    }

    // The outer Option indicates whether the field was supplied. Explicit
    // JSON null clears it; an omitted field keeps its current value.
    async fn save(
        &self,
        path: &str,
        summary: Option<Option<String>>,
        update: impl FnOnce(bool, Option<&str>) -> MemoryResult<Option<String>>,
    ) -> MemoryResult<String> {
        let path = node_path(path)?;
        let mut db = self.begin_write().await?;
        let row = sqlx::query_as::<_, (i64, Option<String>, Option<String>)>(
            "SELECT id, summary, content FROM memory WHERE id = memory_id($1) AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(path)
        .fetch_optional(&mut *db)
        .await?;
        let (id, old_summary, before) = match row {
            Some((id, summary, content)) => (Some(id), summary, content),
            None => (None, None, None),
        };
        let after = update(id.is_some(), before.as_deref())?;
        let summary = summary.as_ref().unwrap_or(&old_summary);
        let from = id.map(|_| path);
        let id = if let Some(id) = id {
            if *summary == old_summary && before == after {
                return Ok(format!("Unchanged {path}"));
            }
            sqlx::query(
                "UPDATE memory SET summary = $2, content = $3, updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(summary)
            .bind(&after)
            .execute(&mut *db)
            .await?;
            id
        } else {
            insert_node(&mut db, path, summary.as_deref(), after.as_deref()).await?
        };
        db.commit().await?;
        self.mark_dirty([id]);
        let status = if from.is_some() { "M" } else { "A" };
        let mut result = format!("{status} {path}\n");
        if *summary != old_summary {
            let label = format!("{path} (summary)");
            result.push_str(&diff(
                from.map(|_| label.as_str()),
                Some(&label),
                old_summary.as_deref().unwrap_or_default(),
                summary.as_deref().unwrap_or_default(),
            ));
        }
        if before != after {
            result.push_str(&diff(
                from,
                Some(path),
                before.as_deref().unwrap_or_default(),
                after.as_deref().unwrap_or_default(),
            ));
        }
        Ok(result)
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
