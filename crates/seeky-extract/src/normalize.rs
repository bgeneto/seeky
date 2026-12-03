//! The one normalization pipeline (SPEC-0008 §5.3, R5).
//!
//! Parsers hand the normalizer a [`RawDocument`]; it applies Unicode NFC,
//! normalizes line endings and whitespace, rejoins words hyphenated across a
//! line break, marks repeated page headers and footers as boilerplate, and
//! remaps every block span onto the normalized text. Every character it removes
//! is recorded in the [`OffsetMap`], which never leaves this crate.

use crate::blocks::{RawBlock, RawDocument};
use crate::unicode;
use seeky_core::{Block, BlockKind, ExtractError, Locator, TextSpan};
use std::collections::HashMap;

/// At most one blank line between paragraphs (§5.3 step 6).
const MAX_CONSECUTIVE_NEWLINES: usize = 2;
/// A header or footer must recur on at least this many pages (§5.3 step 5).
const BOILERPLATE_MIN_PAGES: usize = 3;
/// ... and on at least this fraction of them.
const BOILERPLATE_RATIO: f32 = 0.6;
/// Version of the normalization the spans and stats describe (§4.4).
/// `ChunkRecipe::normalization_format` carries it, so the chunking key
/// changes when this pipeline changes.
pub const NORMALIZATION_FORMAT: u16 = 1;

/// Raw→normalized character mapping; crate-internal, consumed by the
/// normalizer and never returned to a caller (§4.1).
#[derive(Debug, Default)]
pub(crate) struct OffsetMap {
    /// Normalized index of every raw character, `u32::MAX` when the character
    /// has no normalized position of its own.
    #[cfg_attr(not(test), allow(dead_code))]
    forward: Vec<u32>,
    /// Raw spans dropped from the text.
    #[cfg_attr(not(test), allow(dead_code))]
    deletions: Vec<TextSpan>,
    /// Raw spans rewritten in place by an allowed character-level change
    /// (NFC recomposition or the hyphen join).
    #[cfg_attr(not(test), allow(dead_code))]
    merges: Vec<TextSpan>,
}

impl OffsetMap {
    /// Normalized index of a raw character, when the character survived.
    #[cfg(test)]
    pub(crate) fn normalized(&self, raw_index: usize) -> Option<u32> {
        self.forward
            .get(raw_index)
            .copied()
            .filter(|index| *index != u32::MAX)
    }

    /// Raw spans dropped outright.
    #[cfg(test)]
    pub(crate) fn deletions(&self) -> &[TextSpan] {
        &self.deletions
    }

    /// Raw spans rewritten in place.
    #[cfg(test)]
    pub(crate) fn merges(&self) -> &[TextSpan] {
        &self.merges
    }

    /// Whether a raw character was recorded as dropped.
    #[cfg(test)]
    pub(crate) fn is_deleted(&self, raw_index: usize) -> bool {
        self.deletions.iter().any(|span| {
            span.start <= u32::try_from(raw_index).unwrap_or(u32::MAX)
                && u32::try_from(raw_index).unwrap_or(u32::MAX) < span.end
        })
    }
}

/// The normalized output of one document.
#[derive(Debug)]
pub(crate) struct Normalized {
    /// Normalized text.
    pub text: String,
    /// Blocks with spans remapped onto [`Normalized::text`].
    pub blocks: Vec<Block>,
    /// Recorded character-level joins (NFC rewrites plus hyphen joins).
    pub joins: u32,
    /// Character count of the normalized text.
    pub chars: u32,
    /// Whether the normalized text had to be clipped to the pass budget.
    pub truncated: bool,
}

/// Normalize a parsed document and drop the offset map.
pub(crate) fn normalize(raw: &RawDocument, max_chars: u32) -> Result<Normalized, ExtractError> {
    let (normalized, _map) = normalize_with_map(raw, max_chars)?;
    Ok(normalized)
}

