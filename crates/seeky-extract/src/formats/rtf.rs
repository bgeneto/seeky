//! RTF through a documented control-word subset (SPEC-0008 §5.2, §7 Q12).
//!
//! Paragraphs, runs, `\outlinelevel` headings, table cells, `\uN` escapes, and
//! `\'hh` code-page bytes are understood; every other control word is ignored
//! and never emitted as text. Embedded objects and pictures are skipped and
//! counted, not opened. The bytes of `\bin` are not skipped: the parser sees
//! decoded text, where one byte need not be one character.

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

/// What a group says. It ends with the group (SPEC-0008-R37 (c)).
///
/// Kept small: the stack holds one for every open brace of a file.
#[derive(Clone, Copy)]
struct Group {
    /// The text is not document text.
    skip: bool,
    /// The code page of the `\'hh` bytes.
    code_page: u16,
    /// How many characters follow a `\u` for readers without Unicode (`\uc`).
    unicode_skip: u16,
}

struct State {
    group: Group,
    outline: Option<u8>,
    /// Characters after the last `\u` that are still to be skipped.
    pending_skip: u16,
    /// The first half of a surrogate pair, waiting for the second.
    high_half: Option<u32>,
    paragraph: String,
}

impl State {
    fn new() -> Self {
        Self {
            group: Group {
                skip: false,
                code_page: 1252,
                unicode_skip: 1,
            },
            outline: None,
            pending_skip: 0,
            high_half: None,
            paragraph: String::new(),
        }
    }

    /// Whether the next character of the source is text of the document.
    ///
    /// A character of the fallback that follows `\u` is counted here.
    fn takes_text(&mut self) -> bool {
        if self.group.skip {
            return false;
        }
        if self.pending_skip > 0 {
            self.pending_skip -= 1;
            return false;
        }
        true
    }

    fn push(&mut self, character: char) {
        if self.takes_text() {
            self.end_half();
            self.paragraph.push(character);
        }
    }

    /// Push what `\u` names: a character, or one half of a surrogate pair
    /// (SPEC-0008-R37 (d)).
    fn push_unicode(&mut self, value: u32) {
        if !self.takes_text() {
            return;
        }
        let character = match value {
            0xD800..=0xDBFF => {
                self.end_half();
                self.high_half = Some(value);
                return;
            }
            0xDC00..=0xDFFF => self.high_half.take().and_then(|high| {
                char::from_u32(0x1_0000 + ((high - 0xD800) << 10) + (value - 0xDC00))
            }),
            _ => {
                self.end_half();
                char::from_u32(value)
            }
        };
        self.paragraph
            .push(character.unwrap_or(char::REPLACEMENT_CHARACTER));
    }

    /// A first half that no second half followed is not a character.
    fn end_half(&mut self) {
        if self.high_half.take().is_some() {
            self.paragraph.push(char::REPLACEMENT_CHARACTER);
        }
    }

    /// The paragraph so far, which starts again empty.
    fn take_paragraph(&mut self) -> String {
        self.end_half();
        let text = self.paragraph.trim().to_string();
        self.paragraph.clear();
        text
    }
}

