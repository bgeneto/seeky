//! Pipeline output types: the v1.1 result, the internal ranking view, and the
//! evaluation diagnostics projection (SPEC-0010 §4.3).

use crate::RankingError;
use crate::document::{DocumentGroup, DocumentLayerReport, DuplicateCluster, LengthBiasReport};
use crate::snippet::{self, ExtractOptions, PassageInput, SnippetClock, SnippetReport};
use seeky_core::{
    CancelToken, ChunkContext, DedupeReport, DegradeReason, DepthReport, DocId, DocumentSignals,
    FilterReport, HitUnit, Locator, PassageId, PassageSpan, QueryAnalysis, QueryWords, RankedHit,
    RankingCandidateDepths, RankingDiagnostics, RankingEvent, RerankOutcome, RetrieverRank,
    ScoreDiagnostics, SearchHit, SnippetConfig, SnippetError, SnippetQuery, SnippetScorer,
    StageTiming, UnitRef,
};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// v1.1 pipeline output: hits plus depth and filter diagnostics.
#[derive(Clone, Debug)]
pub struct SearchResult {
    /// Ranked hits.
    pub hits: Vec<SearchHit>,
    /// Depth diagnostics.
    pub depth: DepthReport,
    /// Filter diagnostics when a filter was requested.
    pub filter: Option<FilterReport>,
    /// Stage timings in canonical order; empty unless telemetry was requested.
    pub stages: Vec<StageTiming>,
}

/// Which retrievers surfaced a returned unit, for the `matched` tags.
pub struct HitSources<'a> {
    /// Lexical units.
    pub lexical: &'a [UnitRef],
    /// Dense units.
    pub dense: &'a [UnitRef],
    /// Filename units.
    pub filename: &'a [UnitRef],
}

/// The internal view of one ranking pass (SPEC-0010 §4.3).
///
/// Unlike [`RankingDiagnostics`] it also carries the analyzed query and the
/// document-layer groups; [`RankingOutcome::diagnostics`] drops everything
/// R55/R58 forbids.
#[derive(Clone, Debug)]
pub struct RankingOutcome {
    /// Final hits in the total order of SPEC-0002-R18.
    pub hits: Vec<SearchHit>,
    /// Depth diagnostics.
    pub depth: DepthReport,
    /// Filter diagnostics when a filter was requested.
    pub filter: Option<FilterReport>,
    /// v1.1 stage timings in canonical order; empty unless telemetry was asked.
    pub stages: Vec<StageTiming>,
    /// Typed stage events and fail-open signals of this pass (R5, R48, R55).
    pub events: Vec<RankingEvent>,
    /// Analyzed query.
    pub analysis: QueryAnalysis,
    /// Document-layer groups.
    pub documents: Vec<DocumentGroup>,
    /// What the document layer did; `None` when the layer is disabled (WP-4.4).
    pub document: Option<DocumentLayerReport>,
    /// Dedupe counters when the stage ran.
    pub dedupe: Option<DedupeReport>,
    /// Canonical results with the alternates they hide (R33); empty when the
    /// document layer or dedupe is disabled.
    pub duplicates: Vec<DuplicateCluster>,
    /// Per-bucket length-bias profile of the ordered document list (R38;
    /// WP-4.6); `None` when the document layer is disabled.
    pub length: Option<LengthBiasReport>,
    /// Reranked emission outcome.
    pub rerank: RerankOutcome,
    /// Counts of the snippet pass; `None` when no snippet was computed (WP-4.10).
    pub snippets: Option<SnippetReport>,
    /// Ranked units in R8 order.
    pub ranked_hits: Vec<RankedHit>,
    /// Missing results versus the requested depth, when the list is short.
    pub shortfall: Option<usize>,
    /// Effective candidate depths of the pass; a zero entry is a disabled
    /// retriever (R3).
    pub candidate_depths: RankingCandidateDepths,
    /// Shape version of the configuration the pass used.
    pub config_version: u32,
    /// Canonical hash of the configuration the pass used.
    pub config_hash: String,
    /// The values of the score of each list that it ordered (R92).
    pub score: Vec<ScoreDiagnostics>,
}

impl RankingOutcome {
    /// The v1.1 result without the ranking diagnostics.
    #[must_use]
    pub fn into_result(self) -> SearchResult {
        SearchResult {
            hits: self.hits,
            depth: self.depth,
            filter: self.filter,
            stages: self.stages,
        }
    }

    /// The evaluation diagnostics of §4.3, with no content, title, name, or
    /// path (R55, R58).
    #[must_use]
    pub fn diagnostics(&self) -> RankingDiagnostics {
        RankingDiagnostics {
            config_version: self.config_version,
            config_hash: self.config_hash.clone(),
            query_class: self.analysis.class,
            stage_budget: self.analysis.stage_budget,
            stages: self
                .events
                .iter()
                .filter_map(|event| match event {
                    RankingEvent::Stage(stage) => Some(*stage),
                    RankingEvent::Degraded { .. } => None,
                })
                .collect(),
            signals: self
                .documents
                .iter()
                .map(|document| (document.doc_id.clone(), document.signals))
                .collect::<Vec<(DocId, DocumentSignals)>>(),
            query_rules: self.analysis.rules.clone(),
            query_emphasis: crate::query::route(self.analysis.class, &self.analysis.rules).emphasis,
            dedupe: self.dedupe,
            rerank: self.rerank,
            shortfall: self.shortfall,
            hits: self.ranked_hits.clone(),
            score: self.score.clone(),
        }
    }
}

