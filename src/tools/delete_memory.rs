use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router,
};
use serde::Deserialize;

use super::{tool_error, tool_success};
use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteMemoryArgs {
    path: String,
    /// Set true to also delete all descendants. Defaults to false.
    #[serde(default)]
    recursive: bool,
}

#[tool_router(router = delete_memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Soft-delete a memory. Fails if it has children unless recursive is true."
    )]
    async fn delete_memory(
        &self,
        Parameters(args): Parameters<DeleteMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        let count = self
            .memory()
            .map_err(tool_error)?
            .delete(&args.path, args.recursive)
            .await
            .map_err(tool_error)?;
        Ok(tool_success(format!(
            "Deleted {count} node(s) at {}",
            args.path
        )))
    }
}
