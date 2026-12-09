use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
struct HelloArgs {
    #[schemars(length(min = 1))]
    name: String,
}

#[tool_router(router = hello_router, vis = "pub(super)")]
impl McpServer {
    #[tool(description = "Return a greeting for the given name.")]
    async fn hello(&self, Parameters(args): Parameters<HelloArgs>) -> CallToolResult {
        let name = args.name;
        if name.is_empty() {
            return tool_error("name must not be empty");
        }

        CallToolResult::success(vec![ContentBlock::text(format!("Hello, {name}!"))])
    }
}
