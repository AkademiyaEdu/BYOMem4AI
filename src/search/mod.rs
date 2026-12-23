pub mod chunk;
pub mod filter;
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
use sqlx::{PgPool, Postgres, QueryBuilder, types::Json};
use tokio::time::sleep;

use self::{filter::Filters, jobs::Jobs, provider::Provider};
use crate::{
    adapters::opencode::OpenCode,
    config::SearchConfig,
    memory::{Memory, is_connection_error},
    types::search::{Hit, SearchArgs, SearchFilters, SearchResults},
};

type SearchResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

struct SearchQuery<'a> {
    vector: Option<Vector>,
    since: Option<String>,
    until: Option<String>,
    filters: Filters<'a>,
}

impl SearchQuery<'_> {
    fn apply(&self, sql: &mut QueryBuilder<Postgres>, kind: &str) {
        sql.push(" WHERE c.kind = ").push_bind(kind);
        if let Some(since) = &self.since {
            sql.push(r#" AND (c.location->>'time') COLLATE "C" >= "#)
                .push_bind(since);
        }
        if let Some(until) = &self.until {
            sql.push(r#" AND (c.location->>'time') COLLATE "C" < "#)
                .push_bind(until);
        }
        self.filters.apply(sql, kind);
    }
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
    pub sources: Arc<BTreeMap<String, OpenCode>>,
    pub default_exclude: SearchFilters,
    pool: PgPool,
    provider: Arc<Provider>,
    batch_size: u16,
    concurrency: usize,
    ready: OnceLock<bool>,
    jobs: Jobs,
}

impl Search {
    pub fn start(
        mut config: SearchConfig,
        memory: &Memory,
        sources: Arc<BTreeMap<String, OpenCode>>,
    ) -> Result<Arc<Self>, Box<dyn Error>> {
        let mut default_exclude = std::mem::take(&mut config.default_exclude);
        default_exclude
            .normalize(&sources)
            .map_err(|err| format!("Invalid search.default_exclude: {err}"))?;
        let search = Arc::new(Self {
            sources,
            default_exclude,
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
            while let Err(error) = worker.build(&memory, &worker.sources).await {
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
            worker.run_jobs(&memory, &worker.sources).await;
        });
        Ok(search)
    }

    pub async fn query(&self, mut args: SearchArgs) -> SearchResult<SearchResults> {
        args.include.normalize(&self.sources)?;
        args.exclude.normalize(&self.sources)?;
        let filters = Filters::new(&args, &self.default_exclude)?;
        match self.ready.get() {
            None => return Err("Search index is still building; retry later".into()),
            Some(false) => {
                return Err("Search indexing failed; check server logs and restart".into());
            }
            Some(true) => {}
        }
        let query = SearchQuery {
            filters,
            since: args.since.map(time_bound).transpose()?,
            until: args.until.map(time_bound).transpose()?,
            vector: match &args.query {
                Some(query) => self
                    .provider
                    .embed(std::slice::from_ref(query))
                    .await?
                    .pop(),
                None => None,
            },
        };
        Ok(SearchResults {
            conversations: self
                .hits(&query, "conversation", args.conversations)
                .await?,
            memories: self.hits(&query, "memory", args.memories).await?,
        })
    }

    async fn hits<T: DeserializeOwned + Send + Unpin + 'static>(
        &self,
        query: &SearchQuery<'_>,
        kind: &str,
        limit: Option<u16>,
    ) -> SearchResult<Option<Vec<Hit<T>>>> {
        let Some(limit) = limit else {
            return Ok(None);
        };
        // Prefer the original session, then the oldest surviving fork. Memory
        // nodes have no turn key and remain distinct by document ID.
        let Some(vector) = &query.vector else {
            let mut sql = QueryBuilder::new(
                r#"SELECT DISTINCT ON ((location->>'time') COLLATE "C", source, COALESCE(turn_key, document))
                          location, preview FROM search_chunk c"#,
            );
            query.apply(&mut sql, kind);
            sql.push(
                r#" AND ordinal = 0
                   ORDER BY (location->>'time') COLLATE "C", source, COALESCE(turn_key, document),
                             forked_at NULLS FIRST, document"#,
            );
            if limit > 0 {
                sql.push(" LIMIT ").push_bind(i64::from(limit));
            }
            let rows = sql
                .build_query_as::<(Json<T>, String)>()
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
        let mut sql = QueryBuilder::new(
            r#"WITH ranked AS (
                SELECT DISTINCT ON (c.source, COALESCE(c.turn_key, c.document))
                       c.source, c.document, c.ordinal, e.embedding <=> "#,
        );
        sql.push_bind(vector).push(
            " AS distance
                FROM search_chunk c JOIN search_embedding e ON e.hash = c.hash",
        );
        query.apply(&mut sql, kind);
        sql.push(
            " ORDER BY c.source, COALESCE(c.turn_key, c.document), distance,
                          c.forked_at NULLS FIRST, c.document, c.ordinal
             ), best AS (
                SELECT * FROM ranked ORDER BY distance, source, document LIMIT ",
        )
        .push_bind(i64::from(limit))
        .push(
            ")
             SELECT c.location, c.preview, 1 - best.distance
             FROM best JOIN search_chunk c USING (source, document, ordinal)
             WHERE c.kind = ",
        )
        .push_bind(kind)
        .push(" ORDER BY best.distance, best.source, best.document");
        let rows = sql
            .build_query_as::<(Json<T>, String, f64)>()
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
