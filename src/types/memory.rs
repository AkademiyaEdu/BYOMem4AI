use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::nullable_string;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListMemoryArgs {
    /// Directories to browse in order. Use [{}] for the root at the default depth.
    #[schemars(length(min = 1))]
    pub queries: Vec<CatalogQuery>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogQuery {
    /// Parent path, e.g. project/BYOMem4AI. Defaults to the root (/).
    #[serde(default = "root")]
    pub path: String,
    /// Number of child levels to show. Defaults to 2.
    #[serde(default = "default_depth")]
    #[schemars(range(min = 1))]
    pub depth: i32,
}

#[derive(Serialize, JsonSchema)]
pub struct Catalogs {
    pub catalogs: Vec<Catalog>,
}

#[derive(Serialize, JsonSchema)]
pub struct Catalog {
    pub path: String,
    pub catalog: Map<String, Value>,
}

fn root() -> String {
    "/".into()
}

fn default_depth() -> i32 {
    2
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadMemoryArgs {
    /// Full paths without directory brackets, e.g. ["project/BYOMem4AI", "user/preferences"].
    #[schemars(length(min = 1))]
    pub paths: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchMemoryArgs {
    /// A complete V4A patch, including the Begin Patch and End Patch markers.
    pub patch_text: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateMemoryArgs {
    /// Full new path, e.g. project/BYOMem4AI. Names of the form [name] or __name__ are reserved.
    pub path: String,
    /// Short description for list_memory.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Markdown body. Omit to create a node without a body.
    #[schemars(with = "String", default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMemoryArgs {
    pub path: String,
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
    /// Markdown to append after a blank line, or the first body if empty. Omit content.
    #[serde(default, deserialize_with = "provided")]
    #[schemars(
        with = "String",
        length(min = 1),
        skip_serializing_if = "Option::is_none"
    )]
    pub append: Option<String>,
    /// Exact replacements applied in order. Any failed match cancels the whole update.
    #[serde(default, deserialize_with = "provided")]
    #[schemars(
        with = "Vec<MemoryEdit>",
        length(min = 1),
        skip_serializing_if = "Option::is_none"
    )]
    pub edits: Option<Vec<MemoryEdit>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryEdit {
    /// Non-empty text that must match after preceding edits. Must be unique by default.
    #[schemars(length(min = 1))]
    pub old: String,
    /// Replacement text. Use "" to delete, or include the old text to insert around it.
    pub new: String,
    /// Dangerous: replace every non-overlapping match in this node's body, including in
    /// unrelated sections. Read the full body first and verify every match should change.
    #[serde(default)]
    pub replace_all: bool,
}

fn provided<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    value: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(value).map(Some)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveMemoryArgs {
    /// Current full path.
    pub path: String,
    /// New full path, including the desired node name.
    pub destination: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteMemoryArgs {
    pub path: String,
    /// Set true to also delete all descendants. Defaults to false.
    #[serde(default)]
    pub recursive: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Memories {
    pub memories: Vec<Body>,
}

#[derive(Serialize, JsonSchema)]
pub struct Body {
    pub path: String,
    pub created_at: String,
    pub updated_at: String,
    #[schemars(schema_with = "nullable_string")]
    pub content: Option<String>,
}
