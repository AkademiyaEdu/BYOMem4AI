use sqlx::{AssertSqlSafe, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, MessageRow, decode_messages, read_session},
};
use crate::types::{conversation::Content, search::TurnRef};

pub struct IndexedTurn {
    pub idle_id: String,
    pub location: TurnRef,
    pub text: String,
}

impl OpenCode {
    pub async fn session_ids(&self) -> ReadResult<Vec<String>> {
        let mut db = self.begin_read().await?;
        let ids = query_scalar("SELECT id FROM session_v2")
            .fetch_all(&mut *db)
            .await?;
        db.commit().await?;
        Ok(ids)
    }

    pub async fn completed_turns(&self, session_id: &str) -> ReadResult<Vec<IndexedTurn>> {
        let mut db = self.begin_read().await?;
        let session = read_session(&mut db, &self.source, session_id).await?;
        // A staged revert hides the suffix before OpenCode physically deletes it.
        let sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM session_message
             WHERE session_id = $1 AND type IN ('user', 'assistant', 'idle')
               AND seq < COALESCE((
                   SELECT m.seq FROM session_v2 s JOIN session_message m
                   ON m.session_id = s.id AND m.id = json_extract(s.revert, '$.messageID')
                   WHERE s.id = $1
               ), 9223372036854775807)
             ORDER BY seq"
        );
        let rows = query_as::<_, MessageRow>(AssertSqlSafe(sql))
            .bind(session_id)
            .fetch_all(&mut *db)
            .await?;
        let mut turns = Vec::new();
        let mut pending = Vec::new();
        for row in rows {
            if row.1 != "idle" {
                pending.push(row);
                continue;
            }
            let messages = decode_messages(&mut db, std::mem::take(&mut pending), false).await?;
            let mut lines = Vec::new();
            let mut location = None;
            for msg in messages {
                let text = msg
                    .contents
                    .into_iter()
                    .filter_map(|part| match part {
                        Content::Text { text } => Some(text),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.trim().is_empty() {
                    continue;
                }
                location.get_or_insert_with(|| TurnRef {
                    source: self.source.clone(),
                    session_id: session.id.clone(),
                    message_id: msg.id,
                    title: session.title.as_ref().map(|title| title.replace('\0', "�")),
                    time: msg.time,
                });
                // PostgreSQL text (including jsonb strings) cannot contain NUL.
                lines.push(format!("{}: {}", msg.role, text.trim().replace('\0', "�")));
            }
            if let Some(location) = location {
                turns.push(IndexedTurn {
                    idle_id: row.0,
                    location,
                    text: lines.join("\n\n"),
                });
            }
        }
        db.commit().await?;
        Ok(turns)
    }
}
