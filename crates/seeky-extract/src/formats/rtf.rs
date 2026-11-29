//! RTF through a documented control-word subset (SPEC-0008 §5.2, §7 Q12).
//!
//! Paragraphs, runs, `\outlinelevel` headings, table cells, `\uN` escapes, and
//! `\'hh` code-page bytes are understood; every other control word is ignored
//! and never emitted as text. Embedded objects and pictures are skipped and
//! counted, not opened.

use crate::blocks::Builder;
use crate::read::read_text;
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor,
};

/// Destinations whose content is not document text.
const IGNORED_DESTINATIONS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "objdata",
    "themedata",
    "datastore",
    "generator",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "xmlnstbl",
    "revtbl",
    "filetbl",
    "header",
    "footer",
    "headerl",
    "headerr",
    "footerl",
    "footerr",
    "annotation",
];

/// The RTF extractor.
pub(crate) struct RtfExtractor;

impl Extractor for RtfExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::Rtf
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let decoded = read_text(input.path, limits, cancel)?;
        let mut builder = Builder::new(DocumentFormat::Rtf, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        let skipped = build(&mut builder, &decoded.text, cancel)?;
        let _ = skipped;
        crate::registry::finish(builder, limits, cancel)
    }
}

struct State {
    skip_depth: usize,
    outline: Option<u8>,
    code_page: u16,
    unicode_skip: usize,
    pending_skip: usize,
    paragraph: String,
}

impl State {
    fn new() -> Self {
        Self {
            skip_depth: 0,
            outline: None,
            code_page: 1252,
            unicode_skip: 1,
            pending_skip: 0,
            paragraph: String::new(),
        }
    }

    fn push(&mut self, character: char) {
        if self.skip_depth > 0 {
            return;
        }
        if self.pending_skip > 0 {
            self.pending_skip -= 1;
            return;
        }
        self.paragraph.push(character);
    }
}

/// The first character boundary at or after `index`.
///
/// The parser scans bytes but slices the decoded text, so an escape can leave
/// `index` inside a multi-byte character; every slice must start and end on a
/// boundary (SPEC-0008-R4: malformed input never panics).
fn char_boundary(rtf: &str, mut index: usize) -> usize {
    while index < rtf.len() && !rtf.is_char_boundary(index) {
        index += 1;
    }
    index
}