/// A snippet an earlier emission of the same pass already extracted (S3.4).
///
/// The `Reranked` emission reorders the passages the `Refined` emission
/// already dressed, so reusing the earlier result skips a second extraction of
/// the same text. The entry carries the passage text it was extracted from, so
/// the reuse is only taken for a hit that really is that passage's text.
#[derive(Clone, Debug, PartialEq)]
pub struct ReusedSnippet {
    /// The passage text the snippet was extracted from.
    pub text: String,
    /// The snippet's text, which is the v1 `SearchHit.snippet` (R31).
    pub snippet_text: String,
    /// The structured snippet, projected by SPEC-0002 v2.
    pub detail: Option<seeky_core::Snippet>,
}

/// Snippet inputs of one hit list (SPEC-0011-R30).
pub struct SnippetPass<'a> {
    /// Whether snippets are computed at all (`snippets.enabled`).
    pub enabled: bool,
    /// Validated snippet configuration.
    pub config: &'a SnippetConfig,
    /// The words of the query as the full text searched them (R9).
    pub words: &'a QueryWords,
    /// The quoted phrases of the analysis.
    pub phrases: &'a [String],
    /// Provisioned scorer; `None` keeps the heuristic baseline (R23).
    pub scorer: Option<&'a dyn SnippetScorer>,
    /// Time source of the per-result budget (R26).
    pub clock: &'a dyn SnippetClock,
    /// Cancellation token polled between results (R17).
    pub cancel: Option<&'a CancelToken>,
    /// Remaining S3 headroom in milliseconds, if the caller tracks it (§5.4).
    pub headroom_ms: Option<u64>,
    /// Snippets an earlier emission of this pass already extracted (S3.4).
    ///
    /// Keyed by unit. A hit whose unit and text match an entry keeps
    /// that snippet instead of being extracted again; the report describes the
    /// extraction this call performed, so a fully reused list reports none.
    pub reuse: Option<&'a HashMap<UnitRef, ReusedSnippet>>,
    /// The passages that results show in place of their own (SPEC-0002-R79).
    /// Only what a result shows changes: its place in the list and its matched
    /// channels stay those of its unit.
    pub shown: Option<&'a HashMap<UnitRef, ChunkContext>>,
}

/// The passage that the result of `context` shows.
fn shown_passage<'a>(
    shown: Option<&'a HashMap<UnitRef, ChunkContext>>,
    context: &'a ChunkContext,
) -> &'a ChunkContext {
    shown
        .and_then(|shown| shown.get(&context.unit))
        .unwrap_or(context)
}

/// Hits plus what the snippet pass did (WP-4.10).
#[derive(Debug)]
pub struct BuiltHits {
    /// v1 hits in their frozen order; `snippet` is the bare slice (R5, R31).
    pub hits: Vec<SearchHit>,
    /// The unit of each hit, aligned 1:1. A hit carries only its number, which
    /// does not say what kind of unit it is, and which is that of another
    /// passage of the file where [`SnippetPass::shown`] has one.
    pub units: Vec<UnitRef>,
    /// The score of each hit as computed, before it is rounded, aligned 1:1.
    pub scores: Vec<f64>,
    /// The structured snippet of each hit, aligned 1:1; `None` without a
    /// snippet. SPEC-0002 v2 projects these without duplicating the text.
    pub snippets: Vec<Option<seeky_core::Snippet>>,
    /// Counts of the pass; `None` when snippets were disabled.
    pub report: Option<SnippetReport>,
    /// Distinct scorer fallbacks, for the pipeline's `Degraded` events (R26).
    pub degraded: Vec<DegradeReason>,
}

/// The v1 score scale over one emission's list (SPEC-0002 §10.5.5).
///
/// A list of positive scores is divided by its maximum, as v1 always did. A
/// list holding a zero or negative score (a cross-encoder logit, a calibrated
/// document score) is min-max normalized instead: dividing by a non-positive
/// maximum (clamped to `1e-12`) turned a lone `-6.27` logit into
/// `-6.27e12`. Both maps are monotone, put the best hit at `1.0`, and keep
/// every score in `[0, 1]`; an all-equal list maps to `1.0`. A non-finite
/// input stays non-finite so the caller still rejects it (SPEC-0010-R56).
enum ScoreScale {
    DivideByMax(f64),
    MinMax { min: f64, range: f64 },
}

