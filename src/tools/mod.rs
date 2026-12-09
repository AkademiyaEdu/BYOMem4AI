mod hello;
mod read_conversation;

use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, ContentBlock},
};

use crate::server::McpServer;

impl McpServer {
    pub(super) fn tool_router() -> ToolRouter<Self> {
        Self::hello_router() + Self::read_conversation_router()
    }
}

fn tool_error(message: impl ToString) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_string())])
}