/// Parse an RTF document, returning how many picture or object groups were
/// skipped.
fn build(builder: &mut Builder, rtf: &str, cancel: &CancelToken) -> Result<u32, ExtractError> {
    let bytes = rtf.as_bytes();
    let mut state = State::new();
    let mut stack: Vec<bool> = Vec::new();
    let mut skipped_objects = 0u32;
    let mut index = 0usize;
    while index < bytes.len() {
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        // The scan walks bytes but the slices below index `rtf`, so an escape
        // that ended inside a multi-byte character — a control symbol that is a
        // continuation byte, or `\'` over a three-byte character — must move to
        // the next boundary first: slicing inside one would panic
        // (SPEC-0008-R4: malformed input never panics).
        index = char_boundary(rtf, index);
        let Some(&byte) = bytes.get(index) else {
            break;
        };
        match byte {
            b'{' => {
                stack.push(state.skip_depth > 0);
                index += 1;
                // `{\*` marks an ignorable destination.
                if bytes.get(index) == Some(&b'\\') && bytes.get(index + 1) == Some(&b'*') {
                    state.skip_depth += 1;
                    index += 2;
                }
            }
            b'}' => {
                let inherits_skip = stack.pop().unwrap_or(false);
                if !inherits_skip && state.skip_depth > 0 {
                    state.skip_depth -= 1;
                }
                index += 1;
            }
            b'\\' => {
                index += 1;
                let start = index;
                while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                    index += 1;
                }
                let word = &rtf[start..index];
                let mut parameter: Option<i64> = None;
                let mut negative = false;
                if bytes.get(index) == Some(&b'-') {
                    negative = true;
                    index += 1;
                }
                let digits_start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if index > digits_start {
                    parameter = rtf[digits_start..index].parse::<i64>().ok();
                    if negative {
                        parameter = parameter.map(|value| -value);
                    }
                }
                if bytes.get(index) == Some(&b' ') {
                    index += 1;
                }
                if word.is_empty() {
                    // A control symbol.
                    let symbol = bytes.get(index).copied();
                    index += 1;
                    match symbol {
                        Some(b'\\' | b'{' | b'}') => {
                            state.push(char::from(symbol.unwrap_or(b'\\')));
                        }
                        Some(b'*') => state.skip_depth += 1,
                        Some(b'~') => state.push('\u{00A0}'),
                        Some(b'-') => {}
                        Some(b'\'') => {
                            let high = bytes.get(index).copied().unwrap_or(b'0');
                            let low = bytes.get(index + 1).copied().unwrap_or(b'0');
                            index += 2;
                            let byte = (hex_value(high) << 4) | hex_value(low);
                            let character = decode_code_page(state.code_page, byte);
                            state.push(character);
                        }
                        Some(b'\n' | b'\r') => {}
                        _ => {}
                    }
                    continue;
                }
                if IGNORED_DESTINATIONS.contains(&word) {
                    if matches!(word, "pict" | "object" | "objdata") {
                        skipped_objects = skipped_objects.saturating_add(1);
                    }
                    state.skip_depth += 1;
                    continue;
                }
                match word {
                    "par" | "line" | "sect" | "page" => {
                        flush(builder, &mut state)?;
                    }
                    "pard" => state.outline = None,
                    "outlinelevel" => {
                        state.outline = parameter
                            .and_then(|value| u8::try_from(value).ok())
                            .map(|value| value.saturating_add(1).clamp(1, 9));
                    }
                    "tab" => state.push('\t'),
                    "ansicpg" => {
                        state.code_page = parameter
                            .and_then(|value| u16::try_from(value).ok())
                            .unwrap_or(1252);
                    }
                    "uc" => {
                        state.unicode_skip = parameter
                            .and_then(|value| usize::try_from(value).ok())
                            .unwrap_or(1);
                    }
                    "u" => {
                        let code = parameter
                            .and_then(|value| u32::try_from(value).ok())
                            .and_then(char::from_u32)
                            .unwrap_or('\u{FFFD}');
                        state.push(code);
                        state.pending_skip = state.unicode_skip;
                    }
                    "cell" => {
                        let text = state.paragraph.trim().to_string();
                        state.paragraph.clear();
                        if !text.is_empty() {
                            builder.block(BlockKind::TableCell, None, None, &text)?;
                        }
                    }
                    "row" => flush(builder, &mut state)?,
                    "emdash" => state.push('—'),
                    "endash" => state.push('–'),
                    "lquote" => state.push('‘'),
                    "rquote" => state.push('’'),
                    "ldblquote" => state.push('“'),
                    "rdblquote" => state.push('”'),
                    "bullet" => state.push('•'),
                    _ => {}
                }
            }
            b'\r' | b'\n' => index += 1,
            _ => {
                let start = index;
                while index < bytes.len()
                    && !matches!(bytes[index], b'{' | b'}' | b'\\' | b'\r' | b'\n')
                {
                    index += 1;
                }
                if state.skip_depth == 0 {
                    let slice = &rtf[start..index];
                    for character in slice.chars() {
                        state.push(character);
                    }
                }
            }
        }
    }
    flush(builder, &mut state)?;
    Ok(skipped_objects)
}

fn flush(builder: &mut Builder, state: &mut State) -> Result<(), ExtractError> {
    let text = state.paragraph.trim().to_string();
    state.paragraph.clear();
    let outline = state.outline;
    state.outline = None;
    if text.is_empty() {
        return Ok(());
    }
    let kind = match outline {
        Some(level) => BlockKind::Heading { level },
        None if crate::formats::text::is_list_item(&text) => BlockKind::ListItem,
        None => BlockKind::Paragraph,
    };
    builder.block(kind, None, None, &text)
}

fn hex_value(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => 0,
    }
}

