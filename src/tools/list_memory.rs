use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router,
};
use serde::Deserialize;

use super::tool_error;
use crate::server::McpServer;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListMemoryArgs {
    /// Parent path, e.g. project/BYOMem4AI. Defaults to the root (/).
    #[serde(default = "root")]
    path: String,
    /// Number of child levels to show. Defaults to 2.
    #[serde(default = "default_depth")]
    #[schemars(range(min = 1))]
    depth: i32,
}

fn root() -> String {
    "/".into()
}

fn default_depth() -> i32 {
    2
}

#[tool_router(router = list_memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Browse long-term memory before reading or editing it. Returns only \
        children and summaries. [name] has children; omit brackets from paths. A string is \
        a summary and null means no summary. Objects contain children and/or metadata: \
        __summary__ is the node summary, __no_content__ means it has no body. Even branches \
        can have bodies. Use read_memory for Markdown."
    )]
    async fn list_memory(
        &self,
        Parameters(args): Parameters<ListMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .list(&args.path, args.depth)
            .await
            .map(CallToolResult::structured)
            .map_err(tool_error)
    }
}
