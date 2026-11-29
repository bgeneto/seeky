//! Model-independent, structure-aware chunking (SPEC-0008-R17-R22, §5.7).
//!
//! The chunker never loads a tokenizer: it budgets with a versioned
//! script-aware character estimator (R20, R21), so a model swap re-embeds
//! without re-chunking. Boundaries are anchored to the chunk's own start: a
//! chunk's end is chosen from candidate boundaries at or after that start and
//! from the content there, never from the previous chunk's length, so an edit
//! moves at most the chunk that contains it and the one after it (R19).

use seeky_core::{
    Block, BlockKind, CancelToken, Chunk, ChunkRecipe, ChunkSource, ChunkStats, ExtractedDocument,
    HeadingRef, Locator, TextSpan,
};
use std::borrow::Cow;

mod strategy;

pub use strategy::{ChunkPlan, ChunkStrategy, chunk_with_plan};

/// Characters per token for Latin script (a deliberate over-estimate).
const LATIN_CHARS_PER_TOKEN: f32 = 3.2;
/// Characters per token for CJK script.
const CJK_CHARS_PER_TOKEN: f32 = 1.6;
/// One candidate boundary in four is an anchor, for content-defined chunking.
const ANCHOR_MODULUS: u64 = 4;
/// A chunk may grow to this multiple of the target to reach an anchor.
const CEILING_FACTOR: f32 = 2.0;

/// One sentence-sized unit of the document.
#[derive(Clone, Copy, Debug)]
struct Unit {
    start: u32,
    end: u32,
    /// Section identifier; a new value starts at a hard boundary.
    section: u32,
    /// The heading level when this unit begins a heading block.
    heading_level: Option<u8>,
}

/// Versioned token estimate of a slice of text (§5.7 step 7).
#[must_use]
pub fn estimate_tokens(text: &str) -> u32 {
    let units: f32 = text.chars().map(token_units).sum();
    units.ceil() as u32
}

/// The additive weight of one character, in tokens.
///
/// [`estimate_tokens`] is the ceiling of the sum, so a scan can accumulate the
/// weights incrementally and stay linear (the window strategies in
/// [`self::strategy`] rely on it).
pub(crate) fn token_units(character: char) -> f32 {
    if is_cjk(character) {
        1.0 / CJK_CHARS_PER_TOKEN
    } else {
        1.0 / LATIN_CHARS_PER_TOKEN
    }
}

fn is_cjk(character: char) -> bool {
    matches!(character as u32,
        0x3040..=0x30FF      // kana
        | 0x3400..=0x4DBF    // CJK extension A
        | 0x4E00..=0x9FFF    // CJK unified
        | 0xAC00..=0xD7AF    // Hangul syllables
        | 0xF900..=0xFAFF    // CJK compatibility
        | 0x20000..=0x2FA1F  // CJK extensions B+
    )
}

