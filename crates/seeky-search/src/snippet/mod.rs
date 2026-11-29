//! Snippet engine (SPEC-0011; WP-4.10).
//!
//! A snippet is an **exact slice** of the canonical document text: the engine
//! never rewrites, reflows, or collapses it, and never emits markup (R2, R4,
//! R14). It is computed from caller-supplied inputs only — the document text,
//! the passage's character span, the passage locator, and the query — so it
//! performs no I/O, needs no store or index handle, and loads no model (R1,
//! R23).
//!
//! The unit rule of R33 lives in [`offsets`]: the passage's character span is
//! converted to a byte range exactly once, and every emitted offset is a byte
//! offset into the same document text. Windows, sentences, and highlights do all
//! their arithmetic in characters and ask that one map for bytes.
//!
//! Stage order inside one call:
//!
//! 1. [`segment`] splits the passage into sentences (R7);
//! 2. the active [`seeky_core::SnippetScorer`] scores at most
//!    `max_sentences_examined` of them, failing open to the heuristic (R16, R26);
//! 3. [`window`] picks and clips the window in characters (R6);
//! 4. [`highlight`] maps folded matches back to the original byte ranges (R9);
//! 5. the snippet is emitted with a locator carried through unchanged (R21).

mod offsets;
mod segment;
mod window;

mod highlight;
mod scorer;

#[cfg(test)]
mod tests;

pub use scorer::{
    HEURISTIC_VERSION, HeuristicScorer, PassClock as SnippetPassClock, SnippetClock, SnippetWiring,
};

use seeky_core::{
    CancelToken, DegradeReason, Highlight, InferError, PassageSpan, Snippet, SnippetConfig,
    SnippetError, SnippetOptions, SnippetRequest, SnippetScorer, SnippetStrategy,
};
use unicode_segmentation::UnicodeSegmentation;

/// One result the pipeline wants dressed.
#[derive(Clone, Copy, Debug)]
pub struct PassageInput<'a> {
    /// Canonical text the passage's character span indexes (R1).
    pub document_text: &'a str,
    /// The passage: character span plus its locator.
    pub passage: PassageSpan,
    /// Rank of the passage inside the result's shown passages.
    pub passage_rank: usize,
}

/// Per-pass inputs of the engine: configuration, scorer, clock, and cancel.
pub struct ExtractOptions<'a> {
    /// Validated snippet configuration (R24).
    pub config: &'a SnippetConfig,
    /// Provisioned scorer; `None` keeps the heuristic baseline (R23, R26).
    pub scorer: Option<&'a dyn SnippetScorer>,
    /// Time source of the per-result budget (§5.4).
    pub clock: &'a dyn SnippetClock,
    /// Remaining S3 headroom in milliseconds, if the caller tracks it (§5.4).
    pub headroom_ms: Option<u64>,
    /// Cancellation token; polled before each result and each scorer call (R17).
    pub cancel: Option<&'a CancelToken>,
}

/// One extracted snippet plus the reason a scorer fell back, if any (R26).
#[derive(Clone, Debug, PartialEq)]
pub struct ExtractOutcome {
    /// The selected snippet.
    pub snippet: Snippet,
    /// Set when the configured model scorer was not used (R15, R26).
    pub degraded: Option<DegradeReason>,
}

/// Counts of one snippet pass (R16, R18).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SnippetReport {
    /// Results offered to the pass.
    pub requested: usize,
    /// Results that received a snippet.
    pub computed: usize,
    /// Results beyond the effective depth; they carry no snippet (R16).
    pub beyond_cap: usize,
    /// Results that degraded and carry no snippet (R18, R26).
    pub degraded: usize,
}

/// Outcome of a batch pass over one query's visible results.
#[derive(Clone, Debug, Default)]
pub struct BatchOutcome {
    /// One entry per offered result, in input order (R15).
    pub snippets: Vec<Option<Snippet>>,
    /// Counts of the pass.
    pub report: SnippetReport,
    /// Distinct fallback reasons of the pass, for the pipeline's events (R26).
    pub degraded: Vec<DegradeReason>,
}

