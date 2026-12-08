//! Line-oriented formats: plain text, logs, source, CSV, RST, and the data and
//! markup text views (SPEC-0008 Appendix A and B).

use crate::blocks::Builder;
use crate::read::{EncodingHint, read_text_with_hint};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor,
};
use std::borrow::Cow;
use std::time::Instant;

/// The line-oriented extractor family.
///
/// Appendix B gives these formats the same shape: one block per line or field,
/// a `Line` locator, and an atomic partial policy.
pub(crate) struct TextExtractor {
    /// Format this instance was registered under.
    pub format: DocumentFormat,
}

impl Extractor for TextExtractor {
    fn format(&self) -> DocumentFormat {
        self.format
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        matches!(
            format,
            DocumentFormat::PlainText
                | DocumentFormat::Log
                | DocumentFormat::Csv
                | DocumentFormat::Json
                | DocumentFormat::Jsonl
                | DocumentFormat::Xml
                | DocumentFormat::Yaml
                | DocumentFormat::Toml
                | DocumentFormat::Rst
        )
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let hint = encoding_hint_for_text(input);
        let decoded = read_text_with_hint(input.path, limits, cancel, hint)?;
        let total_chars = u64::try_from(decoded.text.chars().count()).unwrap_or(u64::MAX);
        let start = usize::try_from(limits.start_char).unwrap_or(usize::MAX);
        let (text, line_offset) = if start > 0 {
            let line_offset = decoded
                .text
                .chars()
                .take(start)
                .filter(|character| *character == '\n')
                .count();
            let text: String = decoded.text.chars().skip(start).collect();
            (
                Cow::Owned(text),
                u32::try_from(line_offset).unwrap_or(u32::MAX),
            )
        } else {
            (Cow::Borrowed(decoded.text.as_str()), 0)
        };
        let mut builder = Builder::new(input.format, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        builder.set_chars_total(total_chars);
        builder.set_line_offset(line_offset);
        // Stop before the outer hard deadline can discard the whole document.
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));

        let consumed = match input.format {
            DocumentFormat::Csv => build_csv(&mut builder, text.as_ref())?,
            DocumentFormat::Rst => build_rst(&mut builder, text.as_ref())?,
            DocumentFormat::Json
            | DocumentFormat::Jsonl
            | DocumentFormat::Xml
            | DocumentFormat::Yaml
            | DocumentFormat::Toml => build_data(&mut builder, text.as_ref())?,
            _ => build_plain(&mut builder, text.as_ref(), input.format)?,
        };
        if builder.is_truncated() {
            let advance = consumed.max(u64::from(builder.chars())).max(1);
            let next = limits.start_char.saturating_add(advance).min(total_chars);
            builder.set_next_char(next);
        }

        crate::registry::finish(builder, limits, cancel)
    }
}

fn encoding_hint_for_text(input: &ExtractInput<'_>) -> EncodingHint {
    if input.format == DocumentFormat::Xml {
        return EncodingHint::Xml;
    }
    let ext = input
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if matches!(
        ext.to_ascii_lowercase().as_str(),
        "tex" | "latex" | "ltx" | "sty" | "cls" | "bib" | "texi" | "texinfo"
    ) {
        return EncodingHint::Latex;
    }
    EncodingHint::None
}

pub(crate) fn strip_line_ending(raw_line: &str) -> &str {
    let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
    line.strip_suffix('\r').unwrap_or(line)
}

pub(crate) fn accepted_chars(before: u32, after: u32) -> u64 {
    let sep = u32::from(before > 0);
    u64::from(after.saturating_sub(before.saturating_add(sep)))
}

pub(crate) fn partial_line_advance(raw_line: &str, written: &str, accepted: u64) -> u64 {
    if accepted == 0 {
        return 0;
    }
    let written_chars = u64::try_from(written.chars().count()).unwrap_or(u64::MAX);
    if accepted >= written_chars {
        return u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
    }
    let leading_ws = raw_line
        .chars()
        .take_while(|character| character.is_whitespace())
        .count();
    u64::try_from(leading_ws)
        .unwrap_or(u64::MAX)
        .saturating_add(accepted)
}

