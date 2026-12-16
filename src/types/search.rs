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
    pub query: String,
    /// Number of completed conversation turns to return. Omit to skip.
    #[serde(default)]
    pub conversations: u16,
    /// Number of memory nodes outside dreams to return. Omit to skip.
    #[serde(default)]
    pub memories: u16,
    /// Number of nodes under dreams to return. Omit to skip.
    #[serde(default)]
    pub dreams: u16,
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
    pub similarity: f64,
    /// Original text of the highest-scoring chunk.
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
