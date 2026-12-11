use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router,
};
use serde::Deserialize;

use super::{tool_error, tool_success};
use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct CreateMemoryArgs {
    /// Full new path, e.g. project/BYOMem4AI. Names of the form [name] or __name__ are reserved.
    path: String,
    /// Short description for list_memory.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Markdown body. Omit to create a node without a body.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

#[tool_router(router = create_memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Create one long-term memory node. Check list_memory first. The parent \
        must already exist and the new path must be unused. Any node can have children."
    )]
    async fn create_memory(
        &self,
        Parameters(args): Parameters<CreateMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .create(&args.path, args.summary, args.content)
            .await
            .map_err(tool_error)?;
        Ok(tool_success(format!("Created {}", args.path)))
    }
}
