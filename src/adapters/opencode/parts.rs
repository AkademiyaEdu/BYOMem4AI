use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::{SqliteConnection, query_as};

use super::ReadResult;
use crate::types::conversation::{Content, ToolInput};

#[derive(Clone, Copy)]
pub enum ToolMode {
    Omit,
    Summary,
    Full,
}

const PREVIEW_CHARS: usize = 120;

#[derive(Deserialize)]
struct ToolSummary {
    name: String,
    status: String,
    input: Option<String>,
}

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
    tools: ToolMode,
) -> ReadResult<Vec<Content>> {
    // OpenCode reads split parts by ordinal, followed by any older inline content.
    let parts = query_as::<_, (String, String)>(
        "WITH parts AS (
             SELECT 0 AS storage, ordinal, type, data FROM session_part WHERE message_id = $1
             UNION ALL
             SELECT 1, key, json_extract(value, '$.type'), value FROM json_each($2)
         )
         SELECT type, CASE
             WHEN type = 'text' THEN json_extract(data, '$.text')
             WHEN $3 THEN json_object(
                 'name', json_extract(data, '$.name'),
                 'status', json_extract(data, '$.state.status'),
                 'input', substr(json_extract(data, '$.state.input'), 1, $4)
             )
             ELSE data END
         FROM parts WHERE type = 'text' OR ($5 AND type = 'tool')
         ORDER BY storage, ordinal",
    )
    .bind(id)
    .bind(inline)
    .bind(matches!(tools, ToolMode::Summary))
    .bind(PREVIEW_CHARS as i64 + 1)
    .bind(!matches!(tools, ToolMode::Omit))
    .fetch_all(db)
    .await?;

    parts
        .into_iter()
        .map(|(kind, data)| {
            if kind == "text" {
                return Ok(Content::Text { text: data });
            }
            if matches!(tools, ToolMode::Summary) {
                let tool: ToolSummary = serde_json::from_str(&data)?;
                let input_preview = tool.input.map(|mut input| {
                    if let Some((end, _)) = input.char_indices().nth(PREVIEW_CHARS) {
                        input.truncate(end);
                        input.push('…');
                    }
                    input
                });
                return Ok(Content::ToolSummary {
                    name: tool.name,
                    status: tool.status,
                    input_preview,
                });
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
