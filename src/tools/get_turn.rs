use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::{adapters::opencode::ConversationTurn, server::McpServer};

#[derive(Deserialize, schemars::JsonSchema)]
struct GetTurnArgs {
    /// Configured memory source ID (for example, opencode-main).
    source: String,
    /// The OpenCode session ID (ses_...).
    session_id: String,
    /// Any user or assistant message ID (msg_...) in the target turn.
    message_id: String,
}

#[tool_router(router = get_turn_router, vis = "pub")]
impl McpServer {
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
