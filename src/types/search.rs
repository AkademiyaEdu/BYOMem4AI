use jiff::Timestamp;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexJobArgs {
    pub source: String,
    pub session_id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchArgs {
    /// Natural-language question or description to look up.
    /// Omit for chronological results instead of semantic ranking.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Inclusive creation time, e.g. 2026-12-18T00:00:00+08:00.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// Exclusive creation time, e.g. 2026-12-19T00:00:00+08:00.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub until: Option<Timestamp>,
    /// Number of completed conversation turns to return. Omit to skip.
    #[schemars(with = "u16", default, skip_serializing_if = "Option::is_none")]
    pub conversations: Option<u16>,
    /// Number of memory nodes outside dreams to return. Omit to skip.
    #[schemars(with = "u16", default, skip_serializing_if = "Option::is_none")]
    pub memories: Option<u16>,
    /// Number of nodes under dreams to return. Omit to skip.
    #[schemars(with = "u16", default, skip_serializing_if = "Option::is_none")]
    pub dreams: Option<u16>,
    /// Restrict conversations to this source. Omit to search all sources.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SearchResults {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Hit<TurnRef>>", default)]
    pub conversations: Option<Vec<Hit<TurnRef>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Hit<NodeRef>>", default)]
    pub memories: Option<Vec<Hit<NodeRef>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<Hit<NodeRef>>", default)]
    pub dreams: Option<Vec<Hit<NodeRef>>>,
}

#[derive(Serialize, JsonSchema)]
pub struct Hit<T> {
    #[serde(flatten)]
    pub location: T,
    /// Cosine similarity, only present for semantic searches.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64", default)]
    pub similarity: Option<f64>,
    /// Original text of the highest-scoring chunk.
    /// For chronological results, the first chunk instead.
    pub preview: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct TurnRef {
    pub source: String,
    pub session_id: String,
    pub message_id: String,
    #[schemars(schema_with = "super::nullable_string")]
    pub title: Option<String>,
    /// Turn creation time (UTC), even if the matching text comes later.
    pub time: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct NodeRef {
    pub path: String,
    /// Memory creation time (UTC), not the indexing time.
    pub time: String,
    #[schemars(schema_with = "super::nullable_string")]
    pub summary: Option<String>,
}
