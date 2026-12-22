use std::collections::HashSet;

use sqlx::{SqliteConnection, query_as, query_scalar, types::Json};

use super::{OpenCode, ReadResult, parts::ToolMode, turn::read_turn_messages};
use crate::types::{
    conversation::Content,
    search::{SessionMetadata, TurnRef},
};

pub struct IndexedTurn {
    pub idle_id: String,
    pub location: TurnRef,
    pub text: String,
}

pub struct SessionIndex {
    pub metadata: SessionMetadata,
    pub forked_at: Option<i64>,
    pub removed: HashSet<String>,
    pub turns: Vec<IndexedTurn>,
}

#[derive(Default, sqlx::FromRow)]
#[sqlx(default)]
struct SessionRow {
    title: Option<String>,
    project_id: Option<String>,
    directory: Option<String>,
    parent_id: Option<String>,
    agent: Option<String>,
    fork_session_id: Option<String>,
    time_created: i64,
}

impl OpenCode {
    async fn indexable_session(
        &self,
        db: &mut SqliteConnection,
        session_id: &str,
    ) -> ReadResult<Option<SessionRow>> {
        let Some(session) = query_as::<_, SessionRow>("SELECT * FROM session_v2 WHERE id = $1")
            .bind(session_id)
            .fetch_optional(&mut *db)
            .await?
        else {
            return Ok(None);
        };
        // Subagents have a parent; user forks only have a fork_session_id.
        if session.parent_id.is_some() {
            return Ok(None);
        }
        if self.exclude_agents.is_empty() {
            return Ok(Some(session));
        }
        if let Some(agent) = &session.agent
            && self.exclude_agents.contains(agent)
        {
            return Ok(None);
        }
        // The selected agent may be unset or have changed since a private turn.
        let excluded = query_scalar::<_, bool>(
            "SELECT EXISTS (
                SELECT 1 FROM session_message
                WHERE session_id = $1 AND type = 'assistant'
                  AND json_extract(data, '$.agent') IN (SELECT value FROM json_each($2))
            )",
        )
        .bind(session_id)
        .bind(Json(&self.exclude_agents))
        .fetch_one(db)
        .await?;
        Ok((!excluded).then_some(session))
    }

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
        let Some(session) = self.indexable_session(&mut db, session_id).await? else {
            // An absent session is a deletion. Database errors must never take this path.
            return Ok(SessionIndex {
                metadata: SessionMetadata::default(),
                forked_at: None,
                removed: indexed,
                turns: Vec::new(),
            });
        };
        let metadata = SessionMetadata {
            title: session.title.map(|s| s.replace('\0', "�")),
            project_id: session.project_id,
            directory: session.directory.filter(|s| !s.is_empty()),
        };
        let forked_at = session.fork_session_id.map(|_| session.time_created);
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
        let mut turns = Vec::new();
        let mut previous = i64::MIN;
        for (idle_id, end) in boundaries {
            let start = std::mem::replace(&mut previous, end);
            if indexed.remove(&idle_id) {
                continue;
            }
            let Some((time, messages)) =
                read_turn_messages(&mut db, session_id, start, end, ToolMode::Omit).await?
            else {
                continue;
            };
            let mut lines = Vec::new();
            let mut message_id = None;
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
                message_id.get_or_insert(msg.id);
                // PostgreSQL text (including jsonb strings) cannot contain NUL.
                lines.push(format!("{}: {}", msg.role, text.trim().replace('\0', "�")));
            }
            if let Some(message_id) = message_id {
                turns.push(IndexedTurn {
                    idle_id,
                    location: TurnRef {
                        source: self.source.clone(),
                        session_id: session_id.to_owned(),
                        message_id,
                        session: metadata.clone(),
                        time,
                    },
                    text: lines.join("\n\n"),
                });
            }
        }
        db.commit().await?;
        Ok(SessionIndex {
            metadata,
            forked_at,
            removed: indexed,
            turns,
        })
    }
}