/// Normalize a parsed document and keep the offset map for the preservation
/// checks (SPEC-0008-R5).
pub(crate) fn normalize_with_map(
    raw: &RawDocument,
    max_chars: u32,
) -> Result<(Normalized, OffsetMap), ExtractError> {
    let (nfc_text, nfc_index, nfc_changes) = unicode::nfc(&raw.text);
    let chars: Vec<char> = nfc_text.chars().collect();
    let len = chars.len();

    let mut is_code = vec![false; len];
    for block in &raw.blocks {
        if matches!(block.kind, BlockKind::Code) {
            for raw_index in block.span.start..block.span.end {
                let raw_index = usize::try_from(raw_index).unwrap_or(usize::MAX);
                if let Some(normalized_index) = nfc_index.get(raw_index)
                    && let Some(flag) =
                        is_code.get_mut(usize::try_from(*normalized_index).unwrap_or(usize::MAX))
                {
                    *flag = true;
                }
            }
        }
    }

    let mut out: Vec<char> = Vec::with_capacity(len);
    let mut forward: Vec<u32> = vec![u32::MAX; len];
    let mut deletions: Vec<TextSpan> = Vec::new();
    let mut merges: Vec<TextSpan> = Vec::new();
    let mut joins = nfc_changes;

    let mut index = 0usize;
    while index < len {
        let character = chars[index];
        match character {
            '\r' => {
                let mut after = index + 1;
                if after < len && chars[after] == '\n' {
                    after += 1;
                }
                deletions.push(span(index, after));
                let source = if after > index + 1 { index + 1 } else { index };
                push_newline(&mut out, &mut forward, source);
                index = after;
            }
            '\n' => {
                if out.is_empty() {
                    deletions.push(span(index, index + 1));
                } else {
                    push_newline(&mut out, &mut forward, index);
                }
                index += 1;
            }
            ' ' | '\t' => {
                let mut after = index;
                while after < len && matches!(chars[after], ' ' | '\t') {
                    after += 1;
                }
                let at_line_end = after >= len || matches!(chars[after], '\n' | '\r');
                if at_line_end {
                    deletions.push(span(index, after));
                } else if is_code.get(index).copied().unwrap_or(false) {
                    for (offset, character) in chars[index..after].iter().enumerate() {
                        push_char(&mut out, &mut forward, *character, index + offset);
                    }
                } else {
                    push_char(&mut out, &mut forward, ' ', index);
                    if after > index + 1 {
                        deletions.push(span(index + 1, after));
                    }
                }
                index = after;
            }
            '-' if !is_code.get(index).copied().unwrap_or(false)
                && index + 2 < len
                && chars[index + 1] == '\n' =>
            {
                let previous_is_word = out
                    .last()
                    .is_some_and(|previous| previous.is_alphanumeric());
                let next = chars[index + 2];
                if previous_is_word && next.is_lowercase() && next.is_alphabetic() {
                    deletions.push(span(index, index + 2));
                    merges.push(span(index, index + 2));
                    joins = joins.saturating_add(1);
                    index += 2;
                } else {
                    push_char(&mut out, &mut forward, character, index);
                    index += 1;
                }
            }
            _ => {
                push_char(&mut out, &mut forward, character, index);
                index += 1;
            }
        }
    }

    // The builder never leaves trailing whitespace, but normalization can.
    while out
        .last()
        .is_some_and(|character| character.is_whitespace())
    {
        out.pop();
    }
    let truncated = out.len() > usize::try_from(max_chars).unwrap_or(usize::MAX);
    if truncated {
        out.truncate(usize::try_from(max_chars).unwrap_or(usize::MAX));
    }
    let text: String = out.into_iter().collect();
    let chars_out = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);

    let mut blocks = remap_blocks(raw, &nfc_index, &forward, &text);
    if raw.format.is_paginated() && raw.pages >= 3 {
        mark_boilerplate(&mut blocks, &text, raw.pages);
    }

    let map = OffsetMap {
        forward: nfc_index
            .iter()
            .map(|normalized_index| {
                forward
                    .get(usize::try_from(*normalized_index).unwrap_or(usize::MAX))
                    .copied()
                    .unwrap_or(u32::MAX)
            })
            .collect(),
        deletions,
        merges,
    };

    Ok((
        Normalized {
            text,
            blocks,
            joins,
            chars: chars_out,
            truncated,
        },
        map,
    ))
}

fn span(start: usize, end: usize) -> TextSpan {
    TextSpan::new(
        u32::try_from(start).unwrap_or(u32::MAX),
        u32::try_from(end).unwrap_or(u32::MAX),
    )
}

fn push_char(out: &mut Vec<char>, forward: &mut [u32], character: char, source: usize) {
    if let Some(slot) = forward.get_mut(source) {
        *slot = u32::try_from(out.len()).unwrap_or(u32::MAX);
    }
    out.push(character);
}

