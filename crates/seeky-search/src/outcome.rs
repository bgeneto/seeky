//! Pipeline output types: the v1.1 result, the internal ranking view, and the
//! evaluation diagnostics projection (SPEC-0010 §4.3).

use crate::RankingError;
use crate::document::{DocumentGroup, DocumentLayerReport, DuplicateCluster};
use seeky_core::{
    ChunkContext, DedupeReport, DepthReport, DocId, DocumentSignals, FilterReport, PassageId,
    QueryAnalysis, RankedHit, RankingCandidateDepths, RankingDiagnostics, RankingEvent,
    RerankOutcome, RetrieverRank, SearchHit, StageTiming,
};
use std::collections::HashSet;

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

/// Which retrievers surfaced a returned passage, for the `matched` tags.
pub struct HitSources<'a> {
    /// Lexical passages.
    pub lexical: &'a [PassageId],
    /// Dense passages.
    pub dense: &'a [PassageId],
    /// Filename passages.
    pub filename: &'a [PassageId],
}

/// The internal view of one ranking pass (SPEC-0010 §4.3).
///
/// Unlike [`RankingDiagnostics`] it also carries the analyzed query and the
/// document-layer groups; [`RankingOutcome::diagnostics`] drops everything
/// R55/R58 forbids.
#[derive(Clone, Debug)]
pub struct RankingOutcome {
    /// Final hits in the frozen v1 order (SPEC-0002-R18).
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
    /// Reranked emission outcome.
    pub rerank: RerankOutcome,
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
        }
    }
}

/// Build the v1 hit list from hydrated candidates.
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] when a fused or normalized score is not
/// finite; a non-finite score is a backend contract violation, never a silent
/// reordering (R39, R56).
pub fn build_hits(
    top: Vec<(ChunkContext, f64)>,
    query: &str,
    sources: &HitSources<'_>,
    snippets_enabled: bool,
) -> Result<Vec<SearchHit>, RankingError> {
    let lexical: HashSet<i64> = sources.lexical.iter().map(|id| id.0).collect();
    let dense: HashSet<i64> = sources.dense.iter().map(|id| id.0).collect();
    let filename: HashSet<i64> = sources.filename.iter().map(|id| id.0).collect();
    let mut hits: Vec<SearchHit> = Vec::with_capacity(top.len());
    let _span = tracing::info_span!("search.snippets", results = top.len()).entered();
    let max_score = top
        .iter()
        .map(|(_, score)| *score)
        .fold(f64::MIN, f64::max)
        .max(1e-12);
    for (context, score) in top {
        let mut matched = Vec::new();
        if lexical.contains(&context.chunk_id) {
            matched.push("bm25".to_string());
        }
        if dense.contains(&context.chunk_id) {
            matched.push("semantic".to_string());
        }
        if filename.contains(&context.chunk_id) {
            matched.push("filename".to_string());
        }
        let score = (score / max_score * 1000.0).round() / 1000.0;
        if !score.is_finite() {
            return Err(RankingError::NonFiniteScore { retriever: "fuse" });
        }
        hits.push(SearchHit {
            chunk_id: context.chunk_id,
            doc_id: context.doc_id.clone(),
            title: context.title.clone(),
            path: context.path.clone(),
            ext: context.ext.clone(),
            snippet: if snippets_enabled {
                snippet(&context.text, query)
            } else {
                String::new()
            },
            score,
            page: context.page,
            start: context.start,
            end: context.end,
            matched,
        });
    }
    hits.sort_by(rank_hits);
    for hit in &hits {
        if !hit.score.is_finite() {
            return Err(RankingError::NonFiniteScore { retriever: "fuse" });
        }
    }
    Ok(hits)
}

/// Build the R8-ranked view of the returned hits.
///
/// Scores are equal to the v1 hits; ties order by document ID then passage ID
/// ascending, which the frozen SPEC-0002-R18 hit order cannot express because it
/// also carries character offsets (recorded in the decision log).
#[must_use]
pub fn ranked_hits(
    hits: &[SearchHit],
    ranks: &std::collections::HashMap<i64, Vec<RetrieverRank>>,
) -> Vec<RankedHit> {
    let mut ranked: Vec<RankedHit> = hits
        .iter()
        .map(|hit| RankedHit {
            doc_id: hit.doc_id.clone(),
            passage_id: PassageId(hit.chunk_id),
            score: hit.score as f32,
            ranks: ranks.get(&hit.chunk_id).cloned().unwrap_or_default(),
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.doc_id.cmp(&right.doc_id))
            .then_with(|| left.passage_id.cmp(&right.passage_id))
    });
    ranked
}

