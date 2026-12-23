use jiff::Timestamp;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::nullable_string;

pub const MAX_MESSAGES: u16 = 50;
pub const MAX_CONVERSATIONS: u16 = 50;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListConversationsArgs {
    /// Target page size across all sources. Ties at either edge are returned together.
    #[schemars(range(min = 1, max = MAX_CONVERSATIONS))]
    pub limit: u16,
    /// Only sessions updated strictly before this RFC 3339 timestamp.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Timestamp>,
    /// Only sessions updated strictly after this RFC 3339 timestamp.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Timestamp>,
    /// Center the page on this RFC 3339 timestamp within any supplied bounds.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub around: Option<Timestamp>,
    /// Keep matches. Each supplied array must be nonempty.
    #[serde(default)]
    pub include: ConversationFilters,
    /// Drop matches. An empty array clears the default exclusion for that field.
    #[serde(default)]
    pub exclude: ConversationFilters,
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConversationFilters {
    /// Conversation source IDs.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>", default)]
    pub source: Option<Vec<String>>,
    /// Conversation project IDs.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>", default)]
    pub project_id: Option<Vec<String>>,
    /// Session working directories, including subdirectories.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>", default)]
    pub directory: Option<Vec<String>>,
    /// Conversation session IDs.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>", default)]
    pub session_id: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
pub struct Conversations {
    pub conversations: Vec<Conversation>,
}

#[derive(sqlx::FromRow, Serialize, JsonSchema)]
pub struct Conversation {
    pub source: String,
    pub session_id: String,
    #[schemars(schema_with = "nullable_string")]
    pub title: Option<String>,
    #[schemars(schema_with = "nullable_string")]
    pub project_id: Option<String>,
    #[schemars(schema_with = "nullable_string")]
    pub directory: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip)]
    pub time_updated: i64,
}

impl Conversation {
    pub fn key(&self) -> (i64, &str, &str) {
        (self.time_updated, &self.source, &self.session_id)
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct ReadConversationArgs {
    /// Configured memory source ID (for example, opencode-main).
    pub source: String,
    /// The OpenCode session ID (ses_...).
    pub session_id: String,
    /// Maximum number of messages, counting each user or assistant message separately.
    #[schemars(range(min = 1, max = MAX_MESSAGES))]
    pub limit: u16,
    /// Only return messages older than this message ID in the same session.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// Only return messages newer than this message ID in the same session.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Include this message and its neighbors. Cannot be combined with before or after.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub around: Option<String>,
    /// Include tool names, status and short input previews. Tool-only messages count toward limit.
    #[serde(default)]
    pub tool_summaries: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct GetTurnArgs {
    /// Configured memory source ID (for example, opencode-main).
    pub source: String,
    /// The OpenCode session ID (ses_...).
    pub session_id: String,
    /// Any user or assistant message ID (msg_...) in the target turn.
    pub message_id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadAttachmentArgs {
    pub source: String,
    pub session_id: String,
    /// ID of the user message containing the attachment.
    pub message_id: String,
    /// Zero-based attachment index shown in the message's contents.
    pub index: u32,
}

pub struct Attachment {
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize, JsonSchema)]
pub struct ConversationPage {
    pub session: Session,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    pub older: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String", default)]
    pub newer: Option<String>,
    pub messages: Vec<Message>,
}

#[derive(Serialize, JsonSchema)]
pub struct ConversationTurn {
    pub session: Session,
    pub turn: Turn,
    pub messages: Vec<Message>,
}

#[derive(Serialize, JsonSchema)]
pub struct Session {
    pub source: String,
    pub id: String,
    #[schemars(schema_with = "nullable_string")]
    pub title: Option<String>,
    pub created_at: String,
    /// Last session update, including metadata changes such as renames.
    pub updated_at: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Turn {
    pub boundary: &'static str,
    /// Creation time of the first user or assistant message in the turn (UTC).
    pub time: String,
    /// The recorded idle outcome, or "open" if the turn has no closing marker.
    pub status: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Message {
    pub id: String,
    pub role: String,
    /// Message creation time (UTC).
    pub time: String,
    pub contents: Vec<Content>,
}

#[derive(Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Content {
    Text {
        text: String,
    },
    Attachment {
        index: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String", default)]
        name: Option<String>,
        mime: String,
        /// Decoded size in bytes. Omitted if the attachment is unavailable.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "u64", default)]
        size: Option<u64>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        #[schemars(default)]
        unavailable: bool,
    },
    #[serde(rename = "tool_summary")]
    ToolSummary {
        name: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String", default)]
        input_preview: Option<String>,
    },
    Tool {
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String", default)]
        call_id: Option<String>,
        name: String,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "ToolInput", default)]
        input: Option<ToolInput>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        output: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Map<String, Value>", default)]
        error: Option<Map<String, Value>>,
    },
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ToolInput {
    Arguments(Map<String, Value>),
    Streaming(String),
}
