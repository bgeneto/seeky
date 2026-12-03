//! Chunking strategies compared by the WP-2.10 bake-off.
//!
//! The deployed pipeline chunks with the as-built fixed character window
//! (`crate::chunk_text`, 1,200 characters with 200 characters of overlap) and
//! the SPEC-0008-R17-R22 chunker in [`super::chunk`] is the structure-aware
//! candidate. This module adds the third family the bake-off needs - fixed
//! **token** windows that ignore document structure - and one entry point that
//! runs any of the three over the same [`ExtractedDocument`], so the comparison
//! changes the boundary policy and nothing else:
//!
//! - the text, blocks, locators, and heading stack come from one extraction;
//! - the heading path of a chunk is taken from its position, never from the
//!   strategy (SPEC-0008-R18);
//! - the token budget is the model-independent estimator, never the active
//!   model's tokenizer (SPEC-0008-R20/R21).
//!
//! Nothing here changes the deployed default: the engine selects a plan only
//! when `SEEKY_CHUNK_PROFILE` names one.

use super::{ChunkRecipe, HeadingBoard, estimate_tokens, resident_locator, slice, token_units};
use seeky_core::{CancelToken, Chunk, ChunkSource, ChunkStats, ExtractedDocument, TextSpan};

/// One boundary policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChunkStrategy {
    /// Fixed character windows with character overlap (as built).
    CharsWindow {
        /// Characters per window.
        chars: u32,
        /// Characters repeated from the previous window.
        overlap_chars: u32,
    },
    /// Fixed token windows that ignore document structure.
    TokenWindow {
        /// Target tokens per window.
        target_tokens: u32,
        /// Tokens repeated from the previous window.
        overlap_tokens: u32,
    },
    /// Structure-aware, anchored chunking (SPEC-0008 §5.7).
    Structure(ChunkRecipe),
}

/// A strategy plus the embedding-input options the bake-off ablates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChunkPlan {
    /// Boundary policy.
    pub strategy: ChunkStrategy,
    /// Whether the embedding input carries the in-document heading path
    /// (`heading_path_format = 1`). The stored chunk text never does.
    pub heading_header: bool,
    /// Per-file chunk cap; `0` disables it.
    pub max_chunks_per_file: u32,
}

impl ChunkPlan {
    /// The as-built character window, for a controlled baseline that runs on
    /// the same extraction as the challengers (1,200 characters, 200 overlap).
    pub const CHARS_BASELINE: Self = Self {
        strategy: ChunkStrategy::CharsWindow {
            chars: 1_200,
            overlap_chars: 200,
        },
        heading_header: false,
        max_chunks_per_file: 0,
    };

    /// The pre-amendment structure recipe (384/48), still the fallback the
    /// `structure` override starts from. It is **not** the ADR-0033 target:
    /// SPEC-0008 §4.5 v0.5 moved the target to 256/32 and
    /// [`Self::ADR_0033_TARGET`] carries it. `seeky-core`'s
    /// `ChunkRecipe::DEFAULT` still holds 384/48; moving it needs the measured
    /// report ADR-0033 decision 2 asks for and the engine grid test's update.
    pub const STRUCTURE_DEFAULT: Self = Self {
        strategy: ChunkStrategy::Structure(ChunkRecipe::DEFAULT),
        heading_header: true,
        max_chunks_per_file: ChunkRecipe::DEFAULT.max_chunks_per_file,
    };

    /// The ADR-0033 decision-2 target recipe: structure-aware, anchored
    /// chunking at `target_tokens = 256`, `overlap_tokens = 32`,
    /// `min_tokens = 24`, heading path on, 2,000 chunks per file (SPEC-0008
    /// §4.5 v0.5).
    ///
    /// It is the recipe WP-2.10's post-fix measurement and WP-2.6 Stage B/C
    /// must price; it is deliberately not selected by any profile until that
    /// report exists, so the deployed path is unchanged.
    pub const ADR_0033_TARGET: Self = Self {
        strategy: ChunkStrategy::Structure(ChunkRecipe {
            target_tokens: 256,
            overlap_tokens: 32,
            min_tokens: 24,
            ..ChunkRecipe::DEFAULT
        }),
        heading_header: true,
        max_chunks_per_file: ChunkRecipe::DEFAULT.max_chunks_per_file,
    };

    /// The `heading_path_format` the embedding input is rendered with
    /// (SPEC-0008-R18).
    #[must_use]
    pub const fn input_recipe_version(self) -> u16 {
        if self.heading_header { 1 } else { 0 }
    }

