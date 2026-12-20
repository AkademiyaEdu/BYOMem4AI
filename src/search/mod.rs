pub mod chunk;
mod index;
mod jobs;
mod provider;

use std::{
    collections::BTreeMap,
    error::Error,
    sync::{Arc, OnceLock},
};

use jiff::{RoundMode, Timestamp, TimestampRound, Unit};
use pgvector::Vector;
use serde::de::DeserializeOwned;
use sqlx::{PgPool, types::Json};
use tokio::time::sleep;

use self::{jobs::Jobs, provider::Provider};
use crate::{
    adapters::opencode::OpenCode,
    config::SearchConfig,
    memory::{Memory, is_connection_error},
    types::search::{Hit, SearchArgs, SearchResults},
};

type SearchResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

struct SearchFilter {
    vector: Option<Vector>,
    since: Option<String>,
    until: Option<String>,
}

// Both sources store fixed-width UTC milliseconds. Rounding both bounds up
// preserves [since, until) even when the caller supplies sub-millisecond times.
fn time_bound(time: Timestamp) -> SearchResult<String> {
    let time = time.round(
        TimestampRound::new()
            .smallest(Unit::Millisecond)
            .mode(RoundMode::Ceil),
    )?;
    Ok(format!("{time:.3}"))
}

pub struct Search {
    pool: PgPool,
    provider: Arc<Provider>,
    batch_size: u16,
    concurrency: usize,
    ready: OnceLock<bool>,
    jobs: Jobs,
}

impl Search {
    pub fn start(
        config: SearchConfig,
        memory: &Memory,
        sources: Arc<BTreeMap<String, OpenCode>>,
    ) -> Result<Arc<Self>, Box<dyn Error>> {
        let search = Arc::new(Self {
            pool: memory.pool.clone(),
            batch_size: config.batch_size.map_or(32, |n| n.get()),
            concurrency: config.concurrency.map_or(12, |n| usize::from(n.get())),
            provider: Arc::new(Provider::new(config)?),
            ready: OnceLock::new(),
            jobs: Jobs::default(),
        });
        let memory = memory.clone();
        let worker = search.clone();
        tokio::spawn(async move {
            while let Err(error) = worker.build(&memory, &sources).await {
                if !error
                    .downcast_ref::<sqlx::Error>()
                    .is_some_and(is_connection_error)
                {
                    let _ = worker.ready.set(false);
                    eprintln!("Search indexing failed: {error}");
                    return;
                }
                // The disconnected session owned the temporary tables and advisory lock.
                eprintln!(
                    "PostgreSQL connection lost during indexing: {error}; retrying in {} ms",
                    memory.retry_interval.as_millis()
                );
                sleep(memory.retry_interval).await;
            }
            let _ = worker.ready.set(true);
            worker.run_jobs(&memory, &sources).await;
        });
        Ok(search)
    }

    pub async fn query(&self, args: SearchArgs) -> SearchResult<SearchResults> {
        match self.ready.get() {
            None => return Err("Search index is still building; retry later".into()),
            Some(false) => {
                return Err("Search indexing failed; check server logs and restart".into());
            }
            Some(true) => {}
        }
        let filter = SearchFilter {
            since: args.since.map(time_bound).transpose()?,
            until: args.until.map(time_bound).transpose()?,
            vector: match args.query {
                Some(query) => self.provider.embed(&[query]).await?.pop(),
                None => None,
            },
        };
        Ok(SearchResults {
            conversations: self
                .hits(
                    &filter,
                    "conversation",
                    args.source.as_deref(),
                    args.conversations,
                )
                .await?,
            memories: self.hits(&filter, "memory", None, args.memories).await?,
            dreams: self.hits(&filter, "dreams", None, args.dreams).await?,
        })
    }

    async fn hits<T: DeserializeOwned + Send + Unpin + 'static>(
        &self,
        filter: &SearchFilter,
        kind: &str,
        source: Option<&str>,
        limit: Option<u16>,
    ) -> SearchResult<Option<Vec<Hit<T>>>> {
        let Some(limit) = limit else {
            return Ok(None);
        };
        // Prefer the original session, then the oldest surviving fork. Memory
        // nodes have no turn key and remain distinct by document ID.
        let Some(query) = &filter.vector else {
            let rows = sqlx::query_as::<_, (Json<T>, String)>(
                r#"SELECT DISTINCT ON ((location->>'time') COLLATE "C", source, COALESCE(turn_key, document))
                          location, preview FROM search_chunk
                   WHERE kind = $1 AND ordinal = 0 AND ($2::text IS NULL OR source = $2)
                     AND ($3::text IS NULL OR (location->>'time') COLLATE "C" >= $3)
                     AND ($4::text IS NULL OR (location->>'time') COLLATE "C" < $4)
                   ORDER BY (location->>'time') COLLATE "C", source, COALESCE(turn_key, document),
                            forked_at NULLS FIRST, document
                   LIMIT NULLIF($5, 0)"#,
            )
            .bind(kind)
            .bind(source)
            .bind(&filter.since)
            .bind(&filter.until)
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await?;
            return Ok(Some(
                rows.into_iter()
                    .map(|(Json(location), preview)| Hit {
                        location,
                        preview,
                        similarity: None,
                    })
                    .collect(),
            ));
        };
        // Rank one chunk per document. Fetch the (potentially large) previews
        // only after LIMIT, so they never have to be sorted or spilled to disk.
        let rows = sqlx::query_as::<_, (Json<T>, String, f64)>(
            r#"WITH ranked AS (
                SELECT DISTINCT ON (c.source, COALESCE(c.turn_key, c.document))
                       c.source, c.document, c.ordinal, e.embedding <=> $1 AS distance
                FROM search_chunk c JOIN search_embedding e ON e.hash = c.hash
                WHERE c.kind = $2 AND ($3::text IS NULL OR c.source = $3)
                  AND ($5::text IS NULL OR (c.location->>'time') COLLATE "C" >= $5)
                  AND ($6::text IS NULL OR (c.location->>'time') COLLATE "C" < $6)
                ORDER BY c.source, COALESCE(c.turn_key, c.document), distance,
                         c.forked_at NULLS FIRST, c.document, c.ordinal
             ), best AS (
                SELECT * FROM ranked ORDER BY distance, source, document LIMIT $4
             )
             SELECT c.location, c.preview, 1 - best.distance
             FROM best JOIN search_chunk c USING (source, document, ordinal)
             WHERE c.kind = $2 ORDER BY best.distance, best.source, best.document"#,
        )
        .bind(query)
        .bind(kind)
        .bind(source)
        .bind(i64::from(limit))
        .bind(&filter.since)
        .bind(&filter.until)
        .fetch_all(&self.pool)
        .await?;
        Ok(Some(
            rows.into_iter()
                .map(|(Json(location), preview, similarity)| Hit {
                    location,
                    preview,
                    similarity: Some(similarity),
                })
                .collect(),
        ))
    }
}
