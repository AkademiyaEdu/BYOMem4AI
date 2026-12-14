use std::collections::HashSet;

use sqlx::{AssertSqlSafe, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, MessageRow, decode_messages},
};
use crate::types::{conversation::Content, search::TurnRef};

pub struct IndexedTurn {
    pub idle_id: String,
    pub location: TurnRef,
    pub text: String,
}

pub struct SessionIndex {
    pub title: Option<String>,
    pub removed: HashSet<String>,
    pub turns: Vec<IndexedTurn>,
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

    pub async fn session_index(
        &self,
        session_id: &str,
        mut indexed: HashSet<String>,
    ) -> ReadResult<SessionIndex> {
        let mut db = self.begin_read().await?;
        let title = query_scalar::<_, Option<String>>("SELECT title FROM session_v2 WHERE id = $1")
            .bind(session_id)
            .fetch_optional(&mut *db)
            .await?;
        let Some(title) = title else {
            // An absent session is a deletion. Database errors must never take this path.
            return Ok(SessionIndex {
                title: None,
                removed: indexed,
                turns: Vec::new(),
            });
        };
        let title = title.map(|s| s.replace('\0', "�"));
        // A staged revert hides the suffix before OpenCode physically deletes it.
        let boundaries = query_as::<_, (String, i64)>(
            "SELECT id, seq FROM session_message
             WHERE session_id = $1 AND type = 'idle'
               AND seq < COALESCE((
                   SELECT m.seq FROM session_v2 s JOIN session_message m
                   ON m.session_id = s.id AND m.id = json_extract(s.revert, '$.messageID')
                   WHERE s.id = $1
               ), 9223372036854775807)
             ORDER BY seq",
        )
        .bind(session_id)
        .fetch_all(&mut *db)
        .await?;
        // Completed turns are immutable. Read only missing intervals, and keep
        // unmatched old IDs for removal when the new chunks are published.
        let sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM session_message
             WHERE session_id = $1 AND seq > $2 AND seq < $3
               AND type IN ('user', 'assistant') ORDER BY seq"
        );
        let mut turns = Vec::new();
        let mut previous = i64::MIN;
        for (idle_id, end) in boundaries {
            let start = std::mem::replace(&mut previous, end);
            if indexed.remove(&idle_id) {
                continue;
            }
            let rows = query_as::<_, MessageRow>(AssertSqlSafe(sql.as_str()))
                .bind(session_id)
                .bind(start)
                .bind(end)
                .fetch_all(&mut *db)
                .await?;
            let messages = decode_messages(&mut db, rows, false).await?;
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
                    session_id: session_id.to_owned(),
                    message_id: msg.id,
                    title: title.clone(),
                    time: msg.time,
                });
                // PostgreSQL text (including jsonb strings) cannot contain NUL.
                lines.push(format!("{}: {}", msg.role, text.trim().replace('\0', "�")));
            }
            if let Some(location) = location {
                turns.push(IndexedTurn {
                    idle_id,
                    location,
                    text: lines.join("\n\n"),
                });
            }
        }
        db.commit().await?;
        Ok(SessionIndex {
            title,
            removed: indexed,
            turns,
        })
    }
}