/// Chunk one document with one recipe.
///
/// Cancellation stops the walk and returns the chunks produced so far; the
/// caller decides what to do with an incomplete result.
pub fn chunk(
    doc: &ExtractedDocument,
    recipe: &ChunkRecipe,
    cancel: &CancelToken,
) -> (Vec<Chunk>, ChunkStats) {
    let characters: Vec<char> = doc.text.chars().collect();
    let units = build_units(doc, &characters);
    if units.is_empty() {
        return (Vec::new(), ChunkStats::default());
    }
    let target = recipe.target_tokens.max(1);
    let ceiling = ((target as f32) * CEILING_FACTOR) as u32;

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut index = 0usize;
    while index < units.len() {
        if cancel.is_cancelled() {
            break;
        }
        let section = units[index].section;
        let mut cursor = index;
        let mut tokens = 0u32;
        while cursor < units.len() && units[cursor].section == section {
            // A heading closes the previous chunk and opens this one.
            if cursor > index && units[cursor].heading_level.is_some() {
                break;
            }
            tokens = tokens.saturating_add(tokens_of(&characters, &units[cursor]));
            cursor += 1;
            if tokens >= target {
                break;
            }
        }
        // Reach an anchored boundary so a local edit does not move this chunk's
        // end just because a neighbour changed.
        while cursor < units.len() && units[cursor].section == section && tokens < ceiling {
            if units[cursor].heading_level.is_some() || is_anchor(&characters, &units[cursor]) {
                break;
            }
            tokens = tokens.saturating_add(tokens_of(&characters, &units[cursor]));
            cursor += 1;
        }
        if cursor == index {
            cursor = index + 1;
        }
        ranges.push((index, cursor));
        index = cursor;
    }

    let mut board = HeadingBoard::new(doc, &characters);
    let mut chunks: Vec<Chunk> = Vec::with_capacity(ranges.len());
    for (ordinal, (first, last)) in ranges.iter().copied().enumerate() {
        let start = units[first].start;
        let end = units[last - 1].end;
        let heading_path = board.path_at(start);
        // Overlap repeats the previous chunk's tail, never crossing a hard
        // boundary and never more than half of that chunk.
        let mut chunk_start = start;
        if ordinal > 0
            && recipe.overlap_tokens > 0
            && let Some(&(previous_first, previous_last)) = ranges.get(ordinal - 1)
            && units[previous_first].section == units[first].section
        {
            chunk_start =
                overlap_start_of(&characters, &units, previous_first, previous_last, recipe)
                    .min(start);
        }
        let text = slice(&characters, chunk_start, end);
        chunks.push(Chunk {
            ordinal: u32::try_from(ordinal).unwrap_or(0),
            span: TextSpan::new(chunk_start, end),
            locator: resident_locator(doc, chunk_start),
            heading_path,
            token_estimate: estimate_tokens(&text),
            text_hash: *blake3::hash(text.as_bytes()).as_bytes(),
            source: ChunkSource::Extracted,
        });
    }

    let mut merged_tiny = 0u32;
    let sections: Vec<u32> = ranges
        .iter()
        .map(|(first, _)| units[*first].section)
        .collect();
    merge_tiny(
        &mut chunks,
        &characters,
        &sections,
        recipe,
        &mut merged_tiny,
    );

    let mut capped = false;
    let mut dropped_chars = 0u32;
    let maximum = usize::try_from(recipe.max_chunks_per_file).unwrap_or(usize::MAX);
    if maximum > 0 && chunks.len() > maximum {
        capped = true;
        let drop_from = chunks[maximum].span.start;
        dropped_chars = u32::try_from(characters.len())
            .unwrap_or(u32::MAX)
            .saturating_sub(drop_from);
        chunks.truncate(maximum);
    }
    for (ordinal, chunk) in chunks.iter_mut().enumerate() {
        chunk.ordinal = u32::try_from(ordinal).unwrap_or(0);
    }
    let stats = ChunkStats {
        chunks: u32::try_from(chunks.len()).unwrap_or(u32::MAX),
        merged_tiny,
        capped,
        dropped_chars,
    };
    (chunks, stats)
}

fn heading_level(block: &Block) -> Option<u8> {
    match block.kind {
        BlockKind::Heading { level } => Some(level),
        BlockKind::SlideTitle => Some(1),
        _ => None,
    }
}

fn push_heading(stack: &mut Vec<HeadingRef>, heading: &(u32, u8, String)) {
    while stack.last().is_some_and(|entry| entry.level >= heading.1) {
        let _ = stack.pop();
    }
    stack.push(HeadingRef {
        level: heading.1,
        text: heading.2.clone(),
    });
}

/// The in-document heading stack walked in chunk-start order (SPEC-0008 §5.7
/// step 4), shared by every chunking strategy so the heading path of a chunk
/// depends on its position, never on the boundary policy that produced it.
pub(crate) struct HeadingBoard {
    headings: Vec<(u32, u8, String)>,
    cursor: usize,
    stack: Vec<HeadingRef>,
}

impl HeadingBoard {
    pub(crate) fn new(doc: &ExtractedDocument, characters: &[char]) -> Self {
        let headings = doc
            .blocks
            .iter()
            .filter_map(|block| {
                let level = heading_level(block)?;
                Some((
                    block.span.start,
                    level,
                    slice(characters, block.span.start, block.span.end),
                ))
            })
            .collect();
        Self {
            headings,
            cursor: 0,
            stack: Vec::new(),
        }
    }