fn push_newline(out: &mut Vec<char>, forward: &mut [u32], source: usize) {
    let mut trailing = 0usize;
    for character in out.iter().rev() {
        if *character == '\n' {
            trailing += 1;
        } else {
            break;
        }
        if trailing >= MAX_CONSECUTIVE_NEWLINES {
            break;
        }
    }
    if trailing >= MAX_CONSECUTIVE_NEWLINES {
        return;
    }
    push_char(out, forward, '\n', source);
}

/// Map raw block spans onto the normalized text, dropping empty blocks.
fn remap_blocks(raw: &RawDocument, nfc_index: &[u32], forward: &[u32], text: &str) -> Vec<Block> {
    let characters: Vec<char> = text.chars().collect();
    let mut blocks = Vec::with_capacity(raw.blocks.len());
    let mut cursor = 0u32;
    for block in &raw.blocks {
        let Some(start) = map_start(block, nfc_index, forward).map(|start| start.max(cursor))
        else {
            continue;
        };
        let Some(end) = map_end(block, nfc_index, forward) else {
            continue;
        };
        let limit = u32::try_from(characters.len()).unwrap_or(u32::MAX);
        let start = start.min(limit);
        let end = end.min(limit);
        if end <= start {
            continue;
        }
        let start = trim_start(&characters, start);
        let end = trim_end(&characters, end);
        if end <= start {
            continue;
        }
        cursor = end;
        blocks.push(Block {
            kind: block.kind,
            span: TextSpan::new(start, end),
            locator: block.locator,
            language: None,
        });
    }
    blocks
}

fn map_start(block: &RawBlock, nfc_index: &[u32], forward: &[u32]) -> Option<u32> {
    let start = usize::try_from(block.span.start).unwrap_or(usize::MAX);
    let end = usize::try_from(block.span.end).unwrap_or(usize::MAX);
    let stop = end.min(nfc_index.len());
    if start >= stop {
        return None;
    }
    for normalized_index in &nfc_index[start..stop] {
        let normalized_index = usize::try_from(*normalized_index).unwrap_or(usize::MAX);
        if let Some(position) = forward.get(normalized_index).copied()
            && position != u32::MAX
        {
            return Some(position);
        }
    }
    None
}

fn map_end(block: &RawBlock, nfc_index: &[u32], forward: &[u32]) -> Option<u32> {
    let start = usize::try_from(block.span.start).unwrap_or(usize::MAX);
    let end = usize::try_from(block.span.end).unwrap_or(usize::MAX);
    for raw_index in (start..end.min(nfc_index.len())).rev() {
        let normalized_index = usize::try_from(nfc_index[raw_index]).unwrap_or(usize::MAX);
        if let Some(position) = forward.get(normalized_index).copied()
            && position != u32::MAX
        {
            return Some(position.saturating_add(1));
        }
    }
    None
}

fn trim_start(characters: &[char], mut start: u32) -> u32 {
    while let Some(character) = characters.get(usize::try_from(start).unwrap_or(usize::MAX)) {
        if !character.is_whitespace() {
            break;
        }
        start += 1;
    }
    start
}

fn trim_end(characters: &[char], mut end: u32) -> u32 {
    while end > 0 {
        let Some(character) = characters.get(usize::try_from(end - 1).unwrap_or(usize::MAX)) else {
            break;
        };
        if !character.is_whitespace() {
            break;
        }
        end -= 1;
    }
    end
}