/// Decode one code-page byte; Windows-1252 differs from Latin-1 only in
/// `0x80..=0x9F`, and every other code page falls back to Latin-1 (a documented
/// limit of the subset, §7 Q12).
fn decode_code_page(code_page: u16, byte: u8) -> char {
    const CP1252_HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    if code_page == 1252 && (0x80..=0x9F).contains(&byte) {
        return CP1252_HIGH[usize::from(byte - 0x80)];
    }
    char::from(byte)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Builder;

    fn build_rtf(rtf: &str) -> crate::blocks::RawDocument {
        let mut builder = Builder::new(DocumentFormat::Rtf, 1_000_000);
        build(&mut builder, rtf, &CancelToken::new()).expect("rtf");
        builder.finish().expect("raw")
    }

    // SPEC-0008-R2: paragraphs become separate blocks and control words never
    // reach the text.
    #[test]
    fn paragraphs_and_control_words() {
        let raw = build_rtf(
            "{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Times;}}\
             \\pard\\outlinelevel0 Renewal terms\\par\
             \\pard The agreement stands.\\par}",
        );
        assert_eq!(raw.blocks.len(), 2);
        assert_eq!(raw.blocks[0].kind, BlockKind::Heading { level: 1 });
        assert_eq!(raw.blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(raw.text, "Renewal terms\nThe agreement stands.");
        for forbidden in ["fonttbl", "Times", "outlinelevel", "\\"] {
            assert!(!raw.text.contains(forbidden), "leaked {forbidden}");
        }
    }

    // SPEC-0008-R2: unicode and code-page escapes decode.
    #[test]
    fn unicode_and_code_page_escapes_decode() {
        let raw = build_rtf("{\\rtf1\\ansi\\ansicpg1252 Renova\\u231?\\u227?o caf\\'e9\\par}");
        assert!(raw.text.contains("Renovação"), "text={:?}", raw.text);
        assert!(raw.text.contains("café"), "text={:?}", raw.text);
    }

    // SPEC-0008-R2: pictures and objects are skipped, never opened.
    #[test]
    fn pictures_are_skipped() {
        let raw = build_rtf("{\\rtf1 Before {\\pict\\pngblip 89504e47}after\\par}");
        assert_eq!(raw.text, "Before after");
    }

    // SPEC-0008-R2: table cells are separate blocks.
    #[test]
    fn table_cells_are_separate_blocks() {
        let raw = build_rtf("{\\rtf1\\trowd a\\cell b\\cell\\row}");
        assert_eq!(
            raw.blocks
                .iter()
                .filter(|block| block.kind == BlockKind::TableCell)
                .count(),
            2
        );
    }

    // Malformed input never panics.
    #[test]
    fn malformed_rtf_does_not_panic() {
        for sample in ["", "{", "{}{}{", "\\", "{\\u}", "{\\'", "{\\*\\pict}"] {
            let _ = build_rtf(sample);
        }
    }

    // SPEC-0008-R4: a control symbol that is the first byte of a multi-byte
    // character must not split it. These are the exact bytes the WP-3.5 fuzz
    // run found: `{\rtf1\` then U+00E9 then `}`.
    #[test]
    fn non_ascii_control_symbol_does_not_panic() {
        let bytes: [u8; 10] = [0x7B, 0x5C, 0x72, 0x74, 0x66, 0x31, 0x5C, 0xC3, 0xA9, 0x7D];
        let rtf = std::str::from_utf8(&bytes).expect("the seed is valid UTF-8");
        assert_eq!(rtf, "{\\rtf1\\é}");
        // The unknown non-ASCII control symbol is ignored, as every unknown
        // control symbol is; what matters is that the parser returns a value.
        let raw = build_rtf(rtf);
        assert!(raw.text.trim().is_empty(), "text={:?}", raw.text);

        // The same character after a valid control word stays text, so the
        // boundary guard does not swallow ordinary non-ASCII content.
        let raw = build_rtf("{\\rtf1 Renova\\'e7\\u227?o\\par}");
        assert!(raw.text.contains("Renovação"), "text={:?}", raw.text);
    }
}