/// Deterministic total order over v1 response hits (SPEC-0002 R18).
fn rank_hits(left: &SearchHit, right: &SearchHit) -> std::cmp::Ordering {
    right
        .score
        .partial_cmp(&left.score)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| left.doc_id.cmp(&right.doc_id))
        .then_with(|| left.start.cmp(&right.start))
        .then_with(|| left.end.cmp(&right.end))
        .then_with(|| left.chunk_id.cmp(&right.chunk_id))
}

/// v1 snippet text: the whitespace-collapsed passage, windowed around the first
/// query term (SPEC-0011 owns the snippet engine).
fn snippet(text: &str, query: &str) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= 320 {
        return clean;
    }
    let lower = clean.to_lowercase();
    let needle = query
        .split_whitespace()
        .find(|term| term.len() >= 3)
        .map(str::to_lowercase);
    if let Some(needle) = needle
        && let Some(byte_pos) = lower.find(&needle)
    {
        let char_pos = lower[..byte_pos].chars().count();
        let start = char_pos.saturating_sub(80);
        let snippet: String = clean.chars().skip(start).take(320).collect();
        return format!("…{}…", snippet.trim());
    }
    format!("{}…", clean.chars().take(320).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::Modality;

    fn context(chunk_id: i64, doc: &str, start: i64) -> ChunkContext {
        ChunkContext {
            chunk_id,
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
            locator: None,
        }
    }

    #[test]
    fn hit_order_keeps_the_frozen_spec0002_order() {
        // SPEC-0002-R18: score, document ID, start, end, chunk ID.
        let hits = build_hits(
            vec![
                (context(6, "c", 0), 0.5),
                (context(5, "c", 5), 0.5),
                (context(2, "a", 0), 0.5),
            ],
            "same",
            &HitSources {
                lexical: &[],
                dense: &[],
                filename: &[],
            },
            true,
        )
        .expect("hits");
        let order: Vec<(&str, i64)> = hits
            .iter()
            .map(|hit| (hit.doc_id.as_str(), hit.start))
            .collect();
        assert_eq!(order, vec![("a", 0), ("c", 0), ("c", 5)]);
        assert_eq!(hits[0].score, 1.0);
    }

    #[test]
    fn disabled_snippets_produce_no_text() {
        // SPEC-0010-R2: the snippet switch is observable.
        let hits = build_hits(
            vec![(context(1, "a", 0), 1.0)],
            "chunk",
            &HitSources {
                lexical: &[PassageId(1)],
                dense: &[],
                filename: &[],
            },
            false,
        )
        .expect("hits");
        assert_eq!(hits[0].snippet, "");
        assert_eq!(hits[0].matched, vec!["bm25".to_string()]);
    }

    #[test]
    fn non_finite_fused_score_is_a_typed_error() {
        // SPEC-0010-R56.
        let error = build_hits(
            vec![(context(1, "a", 0), f64::NAN)],
            "any",
            &HitSources {
                lexical: &[],
                dense: &[],
                filename: &[],
            },
            true,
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
        let hits = build_hits(
            vec![
                (context(6, "c", 0), 1.0),
                (context(5, "c", 5), 1.0),
                (context(2, "a", 0), 1.0),
            ],
            "same",
            &HitSources {
                lexical: &[],
                dense: &[],
                filename: &[],
            },
            true,
        )
        .expect("hits");
        let ranked = ranked_hits(&hits, &std::collections::HashMap::new());
        let order: Vec<(&str, i64)> = ranked
            .iter()
            .map(|hit| (hit.doc_id.as_str(), hit.passage_id.0))
            .collect();
        assert_eq!(order, vec![("a", 2), ("c", 5), ("c", 6)]);
    }
}