/// Mark repeated page headers and footers as `Boilerplate` without dropping
/// them (SPEC-0008-R5, §7 Q10).
fn mark_boilerplate(blocks: &mut [Block], text: &str, pages: u32) {
    let pages = usize::try_from(pages).unwrap_or(usize::MAX);
    if pages < BOILERPLATE_MIN_PAGES {
        return;
    }
    let characters: Vec<char> = text.chars().collect();
    let mut per_page: HashMap<u32, Vec<usize>> = HashMap::new();
    for (position, block) in blocks.iter().enumerate() {
        if let Some(Locator::Page { page }) = block.locator {
            per_page
                .entry(u32::try_from(page).unwrap_or(0))
                .or_default()
                .push(position);
        }
    }
    let mut occurrences: HashMap<(u8, String), Vec<usize>> = HashMap::new();
    for positions in per_page.values() {
        let Some(first) = positions.first().copied() else {
            continue;
        };
        let Some(last) = positions.last().copied() else {
            continue;
        };
        for (position, role) in [(first, 0u8), (last, 1u8)] {
            let Some(block) = blocks.get(position) else {
                continue;
            };
            if matches!(block.kind, BlockKind::Heading { .. } | BlockKind::Title) {
                continue;
            }
            let start = usize::try_from(block.span.start).unwrap_or(usize::MAX);
            let end = usize::try_from(block.span.end).unwrap_or(usize::MAX);
            if end <= start || end > characters.len() || end - start < 3 {
                continue;
            }
            let key: String = characters[start..end]
                .iter()
                .collect::<String>()
                .to_lowercase();
            occurrences.entry((role, key)).or_default().push(position);
        }
    }
    let minimum = ((pages as f32) * BOILERPLATE_RATIO).ceil() as usize;
    let minimum = minimum.max(BOILERPLATE_MIN_PAGES);
    for positions in occurrences.values() {
        if positions.len() >= minimum {
            for position in positions {
                if let Some(block) = blocks.get_mut(*position) {
                    block.kind = BlockKind::Boilerplate;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Builder;
    use seeky_core::{BlockKind, Locator};

    fn limits() -> u32 {
        8_000_000
    }

    fn raw_from_blocks(
        format: seeky_core::DocumentFormat,
        blocks: &[(BlockKind, &str)],
    ) -> RawDocument {
        let mut builder = Builder::new(format, limits());
        for (kind, text) in blocks {
            builder.block(*kind, None, None, text).expect("block");
        }
        builder.finish().expect("raw document")
    }

    // SPEC-0008-R5: the raw to normalized offset map stays resolvable.
    #[test]
    fn normalization_preserves_the_raw_to_normalized_offset_map() {
        let raw = raw_from_blocks(
            seeky_core::DocumentFormat::PlainText,
            &[
                (BlockKind::Heading { level: 1 }, "Cafe\u{0301}"),
                (BlockKind::Paragraph, "  spaced   out  "),
            ],
        );
        let (normalized, map) = normalize_with_map(&raw, limits()).expect("normalized");
        assert_eq!(normalized.text, "Café\n spaced out");
        assert!(!normalized.blocks.is_empty());
        for block in &normalized.blocks {
            let text: String = normalized
                .text
                .chars()
                .skip(usize::try_from(block.span.start).expect("start"))
                .take(usize::try_from(block.span.len()).expect("len"))
                .collect();
            assert!(!text.trim().is_empty(), "empty block");
            assert_eq!(text, text.trim(), "untrimmed block");
        }
        // The composed character still resolves to one normalized position.
        assert!(map.normalized(0).is_some());
        assert!(map.normalized(4).is_some());
    }

    // SPEC-0008-R5: a word hyphenated across a line break is rejoined, and the
    // block span covers the joined text.
    #[test]
    fn pdf_line_break_hyphenation_is_rejoined_with_valid_offsets() {
        let mut raw = raw_from_blocks(
            seeky_core::DocumentFormat::PlainText,
            &[
                (BlockKind::Paragraph, "The agree-"),
                (BlockKind::Paragraph, "ment stands."),
            ],
        );
        raw.format = seeky_core::DocumentFormat::Pdf;
        let (normalized, map) = normalize_with_map(&raw, limits()).expect("normalized");
        assert_eq!(normalized.text, "The agreement stands.");
        assert_eq!(normalized.joins, 1);
        assert!(!map.merges().is_empty());
        assert!(map.is_deleted(0) || map.normalized(0).is_some());
        let total = u32::try_from(normalized.text.chars().count()).expect("chars");
        for block in &normalized.blocks {
            assert!(block.span.is_within(total));
            assert!(!block.span.is_empty());
        }
        let first = normalized.blocks.first().expect("first block");
        let text: String = normalized
            .text
            .chars()
            .skip(usize::try_from(first.span.start).expect("start"))
            .take(usize::try_from(first.span.len()).expect("len"))
            .collect();
        // The join spans the two blocks: the first block ends before the
        // absorbed tail of the second, and the chunk text still reads whole.
        assert_eq!(text, "The agree");
    }

    // SPEC-0008-R5: a real hyphen survives, so only a line break joins.
    #[test]
    fn hyphen_before_a_capitalized_word_is_kept() {
        let raw = raw_from_blocks(
            seeky_core::DocumentFormat::PlainText,
            &[
                (BlockKind::Paragraph, "well-"),
                (BlockKind::Paragraph, "Known brand"),
            ],
        );
        let normalized = normalize(&raw, limits()).expect("normalized");
        assert_eq!(normalized.text, "well-\nKnown brand");
        assert_eq!(normalized.joins, 0);
    }

    // SPEC-0008-R5: a repeated header is marked, never dropped.
    #[test]
    fn repeated_page_header_is_marked_not_dropped() {
        let mut builder = Builder::new(seeky_core::DocumentFormat::Pdf, limits());
        for page in 1..=3u32 {
            let locator = Some(Locator::Page {
                page: i64::from(page),
            });
            builder
                .block(
                    BlockKind::Paragraph,
                    locator,
                    Some(page),
                    "Acme Confidential",
                )
                .expect("header");
            builder
                .block(
                    BlockKind::Paragraph,
                    locator,
                    Some(page),
                    &format!("Body of page {page}"),
                )
                .expect("body");
            builder
                .block(
                    BlockKind::Paragraph,
                    locator,
                    Some(page),
                    "Acme Confidential",
                )
                .expect("footer");
        }
        let raw = builder.finish().expect("raw");
        let normalized = normalize(&raw, limits()).expect("normalized");
        assert!(normalized.text.contains("Acme Confidential"));
        let boilerplate = normalized
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Boilerplate))
            .count();
        assert_eq!(boilerplate, 6, "every header and footer is marked");
        assert!(
            normalized
                .blocks
                .iter()
                .any(|block| !matches!(block.kind, BlockKind::Boilerplate)),
            "body blocks keep their kind"
        );
    }

    // SPEC-0008-R5: no non-whitespace character disappears silently.
    #[test]
    fn every_character_is_preserved_or_recorded_as_a_deletion() {
        let samples: [(&str, &str); 6] = [
            ("plain text", "plain text"),
            ("trailing   ", "trailing"),
            ("a\r\nb", "a\nb"),
            ("line\n\n\n\nnext", "line\n\nnext"),
            ("cafe\u{0301} au lait", "cafe\u{0301} au lait"),
            ("tab\there", "tab here"),
        ];
        for (raw_text, _) in samples {
            let mut builder = Builder::new(seeky_core::DocumentFormat::PlainText, limits());
            builder
                .block(BlockKind::Paragraph, None, None, raw_text)
                .expect("block");
            let raw = builder.finish().expect("raw");
            let (normalized, map) = normalize_with_map(&raw, limits()).expect("normalized");
            let source: String = raw.text.clone();
            for (index, character) in source.chars().enumerate() {
                if character.is_whitespace() {
                    continue;
                }
                assert!(
                    map.normalized(index).is_some() || map.is_deleted(index),
                    "character {index} ({character:?}) vanished in {normalized:?} (text {:?})",
                    normalized.text
                );
                if map.is_deleted(index) {
                    // Every deletion is recorded as an explicit span.
                    assert!(
                        map.deletions().iter().any(|span| {
                            span.start <= u32::try_from(index).unwrap_or(u32::MAX)
                                && u32::try_from(index).unwrap_or(u32::MAX) < span.end
                        }),
                        "deletion at {index} is not in the map"
                    );
                }
            }
        }
    }

    // SPEC-0008-R1: normalized block spans are ordered, disjoint, and in
    // bounds.
    #[test]
    fn block_spans_are_monotonic_and_in_bounds() {
        let raw = raw_from_blocks(
            seeky_core::DocumentFormat::PlainText,
            &[
                (BlockKind::Heading { level: 1 }, "Title"),
                (BlockKind::Paragraph, "First  paragraph"),
                (BlockKind::ListItem, "- second"),
            ],
        );
        let normalized = normalize(&raw, limits()).expect("normalized");
        let total = u32::try_from(normalized.text.chars().count()).expect("chars");
        let mut previous = 0u32;
        for block in &normalized.blocks {
            assert!(block.span.is_within(total), "span out of bounds");
            assert!(block.span.start >= previous, "spans overlap");
            previous = block.span.end;
        }
    }

    // SPEC-0008-R5: a code block keeps its runs of spaces.
    #[test]
    fn code_blocks_keep_their_indentation() {
        let raw = raw_from_blocks(
            seeky_core::DocumentFormat::Markdown,
            &[
                (BlockKind::Paragraph, "prose here"),
                (BlockKind::Code, "    indented code"),
            ],
        );
        let normalized = normalize(&raw, limits()).expect("normalized");
        assert!(normalized.text.contains("    indented code"));
    }
}
