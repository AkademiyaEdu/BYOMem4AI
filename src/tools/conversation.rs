use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD, Engine as _};
use rmcp::{
    handler::server::wrapper::{Json, Parameters},
    model::{CallToolResult, ContentBlock, ResourceContents},
    tool, tool_router,
};
use sha2::{Digest, Sha256};

use super::tool_error;
use crate::{search::filter::Filters, server::McpServer, types::conversation::*};

#[tool_router(router = conversation_router, vis = "pub")]
impl McpServer {
    #[tool(
        description = "List top-level conversations by last update, newest first, including \
        metadata changes. Pass the returned cursor with the same filters for the next page. \
        Each field can appear in include or exclude, not both. Use source and session_id \
        with read_conversation to read a session."
    )]
    async fn list_conversations(
        &self,
        Parameters(mut args): Parameters<ListConversationsArgs>,
    ) -> Result<Json<Conversations>, CallToolResult> {
        if !(1..=MAX_CONVERSATIONS).contains(&args.limit) {
            return Err(tool_error(format!(
                "limit must be between 1 and {MAX_CONVERSATIONS}"
            )));
        }
        let cursor = args
            .cursor
            .map(|text| {
                BASE64_URL_SAFE_NO_PAD
                    .decode(text)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<ConversationCursor>(&bytes).ok())
                    .ok_or("Invalid conversation cursor")
            })
            .transpose()
            .map_err(tool_error)?;
        args.include.normalize(&self.sources).map_err(tool_error)?;
        args.exclude.normalize(&self.sources).map_err(tool_error)?;
        let filters = Filters::conversations(
            &args.include,
            &args.exclude,
            self.search
                .as_ref()
                .map(|s| &s.default_exclude.conversations),
            true,
        )
        .map_err(tool_error)?;
        let mut conversations = Vec::new();
        for (name, source) in self.sources.iter() {
            if filters.allows_source(name) {
                conversations.extend(
                    source
                        .list_conversations(&filters, cursor.as_ref(), args.limit + 1)
                        .await
                        .map_err(|err| tool_error(format!("{name}: {err}")))?,
                );
            }
        }
        // The cursor and every source query use the same total ordering, even for ties.
        conversations.sort_unstable_by(|a, b| b.key().cmp(&a.key()));
        let limit = usize::from(args.limit);
        let cursor = if conversations.len() > limit {
            conversations.truncate(limit);
            let key = conversations[limit - 1].key();
            Some(BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&key).map_err(tool_error)?))
        } else {
            None
        };
        Ok(Json(Conversations {
            conversations,
            cursor,
        }))
    }

    #[tool(
        description = "Read original user and assistant messages from an OpenCode session in \
        chronological order. User attachments are listed by index; use read_attachment to \
        retrieve one. Tools are omitted by default. Set tool_summaries for brief calls \
        or use get_turn for full details. Pass around with a search hit's message ID to \
        center the page on it (one extra message after for even limits). Otherwise read \
        the latest page or use exclusive before/after IDs. Continue with older as before \
        or newer as after, omitting around. Keep before fixed when paging through an interval."
    )]
    async fn read_conversation(
        &self,
        Parameters(args): Parameters<ReadConversationArgs>,
    ) -> Result<Json<ConversationPage>, CallToolResult> {
        if !(1..=MAX_MESSAGES).contains(&args.limit) {
            return Err(tool_error(format!(
                "limit must be between 1 and {MAX_MESSAGES}"
            )));
        }
        if args.around.is_some() && (args.before.is_some() || args.after.is_some()) {
            return Err(tool_error("around cannot be combined with before or after"));
        }
        self.source(&args.source)
            .map_err(tool_error)?
            .read_conversation(&args)
            .await
            .map(Json)
            .map_err(tool_error)
    }

    #[tool(
        description = "Get the OpenCode turn containing a particular message, including user \
        prompts, attachment metadata, assistant text, and tool calls with inputs, text \
        outputs, and errors. Use read_attachment to retrieve a user attachment. Use \
        read_conversation to find the message first. Turns use OpenCode's idle markers. \
        A turn with no closing marker includes messages through the end of the session."
    )]
    async fn get_turn(
        &self,
        Parameters(args): Parameters<GetTurnArgs>,
    ) -> Result<Json<ConversationTurn>, CallToolResult> {
        self.source(&args.source)
            .map_err(tool_error)?
            .get_turn(&args.session_id, &args.message_id)
            .await
            .map(Json)
            .map_err(tool_error)
    }

    #[tool(
        description = "Read one original user attachment by its index from read_conversation \
        or get_turn. Returns an image, UTF-8 text, or an embedded binary resource. \
        Skip attachments marked unavailable."
    )]
    async fn read_attachment(
        &self,
        Parameters(args): Parameters<ReadAttachmentArgs>,
    ) -> Result<CallToolResult, CallToolResult> {
        let file = self
            .source(&args.source)
            .map_err(tool_error)?
            .read_attachment(&args.session_id, &args.message_id, args.index)
            .await
            .map_err(tool_error)?;
        Ok(CallToolResult::success(vec![attachment_content(file)]))
    }
}

fn attachment_content(Attachment { mime, bytes }: Attachment) -> ContentBlock {
    let kind = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if kind.starts_with("image/") && kind != "image/svg+xml" {
        return ContentBlock::image(BASE64_STANDARD.encode(bytes), kind);
    }
    if (kind.starts_with("text/")
        || kind.ends_with("+json")
        || kind.ends_with("+xml")
        || matches!(
            kind.as_str(),
            "application/json" | "application/xml" | "application/yaml" | "application/javascript"
        ))
        && let Ok(text) = str::from_utf8(&bytes)
    {
        return ContentBlock::text(text);
    }
    let uri = format!("urn:sha256:{}", hex::encode(Sha256::digest(&bytes)));
    ContentBlock::resource(
        ResourceContents::blob(BASE64_STANDARD.encode(bytes), uri).with_mime_type(mime),
    )
}