/// Extract one snippet (SPEC-0011 §4.3–§4.4).
///
/// # Errors
///
/// [`SnippetError::MissingOffsets`] when the passage has no usable span,
/// [`SnippetError::OffsetsOutOfRange`] when it is reversed or past the text,
/// [`SnippetError::Cancelled`] when the request was cancelled, and
/// [`SnippetError::InvalidScorerOutput`] only through internal fallbacks (a
/// scorer failure never fails the call, R26).
pub fn extract(
    request: &SnippetRequest<'_>,
    options: &ExtractOptions<'_>,
) -> Result<ExtractOutcome, SnippetError> {
    poll(options.cancel)?;
    let config = options.config;
    let passage = request.passage;
    let text = request.document_text;
    if text.is_empty() || passage.start_char == passage.end_char {
        // Q9: an empty document or an empty span has no valid window.
        return Err(SnippetError::MissingOffsets);
    }

    // R33: the one character -> byte conversion of this call.
    let map = offsets::CharMap::new(text, passage.start_char, passage.end_char)?;
    let start_byte = map
        .byte(passage.start_char)
        .ok_or(SnippetError::MissingOffsets)?;
    let end_byte = map.end_byte();
    let passage_text = text
        .get(start_byte..end_byte)
        .ok_or(SnippetError::MissingOffsets)?;
    let chars: Vec<char> = passage_text.chars().collect();
    if chars.is_empty() {
        return Err(SnippetError::MissingOffsets);
    }

    let sentences = segment::sentences(passage_text);
    if sentences.is_empty() {
        return Err(SnippetError::MissingOffsets);
    }
    // R16: at most `max_sentences_examined` sentences per result.
    let examined = sentences.len().min(config.max_sentences_examined.max(1));
    let sentences = &sentences[..examined];
    let sentence_texts: Vec<&str> = sentences
        .iter()
        .filter_map(|sentence| {
            passage_slice(
                passage_text,
                &map,
                passage.start_char,
                start_byte,
                sentence.start,
                sentence.end,
            )
        })
        .collect();
    if sentence_texts.len() != sentences.len() {
        return Err(SnippetError::MissingOffsets);
    }

    let (scores, strategy, degraded) =
        score_sentences(request.query, &sentence_texts, options, config)?;

    let content = scorer::content_keys(request.lexical_keys);
    let found = highlight::matches(&chars, &content, config.highlight_folded);
    let first_match = found.first().map(|hit| hit.start);
    let selected = window::select(
        &chars,
        sentences,
        &scores,
        config.window_max_chars,
        config.window_min_chars,
        first_match,
    );

    // R3: window edges are grapheme boundaries; a combining mark, a jamo
    // syllable, or a ZWJ sequence is never split.
    let boundaries = grapheme_boundaries(passage_text);
    let char_len = u32::try_from(chars.len()).unwrap_or(u32::MAX);
    let window_start = grapheme_floor(&boundaries, selected.start);
    let window_end = grapheme_ceil(&boundaries, selected.end).min(char_len);
    if window_start >= window_end {
        return Err(SnippetError::MissingOffsets);
    }

    let snippet_start = map
        .byte(passage.start_char.saturating_add(window_start))
        .ok_or(SnippetError::MissingOffsets)?;
    let snippet_end = map
        .byte(passage.start_char.saturating_add(window_end))
        .ok_or(SnippetError::MissingOffsets)?;
    if snippet_start >= snippet_end {
        return Err(SnippetError::MissingOffsets);
    }
    let text = text[snippet_start..snippet_end].to_string();

    // R9, R32: highlights are byte ranges into the snippet text, sorted,
    // non-overlapping, and fully inside it.
    let mut highlights: Vec<Highlight> = Vec::new();
    for hit in &found {
        if hit.start < window_start || hit.end > window_end {
            continue;
        }
        let start_char = passage.start_char.saturating_add(hit.start);
        let end_char = passage.start_char.saturating_add(hit.end);
        let (Some(start), Some(end)) = (map.byte(start_char), map.byte(end_char)) else {
            continue;
        };
        let (Some(start), Some(end)) = (
            start.checked_sub(snippet_start),
            end.checked_sub(snippet_start),
        ) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
            continue;
        };
        if end <= start || usize::try_from(end).map_or(true, |end| end > text.len()) {
            continue;
        }
        highlights.push(Highlight {
            start_utf8: start,
            end_utf8: end,
            kind: hit.kind,
        });
    }
    highlights.sort_by_key(|highlight| (highlight.start_utf8, highlight.end_utf8));
    highlights.dedup_by_key(|highlight| (highlight.start_utf8, highlight.end_utf8));

    let snippet = Snippet {
        start_utf8: u32::try_from(snippet_start).unwrap_or(u32::MAX),
        end_utf8: u32::try_from(snippet_end).unwrap_or(u32::MAX),
        text,
        highlights,
        leading_truncated: window_start > 0,
        trailing_truncated: window_end < char_len,
        locator: passage.locator,
        strategy,
    };
    Ok(ExtractOutcome { snippet, degraded })
}