fn build_plain(
    builder: &mut Builder,
    text: &str,
    format: DocumentFormat,
) -> Result<u64, ExtractError> {
    let mut consumed = 0u64;
    for raw_line in text.split_inclusive('\n') {
        let line_chars = u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
        let line = strip_line_ending(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consumed = consumed.saturating_add(line_chars);
            continue;
        }
        let kind = match format {
            DocumentFormat::CodeText => BlockKind::Code,
            _ if is_list_item(trimmed) => BlockKind::ListItem,
            _ if is_shouting_heading(trimmed) => BlockKind::Heading { level: 1 },
            _ if line.starts_with("    ") || line.starts_with('\t') => BlockKind::Code,
            _ => BlockKind::Paragraph,
        };
        let before = builder.chars();
        builder.block(kind, None, None, trimmed)?;
        if builder.is_truncated() {
            let accepted = accepted_chars(before, builder.chars());
            consumed = consumed.saturating_add(partial_line_advance(raw_line, trimmed, accepted));
            break;
        }
        consumed = consumed.saturating_add(line_chars);
    }
    Ok(consumed)
}

fn build_data(builder: &mut Builder, text: &str) -> Result<u64, ExtractError> {
    let mut fence: Option<&str> = None;
    let mut consumed = 0u64;
    for raw_line in text.split_inclusive('\n') {
        let line_chars = u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
        let line = strip_line_ending(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consumed = consumed.saturating_add(line_chars);
            continue;
        }
        if trimmed.starts_with("```") {
            fence = if fence.is_some() { None } else { Some("```") };
            consumed = consumed.saturating_add(line_chars);
            continue;
        }
        let kind = if fence.is_some() {
            BlockKind::Code
        } else if trimmed.starts_with('#') || trimmed.starts_with("//") {
            BlockKind::Paragraph
        } else {
            BlockKind::Code
        };
        let before = builder.chars();
        builder.block(kind, None, None, line)?;
        if builder.is_truncated() {
            let accepted = accepted_chars(before, builder.chars());
            consumed = consumed.saturating_add(partial_line_advance(raw_line, line, accepted));
            break;
        }
        consumed = consumed.saturating_add(line_chars);
    }
    Ok(consumed)
}

fn build_csv(builder: &mut Builder, text: &str) -> Result<u64, ExtractError> {
    let mut consumed = 0u64;
    for raw_line in text.split_inclusive('\n') {
        let line_chars = u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
        let line = strip_line_ending(raw_line);
        if line.trim().is_empty() {
            consumed = consumed.saturating_add(line_chars);
            continue;
        }
        let before = builder.chars();
        for field in split_csv_record(line) {
            let field = field.trim();
            if !field.is_empty() {
                builder.block(BlockKind::TableCell, None, None, field)?;
                if builder.is_truncated() {
                    break;
                }
            }
        }
        if builder.is_truncated() {
            let accepted = accepted_chars(before, builder.chars());
            consumed = consumed.saturating_add(partial_line_advance(raw_line, line, accepted));
            break;
        }
        consumed = consumed.saturating_add(line_chars);
    }
    Ok(consumed)
}

fn build_rst(builder: &mut Builder, text: &str) -> Result<u64, ExtractError> {
    let raw_lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut index = 0usize;
    let mut consumed = 0u64;
    while index < raw_lines.len() {
        let raw_line = raw_lines[index];
        let line_chars = u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
        let line = strip_line_ending(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consumed = consumed.saturating_add(line_chars);
            index += 1;
            continue;
        }
        // A section title is a line underlined (or overlined) with punctuation.
        let next_line = raw_lines.get(index + 1).map(|raw| strip_line_ending(raw));
        let underlined =
            next_line.is_some_and(|next| is_rst_adornment(next) && !trimmed.is_empty());
        if underlined && !is_rst_adornment(line) {
            let character = next_line
                .and_then(|next| next.trim().chars().next())
                .unwrap_or('=');
            let level = rst_heading_level(character);
            let before = builder.chars();
            builder.block(BlockKind::Heading { level }, None, None, trimmed)?;
            if builder.is_truncated() {
                let accepted = accepted_chars(before, builder.chars());
                consumed =
                    consumed.saturating_add(partial_line_advance(raw_line, trimmed, accepted));
                break;
            }
            let underline_chars = raw_lines.get(index + 1).map_or(0, |raw| {
                u64::try_from(raw.chars().count()).unwrap_or(u64::MAX)
            });
            consumed = consumed
                .saturating_add(line_chars)
                .saturating_add(underline_chars);
            index += 2;
            continue;
        }
        if is_rst_adornment(line) {
            consumed = consumed.saturating_add(line_chars);
            index += 1;
            continue;
        }
        let kind = if line.starts_with("    ") || line.starts_with('\t') || trimmed.ends_with("::")
        {
            BlockKind::Code
        } else if is_list_item(trimmed) {
            BlockKind::ListItem
        } else if trimmed.starts_with('>') {
            BlockKind::Other
        } else {
            BlockKind::Paragraph
        };
        let before = builder.chars();
        builder.block(kind, None, None, trimmed)?;
        if builder.is_truncated() {
            let accepted = accepted_chars(before, builder.chars());
            consumed = consumed.saturating_add(partial_line_advance(raw_line, trimmed, accepted));
            break;
        }
        consumed = consumed.saturating_add(line_chars);
        index += 1;
    }
    Ok(consumed)
}

