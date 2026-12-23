use sqlx::types::Json;

use super::{OpenCode, ReadResult};
use crate::{
    search::filter::{Filters, Rule},
    types::conversation::{Conversation, ConversationCursor},
};

// EXISTS is true for matches, false for missing metadata and nonmatches.
fn predicate(rule: Option<Rule<'_>>) -> (Option<Json<&[String]>>, bool) {
    match rule {
        Some(Rule::Include(values)) => (Some(Json(values)), true),
        Some(Rule::Exclude(values)) => (Some(Json(values)), false),
        None => (None, false),
    }
}

impl OpenCode {
    pub async fn list_conversations(
        &self,
        filters: &Filters<'_>,
        cursor: Option<&ConversationCursor>,
        limit: u16,
    ) -> ReadResult<Vec<Conversation>> {
        let (projects, include_projects) = predicate(filters.project_id);
        let (sessions, include_sessions) = predicate(filters.session_id);
        let (directories, include_directories) = predicate(filters.directory);
        let mut db = self.begin_read().await?;
        let rows = sqlx::query_as(
            "SELECT $1 AS source, s.id AS session_id, s.title, s.project_id,
                    NULLIF(s.directory, '') AS directory, s.time_updated,
                    strftime('%Y-%m-%dT%H:%M:%fZ', s.time_created / 1000.0, 'unixepoch') AS created_at,
                    strftime('%Y-%m-%dT%H:%M:%fZ', s.time_updated / 1000.0, 'unixepoch') AS updated_at
             FROM session_v2 s
             WHERE s.parent_id IS NULL
               AND s.time_updated <= COALESCE($2, 9223372036854775807)
               AND ($2 IS NULL OR (s.time_updated, $1, s.id) < ($2, $3, $4))
               AND ($5 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($5) WHERE value = s.project_id
               ) = $6)
               AND ($7 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($7) WHERE value = s.id
               ) = $8)
               AND ($9 IS NULL OR EXISTS (
                   SELECT 1 FROM json_each($9)
                   WHERE instr(rtrim(NULLIF(s.directory, ''), '/') || '/', rtrim(value, '/') || '/') = 1
               ) = $10)
               AND ($11 IS NULL OR (
                   (s.agent IS NULL OR s.agent NOT IN (SELECT value FROM json_each($11)))
                   AND NOT EXISTS (
                       SELECT 1 FROM session_message m
                       WHERE m.session_id = s.id AND m.type = 'assistant'
                         AND json_extract(m.data, '$.agent') IN (SELECT value FROM json_each($11))
                   )
               ))
             ORDER BY s.time_updated DESC, s.id DESC LIMIT $12",
        )
        .bind(&self.source)
        .bind(cursor.map(|c| c.0))
        .bind(cursor.map(|c| &c.1))
        .bind(cursor.map(|c| &c.2))
        .bind(projects)
        .bind(include_projects)
        .bind(sessions)
        .bind(include_sessions)
        .bind(directories)
        .bind(include_directories)
        .bind((!self.exclude_agents.is_empty()).then_some(Json(&self.exclude_agents)))
        .bind(i64::from(limit))
        .fetch_all(&mut *db)
        .await?;
        db.commit().await?;
        Ok(rows)
    }
}
