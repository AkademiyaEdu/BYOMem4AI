use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, schemars, tool, tool_router,
};
use serde::{Deserialize, Deserializer};

use super::{tool_error, tool_success};
use crate::{memory::nullable_string, server::McpServer};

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

#[tool_router(router = update_memory_router, vis = "pub")]
impl McpServer {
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
}
