mod create_memory;
mod delete_memory;
mod get_turn;
mod hello;
mod list_memory;
mod move_memory;
mod read_conversation;
mod read_memory;
pub mod update_memory;

use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, ContentBlock},
};

use crate::server::McpServer;

impl McpServer {
    pub fn tool_router(&self) -> ToolRouter<Self> {
        let tools =
            Self::hello_router() + Self::read_conversation_router() + Self::get_turn_router();
        if self.memory().is_err() {
            return tools;
        }
        tools
            + Self::list_memory_router()
            + Self::read_memory_router()
            + Self::create_memory_router()
            + Self::update_memory_router()
            + Self::move_memory_router()
            + Self::delete_memory_router()
    }
}

fn tool_success(message: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(message)])
}

fn tool_error(message: impl ToString) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_string())])
}
