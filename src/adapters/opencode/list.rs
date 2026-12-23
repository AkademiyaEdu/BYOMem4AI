use std::ops::Range;

use jiff::Timestamp;
use sqlx::{AssertSqlSafe, SqliteConnection, types::Json};

use super::{OpenCode, ReadResult};
use crate::{
    search::filter::{Filters, Rule},
    types::conversation::{Conversation, ListConversationsArgs},
};

// EXISTS is true for matches, false for missing metadata and nonmatches.
fn predicate(rule: Option<Rule<'_>>) -> (Option<Json<&[String]>>, bool) {
    match rule {
        Some(Rule::Include(values)) => (Some(Json(values)), true),
        Some(Rule::Exclude(values)) => (Some(Json(values)), false),
        None => (None, false),
    }
}

// Convert exclusive bounds to a half-open interval of integer milliseconds.
// Subtract one nanosecond before rounding up so exact milliseconds stay exact.
fn ceil_ms(time: Timestamp) -> i64 {
    (time.as_nanosecond() - 1).div_euclid(1_000_000) as i64 + 1
}

impl OpenCode {
    pub async fn list_conversations(
        &self,
        filters: &Filters<'_>,
        args: &ListConversationsArgs,
    ) -> ReadResult<Vec<Conversation>> {
        let lower = args.after.map_or(i64::MIN, |time| {
            time.as_nanosecond().div_euclid(1_000_000) as i64 + 1
        });
        let upper = args.before.map_or(i64::MAX, ceil_ms);
        if lower >= upper {
            return Ok(Vec::new());
        }
        let mut db = self.begin_read().await?;
        let limit = args.limit;
        let rows = if let Some(around) = args.around {
            // Read both sides in one snapshot. Either side may need to fill the entire page.
            let split = ceil_ms(around).clamp(lower, upper);
            let mut rows = self
                .page(&mut db, filters, lower..split, false, limit)
                .await?;
            rows.extend(
                self.page(&mut db, filters, split..upper, true, limit)
                    .await?,
            );
            rows
        } else {
            let earliest = args.after.is_some() && args.before.is_none();
            self.page(&mut db, filters, lower..upper, earliest, limit)
                .await?
        };
        db.commit().await?;
        Ok(rows)
    }

    async fn page(
        &self,
        db: &mut SqliteConnection,
        filters: &Filters<'_>,
        range: Range<i64>,
        earliest: bool,
        limit: u16,
    ) -> ReadResult<Vec<Conversation>> {
        if range.is_empty() {
            return Ok(Vec::new());
        }
        let (projects, include_projects) = predicate(filters.project_id);
        let (sessions, include_sessions) = predicate(filters.session_id);
        let (directories, include_directories) = predicate(filters.directory);
        let order = if earliest { "ASC" } else { "DESC" };
        let sql = format!(
            "SELECT $1 AS source, s.id AS session_id, s.title, s.project_id,
                    NULLIF(s.directory, '') AS directory, s.time_updated,
                    strftime('%Y-%m-%dT%H:%M:%fZ', s.time_created / 1000.0, 'unixepoch') AS created_at,
                    strftime('%Y-%m-%dT%H:%M:%fZ', s.time_updated / 1000.0, 'unixepoch') AS updated_at
             FROM session_v2 s
             WHERE s.parent_id IS NULL
               AND s.time_updated >= $2 AND s.time_updated < $3
               AND ($4 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($4) WHERE value = s.project_id
               ) = $5)
               AND ($6 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($6) WHERE value = s.id
               ) = $7)
               AND ($8 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($8)
                   WHERE instr(rtrim(NULLIF(s.directory, ''), '/') || '/', rtrim(value, '/') || '/') = 1
               ) = $9)
               AND ($10 IS NULL OR (
                   (s.agent IS NULL OR s.agent NOT IN (SELECT value FROM json_each($10)))
                   AND NOT EXISTS (
                       SELECT 1 FROM session_message m
                       WHERE m.session_id = s.id AND m.type = 'assistant'
                         AND json_extract(m.data, '$.agent') IN (SELECT value FROM json_each($10))
                   )
               ))
             ORDER BY s.time_updated {order} LIMIT $11",
        );
        let query = |range: Range<i64>, count: i64| {
            sqlx::query_as::<_, Conversation>(AssertSqlSafe(sql.as_str()))
                .bind(&self.source)
                .bind(range.start)
                .bind(range.end)
                .bind(projects)
                .bind(include_projects)
                .bind(sessions)
                .bind(include_sessions)
                .bind(directories)
                .bind(include_directories)
                .bind((!self.exclude_agents.is_empty()).then_some(Json(&self.exclude_agents)))
                .bind(count)
        };
        let mut rows = query(range, i64::from(limit) + 1)
            .fetch_all(&mut *db)
            .await?;
        // Only re-read the boundary millisecond when the extra row shares it.
        if rows.len() > usize::from(limit) {
            let boundary = rows.pop().unwrap().time_updated;
            if rows.last().is_some_and(|r| r.time_updated == boundary) {
                rows.retain(|r| r.time_updated != boundary);
                rows.extend(query(boundary..boundary + 1, -1).fetch_all(db).await?);
            }
        }
        Ok(rows)
    }
}
