//! Reranker integration (SPEC-0010 5.5, R44-R50; ADR-0027; WP-4.8).
//!
//! The cross-encoder is a progressive refinement: the Refined ordering is
//! already final when this stage starts, so every failure path here keeps it
//! and only records why (R48). The stage selects the pairs, asks the model
//! through [`CrossEncoderReranker::score_pairs`] in configured micro-batches,
//! caches scores in a bounded process-local LRU (R47), and stops by whole
//! micro-batches when the measured per-pair cost predicts an S6 overrun
//! (5.5). S6 wins over the ten-pair floor: a query whose remaining headroom
//! cannot fit one micro-batch of the floor is skipped, never overrun (R44).
//!
//! Nothing here holds a store snapshot or a writer lock: the stage is a pure
//! function of the refined document groups, the hydrated passage text, the
//! provisioned model, and a time source (R45).
//!
//! The cache key is `(SHA-256 of the NFC query, SHA-256 of the passage text,
//! variant digest)`. It is process-local, never persisted, and never rendered
//! into a log, span, or event (R47, R55); [`RerankCache`]'s `Debug` prints
//! counters only.

use crate::RankingError;
use crate::document::DocumentGroup;
use crate::document::length;
use seeky_core::{
    ActiveModelDescriptor, CancelToken, CrossEncoderReranker, DegradeReason, Emission, InferError,
    LengthConfig, OutputActivation, QueryClass, RERANK_PAIR_FLOOR, RankingEvent, RankingStage,
    RerankConfig, RerankOptions, RerankOutcome, RetrieverKind, S6_RERANK_BUDGET_MS, SkipReason,
    UnitRef, sha256_hex_bytes,
};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

/// One `(query, passage)` pair handed to the cross-encoder (R44).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pair {
    /// Zero-based rank of the owning document in the refined ordering.
    pub document_rank: usize,
    /// Unit whose text is sent to the model.
    pub unit: UnitRef,
}

/// Select the reranking pairs of one pass (R44).
///
/// Take the best `config.passages_per_document` passages of the top
/// `config.documents` documents, order pairs by document rank and then
/// passage rank, and truncate to `config.max_pairs`. The document layer
/// already orders each document's candidates by score with the R8 tie-break,
/// so the selection is deterministic for a fixed refined ordering and reads
/// no query text: the model's input is the query plus the passage text, never
/// the file name.
#[must_use]
pub fn select_pairs(documents: &[DocumentGroup], config: &RerankConfig) -> Vec<Pair> {
    let capacity = config.max_pairs.min(
        config
            .documents
            .saturating_mul(config.passages_per_document),
    );
    let mut pairs = Vec::with_capacity(capacity);
    // A file without text has nothing to read: it is never sent, and it takes
    // no place among the documents that are read (SPEC-0010-R71).
    let readable = documents.iter().filter(|document| {
        document
            .candidates
            .iter()
            .any(|candidate| candidate.unit.file().is_none())
    });
    for (document_rank, document) in readable.take(config.documents).enumerate() {
        for candidate in document
            .candidates
            .iter()
            .take(config.passages_per_document)
        {
            if pairs.len() == config.max_pairs {
                return pairs;
            }
            pairs.push(Pair {
                document_rank,
                unit: candidate.unit,
            });
        }
    }
    pairs
}

/// Estimated tokens of one pair, as the micro-batch scheduler sees it (S3.4).
///
/// The model truncates every pair to `max_pair_tokens`, so a passage longer than
/// the budget costs no more than one at the budget. The estimate has to agree
/// with that ceiling, or the sort would separate two pairs the model treats as
/// equally long.
fn pair_token_estimate(text: &str, token_budget: usize) -> usize {
    length::tokens(text).min(token_budget.max(1))
}

/// Tuple key of a cached score (R47): query digest, passage digest, variant
/// digest.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct CacheKey {
    query: String,
    passage: String,
    variant: String,
}

/// One cached score and its last-use tick; the lowest tick is evicted first.
#[derive(Clone, Copy, Debug)]
struct CacheEntry {
    score: f32,
    tick: u64,
}

#[derive(Debug, Default)]
struct CacheState {
    entries: BTreeMap<CacheKey, CacheEntry>,
    by_tick: BTreeMap<u64, CacheKey>,
    tick: u64,
}

/// Bounded process-local LRU of reranker scores (R47).
///
/// Shared across passes by the engine (one instance per engine), never
/// persisted, and never keyed by anything but digests. The critical section
/// contains no inference (5.7).
pub struct RerankCache {
    capacity: usize,
    state: Mutex<CacheState>,
}

impl RerankCache {
    /// A cache that holds at most `capacity` scores.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            state: Mutex::new(CacheState::default()),
        }
    }

    /// Number of cached scores.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    /// Whether the cache is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Remove every entry, used by a variant change or a benchmark reset.
    pub fn clear(&self) {
        let mut state = self.lock();
        state.entries.clear();
        state.by_tick.clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Look one score up and mark it most recently used.
    fn get(&self, key: &CacheKey) -> Option<f32> {
        let mut state = self.lock();
        state.tick = state.tick.wrapping_add(1);
        let tick = state.tick;
        let (old_tick, score) = {
            let entry = state.entries.get_mut(key)?;
            let old_tick = entry.tick;
            entry.tick = tick;
            (old_tick, entry.score)
        };
        if let Some(existing) = state.by_tick.remove(&old_tick) {
            state.by_tick.insert(tick, existing);
        }
        Some(score)
    }

    /// Insert one score, evicting the least recently used entry at capacity.
    fn insert(&self, key: CacheKey, score: f32) {
        let mut state = self.lock();
        state.tick = state.tick.wrapping_add(1);
        let tick = state.tick;
        if let Some(previous) = state
            .entries
            .insert(key.clone(), CacheEntry { score, tick })
        {
            state.by_tick.remove(&previous.tick);
        }
        state.by_tick.insert(tick, key);
        while state.entries.len() > self.capacity {
            let Some((_, oldest)) = state.by_tick.pop_first() else {
                break;
            };
            state.entries.remove(&oldest);
        }
    }
}

impl std::fmt::Debug for RerankCache {
    /// Counters only: a key must never reach a log or a span (R47, R55).
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RerankCache")
            .field("capacity", &self.capacity)
            .field("entries", &self.len())
            .finish()
    }
}

impl Default for RerankCache {
    fn default() -> Self {
        Self::new(RerankConfig::default().cache_capacity)
    }
}

/// Time source of the adaptive budget (5.5).
///
/// Production uses [`PassClock`]; tests substitute a deterministic fake so a
/// budget test never sleeps (AGENTS.md 6).
pub trait RerankTime: Send + Sync {
    /// Milliseconds that the search has taken, from its start.
    fn now_ms(&self) -> u64;
}

/// Wall clock of one search. It starts when the search does, not when the
/// reranker does, because the S6 budget counts from query submission
/// (ADR-0027 decision 2).
#[derive(Debug)]
pub struct PassClock {
    start: Instant,
}

impl PassClock {
    /// The clock of a search that began at `start`.
    #[must_use]
    pub fn since(start: Instant) -> Self {
        Self { start }
    }
}

impl RerankTime for PassClock {
    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

/// Optional reranker wiring of one pass (WP-4.8).
///
/// The engine owns the provisioned model and the process-local score cache and
/// passes them here; [`RerankWiring::none`] is the as-built no-model path, so
/// the default pipeline never calls a model (R48).
pub struct RerankWiring<'a> {
    /// Provisioned cross-encoder; `None` keeps the refined ordering (R48).
    pub reranker: Option<&'a dyn CrossEncoderReranker>,
    /// Process-local score cache shared across passes (R47).
    pub cache: Option<&'a RerankCache>,
    /// Rolling per-pair cost estimate in milliseconds; `None` until measured.
    pub per_pair_ms: Option<f64>,
    /// Time source of the adaptive budget; `None` uses a [`PassClock`] from
    /// the start of the search.
    pub clock: Option<&'a dyn RerankTime>,
    /// Where a pass reports the per-pair cost it measured (S3.4).
    ///
    /// The engine folds the sample into its rolling estimate, so the next pass
    /// predicts the adaptive budget with measured cost instead of `None`. The
    /// stage calls it at most once per pass, and only when at least one
    /// inference call completed; it is never called while a lock is held.
    pub cost_sink: Option<&'a dyn Fn(f64)>,
}

