use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    tool, tool_router,
};

use super::tool_error;
use crate::{server::McpServer, types::search::*};

#[tool_router(router = search_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Semantic search of indexed conversations and memories. Request at least one positive \
        count: conversations, memories or dreams. Each category is ranked separately. \
        Returns one matching chunk per turn or node. Use get_turn or read_memory for context."
    )]
    async fn search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<Json<SearchResults>, CallToolResult> {
        if args.query.trim().is_empty() {
            return Err(tool_error("query must not be empty"));
        }
        if args.conversations == 0 && args.memories == 0 && args.dreams == 0 {
            return Err(tool_error("Request conversations, memories or dreams"));
        }
        if let Some(source) = &args.source {
            if args.conversations == 0 {
                return Err(tool_error("source requires conversations"));
            }
            self.source(source).map_err(tool_error)?;
        }
        self.search
            .as_ref()
            .ok_or_else(|| tool_error("Search is disabled"))?
            .query(args)
            .await
            .map(Json)
            .map_err(tool_error)
    }
}