fn is_rst_adornment(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 2
        && !trimmed.chars().any(char::is_alphanumeric)
        && trimmed.chars().all(|character| !character.is_whitespace())
}

fn rst_heading_level(character: char) -> u8 {
    match character {
        '=' => 1,
        '-' => 2,
        '~' => 3,
        '^' => 4,
        '"' => 5,
        '\'' => 6,
        _ => 7,
    }
}

pub(crate) fn is_list_item(line: &str) -> bool {
    let mut characters = line.chars();
    match characters.next() {
        Some('-' | '*' | '+' | '•' | '·') => {
            line.chars().nth(1).is_some_and(char::is_whitespace)
        }
        Some('(') => false,
        Some(first) if first.is_ascii_digit() => {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            matches!(line.chars().nth(digits), Some('.' | ')'))
                && line
                    .chars()
                    .nth(digits + 1)
                    .is_some_and(char::is_whitespace)
        }
        _ => false,
    }
}

fn is_shouting_heading(line: &str) -> bool {
    let letters = line.chars().filter(|character| character.is_alphabetic());
    let mut total = 0usize;
    let mut uppercase = 0usize;
    for character in letters {
        total += 1;
        if character.is_uppercase() {
            uppercase += 1;
        }
    }
    total >= 3
        && uppercase == total
        && line.chars().count() <= 60
        && line.split_whitespace().count() >= 2
        && !line.ends_with('.')
}

/// Split one CSV record, honouring double-quoted fields with doubled quotes.
pub(crate) fn split_csv_record(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '"' if quoted => {
                if characters.peek() == Some(&'"') {
                    current.push('"');
                    let _ = characters.next();
                } else {
                    quoted = false;
                }
            }
            '"' => quoted = true,
            ',' | ';' | '\t' if !quoted => {
                fields.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    fields.push(current);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quoted_field_with_separator_stays_one_field() {
        let fields = split_csv_record("\"a,b\",c,\"say \"\"hi\"\"\"");
        assert_eq!(fields, vec!["a,b", "c", "say \"hi\""]);
    }

    #[test]
    fn shouting_lines_are_headings_not_paragraphs() {
        assert!(is_shouting_heading("RENEWAL TERMS"));
        assert!(!is_shouting_heading("Renewal Terms"));
        assert!(!is_shouting_heading("OK"));
    }

    #[test]
    fn list_items_are_detected() {
        assert!(is_list_item("- one"));
        assert!(is_list_item("1. first"));
        assert!(!is_list_item("-no space"));
    }

    #[test]
    fn resumed_text_extraction_advances_past_blank_lines_and_crlf() {
        let dir = std::env::temp_dir().join(format!("seeky-text-resume-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("sample.txt");
        std::fs::write(&path, "   \r\n\r\nhello\r\n\r\nworld\r\n").expect("write");

        let extractor = TextExtractor {
            format: DocumentFormat::PlainText,
        };
        let mut limits = ExtractLimits {
            max_chars: 5,
            ..Default::default()
        };
        let cancel = CancelToken::new();

        let first = extractor
            .extract(
                &ExtractInput {
                    path: &path,
                    format: DocumentFormat::PlainText,
                    class: seeky_core::FileClass::Document,
                },
                &limits,
                &cancel,
            )
            .expect("first pass");
        assert_eq!(first.text, "hello");
        let next_char = first
            .partial
            .coverage
            .next_char
            .expect("truncated next_char");

        limits.start_char = next_char;
        let second = extractor
            .extract(
                &ExtractInput {
                    path: &path,
                    format: DocumentFormat::PlainText,
                    class: seeky_core::FileClass::Document,
                },
                &limits,
                &cancel,
            )
            .expect("second pass");
        assert_eq!(second.text, "world");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
