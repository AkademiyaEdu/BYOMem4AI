use sqlx::{SqliteConnection, query_as};

use super::{
    ReadResult,
    parts::{ToolMode, read_parts},
};
use crate::types::conversation::{Content, Message, Session};

pub const MESSAGE_COLUMNS: &str =
    "id, type, strftime('%Y-%m-%dT%H:%M:%fZ', time_created / 1000.0, 'unixepoch'),
     CASE type WHEN 'user' THEN json_extract(data, '$.text')
               ELSE json_extract(data, '$.content') END";

pub type MessageRow = (String, String, String, Option<String>);

pub async fn read_session(
    db: &mut SqliteConnection,
    source: &str,
    session_id: &str,
) -> ReadResult<Session> {
    let (id, title, created_at, updated_at) = query_as(
        "SELECT id, title,
                strftime('%Y-%m-%dT%H:%M:%fZ', time_created / 1000.0, 'unixepoch'),
                strftime('%Y-%m-%dT%H:%M:%fZ', time_updated / 1000.0, 'unixepoch')
         FROM session_v2 WHERE id = $1",
    )
    .bind(session_id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| format!("OpenCode session not found: {session_id} (source {source:?})"))?;
    Ok(Session {
        source: source.to_owned(),
        id,
        title,
        created_at,
        updated_at,
    })
}

pub async fn decode_messages(
    db: &mut SqliteConnection,
    rows: Vec<MessageRow>,
    tools: ToolMode,
) -> ReadResult<Vec<Message>> {
    let mut messages = Vec::with_capacity(rows.len());
    for (id, role, time, content) in rows {
        let contents = if role == "user" {
            content
                .into_iter()
                .map(|text| Content::Text { text })
                .collect()
        } else {
            let parts = read_parts(db, &id, content, tools).await?;
            if parts.is_empty() {
                continue;
            }
            parts
        };
        messages.push(Message {
            id,
            role,
            time,
            contents,
        });
    }
    Ok(messages)
}
