use std::collections::BTreeMap;

use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, types::Json};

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
        eprintln!("Search index: {missing} new embeddings needed");
        sqlx::query("CREATE INDEX ON pending (hash)")
            .execute(&mut *db)
            .await?;
        let mut cursor = String::new();
        let mut count = 0;
        let mut batch = 0;
        loop {
            let rows = sqlx::query_as::<_, (String, String)>(
                "SELECT hash, input FROM pending WHERE hash > $1 ORDER BY hash LIMIT 32",
            )
            .bind(&cursor)
            .fetch_all(&mut *db)
            .await?;
            let Some((last, _)) = rows.last() else { break };
            cursor.clone_from(last);
            let (hashes, inputs): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
            batch += 1;
            let vectors = self.provider.embed(&inputs).await.map_err(|err| {
                format!("batch {batch} ({count}/{missing} new embeddings saved): {err}")
            })?;
            sqlx::query(
                "INSERT INTO search_embedding (hash, embedding)
                 SELECT * FROM unnest($1::text[], $2::vector[])",
            )
            .bind(&hashes)
            .bind(vectors)
            .execute(&mut *db)
            .await?;
            count += hashes.len();
            if count % 320 == 0 {
                eprintln!("Search index: embedded {count}/{missing}");
            }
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
