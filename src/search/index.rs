use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection, types::Json};
use tokio::task::JoinSet;

use super::{Search, SearchResult, chunk};
use crate::{adapters::opencode::OpenCode, memory::Memory, types::search::NodeRef};

impl Search {
    async fn prepare(&self, startup: bool) -> SearchResult<PgConnection> {
        // A dedicated session owns the startup lock and temporary tables. Dropping
        // it also releases them on error, without pinning a transaction during HTTP.
        let mut db = self.pool.acquire().await?.detach();
        sqlx::query("SELECT pg_advisory_lock(hashtextextended('byomem4ai:search', 0))")
            .execute(&mut db)
            .await?;
        if startup {
            sqlx::raw_sql(include_str!("schema.sql"))
                .execute(&mut db)
                .await?;
        }
        sqlx::query("CREATE TEMP TABLE stage (LIKE search_chunk, input text NOT NULL)")
            .execute(&mut db)
            .await?;
        Ok(db)
    }

    pub async fn build(
        &self,
        memory: &Memory,
        sources: &BTreeMap<String, OpenCode>,
    ) -> SearchResult<()> {
        let mut db = self.prepare(true).await?;
        self.stage_memories(&mut db, memory, None).await?;
        for source in sources.values() {
            // Keep SQLite errors distinct from PostgreSQL failures during startup.
            let ids = source
                .session_ids()
                .await
                .map_err(|err| format!("Cannot list OpenCode sessions: {err}"))?;
            for id in ids {
                self.stage_session(&mut db, source, &id, HashSet::new())
                    .await?;
            }
        }
        self.embed_missing(&mut db).await?;

        // Publish only a complete snapshot. A failed run keeps its paid batches
        // in search_embedding, but never makes a partial index visible.
        let mut tx = db.begin().await?;
        sqlx::query(
            "DELETE FROM search_chunk c WHERE NOT EXISTS (
               SELECT 1 FROM stage s WHERE (s.kind,s.source,s.document,s.ordinal)
                                        = (c.kind,c.source,c.document,c.ordinal)
             )",
        )
        .execute(&mut *tx)
        .await?;
        let changes = Self::publish(&mut tx).await?;
        // Keep unreferenced vectors reusable across incremental jobs until startup.
        sqlx::query(
            "DELETE FROM search_embedding e WHERE NOT EXISTS (
                SELECT 1 FROM search_chunk c WHERE c.hash = e.hash
             )",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        eprintln!("Search index ready: {changes} chunks inserted or updated");
        Ok(())
    }

    pub async fn refresh_memories(&self, memory: &Memory, ids: &[i64]) -> SearchResult<()> {
        let mut db = self.prepare(false).await?;
        self.stage_memories(&mut db, memory, Some(ids)).await?;
        self.embed_missing(&mut db).await?;
        // Replace both categories: moving a subtree can cross the dreams boundary.
        let mut tx = db.begin().await?;
        sqlx::query(
            "DELETE FROM search_chunk WHERE kind IN ('memory', 'dreams')
             AND source = '' AND document = ANY($1)",
        )
        .bind(ids.iter().map(i64::to_string).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        Self::publish(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn refresh_session(
        &self,
        name: &str,
        source: &OpenCode,
        session_id: &str,
    ) -> SearchResult<()> {
        let mut db = self.prepare(false).await?;
        let indexed = sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT document FROM search_chunk
             WHERE kind = 'conversation' AND source = $1 AND location->>'session_id' = $2",
        )
        .bind(name)
        .bind(session_id)
        .fetch_all(&mut db)
        .await?;
        let (removed, title) = self
            .stage_session(&mut db, source, session_id, indexed.into_iter().collect())
            .await?;
        self.embed_missing(&mut db).await?;
        let mut tx = db.begin().await?;
        sqlx::query(
            "DELETE FROM search_chunk WHERE kind = 'conversation' AND source = $1
             AND location->>'session_id' = $2 AND document = ANY($3)",
        )
        .bind(name)
        .bind(session_id)
        .bind(removed)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE search_chunk SET location = jsonb_set(location, '{title}', $3)
             WHERE kind = 'conversation' AND source = $1 AND location->>'session_id' = $2
             AND location->'title' IS DISTINCT FROM $3",
        )
        .bind(name)
        .bind(session_id)
        .bind(Json(title))
        .execute(&mut *tx)
        .await?;
        Self::publish(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn stage_memories(
        &self,
        db: &mut PgConnection,
        memory: &Memory,
        ids: Option<&[i64]>,
    ) -> SearchResult<()> {
        let mut rows = Vec::new();
        for node in memory.live_nodes(ids).await? {
            let kind = if node.path.split('/').next() == Some("dreams") {
                "dreams"
            } else {
                "memory"
            };
            let mut header = node.path.clone();
            if let Some(summary) = &node.summary {
                header.push_str("\n\n");
                header.push_str(summary);
            }
            let location = NodeRef {
                path: node.path,
                time: node.created_at,
                summary: node.summary,
            };
            let body = node.content.as_deref().unwrap_or_default();
            for (ordinal, part) in chunk::split(&header, body).into_iter().enumerate() {
                rows.push(json!({
                    "kind": kind, "source": "", "document": node.id.to_string(),
                    "ordinal": ordinal, "location": location, "preview": part.preview,
                    "hash": self.provider.hash(&part.input), "input": part.input
                }));
            }
            if rows.len() >= 512 {
                stage(db, &mut rows).await?;
            }
        }
        stage(db, &mut rows).await
    }

    async fn stage_session(
        &self,
        db: &mut PgConnection,
        source: &OpenCode,
        id: &str,
        indexed: HashSet<String>,
    ) -> SearchResult<(Vec<String>, Option<String>)> {
        let session = source
            .session_index(id, indexed)
            .await
            .map_err(|err| format!("Cannot read OpenCode session {id}: {err}"))?;
        let mut rows = Vec::new();
        for turn in session.turns {
            // Forks preserve the original time and text, but not the idle ID.
            // Hash before splitting: different turns can share individual chunks.
            let turn_key = hex::encode(
                Sha256::new()
                    .chain_update(&turn.location.time)
                    .chain_update([0])
                    .chain_update(&turn.text)
                    .finalize(),
            );
            for (ordinal, part) in chunk::split("", &turn.text).into_iter().enumerate() {
                rows.push(json!({
                    "kind": "conversation", "source": turn.location.source, "document": turn.idle_id,
                    "turn_key": turn_key, "forked_at": session.forked_at,
                    "ordinal": ordinal, "location": turn.location, "preview": part.preview,
                    "hash": self.provider.hash(&part.input), "input": part.input
                }));
            }
            if rows.len() >= 512 {
                stage(db, &mut rows).await?;
            }
        }
        stage(db, &mut rows).await?;
        Ok((session.removed.into_iter().collect(), session.title))
    }

    async fn publish(db: &mut PgConnection) -> SearchResult<u64> {
        let changes = sqlx::query(
            "INSERT INTO search_chunk AS c
                (kind, source, document, ordinal, location, preview, hash, turn_key, forked_at)
             SELECT kind, source, document, ordinal, location, preview, hash, turn_key, forked_at FROM stage
             ON CONFLICT (kind, source, document, ordinal) DO UPDATE
             SET hash = excluded.hash, location = excluded.location, preview = excluded.preview,
                 turn_key = excluded.turn_key, forked_at = excluded.forked_at
             WHERE c.hash <> excluded.hash OR c.location <> excluded.location
                 OR c.preview <> excluded.preview OR c.turn_key IS DISTINCT FROM excluded.turn_key
                 OR c.forked_at IS DISTINCT FROM excluded.forked_at",
        )
        .execute(db)
        .await?;
        Ok(changes.rows_affected())
    }

    async fn embed_missing(&self, db: &mut PgConnection) -> SearchResult<()> {
        let missing = sqlx::query(
            "CREATE TEMP TABLE pending AS
             SELECT DISTINCT ON (s.hash) s.hash, s.input FROM stage s
             WHERE NOT EXISTS (SELECT 1 FROM search_embedding e WHERE e.hash = s.hash)",
        )
        .execute(&mut *db)
        .await?
        .rows_affected();
        eprintln!(
            "Search index: {missing} new embeddings needed (batch size {}, concurrency {})",
            self.batch_size, self.concurrency
        );
        if missing == 0 {
            return Ok(());
        }
        sqlx::query("CREATE INDEX ON pending (hash)")
            .execute(&mut *db)
            .await?;
        let mut cursor = String::new();
        let mut workers = JoinSet::new();
        let mut failure = None;
        let mut saved = 0;
        let batches = missing.div_ceil(u64::from(self.batch_size));
        let mut dispatched = 0;
        loop {
            // Only HTTP runs in parallel. The session owning pending advances
            // one cursor and commits each result as soon as it arrives.
            while failure.is_none() && workers.len() < self.concurrency && dispatched < batches {
                let rows = sqlx::query_as::<_, (String, String)>(
                    "SELECT hash, input FROM pending WHERE hash > $1 ORDER BY hash LIMIT $2",
                )
                .bind(&cursor)
                .bind(i64::from(self.batch_size))
                .fetch_all(&mut *db)
                .await?;
                let (last, _) = rows.last().ok_or("Missing pending embedding batch")?;
                cursor.clone_from(last);
                let (hashes, inputs): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
                let provider = self.provider.clone();
                dispatched += 1;
                let batch = dispatched;
                workers.spawn(async move { (batch, hashes, provider.embed(&inputs).await) });
            }
            let Some(job) = workers.join_next().await else {
                break;
            };
            let (batch, hashes, result) = job?;
            let vectors = match result {
                Ok(vectors) => vectors,
                Err(err) => {
                    // Stop dispatching, but keep successful in-flight batches for restart.
                    failure.get_or_insert((batch, err));
                    continue;
                }
            };
            sqlx::query(
                "INSERT INTO search_embedding (hash, embedding)
                 SELECT * FROM unnest($1::text[], $2::vector[])",
            )
            .bind(&hashes)
            .bind(vectors)
            .execute(&mut *db)
            .await?;
            let previous = saved;
            saved += hashes.len();
            if previous / 320 != saved / 320 {
                eprintln!("Search index: embedded {saved}/{missing}");
            }
        }
        if let Some((batch, err)) = failure {
            return Err(format!(
                "batch {batch}/{batches} ({saved}/{missing} new embeddings saved): {err}"
            )
            .into());
        }
        Ok(())
    }
}

async fn stage(db: &mut PgConnection, rows: &mut Vec<Value>) -> SearchResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    sqlx::query("INSERT INTO stage SELECT * FROM jsonb_populate_recordset(NULL::stage, $1)")
        .bind(Json(&*rows))
        .execute(db)
        .await?;
    rows.clear();
    Ok(())
}
