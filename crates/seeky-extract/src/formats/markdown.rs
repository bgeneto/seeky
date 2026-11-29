//! Markdown structure (SPEC-0008 §5.2, Appendix B).

use crate::blocks::Builder;
use crate::formats::text::is_list_item;
use crate::read::read_text;
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor,
};

/// The Markdown extractor.
pub(crate) struct MarkdownExtractor;

impl Extractor for MarkdownExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Markdown
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let decoded = read_text(input.path, limits, cancel)?;
        let mut builder = Builder::new(DocumentFormat::Markdown, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        build(&mut builder, &decoded.text)?;
        crate::registry::finish(builder, limits, cancel)
    }
}

fn build(builder: &mut Builder, text: &str) -> Result<(), ExtractError> {
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        if let Some(fence) = fence(trimmed) {
            index += 1;
            let mut code = Vec::new();
            while index < lines.len() {
                let candidate = lines[index].trim();
                if candidate.starts_with(fence) {
                    index += 1;
                    break;
                }
                code.push(lines[index]);
                index += 1;
            }
            let joined = code.join("\n");
            let joined = joined.trim();
            if !joined.is_empty() {
                builder.block(BlockKind::Code, None, None, joined)?;
            }
            continue;
        }
        if let Some((level, rest)) = atx_heading(trimmed) {
            builder.block(BlockKind::Heading { level }, None, None, rest)?;
            index += 1;
            continue;
        }
        if let Some(next) = lines.get(index + 1)
            && let Some(level) = setext_level(next)
        {
            builder.block(BlockKind::Heading { level }, None, None, trimmed)?;
            index += 2;
            continue;
        }
        if is_table_row(trimmed) {
            for cell in trimmed.trim_matches('|').split('|') {
                let cell = cell.trim();
                if !cell.is_empty() && !is_table_separator(cell) {
                    builder.block(BlockKind::TableCell, None, None, cell)?;
                }
            }
            index += 1;
            continue;
        }
        if is_list_item(trimmed) {
            builder.block(BlockKind::ListItem, None, None, trimmed)?;
            index += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            builder.block(BlockKind::Other, None, None, trimmed)?;
            index += 1;
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            builder.block(BlockKind::Code, None, None, trimmed)?;
            index += 1;
            continue;
        }
        builder.block(BlockKind::Paragraph, None, None, trimmed)?;
        index += 1;
    }
    Ok(())
}

fn fence(trimmed: &str) -> Option<&'static str> {
    if trimmed.starts_with("```") {
        Some("```")
    } else if trimmed.starts_with("~~~") {
        Some("~~~")
    } else {
        None
    }
}

fn atx_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    // CommonMark requires a space after the opening sequence.
    if !trimmed[hashes..].starts_with(' ') {
        return None;
    }
    let text = trimmed[hashes..].trim().trim_end_matches('#').trim();
    if text.is_empty() {
        return None;
    }
    Some((u8::try_from(hashes).unwrap_or(6), text))
}

fn setext_level(line: &str) -> Option<u8> {
    let trimmed = line.trim();
    if trimmed.len() < 2 {
        return None;
    }
    if trimmed.chars().all(|character| character == '=') {
        return Some(1);
    }
    if trimmed.chars().all(|character| character == '-') {
        return Some(2);
    }
    None
}

fn is_table_row(trimmed: &str) -> bool {
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() >= 2
}

fn is_table_separator(cell: &str) -> bool {
    !cell.is_empty()
        && cell
            .chars()
            .all(|character| matches!(character, '-' | ':' | ' '))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Builder;

    fn build_text(text: &str) -> crate::blocks::RawDocument {
        let mut builder = Builder::new(DocumentFormat::Markdown, 1_000_000);
        build(&mut builder, text).expect("markdown");
        builder.finish().expect("raw")
    }

    // SPEC-0008-R2: ATX and setext headings carry a level.
    #[test]
    fn atx_and_setext_headings_keep_their_level() {
        let raw = build_text("# One\n\nTwo\n---\n\n#### Four");
        let levels: Vec<BlockKind> = raw.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(
            levels,
            vec![
                BlockKind::Heading { level: 1 },
                BlockKind::Heading { level: 2 },
                BlockKind::Heading { level: 4 }
            ]
        );
    }

    // SPEC-0008-R2: a fenced block is Code and keeps its lines.
    #[test]
    fn fenced_code_is_one_code_block() {
        let raw = build_text("```rust\nfn main() {}\n```\n");
        assert_eq!(raw.blocks.len(), 1);
        assert_eq!(raw.blocks[0].kind, BlockKind::Code);
        assert_eq!(raw.text, "fn main() {}");
    }

    // SPEC-0008-R2: table cells are separate blocks.
    #[test]
    fn table_cells_are_separate_blocks() {
        let raw = build_text("| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert_eq!(
            raw.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableCell)
                .count(),
            4
        );
    }
}