impl ScoreScale {
    fn over(scores: impl Iterator<Item = f64> + Clone) -> Self {
        let max = scores.clone().fold(f64::NEG_INFINITY, f64::max);
        let min = scores.fold(f64::INFINITY, f64::min);
        if min > 0.0 {
            Self::DivideByMax(max)
        } else {
            Self::MinMax {
                min,
                range: max - min,
            }
        }
    }

    fn apply(&self, score: f64) -> f64 {
        match *self {
            Self::DivideByMax(max) => score / max,
            Self::MinMax { min, range } if range > 0.0 => (score - min) / range,
            // All equal: every hit is the best one; a non-finite one stays so.
            Self::MinMax { .. } if score.is_finite() => 1.0,
            Self::MinMax { .. } => score,
        }
    }
}

/// The order of the results (SPEC-0002-R18): the score as computed, then
/// document ID, chunk start, chunk end, and unit.
pub(crate) fn shown_order(left: (&ChunkContext, f64), right: (&ChunkContext, f64)) -> Ordering {
    right
        .1
        .partial_cmp(&left.1)
        .unwrap_or(Ordering::Equal)
        .then_with(|| left.0.doc_id.cmp(&right.0.doc_id))
        .then_with(|| left.0.start.cmp(&right.0.start))
        .then_with(|| left.0.end.cmp(&right.0.end))
        .then_with(|| left.0.unit.cmp(&right.0.unit))
}

/// Build the v1 hit list from hydrated candidates.
///
/// The v1 `SearchHit.snippet` is exactly the snippet's `text` (R31) — the bare
/// slice, with no injected ellipsis (R5). Hydration returns passages, not whole
/// documents (SPEC-0011 §7 Q3), so the snippet engine sees the passage text as
/// its canonical text and the passage span as the whole text; the hit's
/// character offsets stay the passage's own (SPEC-0002 v1 is unchanged).
///
/// A file without text has no snippet. `held` names the files that stand at a
/// place of their own among reranked documents, with that place (SPEC-0010-R49):
/// they are not ordered by their score, and each takes the score of the nearest
/// document before it, else of the first one after it.
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] when a fused or normalized score is not
/// finite (R39, R56), and [`RankingError::Cancelled`] when the snippet pass is
/// cancelled (R17).
pub fn build_hits(
    top: Vec<(ChunkContext, f64)>,
    query: &str,
    sources: &HitSources<'_>,
    snippets: &SnippetPass<'_>,
    held: &[(UnitRef, usize)],
) -> Result<BuiltHits, RankingError> {
    built(top, query, sources, snippets, Order::ByScore(held))
}

/// [`build_hits`] for results that are in their order already, as the score of
/// SPEC-0010-R85 leaves them: nothing sorts them again.
pub(crate) fn build_hits_in_order(
    top: Vec<(ChunkContext, f64)>,
    query: &str,
    sources: &HitSources<'_>,
    snippets: &SnippetPass<'_>,
) -> Result<BuiltHits, RankingError> {
    built(top, query, sources, snippets, Order::AsGiven)
}

/// Where each result of a list stands.
#[derive(Clone, Copy)]
enum Order<'a> {
    /// By score; a held file at the place that it has.
    ByScore(&'a [(UnitRef, usize)]),
    AsGiven,
}

