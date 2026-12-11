use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::{SqliteConnection, query_as};

use super::ReadResult;
use crate::types::conversation::{Content, ToolInput};

#[derive(Deserialize)]
struct StoredTool {
    id: Option<String>,
    name: String,
    state: StoredToolState,
}

#[derive(Deserialize)]
struct StoredToolState {
    status: String,
    input: Option<ToolInput>,
    #[serde(default)]
    content: Vec<StoredToolOutput>,
    error: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum StoredToolOutput {
    Text {
        text: String,
    },
    #[serde(other)]
    Other,
}

pub async fn read_parts(
    db: &mut SqliteConnection,
    id: &str,
    inline: Option<String>,
    include_tools: bool,
) -> ReadResult<Vec<Content>> {
    // OpenCode reads split parts by ordinal, followed by any older inline content.
    let parts = query_as::<_, (String, String)>(
        "WITH parts AS (
             SELECT 0 AS storage, ordinal, type, data FROM session_part WHERE message_id = ?1
             UNION ALL
             SELECT 1, key, json_extract(value, '$.type'), value FROM json_each(?2)
         )
         SELECT type, CASE type WHEN 'text' THEN json_extract(data, '$.text') ELSE data END
         FROM parts WHERE type = 'text' OR (?3 AND type = 'tool')
         ORDER BY storage, ordinal",
    )
    .bind(id)
    .bind(inline)
    .bind(include_tools)
    .fetch_all(db)
    .await?;

    parts
        .into_iter()
        .map(|(kind, data)| {
            if kind == "text" {
                return Ok(Content::Text { text: data });
            }

            let tool: StoredTool = serde_json::from_str(&data)?;
            let output = tool
                .state
                .content
                .into_iter()
                .filter_map(|part| match part {
                    StoredToolOutput::Text { text } => Some(text),
                    StoredToolOutput::Other => None,
                })
                .collect();
            Ok(Content::Tool {
                call_id: tool.id,
                name: tool.name,
                status: tool.state.status,
                input: tool.state.input,
                output,
                error: tool.state.error,
            })
        })
        .collect()
}
