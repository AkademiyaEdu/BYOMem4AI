mod conversation;
mod memory;
mod search;

use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, ContentBlock},
};

use crate::server::McpServer;

impl McpServer {
    pub fn tool_router(memory_enabled: bool, search_enabled: bool) -> ToolRouter<Self> {
        let mut router = Self::conversation_router();
        if memory_enabled {
            router.merge(Self::memory_router());
        }
        if search_enabled {
            router.merge(Self::search_router());
        }
        router
    }
}

fn tool_success(message: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(message)])
}

fn tool_error(message: impl ToString) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_string())])
}