fn built(
    top: Vec<(ChunkContext, f64)>,
    query: &str,
    sources: &HitSources<'_>,
    snippets: &SnippetPass<'_>,
    order: Order<'_>,
) -> Result<BuiltHits, RankingError> {
    let held = match order {
        Order::ByScore(held) => held,
        Order::AsGiven => &[],
    };
    let lexical: HashSet<UnitRef> = sources.lexical.iter().copied().collect();
    let dense: HashSet<UnitRef> = sources.dense.iter().copied().collect();
    let filename: HashSet<UnitRef> = sources.filename.iter().copied().collect();
    let _span = tracing::info_span!("search.snippets", results = top.len()).entered();

    // Snippets first, in result order, so the later sort cannot mis-associate
    // them (R15): one bounded batch per hit list.
    let (texts, details, report, degraded) = if snippets.enabled {
        // S3.4: a hit an earlier emission of this pass already dressed keeps
        // that snippet, provided the passage text is the same one it was
        // extracted from. Only the rest reaches the extractor, so the `Reranked`
        // update of a two-tier pass does not decompress and score the same
        // passages a second time.
        let passages = top
            .iter()
            .filter(|(context, _)| context.unit.file().is_none())
            .count();
        let budget = passages
            .min(snippets.config.max_results)
            .min(snippets.config.max_results_cap);
        let mut dressed = 0;
        let mut reused: Vec<Option<&ReusedSnippet>> = Vec::with_capacity(top.len());
        let mut items: Vec<PassageInput<'_>> = Vec::with_capacity(budget);
        let mut fresh: Vec<usize> = Vec::with_capacity(budget);
        for (rank, (context, _)) in top.iter().enumerate() {
            // R17: before each result, also one whose snippet is taken over.
            if snippets.cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(RankingError::Cancelled);
            }
            // A file without text has nothing to quote, and takes no place in
            // the budget.
            if context.unit.file().is_some() || dressed == budget {
                reused.push(None);
                continue;
            }
            dressed += 1;
            let passage = shown_passage(snippets.shown, context);
            let earlier = snippets
                .reuse
                .and_then(|map| map.get(&context.unit))
                .filter(|earlier| earlier.text == passage.text);
            if earlier.is_none() {
                fresh.push(rank);
                items.push(PassageInput {
                    document_text: passage.text.as_str(),
                    passage: PassageSpan {
                        start_char: 0,
                        end_char: char_count(&passage.text),
                        locator: passage_locator(passage),
                    },
                    passage_rank: rank,
                });
            }
            reused.push(earlier);
        }
        let options = ExtractOptions {
            config: snippets.config,
            scorer: snippets.scorer,
            clock: snippets.clock,
            headroom_ms: snippets.headroom_ms,
            cancel: snippets.cancel,
        };
        let query = SnippetQuery {
            text: query,
            words: snippets.words,
            phrases: snippets.phrases,
        };
        let mut batch = snippet::extract_many(query, &items, items.len(), &options).map_err(
            |error| match error {
                SnippetError::Cancelled => RankingError::Cancelled,
                other => RankingError::Snippet(other),
            },
        )?;
        batch.report.beyond_cap = passages.saturating_sub(budget);
        let mut texts: Vec<String> = vec![String::new(); top.len()];
        let mut details: Vec<Option<seeky_core::Snippet>> = vec![None; top.len()];
        for (index, earlier) in reused.iter().enumerate() {
            if let Some(earlier) = earlier {
                texts[index] = earlier.snippet_text.clone();
                details[index] = earlier.detail.clone();
            }
        }
        for (slot, index) in fresh.into_iter().enumerate() {
            if let Some(snippet) = batch.snippets.get(slot).cloned().flatten() {
                texts[index] = snippet.text.clone();
                details[index] = Some(snippet);
            }
        }
        (texts, details, Some(batch.report), batch.degraded)
    } else {
        (
            vec![String::new(); top.len()],
            vec![None; top.len()],
            None,
            Vec::new(),
        )
    };

    let place_of = |unit: UnitRef| {
        held.iter()
            .find(|(held, _)| *held == unit)
            .map(|(_, place)| *place)
    };
    // A file at a place of its own does not stretch the scale of the others.
    let ordered_scores = top
        .iter()
        .filter(|(context, _)| place_of(context.unit).is_none())
        .map(|(_, score)| *score);
    let scale = if ordered_scores.clone().next().is_some() {
        ScoreScale::over(ordered_scores)
    } else {
        ScoreScale::over(top.iter().map(|(_, score)| *score))
    };

    // The structured snippets and the units move with their hits, so
    // `hit_index` stays exact (SPEC-0002-R39).
    let mut rows: Vec<(ChunkContext, f64, String, Option<seeky_core::Snippet>)> = top
        .into_iter()
        .zip(texts)
        .zip(details)
        .map(|(((context, score), text), detail)| (context, score, text, detail))
        .collect();
    // The score as computed orders the list, once: it is rounded afterwards.
    if let Order::ByScore(_) = order {
        rows.sort_by(|left, right| shown_order((&left.0, left.1), (&right.0, right.1)));
    }
    let (mut placed, mut rows): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|row| place_of(row.0.unit).is_some());
    placed.sort_by_key(|row| place_of(row.0.unit));
    for row in placed {
        let place = place_of(row.0.unit).unwrap_or(usize::MAX).min(rows.len());
        rows.insert(place, row);
    }

    let mut scores: Vec<f64> = rows.iter().map(|row| scale.apply(row.1)).collect();
    let is_document: Vec<bool> = rows
        .iter()
        .map(|row| place_of(row.0.unit).is_none())
        .collect();
    let mut nearest = scores
        .iter()
        .zip(&is_document)
        .find(|(_, document)| **document)
        .map(|(score, _)| *score);
    for (score, document) in scores.iter_mut().zip(&is_document) {
        if *document {
            nearest = Some(*score);
        } else if let Some(nearest) = nearest {
            *score = nearest;
        }
    }

    let shown = snippets.shown;
    let mut hits: Vec<SearchHit> = Vec::with_capacity(rows.len());
    let mut units = Vec::with_capacity(rows.len());
    let mut snippets = Vec::with_capacity(rows.len());
    for ((context, _, text, detail), computed) in rows.into_iter().zip(&scores) {
        let mut matched = Vec::new();
        if lexical.contains(&context.unit) {
            matched.push("bm25".to_string());
        }
        if dense.contains(&context.unit) {
            matched.push("semantic".to_string());
        }
        if filename.contains(&context.unit) {
            matched.push("filename".to_string());
        }
        let score = (computed * 1000.0).round() / 1000.0;
        if !score.is_finite() {
            return Err(RankingError::NonFiniteScore { retriever: "fuse" });
        }
        let file = context.unit.file().is_some();
        let unit = context.unit;
        let passage = shown_passage(shown, &context);
        let (chunk_id, page, start, end) = (
            if file { 0 } else { passage.unit.id() },
            passage.page,
            passage.start,
            passage.end,
        );
        hits.push(SearchHit {
            chunk_id,
            doc_id: context.doc_id,
            title: context.title,
            path: context.path,
            ext: context.ext,
            snippet: text,
            score,
            page,
            start,
            end,
            partial: context.partial,
            partial_reason: context.partial_reason,
            matched,
            unit: file.then_some(HitUnit::File),
            no_text: None,
            copies: None,
        });
        snippets.push(detail);
        units.push(unit);
    }
    Ok(BuiltHits {
        hits,
        units,
        scores,
        snippets,
        report,
        degraded,
    })
}

