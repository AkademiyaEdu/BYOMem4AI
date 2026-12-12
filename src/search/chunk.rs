const LIMIT: usize = 500;
const OVERLAP: usize = 50;

pub struct Chunk<'a> {
    pub input: String,
    pub preview: &'a str,
}

pub fn split<'a>(header: &'a str, mut body: &'a str) -> Vec<Chunk<'a>> {
    // Oversized metadata still needs to be searchable. Index it separately,
    // then repeat only the leading context alongside the body.
    let mut chunks = Vec::new();
    let mut header = header;
    if let Some((end, _)) = header.char_indices().nth(200) {
        chunks = split("", header);
        if body.is_empty() {
            return chunks;
        }
        header = &header[..end];
    }
    let prefix = if header.is_empty() {
        String::new()
    } else {
        format!("{header}\n\n")
    };
    let room = LIMIT - prefix.chars().count();
    loop {
        let mut end = body
            .char_indices()
            .nth(room)
            .map_or(body.len(), |(pos, _)| pos);
        if end < body.len() {
            // Prefer natural boundaries in the last fifth of the window.
            let start = body.char_indices().nth(room * 4 / 5).unwrap().0;
            for sep in ["\n\n", "\n", "。", "！", "？", ". ", "；", " "] {
                if let Some(pos) = body[start..end].rfind(sep) {
                    end = start + pos + sep.len();
                    break;
                }
            }
        }
        let preview = &body[..end];
        chunks.push(Chunk {
            input: format!("{prefix}{preview}"),
            preview,
        });
        if end == body.len() {
            break;
        }
        let next = preview.char_indices().rev().nth(OVERLAP - 1).unwrap().0;
        body = &body[next..];
    }
    chunks
}
