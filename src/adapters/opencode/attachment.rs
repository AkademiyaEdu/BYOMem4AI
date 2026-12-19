use std::{collections::HashMap, path::PathBuf};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, query_as, query_scalar, types::Json};

use super::{OpenCode, ReadResult};
use crate::types::conversation::{Attachment, Content, Message};

#[derive(sqlx::FromRow)]
struct FileInfo {
    message_id: String,
    ordinal: i64,
    name: Option<String>,
    mime: String,
    size: Option<i64>,
    uri: Option<String>,
}

#[derive(Deserialize)]
struct StoredFile {
    mime: String,
    data: Option<String>,
    uri: Option<String>,
}

struct Blob {
    size: u64,
    path: Option<PathBuf>,
}

impl OpenCode {
    // Only enrich the requested page or turn. Indexing never loads attachment data.
    pub async fn append_attachments(
        &self,
        db: &mut SqliteConnection,
        session_id: &str,
        messages: &mut [Message],
    ) -> ReadResult<()> {
        let mut users: HashMap<_, _> = messages
            .iter_mut()
            .filter(|m| m.role == "user")
            .map(|m| (m.id.as_str(), &mut m.contents))
            .collect();
        if users.is_empty() {
            return Ok(());
        }
        // Count unpadded base64 characters in SQLite instead of copying files into Rust.
        let files = query_as::<_, FileInfo>(
            "SELECT m.id AS message_id, f.key AS ordinal,
                    json_extract(f.value, '$.name') AS name,
                    json_extract(f.value, '$.mime') AS mime,
                    length(rtrim(json_extract(f.value, '$.data'), '=')) * 3 / 4 AS size,
                    json_extract(f.value, '$.uri') AS uri
             FROM session_message m, json_each(m.data, '$.files') f
             WHERE m.session_id = $1 AND m.type = 'user' AND f.type = 'object'
               AND m.id IN (SELECT value FROM json_each($2))
             ORDER BY f.key",
        )
        .bind(session_id)
        .bind(Json(users.keys().collect::<Vec<_>>()))
        .fetch_all(&mut *db)
        .await?;
        for file in files {
            let size = match (file.size, file.uri.as_deref().and_then(media_hash)) {
                (Some(size), _) => Some(size.try_into()?),
                (_, Some(hash)) => self.find_blob(db, hash).await?.map(|blob| blob.size),
                _ => None,
            };
            if let Some(contents) = users.get_mut(file.message_id.as_str()) {
                contents.push(Content::Attachment {
                    index: file.ordinal.try_into()?,
                    name: file.name,
                    mime: file.mime,
                    size,
                    unavailable: size.is_none(),
                });
            }
        }
        Ok(())
    }

    pub async fn read_attachment(
        &self,
        session_id: &str,
        message_id: &str,
        index: u32,
    ) -> ReadResult<Attachment> {
        let mut db = self.begin_read().await?;
        let Json(file) = query_scalar::<_, Option<Json<StoredFile>>>(
            "SELECT json_extract(data, $3) FROM session_message
             WHERE session_id = $1 AND id = $2 AND type = 'user'",
        )
        .bind(session_id)
        .bind(message_id)
        .bind(format!("$.files[{index}]"))
        .fetch_optional(&mut *db)
        .await?
        .flatten()
        .ok_or_else(|| format!("Attachment {index} not found on user message {message_id}"))?;

        let bytes = if let Some(data) = file.data {
            BASE64_STANDARD.decode(data)?
        } else {
            let hash = file
                .uri
                .as_deref()
                .and_then(media_hash)
                .ok_or("Invalid attachment reference")?;
            let blob = self
                .find_blob(&mut db, hash)
                .await?
                .ok_or("Attachment unavailable")?;
            match blob.path {
                Some(path) => {
                    let bytes = tokio::fs::read(path).await?;
                    if hex::encode(Sha256::digest(&bytes)) != hash {
                        return Err("Attachment does not match its stored hash".into());
                    }
                    bytes
                }
                None => {
                    query_scalar("SELECT data FROM blob WHERE hash = $1")
                        .bind(hash)
                        .fetch_one(&mut *db)
                        .await?
                }
            }
        };
        db.commit().await?;
        Ok(Attachment {
            mime: file.mime,
            bytes,
        })
    }

    async fn find_blob(&self, db: &mut SqliteConnection, hash: &str) -> ReadResult<Option<Blob>> {
        // OpenCode can have legacy SQLite blobs and disk-backed blob_v2 rows side by side.
        let (disk, legacy): (bool, bool) = query_as(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'blob_v2'),
                    EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'blob')",
        )
        .fetch_one(&mut *db)
        .await?;
        if disk
            && query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM blob_v2 WHERE hash = $1)")
                .bind(hash)
                .fetch_one(&mut *db)
                .await?
        {
            let path = self.blobs_dir.join(hash);
            if let Ok(meta) = tokio::fs::symlink_metadata(&path).await
                && meta.is_file()
            {
                return Ok(Some(Blob {
                    size: meta.len(),
                    path: Some(path),
                }));
            }
        }
        if legacy
            && let Some(size) =
                query_scalar::<_, i64>("SELECT length(data) FROM blob WHERE hash = $1")
                    .bind(hash)
                    .fetch_optional(&mut *db)
                    .await?
        {
            return Ok(Some(Blob {
                size: size.try_into()?,
                path: None,
            }));
        }
        Ok(None)
    }
}

// Never interpret a user-provided filename, source path or arbitrary URI as a local path.
fn media_hash(uri: &str) -> Option<&str> {
    let hash = uri.strip_prefix("media:")?;
    let valid = hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    valid.then_some(hash)
}