/// Character count of one passage text, for the whole-passage span.
fn char_count(text: &str) -> u32 {
    u32::try_from(text.chars().count()).unwrap_or(u32::MAX)
}

/// The passage's locator, unchanged when the index recorded one (R21).
///
/// Hydration gives the SPEC-0006 locator and, for older rows, only the page
/// number. A text passage with neither carries the neutral first-line locator;
/// a locator is never derived from the passage's offsets (R21).
fn passage_locator(context: &ChunkContext) -> Locator {
    context.locator.unwrap_or_else(|| {
        context
            .page
            .map_or(Locator::Line { line: 1 }, |page| Locator::Page { page })
    })
}

/// The ranked view of hits whose order is the order of the list, as the score
/// of SPEC-0010-R85 leaves them.
pub(crate) fn ranked_hits_in_order(
    hits: &[SearchHit],
    units: &[UnitRef],
    ranks: &std::collections::HashMap<UnitRef, Vec<RetrieverRank>>,
) -> Vec<RankedHit> {
    hits.iter()
        .zip(units)
        .map(|(hit, unit)| RankedHit {
            doc_id: hit.doc_id.clone(),
            passage_id: PassageId(hit.chunk_id),
            score: hit.score as f32,
            ranks: ranks.get(unit).cloned().unwrap_or_default(),
        })
        .collect()
}

/// Build the R8-ranked view of the returned hits.
///
/// The hits are in their order already, so the view keeps it. Only the passages
/// of one document whose scores are equal as computed order by their ID here
/// (SPEC-0010-R8); the hits order those by their offsets (SPEC-0002-R18).
/// `scores` are the scores as computed, aligned with `hits`. The passage of a
/// file without text is 0.
#[must_use]
pub fn ranked_hits(
    hits: &[SearchHit],
    units: &[UnitRef],
    scores: &[f64],
    ranks: &std::collections::HashMap<UnitRef, Vec<RetrieverRank>>,
) -> Vec<RankedHit> {
    let mut ranked: Vec<(f64, RankedHit)> = scores
        .iter()
        .copied()
        .zip(ranked_hits_in_order(hits, units, ranks))
        .collect();
    for tied in ranked.chunk_by_mut(|left, right| {
        left.0.total_cmp(&right.0).is_eq() && left.1.doc_id == right.1.doc_id
    }) {
        tied.sort_by_key(|(_, hit)| hit.passage_id);
    }
    ranked.into_iter().map(|(_, hit)| hit).collect()
}

