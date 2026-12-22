mod conversation;
mod memory;
mod search;

use rmcp::{
    handler::server::router::tool::ToolRouter,
    model::{CallToolResult, ContentBlock},
};

use crate::{search::Search, server::McpServer};

impl McpServer {
    pub fn tool_router(memory_enabled: bool, search: Option<&Search>) -> ToolRouter<Self> {
        let mut router = Self::conversation_router();
        if memory_enabled {
            router.merge(Self::memory_router());
        }
        if let Some(search) = search {
            router.merge(Self::search_router());
            let tool = &mut router
                .map
                .get_mut("search")
                .expect("registered search tool")
                .attr;
            let description = tool.description.get_or_insert_default().to_mut();
            let sources = search.sources.keys().collect::<Vec<_>>();
            description.push_str(&format!(
                "\nAvailable conversation sources: {}",
                serde_json::json!(sources)
            ));
            let mut defaults = serde_json::json!(search.default_exclude);
            if let Some(fields) = defaults.as_object_mut() {
                fields.retain(|_, values| values.as_array().is_some_and(|items| !items.is_empty()));
            }
            if defaults != serde_json::json!({}) {
                description.push_str(&format!("\nDefault exclusions: {defaults}"));
            }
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