/// The number that `\u` names. It is a signed 16-bit number, so a writer puts a
/// character above 32,767 as a negative one (SPEC-0008-R37 (d)).
fn unicode_value(parameter: Option<i64>) -> u32 {
    parameter
        .map(|value| if value < 0 { value + 65_536 } else { value })
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(u32::from(char::REPLACEMENT_CHARACTER))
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
    let mut stack: Vec<Group> = Vec::new();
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
                stack.push(state.group);
                // The fallback of a `\u` ends at a brace.
                state.pending_skip = 0;
                index += 1;
            }
            b'}' => {
                if let Some(outer) = stack.pop() {
                    state.group = outer;
                }
                state.pending_skip = 0;
                index += 1;
            }
            b'\\' => {
                index += 1;
                let start = index;
                while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                    index += 1;
                }
                let word = &rtf[start..index];
                if word.is_empty() {
                    // A control symbol is one character. It has no parameter
                    // and no delimiting space: `\-` is not a minus sign.
                    let symbol = bytes.get(index).copied();
                    index += 1;
                    match symbol {
                        Some(b'\\' | b'{' | b'}') => {
                            state.push(char::from(symbol.unwrap_or(b'\\')));
                        }
                        // An ignorable destination, as in `{\*\generator`.
                        Some(b'*') => state.group.skip = true,
                        Some(b'~') => state.push('\u{00A0}'),
                        // The non-breaking hyphen. The optional hyphen (`\-`)
                        // is not text.
                        Some(b'_') => state.push('-'),
                        Some(b'\'') => {
                            let high = bytes.get(index).copied().unwrap_or(b'0');
                            let low = bytes.get(index + 1).copied().unwrap_or(b'0');
                            index += 2;
                            let byte = (hex_value(high) << 4) | hex_value(low);
                            let character = decode_code_page(state.group.code_page, byte);
                            state.push(character);
                        }
                        // A backslash before a line break is `\par`. The LF of
                        // a CRLF is then an ordinary line break.
                        Some(b'\r' | b'\n') if !state.group.skip => {
                            flush(builder, &mut state)?;
                        }
                        _ => {}
                    }
                    continue;
                }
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
                if IGNORED_DESTINATIONS.contains(&word) {
                    if matches!(word, "pict" | "object" | "objdata") {
                        skipped_objects = skipped_objects.saturating_add(1);
                    }
                    state.group.skip = true;
                    continue;
                }
                match word {
                    "ansicpg" => {
                        state.group.code_page = parameter
                            .and_then(|value| u16::try_from(value).ok())
                            .unwrap_or(1252);
                    }
                    "uc" => {
                        state.group.unicode_skip = parameter
                            .and_then(|value| u16::try_from(value).ok())
                            .unwrap_or(1);
                    }
                    "u" => {
                        state.push_unicode(unicode_value(parameter));
                        state.pending_skip = state.group.unicode_skip;
                    }
                    // The words above say something about their group. Those
                    // below act on the text, which a group that is not text
                    // must not do (SPEC-0008-R37 (c)).
                    _ if state.group.skip => {}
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
                    "cell" => {
                        let text = state.take_paragraph();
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
                if !state.group.skip {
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
    let text = state.take_paragraph();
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
    use proptest::prelude::*;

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

    // SPEC-0008-R37 (c): the marked destinations that real writers emit end
    // with their own group.
    #[test]
    fn a_marked_rtf_group_hides_only_itself() {
        for hidden in [
            "{\\*\\generator Riched20 10.0;}",
            "{\\*\\listtable{\\list\\listid1 hidden}}",
            "{\\*\\fonttbl hidden}",
            "{\\*\\unknown {\\*\\generator hidden}hidden}",
            "{\\*\\x\\*\\y hidden}",
        ] {
            let raw = build_rtf(&format!(
                "{{\\rtf1 Before {hidden}after\\par Second.\\par}}"
            ));
            assert_eq!(raw.text, "Before after\nSecond.", "{hidden}");
        }
    }

    // SPEC-0008-R37 (c): a picture inside a marked group, as word processors
    // write it, with its fallback beside it.
    #[test]
    fn an_rtf_picture_hides_only_itself() {
        let raw = build_rtf(
            "{\\rtf1 Before {\\*\\shppict{\\pict\\pngblip 89504e47}}\
             {\\nonshppict{\\pict\\wmetafile8 0100}}after\\par Second.\\par}",
        );
        assert_eq!(raw.text, "Before after\nSecond.");
    }

    // SPEC-0008-R37 (c): `\uc`, the code page, and a fallback that is not yet
    // skipped end with their group.
    #[test]
    fn what_an_rtf_group_says_ends_with_it() {
        let raw = build_rtf("{\\rtf1{\\uc0 a}\\u233?b\\par}");
        assert_eq!(raw.text, "aéb", "\\uc");
        let raw = build_rtf("{\\rtf1\\ansicpg1252{\\ansicpg1250 a}\\'80\\par}");
        assert_eq!(raw.text, "a€", "code page");
        let raw = build_rtf("{\\rtf1{\\uc3\\u233?}abc{\\uc3\\u233{d}ef}\\par}");
        assert_eq!(raw.text, "éabcédef", "fallback at a brace");
    }

    // SPEC-0008-R37 (d): a negative number is a UTF-16 unit above 32,767, and
    // two halves of a surrogate pair are one character.
    #[test]
    fn rtf_characters_above_32767_are_right() {
        for (rtf, text) in [
            ("a\\u-244?b", "a\u{FF0C}b"),
            ("a\\u-10179?\\u-8704?b", "a\u{1F600}b"),
            ("\\uc0\\u-10176\\u-9216 b", "\u{20000}b"),
            ("\\u-10179\\'3f{\\u-8704\\'3f}", "\u{1F600}"),
            // A half without the other half.
            ("a\\u-10179?b", "a\u{FFFD}b"),
            ("a\\u-8704?b", "a\u{FFFD}b"),
            ("\\u-10179?\\u-10179?\\u-8704?", "\u{FFFD}\u{1F600}"),
            ("a\\u-10179?\\par b", "a\u{FFFD}\nb"),
            ("a\\u-10179?\\cell b", "a\u{FFFD}\nb"),
            ("a\\u-10179?", "a\u{FFFD}"),
            // A half in a hidden group is not there.
            ("a{\\*\\x\\u-10179?}\\u-8704?b", "a\u{FFFD}b"),
            // No character has this number.
            ("a\\u-70000?b", "a\u{FFFD}b"),
        ] {
            let raw = build_rtf(&format!("{{\\rtf1 {rtf}}}"));
            assert_eq!(raw.text, text, "{rtf}");
        }
    }

    // SPEC-0008-R2: a control symbol is one character. It takes no parameter,
    // so the optional hyphen is not a minus sign.
    #[test]
    fn rtf_hyphens_neither_join_words_nor_lose_letters() {
        for (rtf, text) in [
            // The optional hyphen shows only at a line end; docx drops it too.
            ("co\\-operate", "cooperate"),
            ("a\\-5 b\\- c", "a5 b c"),
            // The non-breaking hyphen is a hyphen.
            ("twenty\\_one", "twenty-one"),
        ] {
            let raw = build_rtf(&format!("{{\\rtf1 {rtf}}}"));
            assert_eq!(raw.text, text, "{rtf}");
        }
    }

    // SPEC-0008-R37 (c): the control words of a group that is not text do not
    // act on the text outside it.
    #[test]
    fn a_header_or_style_sheet_does_not_split_the_paragraphs_outside() {
        let raw = build_rtf(
            "{\\rtf1{\\stylesheet{\\s1\\outlinelevel0 heading 1;}}\
             Body{\\header\\pard\\plain Title\\par}\
             {\\*\\annotation\\par\\line\\sect\\page\\cell\\row\\tab\\emdash note} text\\par}",
        );
        assert_eq!(raw.text, "Body text");
        assert_eq!(raw.blocks.len(), 1);
        assert_eq!(raw.blocks[0].kind, BlockKind::Paragraph);

        let raw = build_rtf("{\\rtf1\\outlinelevel0 Head{\\footer\\pard x\\par}ing\\par}");
        assert_eq!(raw.text, "Heading");
        assert_eq!(raw.blocks[0].kind, BlockKind::Heading { level: 1 });
    }

    // SPEC-0008-R2: a backslash before a line break is `\par`, and in a group
    // that is not text it does nothing (R37 (c)).
    #[test]
    fn a_backslash_before_a_line_break_ends_the_paragraph() {
        for line_break in ["\r", "\n", "\r\n"] {
            let raw = build_rtf(&format!(
                "{{\\rtf1\\outlinelevel0 First\\{line_break}last\
                 {{\\header x\\{line_break}y}} word\\{line_break}}}"
            ));
            assert_eq!(raw.text, "First\nlast word", "{line_break:?}");
            assert_eq!(raw.blocks.len(), 2);
            assert_eq!(raw.blocks[0].kind, BlockKind::Heading { level: 1 });
            assert_eq!(raw.blocks[1].kind, BlockKind::Paragraph);
        }
    }

    /// A piece of a generated document.
    #[derive(Clone, Debug)]
    enum Node {
        Word(String),
        /// An index into `ESCAPES`.
        Escape(usize),
        /// `\u233`, followed by as many fallback characters as `\uc` says here.
        Unicode,
        Group(Vec<Node>),
        /// A group that sets `\uc` for itself.
        Uc(usize, Vec<Node>),
        /// A group that is not text: its opening, then anything.
        Hidden(&'static str, Vec<Node>),
        /// A control word that acts on the text. It is written only inside a
        /// group that is not text, where it must do nothing.
        Action(&'static str),
    }

    const ACTIONS: &[&str] = &[
        "\\par ",
        "\\line ",
        "\\sect ",
        "\\page ",
        "\\cell ",
        "\\row ",
        "\\pard ",
        "\\outlinelevel3 ",
        "\\tab ",
        "\\emdash ",
        "\\\r",
        "\\\n",
        "\\\r\n",
    ];

    /// Control sequences and the text each one stands for.
    const ESCAPES: &[(&str, &str)] = &[
        ("\\{", "{"),
        ("\\}", "}"),
        ("\\\\", "\\"),
        ("\\'e9", "é"),
        ("\\emdash ", "—"),
    ];

    const HIDDEN: &[&str] = &[
        "{\\fonttbl ",
        "{\\pict ",
        "{\\info ",
        "{\\generator ",
        "{\\*\\generator ",
        "{\\*\\listtable ",
        "{\\*\\shppict ",
        "{\\*\\unknown ",
    ];

    fn node() -> impl Strategy<Value = Node> {
        let leaf = prop_oneof![
            "[a-z]{1,5} ?".prop_map(Node::Word),
            (0..ESCAPES.len()).prop_map(Node::Escape),
            Just(Node::Unicode),
            prop::sample::select(ACTIONS).prop_map(Node::Action),
        ];
        leaf.prop_recursive(4, 48, 5, |inner| {
            let children = prop::collection::vec(inner, 0..5);
            prop_oneof![
                children.clone().prop_map(Node::Group),
                (0..4usize, children.clone()).prop_map(|(uc, nodes)| Node::Uc(uc, nodes)),
                (prop::sample::select(HIDDEN), children)
                    .prop_map(|(open, nodes)| Node::Hidden(open, nodes)),
            ]
        })
    }

    /// Write `nodes` as RTF, and into `text` what a reader has to see of them.
    fn render(nodes: &[Node], uc: usize, shown: bool, rtf: &mut String, text: &mut String) {
        for node in nodes {
            let seen = match node {
                Node::Word(word) => {
                    // The space ends a control word that may stand before.
                    rtf.push_str("{}");
                    rtf.push_str(word);
                    word.as_str()
                }
                Node::Escape(index) => {
                    rtf.push_str(ESCAPES[*index].0);
                    ESCAPES[*index].1
                }
                Node::Unicode => {
                    rtf.push_str("\\u233 ");
                    rtf.push_str(&"?".repeat(uc));
                    "é"
                }
                Node::Action(word) => {
                    if !shown {
                        rtf.push_str(word);
                    }
                    ""
                }
                Node::Group(children) => {
                    rtf.push('{');
                    render(children, uc, shown, rtf, text);
                    rtf.push('}');
                    ""
                }
                Node::Uc(own, children) => {
                    rtf.push_str(&format!("{{\\uc{own} "));
                    render(children, *own, shown, rtf, text);
                    rtf.push('}');
                    ""
                }
                Node::Hidden(open, children) => {
                    rtf.push_str(open);
                    render(children, uc, false, rtf, text);
                    rtf.push('}');
                    ""
                }
            };
            if shown {
                text.push_str(seen);
            }
        }
    }

    proptest! {
        // SPEC-0008-R37 (c): whatever groups a document nests, all of the text
        // outside the groups that are not text is read, and nothing inside.
        #[test]
        fn rtf_groups_that_are_not_text_hide_exactly_themselves(
            nodes in prop::collection::vec(node(), 0..8),
        ) {
            let mut rtf = String::from("{\\rtf1\\outlinelevel0 ");
            let mut text = String::new();
            render(&nodes, 1, true, &mut rtf, &mut text);
            rtf.push('}');
            let raw = build_rtf(&rtf);
            prop_assert_eq!(&raw.text, text.trim(), "{}", rtf);
            for block in &raw.blocks {
                prop_assert_eq!(block.kind, BlockKind::Heading { level: 1 }, "{}", rtf);
            }
        }
    }
}