/// Unit tests of the v1 hit assembly and the snippet wiring.
#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{Concept, ConceptKind, Modality, WordStart};

    /// Snippet inputs a test can own: config, keys, and a clock in one place.
    struct Pass {
        config: SnippetConfig,
        words: QueryWords,
        clock: crate::snippet::SnippetPassClock,
    }

    impl Pass {
        fn new(enabled: bool, keys: &[&str]) -> Self {
            Self {
                config: SnippetConfig {
                    enabled,
                    ..SnippetConfig::default()
                },
                words: words(keys),
                clock: crate::snippet::SnippetPassClock::default(),
            }
        }

        fn pass(&self) -> SnippetPass<'_> {
            SnippetPass {
                enabled: self.config.enabled,
                config: &self.config,
                words: &self.words,
                phrases: &[],
                scorer: None,
                clock: &self.clock,
                cancel: None,
                headroom_ms: None,
                reuse: None,
                shown: None,
            }
        }
    }

    /// One concept with one form for each word.
    fn words(forms: &[&str]) -> QueryWords {
        let concepts: Vec<Concept> = forms
            .iter()
            .map(|form| Concept {
                word: (*form).to_string(),
                forms: vec![(*form).to_string()],
                kind: ConceptKind::Word,
                start: WordStart::Never,
            })
            .collect();
        QueryWords::new(&concepts, &[])
    }

    fn context(chunk_id: i64, doc: &str, start: i64) -> ChunkContext {
        ChunkContext {
            unit: UnitRef::Passage(PassageId(chunk_id)),
            doc_id: doc.to_string(),
            title: doc.to_string(),
            path: format!("C:/corpus/{doc}.txt"),
            ext: "txt".to_string(),
            text: "chunk text".to_string(),
            page: None,
            start,
            end: start + 10,
            size: 100,
            modified_ns: 1_000,
            modality: Modality::Text,
            partial: false,
            partial_reason: None,
            locator: None,
            doc_context: None,
        }
    }

    fn sources<'a>() -> HitSources<'a> {
        HitSources {
            lexical: &[],
            dense: &[],
            filename: &[],
        }
    }

    /// SPEC-0002-R80: the cost of the snippets of a first list.
    /// `cargo test -p seeky-search --release --lib first_list_snippet -- --ignored --nocapture`
    #[test]
    #[ignore = "release microbenchmark; run explicitly with --release --ignored"]
    #[allow(clippy::print_stdout)]
    fn first_list_snippet_microbenchmark() {
        const RUNS: usize = 400;
        const PASSAGE_CHARS: usize = 1_800;
        let sentences = [
            "A renovação do contrato de aluguel foi aprovada pelo conselho em março. ",
            "O relatório descreve as despesas, os prazos e as equipas envolvidas no projeto. ",
            "Os orçamentos anuais seguem o plano aprovado na reunião anterior. ",
            "The committee reviewed the schedule and asked for a second estimate. ",
        ];
        let query = "renovação contrato aluguel orçamento";
        let analysis = crate::query::analyze(
            query,
            &seeky_core::QueryConfig::default(),
            &crate::query::QueryEnvironment::default(),
        );
        let mut pass = Pass::new(true, &[]);
        pass.words = QueryWords::new(&analysis.concepts, &[]);
        for hits in [10, 20, 50] {
            let top: Vec<(ChunkContext, f64)> = (0..hits)
                .map(|hit| {
                    let mut chunk = context(hit as i64 + 1, &format!("doc-{hit:02}"), 0);
                    chunk.text = sentences
                        .iter()
                        .cycle()
                        .skip(hit)
                        .flat_map(|sentence| sentence.chars())
                        .take(PASSAGE_CHARS)
                        .collect();
                    (chunk, 1.0 / (hit as f64 + 1.0))
                })
                .collect();
            let mut millis: Vec<f64> = (0..RUNS)
                .map(|_| {
                    let top = top.clone();
                    let started = std::time::Instant::now();
                    let built =
                        build_hits(top, query, &sources(), &pass.pass(), &[]).expect("hits");
                    let elapsed = started.elapsed().as_secs_f64() * 1e3;
                    assert_eq!(built.report.expect("report").computed, hits);
                    elapsed
                })
                .collect();
            millis.sort_by(f64::total_cmp);
            println!(
                "first list snippets, {hits} hits: p50 {:.2} ms, p95 {:.2} ms",
                millis[RUNS / 2],
                millis[RUNS * 95 / 100]
            );
        }
    }

    #[test]
    fn hit_order_keeps_the_frozen_spec0002_order() {
        // SPEC-0002-R18: score, document ID, start, end, chunk ID.
        let pass = Pass::new(true, &["same"]);
        let built = build_hits(
            vec![
                (context(6, "c", 0), 0.5),
                (context(5, "c", 5), 0.5),
                (context(2, "a", 0), 0.5),
            ],
            "same",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        let order: Vec<(&str, i64)> = built
            .hits
            .iter()
            .map(|hit| (hit.doc_id.as_str(), hit.start))
            .collect();
        assert_eq!(order, vec![("a", 0), ("c", 0), ("c", 5)]);
        assert_eq!(built.hits[0].score, 1.0);
        assert_eq!(built.report.expect("report").computed, 3);
    }

    #[test]
    fn rounding_a_score_moves_no_result() {
        // SPEC-0010-R8, SPEC-0002-R18: both show the score 1.0, and the one
        // with the higher score stays first.
        let pass = Pass::new(false, &[]);
        let built = build_hits(
            vec![(context(2, "a", 0), 0.9999), (context(1, "b", 0), 1.0)],
            "same",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        let order: Vec<(&str, f64)> = built
            .hits
            .iter()
            .map(|hit| (hit.doc_id.as_str(), hit.score))
            .collect();
        assert_eq!(order, vec![("b", 1.0), ("a", 1.0)]);
        let ranked = ranked_hits(
            &built.hits,
            &built.units,
            &built.scores,
            &std::collections::HashMap::new(),
        );
        assert_eq!(
            ranked
                .iter()
                .map(|hit| hit.doc_id.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "a"]
        );
    }

    #[test]
    fn partial_hit_carries_the_typed_reason() {
        // ADR-0058 decision 9: a result-level flag carries both the partial
        // state and the typed reason; a complete hit still omits both keys.
        let mut chunk = context(1, "a", 0);
        chunk.partial = true;
        chunk.partial_reason = Some(seeky_core::PartialReason::CharBudget);
        let pass = Pass::new(false, &[]);
        let built =
            build_hits(vec![(chunk, 1.0)], "chunk", &sources(), &pass.pass(), &[]).expect("hits");
        let hit = &built.hits[0];
        assert!(hit.partial);
        assert_eq!(
            hit.partial_reason,
            Some(seeky_core::PartialReason::CharBudget)
        );

        let complete = context(2, "b", 0);
        let built = build_hits(
            vec![(complete, 1.0)],
            "chunk",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        assert!(!built.hits[0].partial);
        assert_eq!(built.hits[0].partial_reason, None);
    }

    #[test]
    fn search_hit_snippet_is_the_snippet_text() {
        // SPEC-0011-R31: the v1 string is exactly the snippet's `text`; the
        // structured fields stay out of v1.
        let mut chunk = context(1, "a", 0);
        chunk.text = "A renovação do orçamento anual foi aprovada.".to_string();
        let pass = Pass::new(true, &["renovacao"]);
        let built = build_hits(
            vec![(chunk.clone(), 1.0)],
            "renovação",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        let expected = crate::snippet::extract(
            &seeky_core::SnippetRequest {
                query: SnippetQuery {
                    text: "renovação",
                    words: &pass.words,
                    phrases: &[],
                },
                document_text: &chunk.text,
                passage: &PassageSpan {
                    start_char: 0,
                    end_char: chunk.text.chars().count() as u32,
                    locator: Locator::Line { line: 1 },
                },
                passage_rank: 0,
            },
            &ExtractOptions {
                config: &pass.config,
                scorer: None,
                clock: &pass.clock,
                headroom_ms: None,
                cancel: None,
            },
        )
        .expect("snippet")
        .snippet;
        assert_eq!(built.hits[0].snippet, expected.text);
        assert_eq!(built.hits[0].snippet, chunk.text);
    }

    #[test]
    fn v1_snippet_string_is_the_bare_slice() {
        // SPEC-0011-R5: no injected ellipsis, no marker, no collapsing.
        let mut chunk = context(1, "a", 0);
        chunk.text = format!("{}\n\ttail", "palavra ".repeat(60));
        let pass = Pass::new(true, &["palavra"]);
        let built = build_hits(
            vec![(chunk.clone(), 1.0)],
            "palavra",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        let snippet = &built.hits[0].snippet;
        assert!(!snippet.contains('…'), "injected marker: {snippet:?}");
        assert!(!snippet.starts_with('…'));
        assert!(chunk.text.contains(snippet.as_str()), "not a slice");
        assert!(!snippet.contains("\n\t"), "whitespace was reflowed");
    }

    #[test]
    fn disabled_snippets_produce_no_text() {
        // SPEC-0010-R2: the snippet switch is observable.
        let pass = Pass::new(false, &["chunk"]);
        let built = build_hits(
            vec![(context(1, "a", 0), 1.0)],
            "chunk",
            &HitSources {
                lexical: &[UnitRef::Passage(PassageId(1))],
                dense: &[],
                filename: &[],
            },
            &pass.pass(),
            &[],
        )
        .expect("hits");
        assert_eq!(built.hits[0].snippet, "");
        assert_eq!(built.hits[0].matched, vec!["bm25".to_string()]);
        assert!(built.report.is_none());
    }

    #[test]
    fn lone_negative_score_normalizes_to_one() {
        // Regression: a single hit with a negative cross-encoder logit was
        // divided by the 1e-12 clamp and shown as -6,270,081,996,917.73.
        let pass = Pass::new(false, &[]);
        let built = build_hits(
            vec![(context(1, "a", 0), -6.270_081_996_917_73)],
            "any",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        assert_eq!(built.hits[0].score, 1.0);
    }

    #[test]
    fn lists_with_non_positive_scores_stay_in_unit_range_and_order() {
        // Negative and mixed-sign lists: best is 1.0, worst 0.0, order kept.
        let pass = Pass::new(false, &[]);
        for scores in [[-2.0, -4.0, -10.0], [3.0, 0.0, -5.0], [1e-9, -1.0, -3.0]] {
            let built = build_hits(
                vec![
                    (context(1, "a", 0), scores[0]),
                    (context(2, "b", 0), scores[1]),
                    (context(3, "c", 0), scores[2]),
                ],
                "any",
                &sources(),
                &pass.pass(),
                &[],
            )
            .expect("hits");
            let ids: Vec<&str> = built.hits.iter().map(|hit| hit.doc_id.as_str()).collect();
            assert_eq!(ids, vec!["a", "b", "c"], "order for {scores:?}");
            assert_eq!(built.hits[0].score, 1.0, "best for {scores:?}");
            assert_eq!(built.hits[2].score, 0.0, "worst for {scores:?}");
            assert!(
                built
                    .hits
                    .iter()
                    .all(|hit| (0.0..=1.0).contains(&hit.score)),
                "range for {scores:?}"
            );
        }
    }

    #[test]
    fn positive_lists_keep_the_divide_by_max_scale() {
        // The v1 scale for positive scores is unchanged (SPEC-0002 §10.5.5).
        let pass = Pass::new(false, &[]);
        let built = build_hits(
            vec![(context(1, "a", 0), 4.0), (context(2, "b", 0), 1.0)],
            "any",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        assert_eq!(built.hits[0].score, 1.0);
        assert_eq!(built.hits[1].score, 0.25);
    }

    #[test]
    fn non_finite_fused_score_is_a_typed_error() {
        // SPEC-0010-R56.
        let pass = Pass::new(true, &["any"]);
        let error = build_hits(
            vec![(context(1, "a", 0), f64::NAN)],
            "any",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect_err("NaN must not become a hit");
        assert!(matches!(
            error,
            RankingError::NonFiniteScore { retriever: "fuse" }
        ));
    }

    #[test]
    fn ties_are_broken_by_stable_ids_in_the_ranked_view() {
        // SPEC-0010-R8: all scores equal, document then passage ascending.
        let pass = Pass::new(true, &["same"]);
        let built = build_hits(
            vec![
                (context(6, "c", 0), 1.0),
                (context(5, "c", 5), 1.0),
                (context(2, "a", 0), 1.0),
            ],
            "same",
            &sources(),
            &pass.pass(),
            &[],
        )
        .expect("hits");
        let ranked = ranked_hits(
            &built.hits,
            &built.units,
            &built.scores,
            &std::collections::HashMap::new(),
        );
        let order: Vec<(&str, i64)> = ranked
            .iter()
            .map(|hit| (hit.doc_id.as_str(), hit.passage_id.0))
            .collect();
        assert_eq!(order, vec![("a", 2), ("c", 5), ("c", 6)]);
    }

    #[test]
    fn passage_locator_is_the_recorded_one() {
        // SPEC-0011-R21: the hit's passage keeps its locator, page fallback
        // included, and never derives one from the offsets.
        let mut recorded = context(1, "a", 0);
        recorded.locator = Some(Locator::Page { page: 7 });
        assert_eq!(passage_locator(&recorded), Locator::Page { page: 7 });
        let mut page_only = context(2, "b", 40);
        page_only.page = Some(3);
        assert_eq!(passage_locator(&page_only), Locator::Page { page: 3 });
        let plain = context(3, "c", 80);
        assert_eq!(passage_locator(&plain), Locator::Line { line: 1 });
    }

    #[test]
    fn build_hits_snippet_reuse_never_exceeds_max_results_budget() {
        // A5 / SPEC-0002-R37: reusing earlier snippets within `0..max_results`
        // must never allow `extract_many` to dress hits at `rank >= max_results`.
        let mut pass = Pass::new(true, &["chunk"]);
        pass.config.max_results = 3;
        pass.config.max_results_cap = 10;

        let top: Vec<(ChunkContext, f64)> = (1..=5)
            .map(|id| (context(id, &format!("doc-{id}"), 0), (6 - id) as f64))
            .collect();

        let reused_detail = |text: &str| seeky_core::Snippet {
            start_utf8: 0,
            end_utf8: text.len() as u32,
            text: text.to_string(),
            highlights: Vec::new(),
            leading_truncated: false,
            trailing_truncated: false,
            locator: Locator::Line { line: 1 },
            strategy: seeky_core::SnippetStrategy::Heuristic,
        };
        let mut reuse = HashMap::new();
        reuse.insert(
            UnitRef::Passage(PassageId(1)),
            ReusedSnippet {
                text: top[0].0.text.clone(),
                snippet_text: "reused-1".to_string(),
                detail: Some(reused_detail("reused-1")),
            },
        );
        reuse.insert(
            UnitRef::Passage(PassageId(3)),
            ReusedSnippet {
                text: top[2].0.text.clone(),
                snippet_text: "reused-3".to_string(),
                detail: Some(reused_detail("reused-3")),
            },
        );

        let mut snippet_pass = pass.pass();
        snippet_pass.reuse = Some(&reuse);
        let built = build_hits(top, "chunk", &sources(), &snippet_pass, &[]).expect("hits");

        let non_empty = built
            .hits
            .iter()
            .filter(|hit| !hit.snippet.is_empty())
            .count();
        assert_eq!(non_empty, 3, "total non-empty snippets must match budget");
        let with_detail = built.snippets.iter().filter(|s| s.is_some()).count();
        assert_eq!(
            with_detail, 3,
            "total structured snippets must match budget"
        );
        assert_eq!(built.hits[0].snippet, "reused-1");
        assert!(!built.hits[1].snippet.is_empty());
        assert_eq!(built.hits[2].snippet, "reused-3");
        for rank in 3..5 {
            assert!(
                built.hits[rank].snippet.is_empty(),
                "hit at rank {rank} beyond max_results must have empty snippet"
            );
            assert!(
                built.snippets[rank].is_none(),
                "hit at rank {rank} beyond max_results must have detail == None"
            );
        }
        let report = built.report.expect("report");
        assert_eq!(report.computed, 1, "only the one non-reused in-budget hit");
        assert_eq!(report.beyond_cap, 2);
    }
}