    /// The heading path in scope at `start`.
    ///
    /// Headings that begin exactly at `start` enter the stack after the path is
    /// taken, so a chunk that starts at a heading does not repeat it (§5.7
    /// step 4). `start` values must be non-decreasing across calls.
    pub(crate) fn path_at(&mut self, start: u32) -> Vec<HeadingRef> {
        while self
            .headings
            .get(self.cursor)
            .is_some_and(|heading| heading.0 < start)
        {
            let heading = &self.headings[self.cursor];
            push_heading(&mut self.stack, heading);
            self.cursor += 1;
        }
        let path = self.stack.clone();
        while self
            .headings
            .get(self.cursor)
            .is_some_and(|heading| heading.0 == start)
        {
            let heading = &self.headings[self.cursor];
            push_heading(&mut self.stack, heading);
            self.cursor += 1;
        }
        path
    }
}

fn tokens_of(characters: &[char], unit: &Unit) -> u32 {
    estimate_tokens(&slice(characters, unit.start, unit.end))
}

fn is_anchor(characters: &[char], unit: &Unit) -> bool {
    let text = slice(characters, unit.start, unit.end);
    let hash = blake3::hash(text.as_bytes());
    let bytes = hash.as_bytes();
    let window = u64::from_be_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    window.is_multiple_of(ANCHOR_MODULUS)
}

fn slice(characters: &[char], start: u32, end: u32) -> String {
    let start = usize::try_from(start).unwrap_or(usize::MAX);
    let end = usize::try_from(end).unwrap_or(usize::MAX);
    characters
        .get(start..end.min(characters.len()))
        .map_or_else(String::new, |slice| slice.iter().collect())
}

fn overlap_start_of(
    characters: &[char],
    units: &[Unit],
    first: usize,
    last: usize,
    recipe: &ChunkRecipe,
) -> u32 {
    let start = units[first].start;
    let end = units[last - 1].end;
    let total = estimate_tokens(&slice(characters, start, end));
    let allowance = (total / 2).max(1);
    let goal = recipe.overlap_tokens.min(allowance);
    let mut chosen = start;
    for position in (first..last).rev() {
        chosen = units[position].start;
        let tokens = estimate_tokens(&slice(characters, units[position].start, end));
        if tokens >= goal {
            break;
        }
    }
    chosen
}

fn resident_locator(doc: &ExtractedDocument, position: u32) -> Option<Locator> {
    doc.blocks
        .iter()
        .find(|block| block.span.start <= position && position < block.span.end)
        .or_else(|| doc.blocks.first())
        .and_then(|block| block.locator)
}

fn merge_tiny(
    chunks: &mut Vec<Chunk>,
    characters: &[char],
    sections: &[u32],
    recipe: &ChunkRecipe,
    merged_tiny: &mut u32,
) {
    if recipe.min_tokens == 0 || chunks.len() < 2 {
        return;
    }
    let mut sections: Vec<u32> = sections.to_vec();
    let mut index = 0usize;
    while index < chunks.len() {
        if chunks[index].token_estimate >= recipe.min_tokens {
            index += 1;
            continue;
        }
        let same_section = sections
            .get(index)
            .zip(sections.get(index + 1))
            .is_some_and(|(left, right)| left == right);
        if index + 1 < chunks.len() && same_section {
            let next_end = chunks[index + 1].span.end;
            let span = TextSpan::new(chunks[index].span.start, next_end);
            let text = slice(characters, span.start, span.end);
            chunks[index].span = span;
            chunks[index].token_estimate = estimate_tokens(&text);
            chunks[index].text_hash = *blake3::hash(text.as_bytes()).as_bytes();
            let _ = chunks.remove(index + 1);
            let _ = sections.remove(index + 1);
            *merged_tiny = merged_tiny.saturating_add(1);
            continue;
        }
        if index + 1 < chunks.len() {
            // A short page or section that cannot merge forward is still
            // indexed (§5.7 step 5).
            index += 1;
            continue;
        }
        // Backward at the end of the document: the one exception to anchoring
        // (R19, R22).
        let previous = chunks.len() - 2;
        let span = TextSpan::new(chunks[previous].span.start, chunks[index].span.end);
        let text = slice(characters, span.start, span.end);
        chunks[previous].span = span;
        chunks[previous].token_estimate = estimate_tokens(&text);
        chunks[previous].text_hash = *blake3::hash(text.as_bytes()).as_bytes();
        let _ = chunks.remove(index);
        let _ = sections.remove(index);
        *merged_tiny = merged_tiny.saturating_add(1);
        index = previous;
    }
}

