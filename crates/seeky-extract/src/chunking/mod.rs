//! Model-independent, structure-aware chunking (SPEC-0008-R17-R22, §5.7).
//!
//! The chunker never loads a tokenizer: it budgets with a versioned
//! script-aware character estimator (R20, R21), so a model swap re-embeds
//! without re-chunking. Boundaries are anchored to the chunk's own start: a
//! chunk's end is chosen from candidate boundaries at or after that start and
//! from the content there, never from the previous chunk's length, so an edit
//! moves at most the chunk that contains it and the one after it (R19).
//!
//! The budget is a hard bound, not a target the fill may overshoot: whole
//! sentence units are added only while they fit within `target_tokens`, an
//! anchored end is one of those boundaries (never a jump past the budget), and
//! a single unit larger than the budget — a long unpunctuated paragraph, one
//! oversized sentence, a table row, a code line, CJK text without whitespace —
//! is split at the last whitespace before the budget, or at a character
//! boundary when the text has none (§5.7 step 2). The heading header of
//! `heading_path_format = 1` is part of the embedding input, so it is charged
//! against the budget too (R18).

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
/// The anchored cut must land in the last quarter of the budget, so an anchor
/// never trades away more than a quarter of the chunk for localisation.
const ANCHOR_FLOOR_FRACTION: f32 = 0.75;
/// The ceiling the spec permits: a chunk (text plus any merge) may reach this
/// multiple of the target, never more (ADR-0033 decision 3).
const CEILING_FACTOR: u32 = 2;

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

/// A chunk boundary under construction: a unit index plus a position inside
/// that unit (its start, or the split point of an oversized sentence).
#[derive(Clone, Copy, Debug)]
struct Cursor {
    unit: usize,
    at: u32,
}

/// Where one planned chunk ends and where the next one starts.
struct Planned {
    end: u32,
    next: Cursor,
    /// Token weight from `next.at` to its unit's end, so a split unit is never
    /// rescanned.
    pending: f32,
}

/// One chunk before the heading path and the overlap are applied.
struct Candidate {
    span: TextSpan,
    section: u32,
    heading_path: Vec<HeadingRef>,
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
    let unit_weights: Vec<f32> = units
        .iter()
        .map(|unit| unit_weight(&characters, unit.start, unit.end))
        .collect();

    let mut board = HeadingBoard::new(doc, &characters);
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut cursor = Cursor {
        unit: 0,
        at: units[0].start,
    };
    let mut pending = unit_weights[0];
    while cursor.unit < units.len() {
        if cancel.is_cancelled() {
            break;
        }
        let section = units[cursor.unit].section;
        let heading_path = board.path_at(cursor.at);
        // The header is part of the embedding input, so it is charged to the
        // same budget as the text (R18, §5.7 step 2). The charge is capped at
        // half the target: a deep heading path cannot starve the chunk's text,
        // and a normal path is charged in full, so the input stays in budget.
        let header_tokens = heading_header_tokens(&heading_path, recipe.heading_path_format);
        let header_charge = header_tokens.min(recipe.target_tokens / 2);
        let budget_tokens = recipe.target_tokens.saturating_sub(header_charge).max(1);
        let text_budget = f32::from(u16::try_from(budget_tokens).unwrap_or(u16::MAX));
        let planned = plan_chunk(
            &characters,
            &units,
            &unit_weights,
            cursor,
            pending,
            section,
            text_budget,
        );
        candidates.push(Candidate {
            span: TextSpan::new(cursor.at, planned.end),
            section,
            heading_path,
        });
        cursor = planned.next;
        pending = planned.pending;
    }

    let mut chunks: Vec<Chunk> = Vec::with_capacity(candidates.len());
    for (ordinal, candidate) in candidates.iter().enumerate() {
        let heading_path = candidate.heading_path.clone();
        // Overlap repeats the previous chunk's tail, never crossing a hard
        // boundary and never more than half of that chunk.
        let mut chunk_start = candidate.span.start;
        if ordinal > 0
            && recipe.overlap_tokens > 0
            && candidates[ordinal - 1].section == candidate.section
            && let Some(overlap) =
                overlap_start_of(&characters, &units, candidates[ordinal - 1].span, recipe)
        {
            chunk_start = overlap.min(candidate.span.start);
        }
        let text = slice(&characters, chunk_start, candidate.span.end);
        chunks.push(Chunk {
            ordinal: u32::try_from(ordinal).unwrap_or(0),
            span: TextSpan::new(chunk_start, candidate.span.end),
            locator: resident_locator(doc, chunk_start),
            heading_path,
            token_estimate: estimate_tokens(&text),
            text_hash: *blake3::hash(text.as_bytes()).as_bytes(),
            source: ChunkSource::Extracted,
        });
    }

