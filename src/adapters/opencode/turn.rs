use sqlx::{AssertSqlSafe, SqliteConnection, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, MessageRow, decode_messages, read_session},
    parts::ToolMode,
};
use crate::types::conversation::{ConversationTurn, Message, Turn};

pub async fn read_turn_messages(
    db: &mut SqliteConnection,
    session_id: &str,
    start_seq: i64,
    end_seq: i64,
    tools: ToolMode,
) -> ReadResult<Option<(String, Vec<Message>)>> {
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM session_message
         WHERE session_id = $1 AND seq > $2 AND seq < $3
           AND type IN ('user', 'assistant') ORDER BY seq"
    );
    let rows = query_as::<_, MessageRow>(AssertSqlSafe(sql))
        .bind(session_id)
        .bind(start_seq)
        .bind(end_seq)
        .fetch_all(&mut *db)
        .await?;
    // Take the timestamp before filtering out tool-only or empty messages.
    let Some((_, _, time, _)) = rows.first() else {
        return Ok(None);
    };
    let time = time.clone();
    let messages = decode_messages(db, rows, tools).await?;
    Ok(Some((time, messages)))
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
             WHERE session_id = $1 AND id = $2 AND type IN ('user', 'assistant')",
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
             WHERE session_id = $1 AND type = 'idle' AND seq < $2
             ORDER BY seq DESC LIMIT 1",
        )
        .bind(session_id)
        .bind(seq)
        .fetch_optional(&mut *db)
        .await?
        .unwrap_or(i64::MIN);
        let next_idle = query_as(
            "SELECT seq, json_extract(data, '$.outcome') FROM session_message
             WHERE session_id = $1 AND type = 'idle' AND seq > $2
             ORDER BY seq LIMIT 1",
        )
        .bind(session_id)
        .bind(seq)
        .fetch_optional(&mut *db)
        .await?;
        let (end_seq, status) = next_idle.unwrap_or_else(|| (i64::MAX, "open".to_owned()));

        let (time, mut messages) =
            read_turn_messages(&mut db, session_id, start_seq, end_seq, ToolMode::Full)
                .await?
                .ok_or("No user or assistant message in turn")?;
        self.append_attachments(&mut db, session_id, &mut messages)
            .await?;
        db.commit().await?;
        Ok(ConversationTurn {
            session,
            turn: Turn {
                boundary: "idle",
                time,
                status,
            },
            messages,
        })
    }
}