impl RerankWiring<'_> {
    /// No model, no shared cache, a wall clock: the as-built path.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            reranker: None,
            cache: None,
            per_pair_ms: None,
            clock: None,
            cost_sink: None,
        }
    }
}

/// One pass's rerank input; every field is explicit (5.7).
pub struct RerankRequest<'a> {
    /// Rerank configuration of the pass.
    pub config: &'a RerankConfig,
    /// Original NFC query text, unfolded (R13); also the cache query digest.
    pub query: &'a str,
    /// Analyzer class, for the confident-filename skip (R46).
    pub class: QueryClass,
    /// Documents in the refined ordering, best first.
    pub documents: &'a [DocumentGroup],
    /// Hydrated text of the pass's passages, by unit.
    pub texts: &'a BTreeMap<UnitRef, &'a str>,
    /// Length configuration: the cross-encoder bucket calibration (R36).
    pub length: &'a LengthConfig,
    /// Rolling per-pair cost estimate in milliseconds; `None` until measured.
    pub per_pair_ms: Option<f64>,
    /// Where the pass reports the per-pair cost it measured (S3.4).
    pub cost_sink: Option<&'a dyn Fn(f64)>,
    /// A skip the caller decided (for example a class that forbids reranking).
    pub skip: Option<SkipReason>,
}

/// What one rerank attempt did.
#[derive(Clone, Debug)]
pub struct RerankReport {
    /// Typed outcome for the diagnostics (R44, R48).
    pub outcome: RerankOutcome,
    /// Scores to integrate, empty unless [`RerankReport::applied`].
    pub scores: BTreeMap<UnitRef, f32>,
    /// Pairs selected by [`select_pairs`].
    pub selected: usize,
    /// Pairs answered from the cache (R47).
    pub cache_hits: usize,
    /// A `Degraded` event when the stage failed open (R48).
    pub event: Option<RankingEvent>,
    /// Whether the scores replace the refined evidence.
    pub applied: bool,
    /// Stage duration in nanoseconds.
    pub duration_ns: u64,
}

impl RerankReport {
    fn terminal(outcome: RerankOutcome, event: Option<RankingEvent>, duration_ns: u64) -> Self {
        Self {
            outcome,
            scores: BTreeMap::new(),
            selected: 0,
            cache_hits: 0,
            event,
            applied: false,
            duration_ns,
        }
    }

    fn skipped(reason: SkipReason, duration_ns: u64) -> Self {
        Self::terminal(RerankOutcome::Skipped { reason }, None, duration_ns)
    }

    /// Fail open after partial or no work (R48).
    fn degraded(reason: DegradeReason, duration_ns: u64) -> Self {
        Self::terminal(
            RerankOutcome::Applied {
                pairs: 0,
                reduced_by_budget: 0,
                degraded: Some(reason),
            },
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason,
            }),
            duration_ns,
        )
    }
}

/// The confident-filename skip of R46.
///
/// A `navigational` or `identifier` query whose leading document is a filename
/// hit and whose observed score margin over the runner-up document reaches
/// `config.skip_margin` does not need a reranker. The margin is
/// `(leader - runner_up) / leader` over the refined document scores, which is
/// defined for any backend and independent of the filename score's unit. The
/// default (`skip_margin = None`) never skips (SPEC-0010 4.2).
#[must_use]
pub fn confident_filename_skip(
    class: QueryClass,
    config: &RerankConfig,
    documents: &[DocumentGroup],
) -> Option<SkipReason> {
    let margin = config.skip_margin?;
    if !matches!(class, QueryClass::Navigational | QueryClass::Identifier) {
        return None;
    }
    let (leader, rest) = documents.split_first()?;
    let from_filename = leader.candidates.iter().any(|candidate| {
        candidate
            .ranks
            .iter()
            .any(|rank| rank.kind == RetrieverKind::Filename)
    });
    if !from_filename || leader.score <= 0.0 {
        return None;
    }
    let runner_up = rest
        .iter()
        .map(|document| document.score)
        .fold(f64::NEG_INFINITY, f64::max);
    let observed = if runner_up.is_finite() {
        (leader.score - runner_up) / leader.score
    } else {
        1.0
    };
    (observed >= margin).then_some(SkipReason::ConfidentFilename)
}

