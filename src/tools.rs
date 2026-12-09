use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_router,
};
use serde::Deserialize;

use crate::{
    opencode::{self, ConversationPage},
    server::McpServer,
};

const MAX_MESSAGES: u16 = 50;

#[derive(Deserialize, schemars::JsonSchema)]
struct HelloArgs {
    #[schemars(length(min = 1))]
    name: String,
}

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
}

fn tool_error(message: impl ToString) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_string())])
}

#[tool_router(vis = "pub(super)")]
impl McpServer {
    #[tool(description = "Return a greeting for the given name.")]
    async fn hello(&self, Parameters(args): Parameters<HelloArgs>) -> CallToolResult {
        let name = args.name;
        if name.is_empty() {
            return tool_error("name must not be empty");
        }

        CallToolResult::success(vec![ContentBlock::text(format!("Hello, {name}!"))])
    }

    #[tool(
        description = "Read original user and assistant messages from an OpenCode session in \
        chronological order, with text and tool summaries. With no bounds, return the latest \
        page. Bounds are exclusive message IDs. To page through an interval, keep before and set \
        after to the returned newer cursor until it is omitted. Use older as before to page back."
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
        let path = self.opencode_db_path.clone().ok_or_else(|| {
            tool_error("Set OPENCODE_DB_PATH to the OpenCode SQLite database path")
        })?;

        tokio::task::spawn_blocking(move || {
            opencode::read_conversation(
                &path,
                &args.session_id,
                args.limit,
                args.before.as_deref(),
                args.after.as_deref(),
            )
        })
        .await
        .map_err(tool_error)?
        .map(Json)
        .map_err(tool_error)
    }
}