    let mut merged_tiny = 0u32;
    let sections: Vec<u32> = candidates
        .iter()
        .map(|candidate| candidate.section)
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

/// Choose one chunk's end, anchored to the chunk's own start.
///
/// Whole units are added only while the accumulated estimate stays within
/// `target`; an anchored end is one of the boundaries the fill already reached,
/// so a chunk can never jump toward the ceiling. A unit that does not fit on its
/// own is split at the last whitespace before the budget (§5.7 step 2).
fn plan_chunk(
    characters: &[char],
    units: &[Unit],
    weights: &[f32],
    start: Cursor,
    pending: f32,
    section: u32,
    target: f32,
) -> Planned {
    let anchor_floor = target * ANCHOR_FLOOR_FRACTION;
    let mut unit = start.unit;
    let mut accumulated = 0f32;
    let mut last_end = start.at;
    loop {
        if unit >= units.len() {
            break;
        }
        let current = &units[unit];
        if current.section != section {
            break;
        }
        // A heading that is not this chunk's own first unit closes the chunk.
        if unit != start.unit && current.heading_level.is_some() {
            break;
        }
        let weight = if unit == start.unit {
            pending
        } else {
            weights[unit]
        };
        if accumulated + weight > target {
            if accumulated > 0.0 {
                break;
            }
            // A single unit larger than the budget: split it at the last
            // whitespace before the budget (a character boundary when it has
            // none), never past it.
            let (end, taken) = split_unit(characters, start.at, current.end, target);
            return Planned {
                end,
                next: Cursor { unit, at: end },
                pending: (pending - taken).max(0.0),
            };
        }
        accumulated += weight;
        last_end = current.end;
        unit += 1;
        if accumulated >= target {
            break;
        }
        // Prefer a content-defined end when one is already inside the budget:
        // the end then depends on this content, not on the previous chunk's
        // length (R19).
        if accumulated >= anchor_floor && is_anchor(characters, current) {
            break;
        }
    }
    let next = match units.get(unit) {
        Some(next) => Cursor {
            unit,
            at: next.start,
        },
        None => Cursor { unit, at: last_end },
    };
    Planned {
        end: last_end,
        next,
        pending: weights.get(unit).copied().unwrap_or(0.0),
    }
}

/// The token weight of one stretch of characters, without the ceiling rounding
/// [`estimate_tokens`] applies; the rounding is applied once per chunk.
fn unit_weight(characters: &[char], start: u32, end: u32) -> f32 {
    let start = usize::try_from(start).unwrap_or(usize::MAX);
    let end = usize::try_from(end)
        .unwrap_or(usize::MAX)
        .min(characters.len());
    characters
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .map(|character| token_units(*character))
        .sum()
}

/// Split `start..end` at the last whitespace before `budget` tokens.
///
/// A run without whitespace (CJK, a long token) falls back to the last character
/// boundary that fits: `characters` is a `char` slice, so every index is a safe
/// boundary and no multi-byte character is cut. Returns the split position and
/// the weight taken, so the caller never rescans the remainder.
fn split_unit(characters: &[char], start: u32, end: u32, budget: f32) -> (u32, f32) {
    let start = usize::try_from(start)
        .unwrap_or(usize::MAX)
        .min(characters.len());
    let end = usize::try_from(end)
        .unwrap_or(usize::MAX)
        .min(characters.len());
    let mut weight = 0f32;
    let mut fit = start;
    while fit < end {
        let next = weight + token_units(characters[fit]);
        if next > budget {
            break;
        }
        weight = next;
        fit += 1;
    }
    if fit >= end {
        return (u32::try_from(end).unwrap_or(u32::MAX), weight);
    }
    let split = (start..fit)
        .rev()
        .find(|index| characters[*index].is_whitespace())
        .filter(|index| *index > start)
        .unwrap_or(fit);
    let taken: f32 = characters
        .get(start..split)
        .unwrap_or_default()
        .iter()
        .map(|character| token_units(*character))
        .sum();
    (u32::try_from(split).unwrap_or(u32::MAX), taken)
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

/// The heading header of `heading_path_format = 1`, shared by the budget and
/// [`embedding_input`] so the two can never disagree.
fn heading_header(heading_path: &[HeadingRef]) -> String {
    let mut out = String::new();
    if heading_path.is_empty() {
        return out;
    }
    for heading in heading_path {
        for _ in 0..heading.level.max(1) {
            out.push('#');
        }
        out.push(' ');
        out.push_str(&heading.text);
        out.push('\n');
    }
    out.push('\n');
    out
}

/// Tokens the heading header costs in the embedding input (0 when the format
/// does not emit one).
fn heading_header_tokens(heading_path: &[HeadingRef], heading_path_format: u16) -> u32 {
    if heading_path_format != 1 {
        return 0;
    }
    estimate_tokens(&heading_header(heading_path))
}

/// Where the next chunk starts when it repeats the previous chunk's tail: a unit
/// start inside the previous chunk, at most half of that chunk and never the
/// whole of it. `None` when the previous chunk holds no repeatable boundary, in
/// which case the next chunk starts at its own boundary and takes no overlap
/// (§5.7 step 3).
fn overlap_start_of(
    characters: &[char],
    units: &[Unit],
    previous: TextSpan,
    recipe: &ChunkRecipe,
) -> Option<u32> {
    let total = estimate_tokens(&slice(characters, previous.start, previous.end));
    if total == 0 {
        return None;
    }
    let allowance = (total / 2).max(1);
    let goal = recipe.overlap_tokens.min(allowance).max(1);
    let first = units.partition_point(|unit| unit.start <= previous.start);
    let last = units.partition_point(|unit| unit.start < previous.end);
    let mut chosen = None;
    for position in (first..last).rev() {
        let start = units[position].start;
        let suffix = estimate_tokens(&slice(characters, start, previous.end));
        if suffix > allowance {
            break;
        }
        chosen = Some(start);
        if suffix >= goal {
            break;
        }
    }
    chosen
}

fn resident_locator(doc: &ExtractedDocument, position: u32) -> Option<Locator> {
    // Blocks are in document order (`span.start` non-decreasing). Binary search
    // for the first block whose end exceeds `position`, then check containment.
    let idx = doc
        .blocks
        .partition_point(|block| block.span.end <= position);
    doc.blocks
        .get(idx)
        .filter(|block| block.span.start <= position && position < block.span.end)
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
    let ceiling = recipe.target_tokens.max(1).saturating_mul(CEILING_FACTOR);
    // A merge must not carry a chunk past the ceiling either: a tiny fragment is
    // still a chunk, and the budget rule outranks the preference to merge.
    let within_ceiling = |chunk: &Chunk, text: &str| {
        let text_tokens = estimate_tokens(text);
        text_tokens.saturating_add(heading_header_tokens(
            &chunk.heading_path,
            recipe.heading_path_format,
        )) <= ceiling
    };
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
            if !within_ceiling(&chunks[index], &text) {
                index += 1;
                continue;
            }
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
        // (R19, R22). A forward merge above can leave a single chunk, so the
        // predecessor index is checked rather than assumed.
        let Some(previous) = chunks.len().checked_sub(2) else {
            break;
        };
        let span = TextSpan::new(chunks[previous].span.start, chunks[index].span.end);
        let text = slice(characters, span.start, span.end);
        if !within_ceiling(&chunks[previous], &text) {
            break;
        }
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

/// The stored heading path of one chunk, or `None` when it has no headings.
///
/// The lines are `#`-prefixed headings in document order, exactly the header
/// [`embedding_input`] renders before the passage text. The file name, folder,
/// and extension never appear (SPEC-0008-R18).
#[must_use]
pub fn heading_path_text(heading_path: &[HeadingRef]) -> Option<String> {
    if heading_path.is_empty() {
        return None;
    }
    Some(
        heading_path
            .iter()
            .map(|heading| {
                let mut line = "#".repeat(usize::from(heading.level.max(1)));
                line.push(' ');
                line.push_str(&heading.text);
                line
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// The stored heading path at each character position, in document order.
///
/// `starts` must be non-decreasing. Each entry is the heading path in scope at
/// that position, rendered exactly as [`heading_path_text`] renders it. The
/// deployed `poc-v1` character window has no structured chunk, so this is how
/// a code file's extracted declarations still reach `chunk_headings`
/// (SPEC-0008-R18, ADR-0075).
#[must_use]
pub fn heading_path_texts(doc: &ExtractedDocument, starts: &[u32]) -> Vec<Option<String>> {
    let characters: Vec<char> = doc.text.chars().collect();
    let mut board = HeadingBoard::new(doc, &characters);
    starts
        .iter()
        .map(|&start| heading_path_text(&board.path_at(start)))
        .collect()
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
    let mut out = heading_header(&chunk.heading_path);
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
