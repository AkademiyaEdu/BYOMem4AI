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
        can have bodies. Use read for Markdown."
    )]
    async fn list(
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
        description = "After browsing with list, read Markdown bodies in the requested \
        order. Does not expand descendants. A node without a body returns null."
    )]
    async fn read(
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
        description = "Create or update one memory. The parent must exist. A path alone creates \
        an empty node. Omitted fields are preserved; null clears a field. Provide content to \
        replace the body after reading it, or append to add a paragraph without reading first. \
        May also set just the summary. Returns a unified diff."
    )]
    async fn write(
        &self,
        Parameters(args): Parameters<WriteMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .write(args)
            .await
            .map(tool_success)
            .map_err(tool_error)
    }

    #[tool(
        description = "Edit an existing memory body atomically with ordered literal \
        replacements. Each old_string must have a unique \
        match by default. Dangerous: use replace_all only after reading the full body and \
        verifying every match should change. If a match fails, reread before retrying. \
        Optionally set or clear the summary in the same operation. Returns a unified diff."
    )]
    async fn edit(
        &self,
        Parameters(args): Parameters<EditMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .edit(args)
            .await
            .map(tool_success)
            .map_err(tool_error)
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
        name = "move",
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
    async fn delete(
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
