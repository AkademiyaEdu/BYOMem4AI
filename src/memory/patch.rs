mod text;

use std::{fmt::Write, path::Path};

use aphrody_patch::Hunk;
use similar::TextDiff;
use sqlx::PgConnection;

use super::{Memory, MemoryResult, MissingMemory, node_path, write};

struct Change<'a> {
    id: i64,
    from: Option<&'a str>,
    to: Option<&'a str>,
    before: String,
    after: String,
}

impl Memory {
    pub async fn patch(&self, patch: &str) -> MemoryResult<String> {
        let patch = text::parse(patch)?;
        if patch.hunks.is_empty() {
            return Err("Patch contains no memory operations".into());
        }
        let mut db = self.begin_write().await?;
        let mut changes = Vec::new();
        for hunk in &patch.hunks {
            changes.push(apply(&mut db, hunk).await?);
        }
        db.commit().await?;
        self.mark_dirty(changes.iter().map(|change| change.id));

        // Diff the actual bodies after releasing the tree's write lock.
        let mut result = String::from("Success. Updated the following memories:\n");
        let mut diffs = String::new();
        for change in changes {
            match (change.from, change.to) {
                (None, Some(path)) => writeln!(result, "A {path}")?,
                (Some(path), None) => writeln!(result, "D {path}")?,
                (Some(from), Some(to)) if from != to => writeln!(result, "M {from} -> {to}")?,
                (Some(path), Some(_)) => writeln!(result, "M {path}")?,
                (None, None) => unreachable!(),
            }
            let diff = TextDiff::from_lines(&change.before, &change.after);
            write!(
                diffs,
                "{}",
                diff.unified_diff().context_radius(1).header(
                    change.from.unwrap_or("/dev/null"),
                    change.to.unwrap_or("/dev/null")
                )
            )?;
        }
        if !diffs.is_empty() {
            result.push('\n');
            result.push_str(&diffs);
        }
        Ok(result)
    }
}

fn path_str(path: &Path) -> MemoryResult<&str> {
    node_path(path.to_str().ok_or("Expected a UTF-8 memory path")?)
}

async fn existing(
    db: &mut PgConnection,
    path: &str,
    require_leaf: bool,
) -> MemoryResult<(i64, String)> {
    let (id, body, children) = sqlx::query_as::<_, (i64, Option<String>, bool)>(
        "SELECT id, content, EXISTS (
            SELECT 1 FROM memory c WHERE c.parent_id = m.id AND c.deleted_at IS NULL
         ) FROM memory m WHERE id = memory_id($1) AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(path)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| MissingMemory(path.to_owned()))?;
    if require_leaf && children {
        return Err(
            format!("{path} has children; use move_memory or delete_memory for a subtree").into(),
        );
    }
    Ok((id, body.unwrap_or_default()))
}

async fn apply<'a>(db: &mut PgConnection, hunk: &'a Hunk) -> MemoryResult<Change<'a>> {
    match hunk {
        Hunk::AddFile { path, contents } => {
            let path = path_str(path)?;
            if contents.is_empty() {
                return Err(format!("{path}: Add File requires +lines").into());
            }
            let id = write::insert_node(db, path, None, Some(contents)).await?;
            Ok(Change {
                id,
                from: None,
                to: Some(path),
                before: String::new(),
                after: contents.clone(),
            })
        }
        Hunk::DeleteFile { path } => {
            let path = path_str(path)?;
            let (id, before) = existing(db, path, true).await?;
            sqlx::query("UPDATE memory SET deleted_at = now(), updated_at = now() WHERE id = $1")
                .bind(id)
                .execute(db)
                .await?;
            Ok(Change {
                id,
                from: Some(path),
                to: None,
                before,
                after: String::new(),
            })
        }
        Hunk::UpdateFile {
            path,
            move_to,
            chunks,
        } => {
            let path = path_str(path)?;
            let target = move_to.as_deref().map(path_str).transpose()?;
            let (id, before) = existing(db, path, target.is_some()).await?;
            let after = text::update(&before, chunks).map_err(|e| format!("{path}: {e}"))?;
            if let Some(target) = target {
                write::validate_move(path, target)?;
                write::relocate(db, id, target).await?;
            }
            sqlx::query(
                "UPDATE memory SET content = NULLIF($2, ''), updated_at = now() WHERE id = $1",
            )
            .bind(id)
            .bind(&after)
            .execute(db)
            .await?;
            Ok(Change {
                id,
                from: Some(path),
                to: Some(target.unwrap_or(path)),
                before,
                after,
            })
        }
    }
}
