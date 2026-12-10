use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{AssertSqlSafe, SqliteConnection, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, Message, MessageRow, Session, decode_messages, read_session},
};

// Legacy compatibility for transcripts tagged by chatgpt-to-opencode.py.
const CHATGPT_IMPORT: &str = "json_type(data, '$.metadata.chatgpt') IS 'object'";

#[derive(Serialize, JsonSchema)]
pub struct ConversationTurn {
    session: Session,
    turn: TurnBoundary,
    messages: Vec<Message>,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "boundary", rename_all = "snake_case")]
enum TurnBoundary {
    Idle {
        /// The recorded idle outcome, or "open" if the turn has no closing marker.
        status: String,
    },
    Inferred,
}

struct TurnBounds {
    start_seq: i64,
    end_seq: i64,
    boundary: TurnBoundary,
}

impl OpenCode {
    pub async fn get_turn(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> ReadResult<ConversationTurn> {
        let mut db = self.begin_read().await?;
        let session = read_session(&mut db, session_id).await?;
        let anchor_sql = format!(
            "SELECT seq, {CHATGPT_IMPORT} FROM session_message
             WHERE session_id = ?1 AND id = ?2 AND type IN ('user', 'assistant')"
        );
        let (seq, imported) = query_as::<_, (i64, bool)>(AssertSqlSafe(anchor_sql))
            .bind(session_id)
            .bind(message_id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(|| {
                format!("User or assistant message {message_id} not found in session {session_id}")
            })?;

        let bounds = if imported {
            imported_bounds(&mut db, session_id, seq).await?
        } else {
            idle_bounds(&mut db, session_id, seq).await?
        };

        // Imported and native rows can share a session, including before the first idle marker.
        let messages_sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM session_message
             WHERE session_id = ?1 AND seq >= ?2 AND seq < ?3
               AND type IN ('user', 'assistant') AND ({CHATGPT_IMPORT}) = ?4
             ORDER BY seq"
        );
        let rows = query_as::<_, MessageRow>(AssertSqlSafe(messages_sql))
            .bind(session_id)
            .bind(bounds.start_seq)
            .bind(bounds.end_seq)
            .bind(imported)
            .fetch_all(&mut *db)
            .await?;
        let messages = decode_messages(&mut db, rows, true).await?;
        db.commit().await?;
        Ok(ConversationTurn {
            session,
            turn: bounds.boundary,
            messages,
        })
    }
}

async fn idle_bounds(
    db: &mut SqliteConnection,
    session_id: &str,
    seq: i64,
) -> Result<TurnBounds, sqlx::Error> {
    let previous_idle = query_scalar(
        "SELECT seq FROM session_message
         WHERE session_id = ?1 AND type = 'idle' AND seq < ?2
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(session_id)
    .bind(seq)
    .fetch_optional(&mut *db)
    .await?;
    let next_idle = query_as(
        "SELECT seq, json_extract(data, '$.outcome') FROM session_message
         WHERE session_id = ?1 AND type = 'idle' AND seq > ?2
         ORDER BY seq LIMIT 1",
    )
    .bind(session_id)
    .bind(seq)
    .fetch_optional(db)
    .await?;
    let (end_seq, status) = next_idle.unwrap_or((i64::MAX, "open".to_owned()));
    Ok(TurnBounds {
        start_seq: previous_idle.unwrap_or(i64::MIN),
        end_seq,
        boundary: TurnBoundary::Idle { status },
    })
}

async fn imported_bounds(
    db: &mut SqliteConnection,
    session_id: &str,
    seq: i64,
) -> Result<TurnBounds, sqlx::Error> {
    let sql = format!(
        "SELECT
           (SELECT seq FROM session_message
            WHERE session_id = ?1 AND type = 'user' AND seq <= ?2 AND {CHATGPT_IMPORT}
            ORDER BY seq DESC LIMIT 1),
           (SELECT seq FROM session_message
            WHERE session_id = ?1 AND type = 'user' AND seq > ?2 AND {CHATGPT_IMPORT}
            ORDER BY seq LIMIT 1)"
    );
    let (start, end): (Option<i64>, Option<i64>) = query_as(AssertSqlSafe(sql))
        .bind(session_id)
        .bind(seq)
        .fetch_one(db)
        .await?;
    Ok(TurnBounds {
        start_seq: start.unwrap_or(i64::MIN),
        end_seq: end.unwrap_or(i64::MAX),
        boundary: TurnBoundary::Inferred,
    })
}
