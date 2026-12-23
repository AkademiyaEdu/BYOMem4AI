use base64::prelude::{BASE64_STANDARD, Engine as _};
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
        metadata changes. Combine before, after and around freely. Use the last updated_at \
        as before for older sessions or the first as after for newer ones. With after alone, \
        select the earliest matches; otherwise select the latest, or center on around. \
        Sessions with the same updated_at stay together even if this exceeds limit. \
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
        if let (Some(after), Some(before)) = (args.after, args.before)
            && after >= before
        {
            return Err(tool_error("after must be earlier than before"));
        }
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
                        .list_conversations(&filters, &args)
                        .await
                        .map_err(|err| tool_error(format!("{name}: {err}")))?,
                );
            }
        }
        conversations.sort_unstable_by(|a, b| b.key().cmp(&a.key()));
        trim_page(&mut conversations, &args);
        Ok(Json(Conversations { conversations }))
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

// Choose the page after merging all sources, then expand both edges to whole milliseconds.
fn trim_page(rows: &mut Vec<Conversation>, args: &ListConversationsArgs) {
    let limit = usize::from(args.limit);
    if rows.len() <= limit {
        return;
    }
    let last_start = rows.len() - limit;
    let mut start = if let Some(around) = args.around {
        let time = |row: &Conversation| i128::from(row.time_updated) * 1_000_000;
        let center = around.as_nanosecond();
        let split = rows.partition_point(|row| time(row) >= center);
        // Give an odd slot to the closer side. Fill from the other side near a bound.
        let nearer_newer = split > 0
            && (split == rows.len()
                || time(&rows[split - 1]) - center <= center - time(&rows[split]));
        let newer = limit / 2 + usize::from(limit % 2 == 1 && nearer_newer);
        split.saturating_sub(newer).min(last_start)
    } else if args.after.is_some() && args.before.is_none() {
        last_start
    } else {
        0
    };
    let mut end = start + limit;
    while start > 0 && rows[start - 1].time_updated == rows[start].time_updated {
        start -= 1;
    }
    while end < rows.len() && rows[end].time_updated == rows[end - 1].time_updated {
        end += 1;
    }
    rows.truncate(end);
    rows.drain(..start);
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