    /// Parse `SEEKY_CHUNK_PROFILE`:
    ///
    /// ```text
    /// legacy
    /// chars,chars=1200,overlap=200[,header=1]
    /// token,target=384,overlap=48[,header=1][,cap=0]
    /// structure,target=384,overlap=48,min=24[,header=1][,cap=0]
    ///
    /// `cap=0` disables the per-file cap; the extraction budget bounds content
    /// and the semantic lane has its own per-pass budget (ADR-0058).
    /// ```
    ///
    /// Unknown keys, unknown strategies, and non-numeric values are rejected,
    /// so a mistyped benchmark profile fails loudly instead of silently
    /// running the default.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let mut parts = spec.split(',').map(str::trim);
        let kind = parts.next().unwrap_or_default();
        let mut plan = match kind {
            "chars" => Self::CHARS_BASELINE,
            "token" => Self {
                strategy: ChunkStrategy::TokenWindow {
                    target_tokens: 384,
                    overlap_tokens: 48,
                },
                heading_header: false,
                max_chunks_per_file: 0,
            },
            "structure" => Self::STRUCTURE_DEFAULT,
            other => {
                return Err(format!(
                    "unknown chunk strategy {other:?}; expected chars, token, or structure"
                ));
            }
        };
        for part in parts {
            if part.is_empty() {
                continue;
            }
            let (key, value) = part
                .split_once('=')
                .ok_or_else(|| format!("expected key=value, got {part:?}"))?;
            let number = |key: &str| -> Result<u32, String> {
                value
                    .parse::<u32>()
                    .map_err(|_| format!("{key} must be a non-negative integer, got {value:?}"))
            };
            match (key, &mut plan.strategy) {
                ("chars", ChunkStrategy::CharsWindow { chars, .. }) => *chars = number(key)?.max(1),
                ("overlap", ChunkStrategy::CharsWindow { overlap_chars, .. }) => {
                    *overlap_chars = number(key)?;
                }
                ("overlap", ChunkStrategy::TokenWindow { overlap_tokens, .. }) => {
                    *overlap_tokens = number(key)?;
                }
                ("target", ChunkStrategy::TokenWindow { target_tokens, .. }) => {
                    *target_tokens = number(key)?.max(1);
                }
                ("target", ChunkStrategy::Structure(recipe)) => {
                    recipe.target_tokens = number(key)?.max(1);
                }
                ("overlap", ChunkStrategy::Structure(recipe)) => {
                    recipe.overlap_tokens = number(key)?;
                }
                ("min", ChunkStrategy::Structure(recipe)) => recipe.min_tokens = number(key)?,
                ("header", _) => plan.heading_header = number(key)? != 0,
                ("cap", _) => plan.max_chunks_per_file = number(key)?,
                (other, _) => return Err(format!("unknown chunk profile key {other:?}")),
            }
        }
        Ok(plan)
    }
}

/// Chunk one document with one plan.
///
/// Deterministic for a fixed document and plan. Cancellation stops the walk and
/// returns the chunks produced so far.
pub fn chunk_with_plan(
    doc: &ExtractedDocument,
    plan: &ChunkPlan,
    cancel: &CancelToken,
) -> (Vec<Chunk>, ChunkStats) {
    let characters: Vec<char> = doc.text.chars().collect();
    if characters.is_empty() {
        return (Vec::new(), ChunkStats::default());
    }
    let windows = match plan.strategy {
        ChunkStrategy::Structure(recipe) => {
            let mut recipe = recipe;
            recipe.max_chunks_per_file = plan.max_chunks_per_file;
            // The header is emitted only when the plan asks for it, and it is
            // charged to the budget only when it is emitted (R18).
            recipe.heading_path_format = if plan.heading_header { 1 } else { 0 };
            return super::chunk(doc, &recipe, cancel);
        }
        ChunkStrategy::CharsWindow {
            chars,
            overlap_chars,
        } => char_windows(&characters, chars, overlap_chars, cancel),
        ChunkStrategy::TokenWindow {
            target_tokens,
            overlap_tokens,
        } => token_windows(&characters, target_tokens, overlap_tokens, cancel),
    };
    finish(doc, &characters, plan, &windows)
}

/// Assemble chunks for the computed windows: heading path, locator, hash, and
/// the cap.
fn finish(
    doc: &ExtractedDocument,
    characters: &[char],
    plan: &ChunkPlan,
    windows: &[(u32, u32)],
) -> (Vec<Chunk>, ChunkStats) {
    let mut capped = false;
    let mut dropped_chars = 0u32;
    let keep = match usize::try_from(plan.max_chunks_per_file) {
        Ok(0) | Err(_) => windows.len(),
        Ok(maximum) if windows.len() > maximum => {
            capped = true;
            dropped_chars = u32::try_from(characters.len())
                .unwrap_or(u32::MAX)
                .saturating_sub(windows[maximum].0);
            maximum
        }
        Ok(_) => windows.len(),
    };
    let mut board = HeadingBoard::new(doc, characters);
    let mut chunks = Vec::with_capacity(keep);
    for (ordinal, &(start, end)) in windows.iter().take(keep).enumerate() {
        let heading_path = board.path_at(start);
        let text = slice(characters, start, end);
        chunks.push(Chunk {
            ordinal: u32::try_from(ordinal).unwrap_or(0),
            span: TextSpan::new(start, end),
            locator: resident_locator(doc, start),
            heading_path,
            token_estimate: estimate_tokens(&text),
            text_hash: *blake3::hash(text.as_bytes()).as_bytes(),
            source: ChunkSource::Extracted,
        });
    }
    let stats = ChunkStats {
        chunks: u32::try_from(chunks.len()).unwrap_or(u32::MAX),
        merged_tiny: 0,
        capped,
        dropped_chars,
    };
    (chunks, stats)
}

