use std::{env, error::Error, time::Duration};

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
        let key = config
            .api_key_env
            .map(|name| {
                env::var(&name)
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| format!("Missing embedding API key in {name}"))
            })
            .transpose()?;
        let client = Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(Policy::none())
            .build()?;
        Ok(Self {
            client,
            endpoint,
            model: config.model,
            key,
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
            let response = req.send().await?;
            let status = response.status();
            if status.is_success() {
                break response.json::<Response>().await?;
            }
            if delay > 8 || !(status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()) {
                return Err(format!("Embedding API returned {status}").into());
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
