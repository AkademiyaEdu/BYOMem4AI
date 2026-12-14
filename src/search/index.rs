use std::collections::BTreeMap;

use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, types::Json};
use tokio::task::JoinSet;

use super::{Search, SearchResult, chunk};
use crate::{adapters::opencode::OpenCode, memory::Memory, types::search::NodeRef};

impl Search {
    pub async fn build(
        &self,
        memory: &Memory,
        sources: &BTreeMap<String, OpenCode>,
    ) -> SearchResult<()> {
        // A dedicated session owns the startup lock and temporary tables. Dropping
        // it also releases them on error, without pinning a transaction during HTTP.
        let mut db = self.pool.acquire().await?.detach();
        sqlx::query("SELECT pg_advisory_lock(hashtextextended('byomem4ai:search', 0))")
            .execute(&mut db)
            .await?;
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&mut db)
            .await?;
        let mut rows = Vec::new();
        for node in memory.live_nodes().await? {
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
                stage(&mut db, &mut rows).await?;
            }
        }
        for (name, source) in sources {
            for id in source.session_ids().await? {
                for turn in source.completed_turns(&id).await? {
                    for (ordinal, part) in chunk::split("", &turn.text).into_iter().enumerate() {
                        rows.push(json!({
                            "kind": "conversation", "source": name, "document": turn.idle_id,
                            "ordinal": ordinal, "location": turn.location, "preview": part.preview,
                            "hash": self.provider.hash(&part.input), "input": part.input
                        }));
                    }
                    if rows.len() >= 512 {
                        stage(&mut db, &mut rows).await?;
                    }
                }
            }
        }
        stage(&mut db, &mut rows).await?;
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
        let changes = sqlx::query(
            "INSERT INTO search_chunk AS c
             SELECT kind, source, document, ordinal, location, preview, hash FROM stage
             ON CONFLICT (kind, source, document, ordinal) DO UPDATE
             SET hash = excluded.hash, location = excluded.location, preview = excluded.preview
             WHERE c.hash <> excluded.hash OR c.location <> excluded.location
                OR c.preview <> excluded.preview",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM search_embedding e WHERE NOT EXISTS (
                SELECT 1 FROM search_chunk c WHERE c.hash = e.hash
             )",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        eprintln!(
            "Search index ready: {} chunks inserted or updated",
            changes.rows_affected()
        );
        Ok(())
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
    sqlx::query("INSERT INTO stage SELECT * FROM jsonb_populate_recordset(NULL::stage, $1)")
        .bind(Json(&*rows))
        .execute(db)
        .await?;
    rows.clear();
    Ok(())
}