/// Run one rerank attempt (R44-R49).
///
/// Returns a report; only [`RankingError::Cancelled`] escapes, and only when
/// the outer request's token is set (R11). An absent model, a typed inference
/// error, a non-finite score, an exhausted budget, or a per-call abandonment
/// keeps the refined ordering and reports `Degraded` (R48).
///
/// # Errors
///
/// [`RankingError::Cancelled`] when `cancel` is set at a stage boundary.
pub fn run(
    request: &RerankRequest<'_>,
    reranker: Option<&dyn CrossEncoderReranker>,
    cancel: Option<&CancelToken>,
    cache: &RerankCache,
    clock: &dyn RerankTime,
) -> Result<RerankReport, RankingError> {
    let started = clock.now_ms();
    let config = request.config;
    if !config.enabled {
        return Ok(RerankReport::terminal(RerankOutcome::Disabled, None, 0));
    }
    if let Some(reason) = request.skip {
        return Ok(RerankReport::skipped(
            reason,
            clock.now_ms().saturating_sub(started) * 1_000_000,
        ));
    }
    if let Some(reason) = confident_filename_skip(request.class, config, request.documents) {
        return Ok(RerankReport::skipped(
            reason,
            clock.now_ms().saturating_sub(started) * 1_000_000,
        ));
    }
    let Some(reranker) = reranker else {
        // R48: no provisioned model is the documented fail-open path, and
        // `SkipReason::NoModel` is how R44 names it.
        return Ok(RerankReport::terminal(
            RerankOutcome::Skipped {
                reason: SkipReason::NoModel,
            },
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::RerankerAbsent,
            }),
            clock.now_ms().saturating_sub(started) * 1_000_000,
        ));
    };

    let selected = select_pairs(request.documents, config);
    let pairs: Vec<(UnitRef, &str)> = selected
        .iter()
        .filter_map(|pair| request.texts.get(&pair.unit).map(|text| (pair.unit, *text)))
        .collect();
    if pairs.is_empty() {
        return Ok(RerankReport::skipped(
            SkipReason::NoPairs,
            clock.now_ms().saturating_sub(started) * 1_000_000,
        ));
    }

    // The S6 remainder is the budget unless the config overrides it (5.5).
    let budget_ms = config
        .latency_budget_ms
        .unwrap_or_else(|| S6_RERANK_BUDGET_MS.saturating_sub(started));
    let floor = pairs.len().min(RERANK_PAIR_FLOOR);
    let predicted_floor = request
        .per_pair_ms
        .map(|per_pair| per_pair.max(0.0) * floor as f64);
    if budget_ms == 0 || predicted_floor.is_some_and(|cost| cost > budget_ms as f64) {
        // R44/ADR-0027: the floor bounds the configured depth, it never
        // overruns S6; the Refined ordering stays final for this query.
        return Ok(RerankReport::skipped(
            SkipReason::Budget,
            clock.now_ms().saturating_sub(started) * 1_000_000,
        ));
    }

    let variant = variant_identity(reranker.descriptor());
    let activation = reranker.output_activation();
    // The cache keeps the model's own score; the pass makes a probability of it
    // (R91), before the factor of R36.
    let read =
        |raw: f32, text: &str| calibrated_score(probability(raw, activation), text, request.length);
    let query_digest = sha256_hex_bytes(request.query.as_bytes());
    let mut scores: BTreeMap<UnitRef, f32> = BTreeMap::new();
    let mut uncached: Vec<(UnitRef, String, &str)> = Vec::with_capacity(pairs.len());
    let mut cache_hits = 0;
    for (unit, text) in &pairs {
        let passage_digest = sha256_hex_bytes(text.as_bytes());
        let key = CacheKey {
            query: query_digest.clone(),
            passage: passage_digest.clone(),
            variant: variant.clone(),
        };
        match cache.get(&key) {
            Some(score) => {
                scores.insert(*unit, read(score, text)?);
                cache_hits += 1;
            }
            None => uncached.push((*unit, passage_digest, text)),
        }
    }

    let mut scored = cache_hits;
    let mut reduced_by_budget = 0;
    let mut measured_per_pair = request.per_pair_ms;
    let mut total_uncached_cost_ms = 0.0_f64;
    let mut total_uncached_pairs = 0_usize;
    // 2026-12-02 inference EP bake-off: WebGPU cross-encoder inference is ~2.2x
    // faster at 10 pairs per dispatch than 4 (19.9 ms vs 44.0 ms on RTX 3090),
    // while CPU keeps the configured micro-batch unchanged.
    const WEBGPU_MIN_RERANK_BATCH: usize = 10;
    let micro_batch = if reranker.descriptor().provider == seeky_core::ProviderKind::WebGpu {
        config
            .micro_batch
            .max(WEBGPU_MIN_RERANK_BATCH)
            .min(config.max_pairs.max(1))
    } else {
        config.micro_batch.max(1)
    };
    // M3: When a predictive per-pair estimate is available and bounds how many
    // uncached pairs fit within the remaining budget, truncate in rank order
    // *before* sorting by token length so long top-ranked passages are never
    // dropped in favor of short low-ranked ones.
    if let Some(per_pair) = request
        .per_pair_ms
        .filter(|value| value.is_finite() && *value > 0.0)
    {
        let remaining_ms = budget_ms.saturating_sub(clock.now_ms().saturating_sub(started));
        let affordable = (remaining_ms as f64 / per_pair).floor();
        let max_pairs = if affordable >= uncached.len() as f64 {
            uncached.len()
        } else {
            affordable.max(0.0) as usize
        };
        if max_pairs < uncached.len() {
            if max_pairs == 0 && cache_hits == 0 {
                return Ok(RerankReport::skipped(
                    SkipReason::Budget,
                    clock.now_ms().saturating_sub(started) * 1_000_000,
                ));
            }
            reduced_by_budget = uncached.len() - max_pairs;
            uncached.truncate(max_pairs);
        }
    }
    // S3.4: bucket the kept uncached set by estimated token length before it
    // is sliced. Slicing the refined selection order first mixed a short pair
    // with a long one in the same call, and a call costs the longest pair in it
    // (the model pads every pair up to that length). A stable sort keeps the
    // refined order among pairs of equal length, so the scores, the cache keys
    // and the resulting ranking do not change.
    let longest_pair = config.token_budget.max(1);
    uncached.sort_by_key(|(_, _, text)| pair_token_estimate(text, longest_pair));
    let _span = tracing::info_span!(
        "search.rerank",
        pairs = pairs.len(),
        cached = cache_hits,
        micro_batch = micro_batch
    )
    .entered();
    for (batch_index, batch) in uncached.chunks(micro_batch).enumerate() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            // R11: the whole pass is cancelled, never a partial result.
            return Err(RankingError::Cancelled);
        }
        let elapsed = clock.now_ms().saturating_sub(started);
        let remaining = budget_ms.saturating_sub(elapsed);
        let predicted_batch =
            measured_per_pair.map(|per_pair| per_pair.max(0.0) * batch.len() as f64);
        if batch_index > 0 && predicted_batch.is_some_and(|cost| cost > remaining as f64) {
            // 5.5: reduce the pair count by whole micro-batches.
            reduced_by_budget = pairs.len().saturating_sub(scored);
            break;
        }
        let passages: Vec<&str> = batch.iter().map(|(_, _, text)| *text).collect();
        let before = clock.now_ms();
        let outcome = reranker.score_pairs(
            request.query,
            &passages,
            RerankOptions {
                max_pairs: batch.len(),
                max_pair_tokens: config.token_budget,
                micro_batch_size: micro_batch,
            },
            cancel.unwrap_or(&CancelToken::new()),
        );
        let after = clock.now_ms();
        let values = match outcome {
            Ok(values) => values,
            Err(InferError::Cancelled) => {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    return Err(RankingError::Cancelled);
                }
                // A per-call abandonment the outer request did not ask for is
                // a degradation, not a cancellation (5.5).
                return Ok(RerankReport::degraded(
                    DegradeReason::Cancelled,
                    clock.now_ms().saturating_sub(started) * 1_000_000,
                ));
            }
            Err(_) => {
                return Ok(RerankReport::degraded(
                    DegradeReason::RerankerError,
                    clock.now_ms().saturating_sub(started) * 1_000_000,
                ));
            }
        };
        if values.len() != batch.len() || values.iter().any(|value| !value.is_finite()) {
            // SPEC-0005-R10 forbids a partial or non-finite score vector; the
            // pipeline never integrates one (R48, R56).
            return Ok(RerankReport::degraded(
                DegradeReason::RerankerError,
                clock.now_ms().saturating_sub(started) * 1_000_000,
            ));
        }
        let cost = after.saturating_sub(before);
        total_uncached_cost_ms += cost as f64;
        total_uncached_pairs += batch.len();
        if cost > remaining {
            // M3: report the measured cost even on overrun so an overly
            // optimistic rolling estimate is corrected for subsequent queries.
            if let Some(sink) = request.cost_sink {
                sink(total_uncached_cost_ms / total_uncached_pairs as f64);
            }
            // The call itself exceeded the S6 headroom; discard it entirely
            // and keep the refined ordering (R48).
            return Ok(RerankReport::degraded(
                DegradeReason::RerankerBudget,
                clock.now_ms().saturating_sub(started) * 1_000_000,
            ));
        }
        // S3.4 / M3: track the cumulative mean per-pair cost across all
        // completed batches so length-sorted late batches do not bias the
        // rolling estimate upward.
        measured_per_pair = Some(total_uncached_cost_ms / total_uncached_pairs as f64);
        for ((unit, passage_digest, text), value) in batch.iter().zip(values) {
            scores.insert(*unit, read(value, text)?);
            cache.insert(
                CacheKey {
                    query: query_digest.clone(),
                    passage: passage_digest.clone(),
                    variant: variant.clone(),
                },
                // The cache keeps the model's raw score: a bucket-table change
                // must not reuse a score calibrated under the old table (R36).
                value,
            );
        }
        scored += batch.len();
    }

    let duration_ns = clock.now_ms().saturating_sub(started) * 1_000_000;
    // S3.4 / M3: report the unbiased mean per-pair cost across all completed
    // uncached batches. A pass with no completed call has nothing to report.
    if let Some(sink) = request.cost_sink
        && total_uncached_pairs > 0
    {
        sink(total_uncached_cost_ms / total_uncached_pairs as f64);
    }
    if scores.is_empty() {
        return Ok(RerankReport::skipped(SkipReason::NoPairs, duration_ns));
    }
    Ok(RerankReport {
        outcome: RerankOutcome::Applied {
            pairs: scored,
            reduced_by_budget,
            degraded: None,
        },
        scores,
        selected: pairs.len(),
        cache_hits,
        event: None,
        applied: true,
        duration_ns,
    })
}

/// The probability that one score of the model stands for (SPEC-0010-R91).
///
/// `score_pairs` has applied the activation of the manifest already, so only a
/// logit is left to change. The manifest says which it is, never the value.
fn probability(score: f32, activation: OutputActivation) -> f32 {
    match activation {
        OutputActivation::Sigmoid => score,
        OutputActivation::None | OutputActivation::Relu | OutputActivation::Log1pRelu => {
            OutputActivation::Sigmoid.apply(score)
        }
    }
}

