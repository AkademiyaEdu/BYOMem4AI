pub mod chunk;
mod index;
mod jobs;
mod provider;

use std::{
    collections::BTreeMap,
    error::Error,
    sync::{Arc, OnceLock},
};

use pgvector::Vector;
use serde::de::DeserializeOwned;
use sqlx::{PgPool, types::Json};

use self::{jobs::Jobs, provider::Provider};
use crate::{
    adapters::opencode::OpenCode,
    config::SearchConfig,
    memory::Memory,
    types::search::{Hit, SearchArgs, SearchResults},
};

type SearchResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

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
            let result = worker.build(&memory, &sources).await;
            let _ = worker.ready.set(result.is_ok());
            if let Err(error) = result {
                eprintln!("Search indexing failed: {error}");
                return;
            }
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
        let vectors = self.provider.embed(&[args.query]).await?;
        let query = &vectors[0];
        Ok(SearchResults {
            conversations: self
                .hits(
                    query,
                    "conversation",
                    args.source.as_deref(),
                    args.conversations,
                )
                .await?,
            memories: self.hits(query, "memory", None, args.memories).await?,
            dreams: self.hits(query, "dreams", None, args.dreams).await?,
        })
    }

    async fn hits<T: DeserializeOwned + Send + Unpin + 'static>(
        &self,
        query: &Vector,
        kind: &str,
        source: Option<&str>,
        limit: u16,
    ) -> SearchResult<Option<Vec<Hit<T>>>> {
        if limit == 0 {
            return Ok(None);
        }
        // Rank one chunk per document. Fetch the (potentially large) previews
        // only after LIMIT, so they never have to be sorted or spilled to disk.
        let rows = sqlx::query_as::<_, (Json<T>, String, f64)>(
            "WITH ranked AS (
                SELECT DISTINCT ON (c.source, c.document)
                       c.source, c.document, c.ordinal, e.embedding <=> $1 AS distance
                FROM search_chunk c JOIN search_embedding e ON e.hash = c.hash
                WHERE c.kind = $2 AND ($3::text IS NULL OR c.source = $3)
                ORDER BY c.source, c.document, distance, c.ordinal
             ), best AS (
                SELECT * FROM ranked ORDER BY distance, source, document LIMIT $4
             )
             SELECT c.location, c.preview, 1 - best.distance
             FROM best JOIN search_chunk c USING (source, document, ordinal)
             WHERE c.kind = $2 ORDER BY best.distance, best.source, best.document",
        )
        .bind(query)
        .bind(kind)
        .bind(source)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        Ok(Some(
            rows.into_iter()
                .map(|(Json(location), preview, similarity)| Hit {
                    location,
                    preview,
                    similarity,
                })
                .collect(),
        ))
    }
}
