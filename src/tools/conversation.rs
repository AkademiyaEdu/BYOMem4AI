use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::{
    adapters::opencode::{ConversationPage, ConversationTurn},
    server::McpServer,
};

const MAX_MESSAGES: u16 = 50;

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadConversationArgs {
    /// Configured memory source ID (for example, opencode-main).
    source: String,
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

#[derive(Deserialize, schemars::JsonSchema)]
struct GetTurnArgs {
    /// Configured memory source ID (for example, opencode-main).
    source: String,
    /// The OpenCode session ID (ses_...).
    session_id: String,
    /// Any user or assistant message ID (msg_...) in the target turn.
    message_id: String,
}

#[tool_router(router = conversation_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Read original user and assistant messages from an OpenCode session in \
        chronological order. Tool calls and tool-only messages are omitted. To inspect one \
        turn's tool calls, use get_turn with the same source and a returned message ID. With no \
        bounds, return the latest page. Bounds are exclusive message IDs. To page through an \
        interval, keep before unchanged and set after to newer until it is omitted. Use older \
        as before to page back."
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
        self.source(&args.source)
            .map_err(tool_error)?
            .read_conversation(
                &args.session_id,
                args.limit,
                args.before.as_deref(),
                args.after.as_deref(),
            )
            .await
            .map(Json)
            .map_err(tool_error)
    }

    #[tool(
        description = "Get the OpenCode turn containing a particular message, including user \
        prompts, assistant text, and tool calls with inputs, text outputs, and errors. Use \
        read_conversation to find the message first. Turns use OpenCode's idle markers. \
        A turn with no closing marker includes messages through the end of the session."
    )]
    async fn get_turn(
        &self,
        Parameters(args): Parameters<GetTurnArgs>,
    ) -> Result<Json<ConversationTurn>, CallToolResult> {
        self.source(&args.source)
            .map_err(tool_error)?
            .get_turn(&args.session_id, &args.message_id)
            .await
            .map(Json)
            .map_err(tool_error)
    }
}
