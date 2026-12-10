use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{AssertSqlSafe, SqliteConnection, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, Message, MessageRow, Session, decode_messages, read_session},
};

// Apply the same text-only filter to page rows and cursor lookups.
const VISIBLE_MESSAGES: &str = "(
    m.type = 'user' OR (m.type = 'assistant' AND (
        EXISTS (
            SELECT 1 FROM session_part AS p
            WHERE p.message_id = m.id AND p.type = 'text'
        )
        OR EXISTS (
            SELECT 1 FROM json_each(m.data, '$.content') AS p
            WHERE json_extract(p.value, '$.type') = 'text'
        )
    ))
)";

impl OpenCode {
    pub async fn read_conversation(
        &self,
        session_id: &str,
        limit: u16,
        before: Option<&str>,
        after: Option<&str>,
    ) -> ReadResult<ConversationPage> {
        let mut db = self.begin_read().await?;
        let page = read_page(&mut db, &self.source, session_id, limit, before, after).await?;
        db.commit().await?;
        Ok(page)
    }
}

#[derive(Serialize, JsonSchema)]
pub struct ConversationPage {
    session: Session,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    older: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    newer: Option<String>,
    messages: Vec<Message>,
}

async fn read_page(
    db: &mut SqliteConnection,
    source: &str,
    session_id: &str,
    limit: u16,
    before: Option<&str>,
    after: Option<&str>,
) -> ReadResult<ConversationPage> {
    let session = read_session(db, source, session_id).await?;

    let upper = match before {
        Some(id) => anchor_seq(db, session_id, "before", id).await?,
        None => i64::MAX,
    };
    let lower = match after {
        Some(id) => anchor_seq(db, session_id, "after", id).await?,
        None => i64::MIN,
    };

    // OpenCode's seq is an event sequence with gaps, so paginate by comparison.
    let forward = after.is_some();
    let order = if forward { "ASC" } else { "DESC" };
    // Only fixed SQL fragments are interpolated; all values are bound below.
    let page_sql = format!(
        "SELECT {MESSAGE_COLUMNS}
         FROM session_message AS m
         WHERE session_id = ?1 AND seq > ?2 AND seq < ?3 AND {VISIBLE_MESSAGES}
         ORDER BY seq {order} LIMIT ?4"
    );
    let mut rows = query_as::<_, MessageRow>(AssertSqlSafe(page_sql))
        .bind(session_id)
        .bind(lower)
        .bind(upper)
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *db)
        .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    if !forward {
        rows.reverse();
    }

    let messages = decode_messages(db, rows, false).await?;

    let (older, newer) = if let (Some(first), Some(last)) = (messages.first(), messages.last()) {
        // A two-bound read stays inside that interval. A one-bound page can turn around.
        let has_older = if !forward {
            has_more
        } else {
            before.is_none() && has_messages(db, session_id, i64::MIN, lower).await?
        };
        let has_newer = if forward {
            has_more
        } else {
            before.is_some() && has_messages(db, session_id, upper, i64::MAX).await?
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

async fn anchor_seq(
    db: &mut SqliteConnection,
    session_id: &str,
    name: &str,
    id: &str,
) -> ReadResult<i64> {
    query_scalar("SELECT seq FROM session_message WHERE session_id = ?1 AND id = ?2")
        .bind(session_id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| format!("{name} message {id} not found in session {session_id}").into())
}

async fn has_messages(
    db: &mut SqliteConnection,
    session_id: &str,
    lower: i64,
    upper: i64,
) -> Result<bool, sqlx::Error> {
    let sql = format!(
        "SELECT EXISTS(
            SELECT 1 FROM session_message AS m
            WHERE session_id = ?1 AND seq BETWEEN ?2 AND ?3 AND {VISIBLE_MESSAGES}
         )"
    );
    query_scalar(AssertSqlSafe(sql))
        .bind(session_id)
        .bind(lower)
        .bind(upper)
        .fetch_one(db)
        .await
}
