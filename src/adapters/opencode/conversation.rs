use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{
    AssertSqlSafe, Row, SqliteConnection, query, query_as, query_scalar, sqlite::SqliteRow,
};

use super::{OpenCode, ReadResult};

impl OpenCode {
    pub async fn read_conversation(
        &self,
        session_id: &str,
        limit: u16,
        before: Option<&str>,
        after: Option<&str>,
    ) -> ReadResult<ConversationPage> {
        let pool = self
            .pool
            .as_ref()
            .ok_or("Set OPENCODE_DB_PATH to the OpenCode SQLite database path")?;
        let mut db = pool.begin().await.map_err(|error| {
            let options = pool.connect_options();
            format!(
                "Cannot start OpenCode read at {}: {error}",
                options.get_filename().display()
            )
        })?;
        let page = read_page(&mut db, session_id, limit, before, after).await?;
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

async fn read_page(
    db: &mut SqliteConnection,
    session_id: &str,
    limit: u16,
    before: Option<&str>,
    after: Option<&str>,
) -> ReadResult<ConversationPage> {
    let (id, title) = query_as("SELECT id, title FROM session_v2 WHERE id = ?1")
        .bind(session_id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| format!("OpenCode session not found: {session_id}"))?;
    let session = Session {
        source: "opencode-main",
        id,
        title,
    };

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
    // Only the constant sort direction is interpolated; all values are bound below.
    let page_sql = format!(
        "SELECT id, type, strftime('%Y-%m-%dT%H:%M:%fZ', time_created / 1000.0, 'unixepoch'),
                CASE type WHEN 'user' THEN json_extract(data, '$.text')
                          ELSE json_extract(data, '$.content') END
         FROM session_message
         WHERE session_id = ?1 AND seq > ?2 AND seq < ?3 AND type IN ('user', 'assistant')
         ORDER BY seq {order} LIMIT ?4"
    );
    let mut rows = query_as::<_, (String, String, String, Option<String>)>(AssertSqlSafe(page_sql))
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

    let mut messages = Vec::with_capacity(rows.len());
    for (id, role, time, content) in rows {
        let contents = if role == "user" {
            content
                .into_iter()
                .map(|text| Content::Text { text })
                .collect()
        } else {
            read_parts(db, &id, content).await?
        };

        messages.push(Message {
            id,
            role,
            time,
            contents,
        });
    }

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
    query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM session_message
            WHERE session_id = ?1 AND seq BETWEEN ?2 AND ?3
              AND type IN ('user', 'assistant')
         )",
    )
    .bind(session_id)
    .bind(lower)
    .bind(upper)
    .fetch_one(db)
    .await
}

async fn read_parts(
    db: &mut SqliteConnection,
    id: &str,
    inline: Option<String>,
) -> Result<Vec<Content>, sqlx::Error> {
    // OpenCode reads split parts by ordinal, followed by any older inline content.
    query(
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
    )
    .bind(id)
    .bind(inline)
    .try_map(|part: SqliteRow| {
        let kind: &str = part.try_get(0)?;
        if kind == "text" {
            Ok(Content::Text {
                text: part.try_get(1)?,
            })
        } else {
            Ok(Content::Tool {
                name: part.try_get(1)?,
                status: part.try_get(2)?,
            })
        }
    })
    .fetch_all(db)
    .await
}
