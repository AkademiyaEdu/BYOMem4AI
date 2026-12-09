use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_router,
};
use serde::Deserialize;

use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
struct HelloArgs {
    #[schemars(length(min = 1))]
    name: String,
}

#[tool_router(vis = "pub(super)")]
impl McpServer {
    #[tool(description = "Return a greeting for the given name.")]
    async fn hello(&self, Parameters(args): Parameters<HelloArgs>) -> CallToolResult {
        let name = args.name;
        if name.is_empty() {
            return CallToolResult::error(vec![ContentBlock::text("name must not be empty")]);
        }

        CallToolResult::success(vec![ContentBlock::text(format!("Hello, {name}!"))])
    }
}