/// Dress every visible result of one query (SPEC-0011 §5.4, R16, R17).
///
/// Results beyond `min(depth, max_results, max_results_cap)` carry no snippet and
/// are counted; a per-result failure produces a result without a snippet and the
/// pass continues (R18); a cancelled pass returns [`SnippetError::Cancelled`]
/// and no partial list (R17).
///
/// # Errors
///
/// [`SnippetError::Cancelled`] only.
pub fn extract_many(
    query: &str,
    lexical_keys: &[String],
    items: &[PassageInput<'_>],
    depth: usize,
    options: &ExtractOptions<'_>,
) -> Result<BatchOutcome, SnippetError> {
    let config = options.config;
    let budget = depth
        .min(config.max_results)
        .min(config.max_results_cap)
        .min(items.len());
    let mut outcome = BatchOutcome {
        snippets: Vec::with_capacity(items.len()),
        report: SnippetReport {
            requested: items.len(),
            beyond_cap: items.len().saturating_sub(budget),
            ..SnippetReport::default()
        },
        degraded: Vec::new(),
    };
    let mut headroom = options.headroom_ms;
    for (index, item) in items.iter().enumerate() {
        if index >= budget {
            outcome.snippets.push(None);
            continue;
        }
        // R17: poll before each result, not only inside the scorer.
        poll(options.cancel)?;
        let request = SnippetRequest {
            query,
            lexical_keys,
            document_text: item.document_text,
            passage: &item.passage,
            passage_rank: item.passage_rank,
        };
        let local = ExtractOptions {
            config,
            scorer: options.scorer,
            clock: options.clock,
            headroom_ms: headroom,
            cancel: options.cancel,
        };
        match extract(&request, &local) {
            Ok(result) => {
                if let Some(reason) = result.degraded {
                    outcome.report.degraded = outcome.report.degraded.saturating_add(1);
                    if !outcome.degraded.contains(&reason) {
                        outcome.degraded.push(reason);
                    }
                    if reason == DegradeReason::SnippetScorerBudget {
                        // §5.4: not retried for the next result while the
                        // headroom stays below one call.
                        headroom = Some(0);
                    }
                }
                outcome.report.computed = outcome.report.computed.saturating_add(1);
                outcome.snippets.push(Some(result.snippet));
            }
            Err(SnippetError::Cancelled) => return Err(SnippetError::Cancelled),
            Err(_) => {
                // R18: one degraded result, never a failed search.
                outcome.report.degraded = outcome.report.degraded.saturating_add(1);
                outcome.snippets.push(None);
            }
        }
    }
    Ok(outcome)
}

/// Score the candidate sentences with the configured scorer, failing open.
fn score_sentences(
    query: &str,
    sentences: &[&str],
    options: &ExtractOptions<'_>,
    config: &SnippetConfig,
) -> Result<(Vec<f32>, SnippetStrategy, Option<DegradeReason>), SnippetError> {
    let fallback_token = CancelToken::new();
    let cancel = options.cancel.unwrap_or(&fallback_token);
    let heuristic = HeuristicScorer::new();
    let scoring = SnippetOptions {
        max_sentences: config.max_sentences_examined,
        // A model scorer truncates by its manifest budget; the heuristic has none.
        max_tokens: 0,
        query_batch_limit: config.query_batch_limit,
    };
    let heuristic_scores = |degraded: Option<DegradeReason>| {
        heuristic
            .score_sentences(query, sentences, scoring, cancel)
            .map(|scores| (scores, SnippetStrategy::Heuristic, degraded))
            .map_err(|_| SnippetError::Cancelled)
    };
    if !config.engine.needs_model() {
        return heuristic_scores(None);
    }
    let Some(scorer) = options.scorer else {
        return heuristic_scores(Some(DegradeReason::SnippetScorerAbsent));
    };
    // §5.4: the remaining S3 headroom takes precedence: below one call the
    // scorer is not invoked at all.
    if options
        .headroom_ms
        .is_some_and(|headroom| headroom < config.scorer_time_budget_ms)
    {
        return heuristic_scores(Some(DegradeReason::SnippetScorerBudget));
    }
    let started = options.clock.now_ms();
    let scored = scorer.score_sentences(query, sentences, scoring, cancel);
    let elapsed = options.clock.now_ms().saturating_sub(started);
    match scored {
        Ok(scores) if valid_scores(&scores, sentences.len()) => {
            if elapsed > config.scorer_time_budget_ms {
                // R26: a call that exceeded its per-result budget is abandoned
                // for this result and the heuristic ordering is used.
                return heuristic_scores(Some(DegradeReason::SnippetScorerBudget));
            }
            Ok((scores, config.engine.strategy(), None))
        }
        Ok(_) => heuristic_scores(Some(DegradeReason::SnippetScorerError)),
        Err(InferError::Cancelled) => Err(SnippetError::Cancelled),
        Err(_) => heuristic_scores(Some(DegradeReason::SnippetScorerError)),
    }
}

/// A scorer vector is usable only when finite and aligned 1:1 (R19, R26).
fn valid_scores(scores: &[f32], expected: usize) -> bool {
    scores.len() == expected && scores.iter().all(|score| score.is_finite())
}

fn poll(cancel: Option<&CancelToken>) -> Result<(), SnippetError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        Err(SnippetError::Cancelled)
    } else {
        Ok(())
    }
}