/// Sentence boundaries inside a text slice, as offsets from its start.
fn sentence_bounds(text: &str) -> Vec<u32> {
    let characters: Vec<char> = text.chars().collect();
    let mut bounds = Vec::new();
    for (index, character) in characters.iter().enumerate() {
        if !matches!(character, '.' | '!' | '?' | '…' | ';' | '\n') {
            continue;
        }
        if *character == '.' && is_abbreviation(&characters, index) {
            continue;
        }
        bounds.push(u32::try_from(index + 1).unwrap_or(u32::MAX));
    }
    bounds.push(u32::try_from(characters.len()).unwrap_or(u32::MAX));
    bounds
}

fn is_abbreviation(characters: &[char], period: usize) -> bool {
    const ABBREVIATIONS: &[&str] = &[
        "mr", "mrs", "ms", "dr", "dra", "sr", "sra", "prof", "art", "no", "fig", "vs", "etc", "st",
        "ltda", "inc", "co", "p", "pp", "al", "e", "i",
    ];
    let mut start = period;
    while start > 0 && characters[start - 1].is_alphanumeric() {
        start -= 1;
    }
    if period == start + 1 && characters[start].is_uppercase() {
        // A single capital letter is an initial ("J. Silva").
        return true;
    }
    let word: String = characters[start..period]
        .iter()
        .collect::<String>()
        .to_lowercase();
    ABBREVIATIONS.contains(&word.as_str())
}

fn build_units(doc: &ExtractedDocument, characters: &[char]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut section = 1u32;
    let mut previous_page: Option<i64> = None;
    for block in &doc.blocks {
        let page = match block.locator {
            Some(Locator::Page { page }) => Some(page),
            Some(Locator::Slide { slide }) => Some(slide),
            _ => None,
        };
        let page_changed = page.is_some() && page != previous_page;
        if page_changed {
            section = section.saturating_add(1);
        }
        previous_page = page;
        if matches!(block.kind, BlockKind::Code) {
            section = section.saturating_add(1);
        }
        let text = slice(characters, block.span.start, block.span.end);
        let bounds = sentence_bounds(&text);
        let mut previous = 0u32;
        for (position, boundary) in bounds.iter().enumerate() {
            let start = block.span.start.saturating_add(previous);
            let end = block.span.start.saturating_add(*boundary);
            previous = *boundary;
            if end <= start {
                continue;
            }
            units.push(Unit {
                start,
                end,
                section,
                heading_level: if position == 0 {
                    heading_level(block)
                } else {
                    None
                },
            });
        }
    }
    units
}

/// The embedding input of one chunk: the heading path, then the chunk text
/// (SPEC-0008-R18, `heading_path_format = 1`).
///
/// The file name, folder path, extension, and any out-of-document metadata never
/// appear. The document is passed separately because [`Chunk`] carries a span,
/// not a copy of the text.
#[must_use]
pub fn embedding_input<'a>(
    doc: &'a ExtractedDocument,
    chunk: &Chunk,
    input_recipe_version: u16,
) -> Cow<'a, str> {
    let characters: Vec<char> = doc.text.chars().collect();
    let text = slice(&characters, chunk.span.start, chunk.span.end);
    if input_recipe_version != 1 || chunk.heading_path.is_empty() {
        return Cow::Owned(text);
    }
    let mut out = String::with_capacity(text.len() + 64);
    for heading in &chunk.heading_path {
        for _ in 0..heading.level.max(1) {
            out.push('#');
        }
        out.push(' ');
        out.push_str(&heading.text);
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&text);
    Cow::Owned(out)
}

/// The chunking key: blake3 of the recipe's canonical JSON (SPEC-0008-R20).
///
/// The key is derived from the recipe alone, so a model, revision, or tokenizer
/// swap re-embeds without re-chunking. The store writes it on the `chunkings`
/// row (SPEC-0006 §4.3).
#[must_use]
pub fn chunking_key(recipe: &ChunkRecipe) -> [u8; 32] {
    *blake3::hash(recipe.canonical_json().as_bytes()).as_bytes()
}

/// The chunk's own text.
#[must_use]
pub fn chunk_text(doc: &ExtractedDocument, chunk: &Chunk) -> String {
    let characters: Vec<char> = doc.text.chars().collect();
    slice(&characters, chunk.span.start, chunk.span.end)
}

#[cfg(test)]
mod tests;
