use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::{memory::Memories, server::McpServer};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadMemoryArgs {
    /// Full paths without directory brackets, e.g. ["project/BYOMem4AI", "user/preferences"].
    #[schemars(length(min = 1))]
    paths: Vec<String>,
}

#[tool_router(router = read_memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "After browsing with list_memory, read Markdown bodies in the requested \
        order. Does not expand descendants. A node without a body returns null."
    )]
    async fn read_memory(
        &self,
        Parameters(args): Parameters<ReadMemoryArgs>,
    ) -> Result<Json<Memories>, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .read(&args.paths)
            .await
            .map(Json)
            .map_err(tool_error)
    }
}
