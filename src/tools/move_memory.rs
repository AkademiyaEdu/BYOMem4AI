use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router,
};
use serde::Deserialize;

use super::{tool_error, tool_success};
use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveMemoryArgs {
    /// Current full path.
    path: String,
    /// New full path, including the desired node name.
    destination: String,
}

#[tool_router(router = move_memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Move or rename a memory together with its descendants. The new parent \
        must exist, outside the subtree. Never overwrites an existing node."
    )]
    async fn move_memory(
        &self,
        Parameters(args): Parameters<MoveMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .move_node(&args.path, &args.destination)
            .await
            .map_err(tool_error)?;
        Ok(tool_success(format!(
            "Moved {} to {}",
            args.path, args.destination
        )))
    }
}