/// Fixed character windows, the as-built policy: prefer a paragraph, sentence,
/// or word end in the last 180 characters of the window, repeat `overlap`
/// characters, and trim surrounding whitespace.
fn char_windows(
    characters: &[char],
    chars: u32,
    overlap_chars: u32,
    cancel: &CancelToken,
) -> Vec<(u32, u32)> {
    let length = characters.len();
    let width = usize::try_from(chars.max(1)).unwrap_or(usize::MAX);
    let overlap = usize::try_from(overlap_chars)
        .unwrap_or(usize::MAX)
        .min(width / 2);
    let mut windows = Vec::new();
    let mut start = 0usize;
    while start < length {
        if cancel.is_cancelled() {
            break;
        }
        let mut end = start.saturating_add(width).min(length);
        if end < length {
            let window_start = end.saturating_sub(180).max(start + 1);
            if let Some(position) = (window_start..end)
                .rev()
                .find(|index| is_boundary(characters[*index]))
            {
                end = position + 1;
            }
        }
        push_trimmed(characters, start, end, &mut windows);
        if end >= length {
            break;
        }
        let next = snap_word_start(characters, end.saturating_sub(overlap), end);
        start = if next > start && next < end {
            next
        } else {
            end
        };
    }
    windows
}

/// Fixed token windows that ignore structure: fill to `target`, then end at the
/// last whitespace inside the window so a word is never split; repeat the
/// trailing `overlap` tokens, again from a word start.
///
/// Token counts are the additive form of [`super::estimate_tokens`], so one
/// forward pass and one short backward pass per window keep the walk linear in
/// the document length.
fn token_windows(
    characters: &[char],
    target_tokens: u32,
    overlap_tokens: u32,
    cancel: &CancelToken,
) -> Vec<(u32, u32)> {
    let length = characters.len();
    let target = f32::from(u16::try_from(target_tokens.max(1)).unwrap_or(u16::MAX));
    let mut windows = Vec::new();
    let mut start = 0usize;
    while start < length {
        if cancel.is_cancelled() {
            break;
        }
        let mut end = start;
        let mut units = 0f32;
        while end < length && units < target {
            units += token_units(characters[end]);
            end += 1;
        }
        if end < length {
            end = snap_word_end(characters, start, end);
        }
        if end <= start {
            end = (start + 1).min(length);
        }
        push_trimmed(characters, start, end, &mut windows);
        if end >= length {
            break;
        }
        // The overlap is at most half of the window just emitted, so two
        // consecutive windows always advance (R17's "no gaps beyond the
        // configured overlap").
        let mut cursor = end;
        if overlap_tokens > 0 {
            let mut emitted = 0f32;
            for character in &characters[start..end] {
                emitted += token_units(*character);
            }
            let goal = f32::from(u16::try_from(overlap_tokens).unwrap_or(u16::MAX))
                .min(emitted / 2.0)
                .max(1.0);
            let floor = start + (end - start) / 2;
            let mut tail = 0f32;
            while cursor > floor && tail < goal {
                cursor -= 1;
                tail += token_units(characters[cursor]);
            }
        }
        let next = snap_word_start(characters, cursor, end);
        start = if next > start && next < end {
            next
        } else {
            end
        };
    }
    windows
}

/// The last whitespace or sentence boundary in the second half of
/// `start..=end`; `end` itself when the window holds no boundary.
fn snap_word_end(characters: &[char], start: usize, end: usize) -> usize {
    if end >= characters.len() {
        return end;
    }
    let floor = start + (end - start) / 2;
    (floor..end)
        .rev()
        .find(|index| is_boundary(characters[*index]))
        .map_or(end, |position| position + 1)
}

/// The next word start at or after `position`, bounded by `end`: a window never
/// starts with the tail of a word and never starts with whitespace.
fn snap_word_start(characters: &[char], position: usize, end: usize) -> usize {
    let mut cursor = position.min(end);
    let mid_word =
        cursor > 0 && cursor < characters.len() && !characters[cursor - 1].is_whitespace();
    if mid_word {
        while cursor < end && !characters[cursor].is_whitespace() {
            cursor += 1;
        }
    }
    while cursor < end && characters[cursor].is_whitespace() {
        cursor += 1;
    }
    cursor
}

fn push_trimmed(characters: &[char], start: usize, end: usize, windows: &mut Vec<(u32, u32)>) {
    let mut start = start;
    let mut end = end.min(characters.len());
    while start < end && characters[start].is_whitespace() {
        start += 1;
    }
    while end > start && characters[end - 1].is_whitespace() {
        end -= 1;
    }
    if end > start {
        windows.push((
            u32::try_from(start).unwrap_or(u32::MAX),
            u32::try_from(end).unwrap_or(u32::MAX),
        ));
    }
}

fn is_boundary(character: char) -> bool {
    matches!(character, '\n' | '.' | '!' | '?' | ';' | ' ')
}

#[cfg(test)]
mod tests;
