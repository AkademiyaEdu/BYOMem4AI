use std::{
    error::Error,
    time::{Duration, SystemTime},
};

use pgvector::Vector;
use reqwest::{Client, StatusCode, Url, header::RETRY_AFTER, redirect::Policy};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep_until},
};

use super::SearchResult;
use crate::config::SearchConfig;

pub struct Provider {
    client: Client,
    endpoint: Url,
    model: String,
    key: Option<String>,
    spacing: Duration,
    next_request: Mutex<Instant>,
}

#[derive(Deserialize)]
struct Response {
    data: Vec<Embedding>,
}

#[derive(Deserialize)]
struct Embedding {
    index: usize,
    embedding: Vec<f32>,
}

impl Provider {
    pub fn new(config: SearchConfig) -> Result<Self, Box<dyn Error>> {
        let endpoint = Url::parse(&format!(
            "{}/embeddings",
            config.base_url.trim_end_matches('/')
        ))?;
        if !matches!(endpoint.scheme(), "http" | "https") || config.model.trim().is_empty() {
            return Err("search requires an HTTP(S) base_url and a model".into());
        }
        if config
            .api_key
            .as_ref()
            .is_some_and(|key| key.trim().is_empty())
        {
            return Err("search.api_key must not be empty".into());
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(Policy::none())
            .build()?;
        Ok(Self {
            client,
            endpoint,
            model: config.model,
            key: config.api_key,
            spacing: config.max_rps.map_or(Duration::ZERO, |rps| {
                Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(rps.get())))
            }),
            next_request: Mutex::new(Instant::now()),
        })
    }

    async fn wait_for_slot(&self) {
        loop {
            let mut next = self.next_request.lock().await;
            let now = Instant::now();
            if now >= *next {
                *next = now + self.spacing;
                return;
            }
            let deadline = *next;
            drop(next);
            // A concurrent 429 can extend the shared deadline while we sleep.
            sleep_until(deadline).await;
        }
    }

    pub fn hash(&self, input: &str) -> String {
        // Keys may rotate without invalidating the embedding space.
        let digest = Sha256::new()
            .chain_update(self.endpoint.as_str())
            .chain_update([0])
            .chain_update(&self.model)
            .chain_update([0])
            .chain_update(input);
        hex::encode(digest.finalize())
    }

    fn request_error(&self, error: reqwest::Error) -> String {
        // The URL can contain credentials. Keep the origin and follow the
        // transport's error chain down to the resolver, socket or TLS error.
        let error = error.without_url();
        let origin = self.endpoint.origin().ascii_serialization();
        let mut message = format!("Embedding API {origin}: {error}");
        let mut cause = error.source();
        while let Some(err) = cause {
            message.push_str(": ");
            // Serde's error text can quote data from the response.
            if let Some(json) = err.downcast_ref::<serde_json::Error>() {
                message.push_str(&format!(
                    "invalid embedding response at line {}, column {}",
                    json.line(),
                    json.column()
                ));
                break;
            }
            message.push_str(&err.to_string());
            cause = err.source();
        }
        message
    }

    pub async fn embed(&self, input: &[String]) -> SearchResult<Vec<Vector>> {
        let mut delay = 1;
        let response = loop {
            let mut req = self
                .client
                .post(self.endpoint.clone())
                .json(&json!({"model": self.model, "input": input}));
            if let Some(key) = &self.key {
                req = req.bearer_auth(key);
            }
            self.wait_for_slot().await;
            let response = req.send().await.map_err(|err| self.request_error(err))?;
            let status = response.status();
            if status.is_success() {
                break response
                    .json::<Response>()
                    .await
                    .map_err(|err| self.request_error(err))?;
            }
            let throttled = status == StatusCode::TOO_MANY_REQUESTS;
            if !throttled && !status.is_server_error() {
                let origin = self.endpoint.origin().ascii_serialization();
                return Err(format!("Embedding API {origin} returned HTTP {status}").into());
            }
            let wait = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(retry_after)
                .unwrap_or_else(|| {
                    let jitter = getrandom::u32().unwrap_or_default() % 500;
                    Duration::from_secs(delay) + Duration::from_millis(u64::from(jitter))
                });
            let until = Instant::now()
                .checked_add(wait)
                .ok_or("Invalid Retry-After duration")?;
            // Other batches must honor a 429 even if this batch is out of retries.
            if throttled {
                let mut next = self.next_request.lock().await;
                *next = (*next).max(until);
            }
            if delay > 8 {
                let origin = self.endpoint.origin().ascii_serialization();
                return Err(
                    format!("Embedding API {origin} returned HTTP {status} after retries").into(),
                );
            }
            if !throttled {
                sleep_until(until).await;
            }
            delay *= 2;
        };
        // OpenAI-compatible servers may return the batch in a different order.
        let mut data = response.data;
        data.sort_unstable_by_key(|item| item.index);
        let dim = data.first().map_or(0, |item| item.embedding.len());
        if data.len() != input.len()
            || dim == 0
            || data.iter().enumerate().any(|(i, item)| {
                item.index != i
                    || item.embedding.len() != dim
                    || item.embedding.iter().any(|x| !x.is_finite())
                    || item.embedding.iter().all(|x| *x == 0.0)
            })
        {
            return Err("Embedding API returned invalid vectors or indices".into());
        }
        Ok(data
            .into_iter()
            .map(|item| Vector::from(item.embedding))
            .collect())
    }
}

fn retry_after(value: &str) -> Option<Duration> {
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}