/// Cross-encoder length calibration of one model score (R36, R39).
///
/// The bucket factor of the passage's token count multiplies the raw model
/// score before it reaches re-aggregation, so a non-neutral bucket table changes
/// the document evidence while the cache keeps the uncalibrated score.
fn calibrated_score(raw: f32, text: &str, length: &LengthConfig) -> Result<f32, RankingError> {
    let calibrated = length::rerank_calibrate(f64::from(raw), length::tokens(text), length)?;
    let calibrated = calibrated as f32;
    if !calibrated.is_finite() {
        return Err(RankingError::NonFiniteScore {
            retriever: "rerank",
        });
    }
    Ok(calibrated)
}

/// Stable variant identity of the cache key (R47).
///
/// The descriptor's variant digest is the canonical, path-free identity of the
/// deployed artifact; the model id, revision, and variant id are mixed in so
/// two artifacts that were never re-digested still cannot share a score.
fn variant_identity(descriptor: &ActiveModelDescriptor) -> String {
    format!(
        "{}/{}/{}/{}",
        descriptor.id, descriptor.revision, descriptor.variant_id, descriptor.sha256
    )
}

/// The outcome recorded when the class forbids the reranked emission (R19).
#[must_use]
pub fn class_forbidden() -> (RerankOutcome, Option<RankingEvent>) {
    (
        RerankOutcome::Skipped {
            reason: SkipReason::QueryClass,
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Candidate;
    use seeky_core::{
        Modality, ModelRole, PassageId, Precision, ProviderKind, RankingConfig, RetrieverRank,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    fn unit(passage: i64) -> UnitRef {
        UnitRef::Passage(PassageId(passage))
    }

    fn descriptor(sha: char) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Rerank,
            id: "rerank/example/v1".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: None,
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "tok-v1/192/right/1/in_graph/true".into(),
            sha256: sha.to_string().repeat(64),
        }
    }

    fn candidate(passage: i64, doc: &str, score: f64) -> Candidate {
        Candidate {
            unit: unit(passage),
            doc_id: doc.to_string(),
            score,
            ranks: vec![RetrieverRank {
                kind: RetrieverKind::Lexical,
                rank: 1,
            }],
            content_hash: None,
        }
    }

    fn filename_candidate(passage: i64, doc: &str, score: f64) -> Candidate {
        Candidate {
            ranks: vec![RetrieverRank {
                kind: RetrieverKind::Filename,
                rank: 1,
            }],
            ..candidate(passage, doc, score)
        }
    }

    fn document(doc: &str, score: f64, candidates: Vec<Candidate>) -> DocumentGroup {
        DocumentGroup {
            doc_id: doc.to_string(),
            candidates,
            score,
            dropped: 0,
        }
    }

    /// `documents` documents with `per_document` passages each, descending.
    fn corpus(
        documents: usize,
        per_document: usize,
    ) -> (Vec<DocumentGroup>, BTreeMap<UnitRef, &'static str>) {
        let mut groups = Vec::new();
        let mut texts = BTreeMap::new();
        for index in 0..documents {
            let mut candidates = Vec::new();
            for slot in 0..per_document {
                let passage = (index * per_document + slot) as i64 + 1;
                candidates.push(candidate(
                    passage,
                    &format!("doc-{index:02}"),
                    1.0 / (passage as f64 + 1.0),
                ));
                let text: &'static str =
                    Box::leak(format!("passage {passage} of document {index}").into_boxed_str());
                texts.insert(unit(passage), text);
            }
            groups.push(document(
                &format!("doc-{index:02}"),
                candidates[0].score,
                candidates,
            ));
        }
        (groups, texts)
    }

    #[derive(Clone, Copy, Debug)]
    enum Behaviour {
        Scores,
        Error,
        Cancelled,
        NonFinite,
        CancelsOuter,
    }

    struct FakeReranker {
        descriptor: ActiveModelDescriptor,
        behaviour: Behaviour,
        calls: AtomicUsize,
        batches: Mutex<Vec<usize>>,
        options: Mutex<Vec<RerankOptions>>,
        texts: Mutex<Vec<Vec<String>>>,
    }

    impl FakeReranker {
        fn new(behaviour: Behaviour) -> Self {
            Self {
                descriptor: descriptor('a'),
                behaviour,
                calls: AtomicUsize::new(0),
                batches: Mutex::new(Vec::new()),
                options: Mutex::new(Vec::new()),
                texts: Mutex::new(Vec::new()),
            }
        }

        fn with_provider(mut self, provider: ProviderKind) -> Self {
            self.descriptor.provider = provider;
            self
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }

        fn batches(&self) -> Vec<usize> {
            self.batches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// The options of every call, in call order (R45).
        fn options(&self) -> Vec<RerankOptions> {
            self.options
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }

        /// The passage text of every call, in call order (S3.4).
        fn text_batches(&self) -> Vec<Vec<String>> {
            self.texts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    impl CrossEncoderReranker for FakeReranker {
        fn descriptor(&self) -> &ActiveModelDescriptor {
            &self.descriptor
        }

        fn score_pairs(
            &self,
            _query: &str,
            passages: &[&str],
            options: RerankOptions,
            cancel: &CancelToken,
        ) -> Result<Vec<f32>, InferError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(
                passages.len() <= options.max_pairs,
                "SPEC-0005-R13: one call never exceeds max_pairs"
            );
            self.batches
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(passages.len());
            self.options
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(options);
            self.texts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(passages.iter().map(|text| (*text).to_string()).collect());
            match self.behaviour {
                Behaviour::Scores => Ok(passages
                    .iter()
                    .map(|text| (text.len() as f32).sin().abs())
                    .collect()),
                Behaviour::Error => Err(InferError::Runtime {
                    provider: ProviderKind::Cpu,
                    code: 1,
                }),
                Behaviour::Cancelled => Err(InferError::Cancelled),
                Behaviour::NonFinite => Ok(vec![f32::NAN; passages.len()]),
                Behaviour::CancelsOuter => {
                    cancel.cancel();
                    Err(InferError::Cancelled)
                }
            }
        }
    }

    /// Deterministic time source: each read advances by a fixed step.
    struct FakeClock {
        now: Mutex<u64>,
        step: u64,
    }

    impl FakeClock {
        fn new(step: u64) -> Self {
            Self {
                now: Mutex::new(0),
                step,
            }
        }
    }

    impl RerankTime for FakeClock {
        fn now_ms(&self) -> u64 {
            let mut now = self
                .now
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let value = *now;
            *now = now.saturating_add(self.step);
            value
        }
    }

    fn request<'a>(
        config: &'a RerankConfig,
        documents: &'a [DocumentGroup],
        texts: &'a BTreeMap<UnitRef, &'a str>,
    ) -> RerankRequest<'a> {
        RerankRequest {
            config,
            query: "the query",
            class: QueryClass::Mixed,
            documents,
            texts,
            length: default_length(),
            per_pair_ms: None,
            cost_sink: None,
            skip: None,
        }
    }

    /// A neutral length table: `RerankRequest` borrows it for the test's life.
    fn default_length() -> &'static LengthConfig {
        Box::leak(Box::new(LengthConfig::default()))
    }

    /// An enabled reranker config for unit tests exercising the active stage.
    fn enabled_config() -> RerankConfig {
        RerankConfig {
            enabled: true,
            ..RerankConfig::default()
        }
    }

    // ------------------------------------------------------------------
    // R44 - pair selection, floor, cap, budget
    // ------------------------------------------------------------------

    #[test]
    fn pair_selection_takes_best_passages_of_top_documents() {
        // SPEC-0010-R44.
        let (documents, _) = corpus(3, 3);
        let config = RerankConfig {
            documents: 2,
            passages_per_document: 2,
            ..RerankConfig::default()
        };
        let pairs = select_pairs(&documents, &config);
        assert_eq!(
            pairs,
            vec![
                Pair {
                    document_rank: 0,
                    unit: unit(1)
                },
                Pair {
                    document_rank: 0,
                    unit: unit(2)
                },
                Pair {
                    document_rank: 1,
                    unit: unit(4)
                },
                Pair {
                    document_rank: 1,
                    unit: unit(5)
                },
            ]
        );
    }

    #[test]
    fn a_file_without_text_is_never_sent_to_the_reranker() {
        // SPEC-0010-R71: it takes none of the places among the documents that
        // are read, so the second document of two is still read.
        let (mut documents, _) = corpus(3, 1);
        let file = Candidate {
            unit: UnitRef::File(seeky_core::FileId(1)),
            ..candidate(0, "picture", 9.0)
        };
        documents.insert(0, document("picture", 9.0, vec![file]));
        let config = RerankConfig {
            documents: 2,
            passages_per_document: 1,
            ..RerankConfig::default()
        };
        assert_eq!(
            select_pairs(&documents, &config),
            vec![
                Pair {
                    document_rank: 0,
                    unit: unit(1)
                },
                Pair {
                    document_rank: 1,
                    unit: unit(2)
                },
            ]
        );
    }

    #[test]
    fn rerank_depth_moves_documents_and_max_pairs_together() {
        // SPEC-0010-R44 (ADR-0083 S3.2): raising `documents` without raising
        // `max_pairs` truncates at `max_pairs`; `20x1` selects 20 pairs only
        // when `max_pairs >= 20`.
        let (documents, _) = corpus(25, 1);

        let capped = RerankConfig {
            documents: 20,
            passages_per_document: 1,
            max_pairs: 10,
            ..RerankConfig::default()
        };
        assert_eq!(
            select_pairs(&documents, &capped).len(),
            10,
            "documents=20 with max_pairs=10 stays capped at 10 pairs"
        );

        let depth15 = RerankConfig {
            documents: 15,
            passages_per_document: 1,
            max_pairs: 15,
            ..RerankConfig::default()
        };
        let pairs15 = select_pairs(&documents, &depth15);
        assert_eq!(pairs15.len(), 15);
        assert_eq!(pairs15.last().map(|p| p.document_rank), Some(14));

        let depth20 = RerankConfig {
            documents: 20,
            passages_per_document: 1,
            max_pairs: 20,
            ..RerankConfig::default()
        };
        let pairs20 = select_pairs(&documents, &depth20);
        assert_eq!(pairs20.len(), 20);
        assert_eq!(pairs20.last().map(|p| p.document_rank), Some(19));
    }

    #[test]
    fn pair_count_respects_max_and_floor() {
        // SPEC-0010-R44 + property: over generated inputs the selection never
        // exceeds `max_pairs`, never exceeds `documents * passages`, keeps at
        // least the floor once requested, and never repeats a passage.
        struct Lcg(u64);
        impl Lcg {
            fn next(&mut self) -> u64 {
                self.0 = self
                    .0
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                self.0 >> 11
            }
        }
        let mut rng = Lcg(0x5eed_4e44);
        for _ in 0..64 {
            let documents = 10 + (rng.next() % 31) as usize;
            let per_document = 1 + (rng.next() % 3) as usize;
            let (groups, _) = corpus(documents, per_document);
            let config = RerankConfig {
                documents: 10 + (rng.next() % 31) as usize,
                passages_per_document: 1 + (rng.next() % 2) as usize,
                max_pairs: RERANK_PAIR_FLOOR + (rng.next() % 91) as usize,
                ..RerankConfig::default()
            };
            RankingConfig {
                rerank: config.clone(),
                ..RankingConfig::default()
            }
            .validate()
            .expect("generated config is valid");
            let pairs = select_pairs(&groups, &config);
            assert!(pairs.len() <= config.max_pairs);
            assert!(pairs.len() <= config.documents * config.passages_per_document);
            let eligible =
                documents.min(config.documents) * per_document.min(config.passages_per_document);
            assert!(pairs.len() <= eligible);
            if eligible >= RERANK_PAIR_FLOOR {
                assert!(
                    pairs.len() >= RERANK_PAIR_FLOOR,
                    "the floor is kept when enough candidates exist"
                );
            }
            let mut seen = std::collections::BTreeSet::new();
            for pair in &pairs {
                assert!(seen.insert(pair.unit), "a pair is requested twice");
            }
            let mut ordered = pairs.clone();
            ordered.sort_by_key(|pair| (pair.document_rank, pair.unit));
            assert_eq!(ordered, pairs, "document rank then passage rank");
        }
    }

    #[test]
    fn budget_below_one_batch_skips_rerank_instead_of_overrunning() {
        // SPEC-0010-R44, 5.5: S6 wins over the floor.
        let (documents, texts) = corpus(12, 2);
        let config = RerankConfig {
            latency_budget_ms: Some(150),
            ..enabled_config()
        };
        let mut call = request(&config, &documents, &texts);
        call.per_pair_ms = Some(10_000.0);
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(16);
        let clock = FakeClock::new(1);
        let report = run(&call, Some(&reranker), None, &cache, &clock).expect("not cancelled");
        assert_eq!(
            report.outcome,
            RerankOutcome::Skipped {
                reason: SkipReason::Budget
            }
        );
        assert!(!report.applied);
        assert_eq!(reranker.calls(), 0, "the model is never called");
    }

    #[test]
    fn adaptive_budget_reduces_whole_micro_batches() {
        // SPEC-0010 5.5: reduce by whole micro-batches, keep completed scores.
        let (documents, texts) = corpus(6, 2);
        let config = RerankConfig {
            latency_budget_ms: Some(500),
            micro_batch: 2,
            ..enabled_config()
        };
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        // 150 ms per clock read: each completed batch predicts an overrun
        // after one batch, and the stage stops instead of overrunning.
        let clock = FakeClock::new(150);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        match report.outcome {
            RerankOutcome::Applied {
                pairs,
                reduced_by_budget,
                degraded,
            } => {
                assert_eq!(degraded, None);
                assert!(pairs < report.selected, "some pairs were not scored");
                assert!(reduced_by_budget > 0);
            }
            other => panic!("expected an applied outcome, got {other:?}"),
        }
        assert!(report.applied);
        assert!(reranker.calls() >= 1);
    }

    #[test]
    fn slow_reranker_is_abandoned_without_error() {
        // SPEC-0010-R48: an over-budget call keeps the refined ordering.
        let (documents, texts) = corpus(6, 2);
        let config = RerankConfig {
            latency_budget_ms: Some(100),
            ..enabled_config()
        };
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        let clock = FakeClock::new(5_000);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("no error escapes");
        assert!(!report.applied);
        assert!(report.scores.is_empty());
        assert_eq!(
            report.outcome,
            RerankOutcome::Applied {
                pairs: 0,
                reduced_by_budget: 0,
                degraded: Some(DegradeReason::RerankerBudget),
            }
        );
        assert_eq!(
            report.event,
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::RerankerBudget,
            })
        );
    }

    // ------------------------------------------------------------------
    // R36 - cross-encoder length calibration
    // ------------------------------------------------------------------

    #[test]
    fn rerank_scores_are_calibrated_per_length_bucket() {
        // SPEC-0010-R36: the bucket factor of a passage's token count is applied
        // before re-aggregation, and the cache keeps the raw model score so a
        // bucket-table change is never served from a stale calibrated value.
        let (documents, _) = corpus(6, 2);
        let short: &'static str = "alpha beta";
        let long: &'static str = Box::leak("word ".repeat(40).into_boxed_str());
        let mut texts: BTreeMap<UnitRef, &str> = BTreeMap::new();
        for document in &documents {
            for candidate in &document.candidates {
                let text = if candidate.unit.id() % 2 == 0 {
                    long
                } else {
                    short
                };
                texts.insert(candidate.unit, text);
            }
        }
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        let clock = FakeClock::new(1);
        let neutral = LengthConfig::default();
        let mut neutral_request = request(&config, &documents, &texts);
        neutral_request.length = &neutral;
        let raw =
            run(&neutral_request, Some(&reranker), None, &cache, &clock).expect("not cancelled");
        assert!(raw.applied);

        // Short passages are boosted, everything above 16 tokens is halved.
        let calibrated_table = LengthConfig {
            buckets: vec![
                seeky_core::LengthBucket {
                    tokens: 16,
                    factor: 2.0,
                },
                seeky_core::LengthBucket {
                    tokens: 1_000,
                    factor: 0.5,
                },
            ],
            ..LengthConfig::default()
        };
        let mut calibrated_request = request(&config, &documents, &texts);
        calibrated_request.length = &calibrated_table;
        let calibrated = run(&calibrated_request, Some(&reranker), None, &cache, &clock)
            .expect("a cache hit still calibrates");
        assert!(calibrated.applied);
        assert_eq!(calibrated.cache_hits, calibrated.selected, "all cached");
        for (passage, raw_score) in &raw.scores {
            let text = texts.get(passage).expect("passage text");
            let tokens = crate::document::length::tokens(text);
            let factor = if tokens <= 16 { 2.0 } else { 0.5 };
            let expected = f64::from(*raw_score) * factor;
            let observed = f64::from(calibrated.scores[passage]);
            assert!(
                (observed - expected).abs() < 1e-4,
                "{passage:?} ({tokens} tokens): {observed} != {expected}"
            );
        }
        // The raw cache entry is unchanged by the calibration.
        let mut neutral_again = request(&config, &documents, &texts);
        neutral_again.length = &neutral;
        let replayed =
            run(&neutral_again, Some(&reranker), None, &cache, &clock).expect("not cancelled");
        assert_eq!(replayed.scores, raw.scores);
    }

    // ------------------------------------------------------------------
    // R46 - confident filename skip
    // ------------------------------------------------------------------

    #[test]
    fn confident_navigational_query_skips_rerank() {
        // SPEC-0010-R46.
        let documents = vec![
            document("leader", 1.0, vec![filename_candidate(1, "leader", 1.0)]),
            document("runner", 0.5, vec![candidate(2, "runner", 0.5)]),
        ];
        let config = RerankConfig {
            skip_margin: Some(0.25),
            ..RerankConfig::default()
        };
        assert_eq!(
            confident_filename_skip(QueryClass::Navigational, &config, &documents),
            Some(SkipReason::ConfidentFilename)
        );
        assert_eq!(
            confident_filename_skip(QueryClass::Identifier, &config, &documents),
            Some(SkipReason::ConfidentFilename)
        );
        // A conceptual query, a larger margin, an unset margin, and a leader
        // that no filename hit surfaced never skip.
        assert_eq!(
            confident_filename_skip(QueryClass::Mixed, &config, &documents),
            None
        );
        assert_eq!(
            confident_filename_skip(
                QueryClass::Navigational,
                &RerankConfig {
                    skip_margin: Some(0.9),
                    ..RerankConfig::default()
                },
                &documents
            ),
            None
        );
        assert_eq!(
            confident_filename_skip(
                QueryClass::Navigational,
                &RerankConfig::default(),
                &documents
            ),
            None
        );
        let lexical_leader = vec![
            document("leader", 1.0, vec![candidate(1, "leader", 1.0)]),
            document("runner", 0.5, vec![candidate(2, "runner", 0.5)]),
        ];
        assert_eq!(
            confident_filename_skip(QueryClass::Navigational, &config, &lexical_leader),
            None
        );
    }

    #[test]
    fn skip_reason_is_recorded() {
        // SPEC-0010-R46: a skipped rerank leaves the refined ordering final.
        let (documents, texts) = corpus(2, 1);
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let mut call = request(&config, &documents, &texts);
        call.skip = Some(SkipReason::QueryClass);
        let report = run(&call, Some(&reranker), None, &cache, &clock).expect("not cancelled");
        assert_eq!(
            report.outcome,
            RerankOutcome::Skipped {
                reason: SkipReason::QueryClass
            }
        );
        assert!(!report.applied);
        assert_eq!(reranker.calls(), 0);
    }

    // ------------------------------------------------------------------
    // R47 - score cache
    // ------------------------------------------------------------------

    #[test]
    fn rerank_cache_hit_avoids_inference() {
        // SPEC-0010-R47: a repeated pair never reaches the model.
        let (documents, texts) = corpus(6, 2);
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        let clock = FakeClock::new(1);
        let first = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        assert!(first.applied);
        assert_eq!(first.cache_hits, 0);
        let calls_after_first = reranker.calls();
        let second = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        assert_eq!(reranker.calls(), calls_after_first, "no new inference");
        assert_eq!(second.cache_hits, first.selected);
        assert_eq!(second.scores, first.scores, "a cache hit is equivalent");
        assert_eq!(second.applied, first.applied);
    }

    #[test]
    fn rerank_cache_evicts_at_capacity() {
        // SPEC-0010-R47.
        let cache = RerankCache::new(2);
        for index in 0..3 {
            cache.insert(
                CacheKey {
                    query: "q".into(),
                    passage: format!("p{index}"),
                    variant: "v".into(),
                },
                index as f32,
            );
        }
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn rerank_cache_key_never_appears_in_logs() {
        // SPEC-0010-R47, R55: Debug is counters only.
        let cache = RerankCache::new(4);
        cache.insert(
            CacheKey {
                query: "sentinel-query".into(),
                passage: "sentinel-passage".into(),
                variant: "sentinel-variant".into(),
            },
            1.0,
        );
        let rendered = format!("{cache:?}");
        for sentinel in ["sentinel-query", "sentinel-passage", "sentinel-variant"] {
            assert!(!rendered.contains(sentinel));
        }
        assert!(rendered.contains("entries: 1"));
    }

    // ------------------------------------------------------------------
    // R48 - fail-open
    // ------------------------------------------------------------------

    #[test]
    fn absent_reranker_keeps_refined_order() {
        // SPEC-0010-R48.
        let (documents, texts) = corpus(2, 1);
        let config = enabled_config();
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let report = run(
            &request(&config, &documents, &texts),
            None,
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        assert!(!report.applied);
        assert!(report.scores.is_empty());
        assert_eq!(
            report.outcome,
            RerankOutcome::Skipped {
                reason: SkipReason::NoModel
            }
        );
        assert_eq!(
            report.event,
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::RerankerAbsent,
            })
        );
    }

    #[test]
    fn reranker_error_fails_open_with_typed_event() {
        // SPEC-0010-R48.
        let (documents, texts) = corpus(4, 2);
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Error);
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("an inference error never escapes");
        assert!(!report.applied);
        assert_eq!(
            report.event,
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::RerankerError,
            })
        );
    }

    #[test]
    fn non_finite_scores_fail_open() {
        // SPEC-0010-R48, SPEC-0005-R10: never integrate a NaN.
        let (documents, texts) = corpus(4, 2);
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::NonFinite);
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        assert!(!report.applied);
        assert!(report.scores.is_empty());
    }

    #[test]
    fn per_call_cancellation_degrades_instead_of_failing_the_pass() {
        // SPEC-0010 5.5: a per-call abandonment is `Degraded`, not `Cancelled`.
        let (documents, texts) = corpus(4, 2);
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Cancelled);
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &clock,
        )
        .expect("not cancelled");
        assert!(!report.applied);
        assert_eq!(
            report.event,
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::Cancelled,
            })
        );
    }

    #[test]
    fn cancel_between_rerank_pairs_stops_work() {
        // SPEC-0010-R11: the whole pass is cancelled, no partial result.
        let (documents, texts) = corpus(6, 2);
        let config = enabled_config();
        let token = CancelToken::new();
        let reranker = FakeReranker::new(Behaviour::CancelsOuter);
        let cache = RerankCache::new(8);
        let clock = FakeClock::new(1);
        let error = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            Some(&token),
            &cache,
            &clock,
        )
        .expect_err("the outer token was set");
        assert!(matches!(error, RankingError::Cancelled));
        assert_eq!(reranker.calls(), 1, "no further micro-batch ran");
    }

    #[test]
    fn documents_and_passages_reach_the_model_until_the_pair_cap_cuts() {
        // SPEC-0010-R44: the configured depth is what the model reads; the
        // smallest of `documents * passages_per_document` and `max_pairs` cuts.
        let (documents, texts) = corpus(40, 3);
        for (top, passages, max_pairs, read) in [
            (10, 1, 60, 10),
            (20, 1, 60, 20),
            (30, 1, 60, 30),
            (10, 2, 60, 20),
            (20, 2, 60, 40),
            (30, 2, 60, 60),
            (30, 2, 10, 10),
        ] {
            let config = RerankConfig {
                documents: top,
                passages_per_document: passages,
                max_pairs,
                latency_budget_ms: Some(10_000),
                ..enabled_config()
            };
            let reranker = FakeReranker::new(Behaviour::Scores);
            run(
                &request(&config, &documents, &texts),
                Some(&reranker),
                None,
                &RerankCache::new(64),
                &FakeClock::new(1),
            )
            .expect("not cancelled");
            assert_eq!(
                reranker.batches().iter().sum::<usize>(),
                read,
                "{top} documents, {passages} passages, at most {max_pairs}"
            );
        }
    }

    #[test]
    fn rerank_call_uses_configured_options() {
        // SPEC-0010-R45: token budget and micro-batch come from config.
        let (documents, texts) = corpus(10, 2);
        for (token_budget, micro_batch) in [(128, 3), (384, 5)] {
            let config = RerankConfig {
                token_budget,
                micro_batch,
                ..enabled_config()
            };
            let reranker = FakeReranker::new(Behaviour::Scores);
            let report = run(
                &request(&config, &documents, &texts),
                Some(&reranker),
                None,
                &RerankCache::new(64),
                &FakeClock::new(1),
            )
            .expect("not cancelled");
            assert!(report.applied);
            let batches = reranker.batches();
            assert!(batches.len() > 1, "more than one call: {batches:?}");
            assert_eq!(batches.iter().sum::<usize>(), report.selected);
            assert!(batches.iter().all(|size| *size <= micro_batch));
            let options = reranker.options();
            assert_eq!(options.len(), batches.len());
            for (options, size) in options.iter().zip(batches) {
                assert_eq!(
                    (
                        options.max_pair_tokens,
                        options.micro_batch_size,
                        options.max_pairs
                    ),
                    (token_budget, micro_batch, size)
                );
            }
        }
    }

    #[test]
    fn webgpu_reranker_batches_up_to_10_pairs_while_cpu_keeps_config() {
        // 2026-12-02 inference EP bake-off: WebGPU reranking is 2.2x faster at
        // micro_batch=10 than micro_batch=4, while CPU keeps config.micro_batch.
        let (documents, texts) = corpus(10, 1);
        let config = RerankConfig {
            documents: 10,
            passages_per_document: 1,
            max_pairs: 10,
            micro_batch: 4,
            ..enabled_config()
        };
        let cpu = FakeReranker::new(Behaviour::Scores).with_provider(ProviderKind::Cpu);
        let cpu_report = run(
            &request(&config, &documents, &texts),
            Some(&cpu),
            None,
            &RerankCache::new(64),
            &FakeClock::new(1),
        )
        .expect("cpu");
        assert!(cpu_report.applied);
        assert_eq!(cpu.batches(), vec![4, 4, 2]);

        let gpu = FakeReranker::new(Behaviour::Scores).with_provider(ProviderKind::WebGpu);
        let gpu_report = run(
            &request(&config, &documents, &texts),
            Some(&gpu),
            None,
            &RerankCache::new(64),
            &FakeClock::new(1),
        )
        .expect("webgpu");
        assert!(gpu_report.applied);
        assert_eq!(gpu.batches(), vec![10]);
        assert_eq!(cpu_report.outcome, gpu_report.outcome);
    }

    /// S3.4: the whole uncached pair set is length-sorted *before* it is sliced
    /// into micro-batches, so one call never mixes a long pair with a short one.
    ///
    /// The pre-S3.4 order sliced the refined selection order directly, which put
    /// the 1-word and the 9-word passage of this fixture in the same call: the
    /// model pads every pair to the longest one in its batch, so the short pair
    /// paid for the long one.
    #[test]
    fn reranker_sorts_all_uncached_pairs_by_length_before_micro_batching() {
        let config = RerankConfig {
            documents: 6,
            passages_per_document: 2,
            max_pairs: 12,
            micro_batch: 3,
            token_budget: 64,
            latency_budget_ms: Some(10_000),
            ..enabled_config()
        };
        // Deliberately interleaved word counts, in refined selection order.
        let word_counts = [1usize, 9, 2, 8, 3, 7, 4, 6, 5, 5, 10, 1];
        let mut documents: Vec<DocumentGroup> = Vec::new();
        let mut texts: BTreeMap<UnitRef, &'static str> = BTreeMap::new();
        for document_index in 0..6 {
            let doc = format!("doc-{document_index:02}");
            let mut candidates = Vec::new();
            for slot in 0..2 {
                let position = document_index * 2 + slot;
                let passage = position as i64 + 1;
                let text: &'static str =
                    Box::leak(vec!["w"; word_counts[position]].join(" ").into_boxed_str());
                texts.insert(unit(passage), text);
                candidates.push(candidate(passage, &doc, 1.0 / (passage as f64 + 1.0)));
            }
            documents.push(document(&doc, candidates[0].score, candidates));
        }
        let reranker = FakeReranker::new(Behaviour::Scores);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &RerankCache::new(64),
            &FakeClock::new(0),
        )
        .expect("the pass reranks");
        assert!(report.applied);

        let scored: Vec<usize> = reranker
            .text_batches()
            .iter()
            .flatten()
            .map(|text| length::tokens(text))
            .collect();
        assert_eq!(scored.len(), word_counts.len(), "every pair is scored once");
        assert!(
            scored.windows(2).all(|pair| pair[0] <= pair[1]),
            "the calls are length-sorted end to end: {scored:?}"
        );
        // A global sort gives cost-homogeneous batches, and the batch shape is
        // still the configured micro-batch (only the last one is short).
        assert_eq!(
            reranker.batches(),
            vec![3, 3, 3, 3],
            "micro-batch slicing happens after the sort"
        );
    }

    // ------------------------------------------------------------------
    // Determinism
    // ------------------------------------------------------------------

    #[test]
    fn rerank_is_deterministic_given_fixed_scores() {
        // SPEC-0010-R7: fixed component outcomes give identical results.
        let (documents, texts) = corpus(12, 2);
        let config = enabled_config();
        let first_cache = RerankCache::new(256);
        let second_cache = RerankCache::new(256);
        let first = run(
            &request(&config, &documents, &texts),
            Some(&FakeReranker::new(Behaviour::Scores)),
            None,
            &first_cache,
            &FakeClock::new(0),
        )
        .expect("not cancelled");
        let second = run(
            &request(&config, &documents, &texts),
            Some(&FakeReranker::new(Behaviour::Scores)),
            None,
            &second_cache,
            &FakeClock::new(0),
        )
        .expect("not cancelled");
        assert_eq!(first.outcome, second.outcome);
        assert_eq!(first.scores, second.scores);
        assert_eq!(first.selected, second.selected);
    }

    #[test]
    fn empty_candidate_set_skips_with_no_pairs() {
        // SPEC-0010-R44: no eligible pair is a typed skip, not an error.
        let documents: Vec<DocumentGroup> = Vec::new();
        let texts = BTreeMap::new();
        let config = enabled_config();
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(8);
        let report = run(
            &request(&config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &FakeClock::new(1),
        )
        .expect("not cancelled");
        assert_eq!(
            report.outcome,
            RerankOutcome::Skipped {
                reason: SkipReason::NoPairs
            }
        );
    }

    #[test]
    fn budget_cutoff_with_cache_hits_does_not_underflow() {
        // Warm 8 pairs in the cache, then rerank 12 pairs (8 cached + 4 uncached)
        // with micro_batch = 2 and a budget that runs batch 0 then cuts off batch 1.
        // Previously `uncached.len() - scored` underflowed (`4 - 10`).
        let (documents, texts) = corpus(12, 1);
        let warm_config = RerankConfig {
            documents: 8,
            passages_per_document: 1,
            max_pairs: 8,
            micro_batch: 4,
            latency_budget_ms: Some(1_000),
            ..enabled_config()
        };
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        let warm = run(
            &request(&warm_config, &documents[..8], &texts),
            Some(&reranker),
            None,
            &cache,
            &FakeClock::new(1),
        )
        .expect("warm run");
        assert!(warm.applied);
        assert_eq!(cache.len(), 8);

        // Now run with 12 pairs: 8 hit the cache, 4 are uncached (2 batches of 2).
        // FakeClock(step = 30):
        //   started = 0
        //   batch 0: elapsed = 30, before = 60, after = 90 -> cost = 30 <= remaining(70), measured = 15 ms/pair
        //   batch 1: elapsed = 120 -> remaining = 0, predicted = 30 > 0 -> budget cutoff!
        let full_config = RerankConfig {
            documents: 12,
            passages_per_document: 1,
            max_pairs: 12,
            micro_batch: 2,
            latency_budget_ms: Some(100),
            ..enabled_config()
        };
        let report = run(
            &request(&full_config, &documents, &texts),
            Some(&reranker),
            None,
            &cache,
            &FakeClock::new(30),
        )
        .expect("not cancelled");
        assert!(report.applied);
        assert_eq!(report.cache_hits, 8);
        assert_eq!(
            report.outcome,
            RerankOutcome::Applied {
                pairs: 10,
                reduced_by_budget: 2,
                degraded: None,
            }
        );
    }

    #[test]
    fn reranker_budget_cutoff_preserves_top_ranked_pairs_and_reports_mean_cost() {
        // M3: predictive budget sizing truncates in rank order *before* length
        // sorting, reports the unbiased mean per-pair cost across all batches,
        // and also reports cost when a batch overruns S6.
        struct ScriptedClock {
            readings: Vec<u64>,
            index: AtomicUsize,
        }
        impl ScriptedClock {
            fn new(readings: &[u64]) -> Self {
                Self {
                    readings: readings.to_vec(),
                    index: AtomicUsize::new(0),
                }
            }
        }
        impl RerankTime for ScriptedClock {
            fn now_ms(&self) -> u64 {
                let idx = self.index.fetch_add(1, Ordering::SeqCst);
                self.readings
                    .get(idx)
                    .copied()
                    .unwrap_or_else(|| self.readings.last().copied().unwrap_or(0))
            }
        }

        // 16 documents in descending rank order:
        //   ranks 0..4   (passages 1..=4):   20 words (long, highest rank)
        //   ranks 4..8   (passages 5..=8):   10 words (medium)
        //   ranks 8..12  (passages 9..=12):   3 words (short)
        //   ranks 12..16 (passages 13..=16):  1 word  (shortest, lowest rank)
        let word_counts = [20, 20, 20, 20, 10, 10, 10, 10, 3, 3, 3, 3, 1, 1, 1, 1usize];
        let mut documents: Vec<DocumentGroup> = Vec::new();
        let mut texts: BTreeMap<UnitRef, &'static str> = BTreeMap::new();
        for (rank, &words) in word_counts.iter().enumerate() {
            let doc = format!("doc-{rank:02}");
            let passage = rank as i64 + 1;
            let text: &'static str = Box::leak(vec!["w"; words].join(" ").into_boxed_str());
            texts.insert(unit(passage), text);
            let score = 1.0 / (passage as f64 + 1.0);
            documents.push(document(&doc, score, vec![candidate(passage, &doc, score)]));
        }

        let config = RerankConfig {
            documents: 16,
            passages_per_document: 1,
            max_pairs: 16,
            micro_batch: 4,
            token_budget: 64,
            latency_budget_ms: Some(120),
            ..enabled_config()
        };
        let reranker = FakeReranker::new(Behaviour::Scores);
        let cache = RerankCache::new(64);
        // Batch costs: batch 0 (short) = 10ms, batch 1 (medium) = 20ms,
        // batch 2 (long) = 60ms -> total 90ms over 12 pairs = 7.5 ms/pair
        // (not the last batch's 60/4 = 15.0 ms/pair).
        let clock = ScriptedClock::new(&[0, 0, 0, 0, 10, 10, 10, 30, 30, 30, 90, 90]);
        let reported: Mutex<Vec<f64>> = Mutex::new(Vec::new());
        let sink = |sample: f64| {
            reported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(sample);
        };
        let mut req = request(&config, &documents, &texts);
        req.per_pair_ms = Some(10.0);
        req.cost_sink = Some(&sink);

        let report = run(&req, Some(&reranker), None, &cache, &clock).expect("not cancelled");
        assert!(report.applied);
        assert_eq!(
            report.outcome,
            RerankOutcome::Applied {
                pairs: 12,
                reduced_by_budget: 4,
                degraded: None,
            }
        );
        // Top 12 ranked passages (including long ranks 0..4) were scored;
        // shortest low-rank passages 13..=16 were dropped by rank-priority cutoff.
        for passage in 1..=12 {
            assert!(
                report.scores.contains_key(&unit(passage)),
                "top-ranked passage {passage} must be preserved"
            );
        }
        for passage in 13..=16 {
            assert!(
                !report.scores.contains_key(&unit(passage)),
                "low-ranked passage {passage} must be cut off"
            );
        }
        // Kept 12 pairs were still length-sorted before micro-batching.
        let batch_lengths: Vec<usize> = reranker
            .text_batches()
            .iter()
            .flatten()
            .map(|text| length::tokens(text))
            .collect();
        assert!(
            batch_lengths.windows(2).all(|pair| pair[0] <= pair[1]),
            "kept pairs remain length-sorted: {batch_lengths:?}"
        );
        let samples = reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(samples.len(), 1);
        assert!(
            (samples[0] - 7.5).abs() < 1e-9,
            "expected mean 7.5 ms/pair, got {}",
            samples[0]
        );

        // Overrun reporting: when a batch exceeds remaining S6 headroom,
        // `cost_sink` is still called so an optimistic EWMA is corrected.
        let overrun_config = RerankConfig {
            latency_budget_ms: Some(50),
            ..config
        };
        let overrun_clock = ScriptedClock::new(&[0, 0, 0, 0, 100, 100]);
        let overrun_reported: Mutex<Vec<f64>> = Mutex::new(Vec::new());
        let overrun_sink = |sample: f64| {
            overrun_reported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(sample);
        };
        let mut overrun_req = request(&overrun_config, &documents, &texts);
        overrun_req.per_pair_ms = Some(1.0);
        overrun_req.cost_sink = Some(&overrun_sink);
        let overrun = run(
            &overrun_req,
            Some(&FakeReranker::new(Behaviour::Scores)),
            None,
            &RerankCache::new(64),
            &overrun_clock,
        )
        .expect("not cancelled");
        assert!(!overrun.applied);
        assert_eq!(
            overrun.outcome,
            RerankOutcome::Applied {
                pairs: 0,
                reduced_by_budget: 0,
                degraded: Some(DegradeReason::RerankerBudget),
            }
        );
        let overrun_samples = overrun_reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(overrun_samples.len(), 1);
        assert!(
            (overrun_samples[0] - 25.0).abs() < 1e-9,
            "expected overrun mean 25.0 ms/pair, got {}",
            overrun_samples[0]
        );
    }
}
