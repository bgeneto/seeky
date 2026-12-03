//! Line-oriented formats: plain text, logs, source, CSV, RST, and the data and
//! markup text views (SPEC-0008 Appendix A and B).

use crate::blocks::Builder;
use crate::read::read_text;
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
                | DocumentFormat::CodeText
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
        let decoded = read_text(input.path, limits, cancel)?;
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

        match input.format {
            DocumentFormat::Csv => build_csv(&mut builder, text.as_ref())?,
            DocumentFormat::Rst => build_rst(&mut builder, text.as_ref())?,
            DocumentFormat::Json
            | DocumentFormat::Jsonl
            | DocumentFormat::Xml
            | DocumentFormat::Yaml
            | DocumentFormat::Toml => build_data(&mut builder, text.as_ref())?,
            _ => build_plain(&mut builder, text.as_ref(), input.format)?,
        }
        if builder.is_truncated() {
            let next = limits.start_char.saturating_add(u64::from(builder.chars()));
            builder.set_next_char(next);
        }

        crate::registry::finish(builder, limits, cancel)
    }
}

fn build_plain(
    builder: &mut Builder,
    text: &str,
    format: DocumentFormat,
) -> Result<(), ExtractError> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let kind = match format {
            DocumentFormat::CodeText => BlockKind::Code,
            _ if is_list_item(trimmed) => BlockKind::ListItem,
            _ if is_shouting_heading(trimmed) => BlockKind::Heading { level: 1 },
            _ if line.starts_with("    ") || line.starts_with('\t') => BlockKind::Code,
            _ => BlockKind::Paragraph,
        };
        builder.block(kind, None, None, trimmed)?;
    }
    Ok(())
}

fn build_data(builder: &mut Builder, text: &str) -> Result<(), ExtractError> {
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("```") {
            fence = if fence.is_some() { None } else { Some("```") };
            continue;
        }
        let kind = if fence.is_some() {
            BlockKind::Code
        } else if trimmed.starts_with('#') || trimmed.starts_with("//") {
            BlockKind::Paragraph
        } else {
            BlockKind::Code
        };
        builder.block(kind, None, None, line)?;
    }
    Ok(())
}

fn build_csv(builder: &mut Builder, text: &str) -> Result<(), ExtractError> {
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        for field in split_csv_record(line) {
            let field = field.trim();
            if !field.is_empty() {
                builder.block(BlockKind::TableCell, None, None, field)?;
            }
        }
    }
    Ok(())
}

fn build_rst(builder: &mut Builder, text: &str) -> Result<(), ExtractError> {
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        // A section title is a line underlined (or overlined) with punctuation.
        let underlined = lines
            .get(index + 1)
            .is_some_and(|next| is_rst_adornment(next) && !trimmed.is_empty());
        if underlined && !is_rst_adornment(line) {
            let character = lines
                .get(index + 1)
                .and_then(|next| next.trim().chars().next())
                .unwrap_or('=');
            let level = rst_heading_level(character);
            builder.block(BlockKind::Heading { level }, None, None, trimmed)?;
            index += 2;
            continue;
        }
        if is_rst_adornment(line) {
            index += 1;
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') || trimmed.ends_with("::") {
            builder.block(BlockKind::Code, None, None, trimmed)?;
            index += 1;
            continue;
        }
        let kind = if is_list_item(trimmed) {
            BlockKind::ListItem
        } else if trimmed.starts_with('>') {
            BlockKind::Other
        } else {
            BlockKind::Paragraph
        };
        builder.block(kind, None, None, trimmed)?;
        index += 1;
    }
    Ok(())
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
}