/// Slice the passage by two passage-relative character indices.
fn passage_slice<'a>(
    passage_text: &'a str,
    map: &offsets::CharMap,
    base_char: u32,
    base_byte: usize,
    start: u32,
    end: u32,
) -> Option<&'a str> {
    let start = map
        .byte(base_char.saturating_add(start))?
        .checked_sub(base_byte)?;
    let end = map
        .byte(base_char.saturating_add(end))?
        .checked_sub(base_byte)?;
    passage_text.get(start..end)
}

/// Character boundaries of the grapheme clusters of a passage.
fn grapheme_boundaries(text: &str) -> Vec<u32> {
    let mut boundaries = Vec::with_capacity(text.len());
    boundaries.push(0_u32);
    let mut count = 0_u32;
    for grapheme in text.graphemes(true) {
        count = count.saturating_add(u32::try_from(grapheme.chars().count()).unwrap_or(u32::MAX));
        boundaries.push(count);
    }
    boundaries
}

fn grapheme_floor(boundaries: &[u32], index: u32) -> u32 {
    match boundaries.binary_search(&index) {
        Ok(_) => index,
        Err(0) => 0,
        Err(position) => boundaries[position - 1],
    }
}

fn grapheme_ceil(boundaries: &[u32], index: u32) -> u32 {
    match boundaries.binary_search(&index) {
        Ok(_) => index,
        Err(position) => boundaries
            .get(position)
            .copied()
            .or_else(|| boundaries.last().copied())
            .unwrap_or(index),
    }
}
