use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{AssertSqlSafe, SqliteConnection, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    parts::{Content, read_parts},
};

// Apply the same filter to page rows and cursor lookups. ?4 is include_tools.
const VISIBLE_MESSAGES: &str = "(
    m.type = 'user' OR (m.type = 'assistant' AND (
        EXISTS (
            SELECT 1 FROM session_part AS p
            WHERE p.message_id = m.id AND (p.type = 'text' OR (?4 AND p.type = 'tool'))
        )
        OR EXISTS (
            SELECT 1 FROM json_each(m.data, '$.content') AS p
            WHERE json_extract(p.value, '$.type') = 'text'
               OR (?4 AND json_extract(p.value, '$.type') = 'tool')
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
        include_tools: bool,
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
        let page = read_page(&mut db, session_id, limit, before, after, include_tools).await?;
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
    #[schemars(schema_with = "nullable_title")]
    title: Option<String>,
}

fn nullable_title(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "anyOf": [{ "type": "string" }, { "type": "null" }] })
}

#[derive(Serialize, JsonSchema)]
struct Message {
    id: String,
    role: String,
    time: String,
    contents: Vec<Content>,
}

async fn read_page(
    db: &mut SqliteConnection,
    session_id: &str,
    limit: u16,
    before: Option<&str>,
    after: Option<&str>,
    include_tools: bool,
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
    // Only fixed SQL fragments are interpolated; all values are bound below.
    let page_sql = format!(
        "SELECT id, type, strftime('%Y-%m-%dT%H:%M:%fZ', time_created / 1000.0, 'unixepoch'),
                CASE type WHEN 'user' THEN json_extract(data, '$.text')
                          ELSE json_extract(data, '$.content') END
         FROM session_message AS m
         WHERE session_id = ?1 AND seq > ?2 AND seq < ?3 AND {VISIBLE_MESSAGES}
         ORDER BY seq {order} LIMIT ?5"
    );
    let mut rows = query_as::<_, (String, String, String, Option<String>)>(AssertSqlSafe(page_sql))
        .bind(session_id)
        .bind(lower)
        .bind(upper)
        .bind(include_tools)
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
            read_parts(db, &id, content, include_tools).await?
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
            before.is_none() && has_messages(db, session_id, i64::MIN, lower, include_tools).await?
        };
        let has_newer = if forward {
            has_more
        } else {
            before.is_some() && has_messages(db, session_id, upper, i64::MAX, include_tools).await?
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
    include_tools: bool,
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
        .bind(include_tools)
        .fetch_one(db)
        .await
}
