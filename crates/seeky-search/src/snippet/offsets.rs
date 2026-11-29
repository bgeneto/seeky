//! The single character-span → byte-range conversion (SPEC-0011-R33).
//!
//! The index records passage spans in **characters** (SPEC-0008 `TextSpan`)
//! while Rust slicing and the gold evidence spans of SPEC-0004 use **UTF-8
//! bytes**. [`CharMap`] performs that conversion exactly once per snippet call,
//! with one `char_indices` walk over the canonical document text, and every
//! offset the engine emits is asked of this map. Windows, sentences, and
//! highlights do all their arithmetic in character indices and never convert
//! again (§4.3).

use seeky_core::SnippetError;

// A thread-local counter keeps the R33 check exact while the harness runs tests
// in parallel, one thread each.
#[cfg(test)]
thread_local! {
    pub(super) static CONSTRUCTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Byte offsets of the characters `start_char..=end_char` of one text.
///
/// `offsets[index - start_char]` is the byte offset of character `index`, so
/// the slice `offsets[i]..offsets[i + 1]` is exactly that character's UTF-8
/// bytes. The last entry is the byte end of the passage, which is on a
/// character boundary by construction.
#[derive(Clone, Debug)]
pub(super) struct CharMap {
    start_char: u32,
    /// One entry per character plus the exclusive byte end.
    offsets: Vec<usize>,
}

impl CharMap {
    /// Convert one validated character span.
    ///
    /// # Errors
    ///
    /// [`SnippetError::OffsetsOutOfRange`] when the span is reversed or ends
    /// past the text's character count.
    pub(super) fn new(text: &str, start_char: u32, end_char: u32) -> Result<Self, SnippetError> {
        #[cfg(test)]
        CONSTRUCTIONS.with(|counter| counter.set(counter.get() + 1));

        if start_char > end_char {
            return Err(SnippetError::OffsetsOutOfRange {
                start: start_char,
                end: end_char,
                chars: char_count(text),
            });
        }
        let mut offsets = Vec::with_capacity((end_char - start_char) as usize + 1);
        let mut chars = 0_u32;
        for (index, (byte, _)) in text.char_indices().enumerate() {
            let index = index as u32;
            if (start_char..=end_char).contains(&index) {
                offsets.push(byte);
            }
            chars = index + 1;
        }
        if end_char > chars {
            return Err(SnippetError::OffsetsOutOfRange {
                start: start_char,
                end: end_char,
                chars,
            });
        }
        if end_char == chars {
            offsets.push(text.len());
        }
        Ok(Self {
            start_char,
            offsets,
        })
    }

    /// Byte offset of one character index, or `None` outside the span.
    pub(super) fn byte(&self, char_index: u32) -> Option<usize> {
        let relative = char_index.checked_sub(self.start_char)?;
        usize::try_from(relative)
            .ok()
            .and_then(|relative| self.offsets.get(relative).copied())
    }

    /// Exclusive byte end of the span; always on a character boundary.
    pub(super) fn end_byte(&self) -> usize {
        self.offsets.last().copied().unwrap_or(0)
    }
}

/// Character count of a text, computed only on an error path.
fn char_count(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_span_maps_to_the_expected_byte_range() {
        // SPEC-0011-R33: ASCII, pt/en accents, CJK, Thai, combining marks, and
        // emoji all convert through the same walk.
        let cases = [
            ("plain ascii text", 0, 5, 5, "plain"),
            ("café creme", 0, 4, 5, "café"),
            ("café creme", 5, 10, 11, "creme"),
            ("索引 建立", 0, 2, 6, "索引"),
            ("ภาษาไทย", 0, 4, 12, "ภาษา"),
            ("a\u{301}b", 0, 2, 3, "a\u{301}"),
            ("👍🏽 ok", 0, 2, 8, "👍🏽"),
        ];
        for (text, start, end, byte_end, expected) in cases {
            let map = CharMap::new(text, start, end).expect("span is valid");
            let start_byte = map.byte(start).expect("start byte");
            assert_eq!(&text[start_byte..map.end_byte()], expected);
            assert_eq!(map.end_byte(), byte_end, "text {text:?}");
        }
    }

    #[test]
    fn char_span_at_the_text_end_maps_to_the_last_boundary() {
        // SPEC-0011-R33: the exclusive end of the whole text is its byte length.
        for text in ["", "abc", "ação", "索引", "a\u{301}"] {
            let chars = char_count(text);
            let map = CharMap::new(text, chars, chars).expect("end span");
            assert_eq!(map.end_byte(), text.len());
            assert_eq!(map.byte(chars), Some(text.len()));
        }
        // A zero-length span at the start of an empty text is still a boundary.
        let empty = CharMap::new("", 0, 0).expect("empty text");
        assert_eq!(empty.byte(0), Some(0));
        assert_eq!(empty.end_byte(), 0);
    }

    #[test]
    fn reversed_and_out_of_range_spans_are_typed() {
        // SPEC-0011-R18, R19: never slice, always a typed error.
        let reversed = CharMap::new("abc", 2, 1).expect_err("reversed");
        assert_eq!(
            reversed,
            SnippetError::OffsetsOutOfRange {
                start: 2,
                end: 1,
                chars: 3
            }
        );
        let beyond = CharMap::new("abc", 0, 4).expect_err("beyond");
        assert_eq!(
            beyond,
            SnippetError::OffsetsOutOfRange {
                start: 0,
                end: 4,
                chars: 3
            }
        );
        let start_beyond = CharMap::new("ação", 9, 9).expect_err("start beyond");
        assert!(matches!(
            start_beyond,
            SnippetError::OffsetsOutOfRange { chars: 4, .. }
        ));
    }

    #[test]
    fn byte_lookup_outside_the_span_is_none() {
        let map = CharMap::new("abcdef", 2, 4).expect("span");
        assert_eq!(map.byte(1), None);
        assert_eq!(map.byte(2), Some(2));
        assert_eq!(map.byte(4), Some(4));
        assert_eq!(map.byte(5), None);
    }
}
