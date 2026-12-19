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
        description = "Search indexed turns and memory nodes by query and/or creation time. \
        Use since (inclusive) and until (exclusive) with Z or a UTC offset. With query, rank \
        by similarity within the time range. Without query, return the first chunk of each \
        turn or node, oldest first. Set at least one count: conversations, memories or dreams. \
        Omit a category to skip it. Zero means all, only with both bounds and no query. \
        Use get_turn or read_memory for context."
    )]
    async fn search(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<Json<SearchResults>, CallToolResult> {
        if args.query.as_ref().is_some_and(|q| q.trim().is_empty()) {
            return Err(tool_error("query must not be empty"));
        }
        if args.query.is_none() && args.since.is_none() && args.until.is_none() {
            return Err(tool_error("Provide query, since or until"));
        }
        if let (Some(since), Some(until)) = (args.since, args.until)
            && since >= until
        {
            return Err(tool_error("since must be earlier than until"));
        }
        let counts = [args.conversations, args.memories, args.dreams];
        if counts.iter().all(Option::is_none) {
            return Err(tool_error("Request conversations, memories or dreams"));
        }
        if counts.contains(&Some(0))
            && (args.query.is_some() || args.since.is_none() || args.until.is_none())
        {
            return Err(tool_error(
                "A zero count requires both since and until and no query",
            ));
        }
        if let Some(source) = &args.source {
            if args.conversations.is_none() {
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
