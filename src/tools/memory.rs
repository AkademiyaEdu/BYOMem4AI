use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    tool, tool_router,
};

use super::{tool_error, tool_success};
use crate::{server::McpServer, types::memory::*};

#[tool_router(router = memory_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "Browse long-term memory before reading or editing it. Returns one \
        catalog per query in request order, with only children and summaries. \
        [name] has children; omit brackets from paths. A string is \
        a summary and null means no summary. Objects contain children and/or metadata: \
        __summary__ is the node summary, __no_content__ means it has no body. Even branches \
        can have bodies. Use read_memory for Markdown."
    )]
    async fn list_memory(
        &self,
        Parameters(args): Parameters<ListMemoryArgs>,
    ) -> Result<Json<Catalogs>, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .list(&args.queries)
            .await
            .map(Json)
            .map_err(tool_error)
    }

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

    #[tool(
        description = "Update one existing memory atomically. Choose at most one body operation: \
        edits for ordered literal replacements, append to add Markdown without reading first, \
        or content to replace the whole body after reading it. Each edit requires a unique \
        match by default. Dangerous: use replace_all only after reading the full body and \
        verifying every match should change. If a match fails, reread before retrying. \
        Summary can be updated separately or with any operation. Pass null to clear summary \
        or content. Children are preserved."
    )]
    async fn update_memory(
        &self,
        Parameters(args): Parameters<UpdateMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .update(
                &args.path,
                args.summary,
                args.content,
                args.append,
                args.edits,
            )
            .await
            .map_err(tool_error)?;
        Ok(tool_success(format!("Updated {}", args.path)))
    }

    #[tool(
        description = "Apply a V4A patch atomically to Markdown memory bodies. Use memory paths, \
        not filesystem paths. Start with *** Begin Patch and end with *** End Patch. \
        Use *** Add File: path with +lines, *** Delete File: path, or *** Update File: path \
        with optional *** Move to: destination followed by changes. Parents must exist; \
        destinations must be unused. Only leaf nodes can move or be deleted. Summaries are \
        unchanged. Separate changes with @@ or @@ anchor; prefix context lines with a space, \
        removals with - and additions with +. A change containing only +lines appends. \
        Use *** End of File to match the tail. Match exactly, then retry with normalized \
        quotes, dashes and spaces. Returns the affected paths and unified diff."
    )]
    async fn patch(
        &self,
        Parameters(args): Parameters<PatchMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .patch(&args.patch_text)
            .await
            .map(tool_success)
            .map_err(tool_error)
    }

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
