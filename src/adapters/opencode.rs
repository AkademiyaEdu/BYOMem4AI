use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
};

use rmcp::schemars::{self, JsonSchema};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;

type ReadResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub(crate) struct OpenCode {
    db_path: Option<PathBuf>,
}

impl OpenCode {
    pub(crate) fn from_env() -> Self {
        let db_path = env::var_os("OPENCODE_DB_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Self { db_path }
    }

    pub(crate) async fn read_conversation(
        &self,
        session_id: String,
        limit: u16,
        before: Option<String>,
        after: Option<String>,
    ) -> ReadResult<ConversationPage> {
        let path = self
            .db_path
            .clone()
            .ok_or("Set OPENCODE_DB_PATH to the OpenCode SQLite database path")?;

        tokio::task::spawn_blocking(move || {
            read_conversation(
                &path,
                &session_id,
                limit,
                before.as_deref(),
                after.as_deref(),
            )
        })
        .await?
    }
}

#[derive(Serialize, JsonSchema)]
pub(crate) struct ConversationPage {
    session: Session,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    older: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    newer: Option<String>,
    messages: Vec<Message>,
}

#[derive(Serialize, JsonSchema)]
struct Session {
    source: &'static str,
    id: String,
    title: Option<String>,
}

#[derive(Serialize, JsonSchema)]
struct Message {
    id: String,
    role: String,
    time: String,
    contents: Vec<Content>,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Content {
    Text { text: String },
    Tool { name: String, status: String },
}

fn read_conversation(
    path: &Path,
    session_id: &str,
    limit: u16,
    before: Option<&str>,
    after: Option<&str>,
) -> ReadResult<ConversationPage> {
    let mut db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|error| {
            format!(
                "Cannot open OpenCode database at {}: {error}",
                path.display()
            )
        })?;
    let db = db.transaction()?;
    let session = db
        .query_row(
            "SELECT id, title FROM session_v2 WHERE id = ?1",
            [session_id],
            |row| {
                Ok(Session {
                    source: "opencode-main",
                    id: row.get(0)?,
                    title: row.get(1)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| format!("OpenCode session not found: {session_id}"))?;

    let mut anchor =
        db.prepare("SELECT seq FROM session_message WHERE session_id = ?1 AND id = ?2")?;
    let mut anchor_seq = |name: &str, id: &str| -> ReadResult<i64> {
        anchor
            .query_row(params![session_id, id], |row| row.get(0))
            .optional()?
            .ok_or_else(|| format!("{name} message {id} not found in session {session_id}").into())
    };
    let upper = match before {
        Some(id) => anchor_seq("before", id)?,
        None => i64::MAX,
    };
    let lower = match after {
        Some(id) => anchor_seq("after", id)?,
        None => i64::MIN,
    };

    // OpenCode's seq is an event sequence with gaps, so paginate by comparison.
    let forward = after.is_some();
    let order = if forward { "ASC" } else { "DESC" };
    let mut page_query = db.prepare(&format!(
        "SELECT id, type, strftime('%Y-%m-%dT%H:%M:%fZ', time_created / 1000.0, 'unixepoch'),
                CASE type WHEN 'user' THEN json_extract(data, '$.text')
                          ELSE json_extract(data, '$.content') END
         FROM session_message
         WHERE session_id = ?1 AND seq > ?2 AND seq < ?3 AND type IN ('user', 'assistant')
         ORDER BY seq {order} LIMIT ?4"
    ))?;
    let mut rows = page_query.query(params![session_id, lower, upper, i64::from(limit) + 1])?;
    let mut parts_query = db.prepare(
        "WITH parts AS (
             SELECT 0 AS storage, ordinal, type, data FROM session_part WHERE message_id = ?1
             UNION ALL
             SELECT 1, key, json_extract(value, '$.type'), value FROM json_each(?2)
         )
         SELECT type,
                CASE type WHEN 'text' THEN json_extract(data, '$.text')
                          ELSE json_extract(data, '$.name') END,
                json_extract(data, '$.state.status')
         FROM parts WHERE type IN ('text', 'tool')
         ORDER BY storage, ordinal",
    )?;
    let mut messages = Vec::new();
    while messages.len() < usize::from(limit) {
        let Some(row) = rows.next()? else { break };
        let id: String = row.get(0)?;
        let role: String = row.get(1)?;
        let time = row.get(2)?;
        let content: Option<String> = row.get(3)?;
        let contents = if role == "user" {
            content
                .into_iter()
                .map(|text| Content::Text { text })
                .collect()
        } else {
            // OpenCode reads split parts by ordinal, followed by any older inline content.
            parts_query
                .query_map(params![id, content], |part| {
                    let kind: String = part.get(0)?;
                    if kind == "text" {
                        Ok(Content::Text { text: part.get(1)? })
                    } else {
                        Ok(Content::Tool {
                            name: part.get(1)?,
                            status: part.get(2)?,
                        })
                    }
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };

        messages.push(Message {
            id,
            role,
            time,
            contents,
        });
    }
    let has_more = messages.len() == usize::from(limit) && rows.next()?.is_some();
    if !forward {
        messages.reverse();
    }

    let (older, newer) = if let (Some(first), Some(last)) = (messages.first(), messages.last()) {
        // A two-bound read stays inside that interval. A one-bound page can turn around.
        let mut has_messages = db.prepare(
            "SELECT EXISTS(
                SELECT 1 FROM session_message
                WHERE session_id = ?1 AND seq BETWEEN ?2 AND ?3
                  AND type IN ('user', 'assistant')
             )",
        )?;
        let has_older = if !forward {
            has_more
        } else {
            before.is_none()
                && has_messages.query_row(params![session_id, i64::MIN, lower], |row| row.get(0))?
        };
        let has_newer = if forward {
            has_more
        } else {
            before.is_some()
                && has_messages.query_row(params![session_id, upper, i64::MAX], |row| row.get(0))?
        };
        (
            has_older.then(|| first.id.clone()),
            has_newer.then(|| last.id.clone()),
        )
    } else {
        (None, None)
    };

    Ok(ConversationPage {
        session,
        older,
        newer,
        messages,
    })
}
