pub mod conversation;
pub mod memory;
pub mod search;

use rmcp::schemars;

fn nullable_string(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "anyOf": [{ "type": "string" }, { "type": "null" }] })
}
