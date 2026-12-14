use std::{error::Error, time::Duration};

use pgvector::Vector;
use reqwest::{Client, StatusCode, Url, redirect::Policy};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::SearchResult;
use crate::config::SearchConfig;

pub struct Provider {
    client: Client,
    endpoint: Url,
    model: String,
    key: Option<String>,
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
        })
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
            let response = req.send().await.map_err(|err| self.request_error(err))?;
            let status = response.status();
            if status.is_success() {
                break response
                    .json::<Response>()
                    .await
                    .map_err(|err| self.request_error(err))?;
            }
            if delay > 8 || !(status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()) {
                let origin = self.endpoint.origin().ascii_serialization();
                return Err(format!("Embedding API {origin} returned HTTP {status}").into());
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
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
