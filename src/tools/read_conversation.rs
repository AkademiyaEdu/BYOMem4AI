use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::{adapters::opencode::ConversationPage, server::McpServer};

const MAX_MESSAGES: u16 = 50;

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadConversationArgs {
    /// The OpenCode session ID (ses_...).
    session_id: String,
    /// Maximum number of messages, counting each user or assistant message separately.
    #[schemars(range(min = 1, max = MAX_MESSAGES))]
    limit: u16,
    /// Only return messages older than this message ID in the same session.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    /// Only return messages newer than this message ID in the same session.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
    /// Include tool calls with their inputs, text outputs, and errors. Defaults to false.
    #[serde(default)]
    include_tools: bool,
}

#[tool_router(router = read_conversation_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Read original user and assistant messages from an OpenCode session in \
        chronological order. By default, tool calls and tool-only messages are omitted. Set \
        include_tools to include tool details. With no bounds, return the latest page. Bounds \
        are exclusive message IDs. To page through an interval, keep before and include_tools \
        unchanged and set after to newer until it is omitted. Use older as before to page back."
    )]
    async fn read_conversation(
        &self,
        Parameters(args): Parameters<ReadConversationArgs>,
    ) -> Result<Json<ConversationPage>, CallToolResult> {
        if !(1..=MAX_MESSAGES).contains(&args.limit) {
            return Err(tool_error(format!(
                "limit must be between 1 and {MAX_MESSAGES}"
            )));
        }
        self.opencode
            .read_conversation(
                &args.session_id,
                args.limit,
                args.before.as_deref(),
                args.after.as_deref(),
                args.include_tools,
            )
            .await
            .map(Json)
            .map_err(tool_error)
    }
}
