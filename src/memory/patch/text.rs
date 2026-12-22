use aphrody_patch::{ApplyPatchArgs, UpdateChunk, parse_patch};
use rehuman::{CleaningOptions, TextCleaner};

use super::MemoryResult;

// The parser merges context into both old_lines and new_lines. Retain the
// original +/- prefixes in update chunks so repeated lines stay unambiguous.
pub fn parse(patch: &str) -> MemoryResult<ApplyPatchArgs> {
    let mut tagged = String::with_capacity(patch.len());
    let mut update = false;
    for line in patch.lines() {
        let header = if update { line } else { line.trim_start() };
        if header.starts_with("*** Update File: ") {
            update = true;
        } else if header.starts_with("*** Add File: ") || header.starts_with("*** Delete File: ") {
            update = false;
        } else if update && let Some(prefix @ ('+' | '-' | ' ')) = line.chars().next() {
            tagged.push(prefix);
        }
        tagged.push_str(line);
        tagged.push('\n');
    }
    Ok(parse_patch(&tagged)?)
}

fn find(lines: &[&str], pattern: &[&str], start: usize, eof: bool) -> Option<usize> {
    let last = lines.len().checked_sub(pattern.len())?;
    if start > last {
        return None;
    }
    let start = if eof { last } else { start };
    let mut windows = lines[start..].windows(pattern.len());
    if let Some(offset) = windows.clone().position(|window| window == pattern) {
        return Some(start + offset);
    }

    let cleaner = TextCleaner::new(CleaningOptions {
        remove_hidden: false,
        normalize_spaces: true,
        normalize_dashes: true,
        normalize_quotes: true,
        ..CleaningOptions::minimal()
    });
    let normalized: Vec<_> = pattern
        .iter()
        .map(|line| cleaner.clean(line).text)
        .collect();
    windows
        .position(|window| {
            window
                .iter()
                .zip(&normalized)
                .all(|(line, expected)| cleaner.clean(line).text == *expected)
        })
        .map(|offset| start + offset)
}

pub fn update(body: &str, chunks: &[UpdateChunk]) -> MemoryResult<String> {
    let lines: Vec<_> = body.lines().collect();
    let raw: Vec<_> = body.split_inclusive('\n').collect();
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = String::new();
    let mut cursor = 0;
    for (index, chunk) in chunks.iter().enumerate() {
        let mut start = cursor;
        if let Some(anchor) = &chunk.context_marker {
            start = find(&lines, &[anchor], start, false)
                .ok_or_else(|| format!("Cannot find @@ {anchor}"))?
                + 1;
        }

        let old: Vec<_> = chunk
            .old_lines
            .iter()
            .map(|line| match line.as_str() {
                "" => Ok(""),
                text => text
                    .strip_prefix(['-', ' '])
                    .ok_or("Invalid patch line prefix"),
            })
            .collect::<Result<_, _>>()?;
        let pos = if old.is_empty() {
            lines.len()
        } else {
            find(&lines, &old, start, chunk.is_eof)
                .ok_or_else(|| format!("Cannot match change {}; reread the memory", index + 1))?
        };
        result.extend(raw[cursor..pos].iter().copied());
        cursor = pos + old.len();

        let mut context = chunk
            .old_lines
            .iter()
            .zip(&raw[pos..cursor])
            .filter(|(line, _)| !line.starts_with('-'));
        for line in &chunk.new_lines {
            if let Some(added) = line.strip_prefix('+') {
                if !result.is_empty() && !result.ends_with('\n') {
                    result.push_str(newline);
                }
                result.push_str(added);
                result.push_str(newline);
            } else {
                let (_, original) = context.next().ok_or("Invalid patch context")?;
                result.push_str(original);
            }
        }
    }
    result.extend(raw[cursor..].iter().copied());
    if !body.ends_with('\n') && result.len() > newline.len() && result.ends_with(newline) {
        result.truncate(result.len() - newline.len());
    }
    Ok(result)
}
