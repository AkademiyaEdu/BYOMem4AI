use sqlx::{AssertSqlSafe, SqliteConnection, query_as, query_scalar};

use super::{
    OpenCode, ReadResult,
    messages::{MESSAGE_COLUMNS, MessageRow, decode_messages, read_session},
    parts::ToolMode,
};
use crate::types::conversation::{ConversationPage, ReadConversationArgs};

// Apply the same text-only filter to page rows and cursor lookups.
// Bind $4 to 'tool' instead of NULL to also admit tool-only messages.
const VISIBLE_MESSAGES: &str = "(
    m.type = 'user' OR (m.type = 'assistant' AND (
        EXISTS (
            SELECT 1 FROM session_part AS p
            WHERE p.message_id = m.id AND p.type IN ('text', $4)
        )
        OR EXISTS (
            SELECT 1 FROM json_each(m.data, '$.content') AS p
            WHERE json_extract(p.value, '$.type') IN ('text', $4)
        )
    ))
)";

impl OpenCode {
    pub async fn read_conversation(
        &self,
        args: &ReadConversationArgs,
    ) -> ReadResult<ConversationPage> {
        let mut db = self.begin_read().await?;
        let session = read_session(&mut db, &self.source, &args.session_id).await?;
        let (rows, has_older, has_newer) = match &args.around {
            Some(id) => read_around(&mut db, args, id).await?,
            None => read_page(&mut db, args).await?,
        };
        let tools = if args.tool_summaries {
            ToolMode::Summary
        } else {
            ToolMode::Omit
        };
        let mut messages = decode_messages(&mut db, rows, tools).await?;
        self.append_attachments(&mut db, &args.session_id, &mut messages)
            .await?;
        db.commit().await?;
        Ok(ConversationPage {
            session,
            older: messages.first().filter(|_| has_older).map(|m| m.id.clone()),
            newer: messages.last().filter(|_| has_newer).map(|m| m.id.clone()),
            messages,
        })
    }
}

async fn read_around(
    db: &mut SqliteConnection,
    args: &ReadConversationArgs,
    id: &str,
) -> ReadResult<(Vec<MessageRow>, bool, bool)> {
    let seq = anchor_seq(db, &args.session_id, "around", id).await?;
    let before = (args.limit - 1) / 2;
    // Include the anchor on the right. Neither side borrows unused slots from the other.
    let (right, newer) = page_rows(
        db,
        args,
        seq,
        i64::MAX,
        Direction::From,
        args.limit - before,
    )
    .await?;
    if right.first().is_none_or(|row| row.0 != id) {
        return Err(format!("around message {id} is not visible with these options").into());
    }
    let (mut rows, older) = page_rows(db, args, i64::MIN, seq, Direction::Before, before).await?;
    rows.extend(right);
    Ok((rows, older, newer))
}

async fn read_page(
    db: &mut SqliteConnection,
    args: &ReadConversationArgs,
) -> ReadResult<(Vec<MessageRow>, bool, bool)> {
    let upper = match &args.before {
        Some(id) => anchor_seq(db, &args.session_id, "before", id).await?,
        None => i64::MAX,
    };
    let lower = match &args.after {
        Some(id) => anchor_seq(db, &args.session_id, "after", id).await?,
        None => i64::MIN,
    };

    // A two-bound read stays inside that interval. A one-bound page can turn around.
    if args.after.is_some() {
        let (rows, newer) = page_rows(db, args, lower, upper, Direction::After, args.limit).await?;
        let older = args.before.is_none() && has_messages(db, args, i64::MIN, lower).await?;
        Ok((rows, older, newer))
    } else {
        let (rows, older) =
            page_rows(db, args, lower, upper, Direction::Before, args.limit).await?;
        let newer = args.before.is_some() && has_messages(db, args, upper, i64::MAX).await?;
        Ok((rows, older, newer))
    }
}

enum Direction {
    Before,
    After,
    From,
}

async fn page_rows(
    db: &mut SqliteConnection,
    args: &ReadConversationArgs,
    lower: i64,
    upper: i64,
    direction: Direction,
    limit: u16,
) -> ReadResult<(Vec<MessageRow>, bool)> {
    // OpenCode's seq is an event sequence with gaps, so paginate by comparison.
    let (op, order) = match direction {
        Direction::Before => (">", "DESC"),
        Direction::After => (">", "ASC"),
        Direction::From => (">=", "ASC"),
    };
    // Only fixed SQL fragments are interpolated; all values are bound below.
    let page_sql = format!(
        "SELECT {MESSAGE_COLUMNS}
         FROM session_message AS m
         WHERE session_id = $1 AND seq {op} $2 AND seq < $3 AND {VISIBLE_MESSAGES}
         ORDER BY seq {order} LIMIT $5"
    );
    let mut rows = query_as::<_, MessageRow>(AssertSqlSafe(page_sql))
        .bind(&args.session_id)
        .bind(lower)
        .bind(upper)
        .bind(args.tool_summaries.then_some("tool"))
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *db)
        .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    if matches!(direction, Direction::Before) {
        rows.reverse();
    }
    Ok((rows, has_more))
}

async fn anchor_seq(
    db: &mut SqliteConnection,
    session_id: &str,
    name: &str,
    id: &str,
) -> ReadResult<i64> {
    query_scalar("SELECT seq FROM session_message WHERE session_id = $1 AND id = $2")
        .bind(session_id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| format!("{name} message {id} not found in session {session_id}").into())
}

async fn has_messages(
    db: &mut SqliteConnection,
    args: &ReadConversationArgs,
    lower: i64,
    upper: i64,
) -> Result<bool, sqlx::Error> {
    let sql = format!(
        "SELECT EXISTS(
            SELECT 1 FROM session_message AS m
            WHERE session_id = $1 AND seq BETWEEN $2 AND $3 AND {VISIBLE_MESSAGES}
         )"
    );
    query_scalar(AssertSqlSafe(sql))
        .bind(&args.session_id)
        .bind(lower)
        .bind(upper)
        .bind(args.tool_summaries.then_some("tool"))
        .fetch_one(db)
        .await
}
