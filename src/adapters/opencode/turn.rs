use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{AssertSqlSafe, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, Message, MessageRow, Session, decode_messages, read_session},
};

#[derive(Serialize, JsonSchema)]
pub struct ConversationTurn {
    session: Session,
    turn: Turn,
    messages: Vec<Message>,
}

#[derive(Serialize, JsonSchema)]
struct Turn {
    boundary: &'static str,
    /// The recorded idle outcome, or "open" if the turn has no closing marker.
    status: String,
}

impl OpenCode {
    pub async fn get_turn(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> ReadResult<ConversationTurn> {
        let mut db = self.begin_read().await?;
        let session = read_session(&mut db, &self.source, session_id).await?;
        let seq: i64 = query_scalar(
            "SELECT seq FROM session_message
             WHERE session_id = ?1 AND id = ?2 AND type IN ('user', 'assistant')",
        )
        .bind(session_id)
        .bind(message_id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| {
            format!("User or assistant message {message_id} not found in session {session_id}")
        })?;

        let start_seq = query_scalar(
            "SELECT seq FROM session_message
             WHERE session_id = ?1 AND type = 'idle' AND seq < ?2
             ORDER BY seq DESC LIMIT 1",
        )
        .bind(session_id)
        .bind(seq)
        .fetch_optional(&mut *db)
        .await?
        .unwrap_or(i64::MIN);
        let next_idle = query_as(
            "SELECT seq, json_extract(data, '$.outcome') FROM session_message
             WHERE session_id = ?1 AND type = 'idle' AND seq > ?2
             ORDER BY seq LIMIT 1",
        )
        .bind(session_id)
        .bind(seq)
        .fetch_optional(&mut *db)
        .await?;
        let (end_seq, status) = next_idle.unwrap_or_else(|| (i64::MAX, "open".to_owned()));

        let messages_sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM session_message
             WHERE session_id = ?1 AND seq > ?2 AND seq < ?3
               AND type IN ('user', 'assistant')
             ORDER BY seq"
        );
        let rows = query_as::<_, MessageRow>(AssertSqlSafe(messages_sql))
            .bind(session_id)
            .bind(start_seq)
            .bind(end_seq)
            .fetch_all(&mut *db)
            .await?;
        let messages = decode_messages(&mut db, rows, true).await?;
        db.commit().await?;
        Ok(ConversationTurn {
            session,
            turn: Turn {
                boundary: "idle",
                status,
            },
            messages,
        })
    }
}
