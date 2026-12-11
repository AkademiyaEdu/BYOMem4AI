use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::CallToolResult,
    schemars, tool, tool_router,
};
use serde::{Deserialize, Deserializer};

use super::{tool_error, tool_success};
use crate::{
    memory::{Memories, nullable_string},
    server::McpServer,
};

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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadMemoryArgs {
    /// Full paths without directory brackets, e.g. ["project/BYOMem4AI", "user/preferences"].
    #[schemars(length(min = 1))]
    paths: Vec<String>,
}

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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMemoryArgs {
    path: String,
    /// New summary, or null to remove the summary.
    #[serde(default, deserialize_with = "provided")]
    #[schemars(
        schema_with = "nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub summary: Option<Option<String>>,
    /// Full replacement Markdown body, or null to remove the body.
    #[serde(default, deserialize_with = "provided")]
    #[schemars(
        schema_with = "nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub content: Option<Option<String>>,
}

fn provided<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(value).map(Some)
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MoveMemoryArgs {
    /// Current full path.
    path: String,
    /// New full path, including the desired node name.
    destination: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteMemoryArgs {
    path: String,
    /// Set true to also delete all descendants. Defaults to false.
    #[serde(default)]
    recursive: bool,
}

#[tool_router(router = memory_router, vis = "pub")]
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
        description = "Update one existing memory. Read it first. Replace only supplied fields; \
        omit a field to keep it, or pass null to clear it. Children are preserved."
    )]
    async fn update_memory(
        &self,
        Parameters(args): Parameters<UpdateMemoryArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        self.memory()
            .map_err(tool_error)?
            .update(&args.path, args.summary, args.content)
            .await
            .map_err(tool_error)?;
        Ok(tool_success(format!("Updated {}", args.path)))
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
