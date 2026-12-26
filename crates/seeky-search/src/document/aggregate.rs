//! Document aggregation and ordering (SPEC-0010 §5.4, R24–R27).
//!
//! After grouping and passage dedupe, one pass computes the named signals of
//! §5.4 over the capped candidate documents `D`, combines them with the weights
//! the config enables, and orders the documents by score with the R8 tie-break.
//!
//! The stage is a pure function of its explicit [`AggregateInput`]: it never
//! reads the clock, the index, or the query text beyond the folded content terms
//! the analyzer recorded (§5.7). Every signal is computed in the fixed field
//! order of [`DocumentSignal::ALL`]; min-max runs once per enabled signal over
//! `D`; a signal whose weight is zero is disabled, so neither its term nor its
//! min-max pass runs (R24, R26).
//!
//! `length_prior` is part of the aggregation contract but the `length` weight
//! ships at zero until the WP-4.6 report (R38), so the term is not computed
//! unless that weight is set.

use super::group::DocumentGroup;
use super::length::{self, LengthBiasReport};
use seeky_core::{
    DocumentConfig, DocumentSignals, DocumentWeights, LengthConfig, QueryWords, RankingTag,
    RetrieverKind, UnitRef,
};
use std::collections::{BTreeMap, HashSet};

/// One named document signal of §5.4.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum DocumentSignal {
    /// Best fused passage score of the document.
    PMax,
    /// Mean of the top `document.topk_k` fused passage scores.
    PTopk,
    /// Fraction of analyzed content terms the document covers.
    Coverage,
    /// Min-max normalized filename score of the ordinal-0 passage.
    Title,
    /// Distinct (retriever kind, channel) rankings that surfaced the document.
    Consensus,
    /// Length prior of the document's token count.
    LengthPrior,
}

impl DocumentSignal {
    /// Every signal, in the fixed reduction order of the weighted sum.
    pub const ALL: [Self; 6] = [
        Self::PMax,
        Self::PTopk,
        Self::Coverage,
        Self::Title,
        Self::Consensus,
        Self::LengthPrior,
    ];

    /// Stable label for the diagnostics and the ablation report.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PMax => "p_max",
            Self::PTopk => "p_topk",
            Self::Coverage => "coverage",
            Self::Title => "title",
            Self::Consensus => "consensus",
            Self::LengthPrior => "length_prior",
        }
    }

    /// The configured weight of this signal; zero disables it (R26).
    #[must_use]
    pub fn weight(self, weights: &DocumentWeights) -> f64 {
        match self {
            Self::PMax => weights.p_max,
            Self::PTopk => weights.p_topk,
            Self::Coverage => weights.coverage,
            Self::Title => weights.title,
            Self::Consensus => weights.consensus,
            Self::LengthPrior => weights.length,
        }
    }
}

/// The signals one configuration enables (weight greater than zero).
///
/// A disabled signal is neither computed nor reported with a value: its term is
/// removed from the document score and its diagnostics field stays zero, which
/// is how the ablation report lists it as `disabled` (R26).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SignalMask {
    enabled: [bool; 6],
}

impl SignalMask {
    /// Derive the mask from the configured weights (R24, R26).
    #[must_use]
    pub fn from_weights(weights: &DocumentWeights) -> Self {
        let mut enabled = [false; 6];
        for (slot, signal) in enabled.iter_mut().zip(DocumentSignal::ALL) {
            *slot = signal.weight(weights) > 0.0;
        }
        Self { enabled }
    }

    /// No signal enabled.
    pub(crate) const fn none() -> Self {
        Self {
            enabled: [false; 6],
        }
    }

    /// Every signal enabled.
    #[must_use]
    pub const fn every() -> Self {
        Self { enabled: [true; 6] }
    }

    /// Whether one signal is enabled.
    #[must_use]
    pub fn is_enabled(self, signal: DocumentSignal) -> bool {
        self.enabled[signal as usize]
    }

    /// Enabled signals in their fixed order.
    pub fn enabled(self) -> impl Iterator<Item = DocumentSignal> {
        DocumentSignal::ALL
            .into_iter()
            .filter(move |signal| self.is_enabled(*signal))
    }

    /// Enabled signal labels, in their fixed order.
    #[must_use]
    pub fn enabled_labels(self) -> Vec<&'static str> {
        self.enabled().map(DocumentSignal::label).collect()
    }

    /// Disabled signal labels, in their fixed order.
    #[must_use]
    pub fn disabled_labels(self) -> Vec<&'static str> {
        DocumentSignal::ALL
            .into_iter()
            .filter(|signal| !self.is_enabled(*signal))
            .map(DocumentSignal::label)
            .collect()
    }
}

/// One passage's evidence for the document signals (§5.4).
#[derive(Clone, Copy, Debug)]
pub struct PassageEvidence<'a> {
    /// Folded source text, for coverage and the token count.
    pub text: &'a str,
    /// Raw filename-retriever score when a filename hit surfaced the passage.
    pub filename_score: Option<f32>,
}

/// One enabled first-stage ranking as the consensus signal sees it (R25).
#[derive(Clone, Debug)]
pub struct RankingEvidence {
    /// Retriever, channel, and modality of the ranking.
    pub tag: RankingTag,
    /// Units the ranking surfaced, in rank order.
    pub units: Vec<UnitRef>,
}

impl RankingEvidence {
    /// The (retriever kind, channel) identity consensus counts once.
    fn identity(&self) -> (RetrieverKind, &str) {
        (self.tag.retriever, self.tag.channel.as_str())
    }
}

/// Explicit inputs of the aggregation stage (§5.4).
pub struct AggregateInput<'a> {
    /// Document-layer configuration: the weights and `topk_k`.
    pub config: &'a DocumentConfig,
    /// Length configuration: `reference_tokens` and `prior_gamma`.
    pub length: &'a LengthConfig,
    /// The words of the analyzed query, for the term coverage (§5.4).
    pub words: &'a QueryWords,
    /// Enabled first-stage rankings of the pass, in fusion order.
    pub rankings: &'a [RankingEvidence],
    /// Evidence by unit; a candidate without an entry covers no term and
    /// contributes no tokens.
    pub evidence: &'a BTreeMap<UnitRef, PassageEvidence<'a>>,
    /// When `Some` (post-rerank `Reaggregate`, ADR-0081 / SPEC-0010-R49),
    /// `p_max` and `p_topk` read exclusively from candidates whose unit is in
    /// this set, preventing unscored sibling RRF scores from mixing with
    /// cross-encoder logits. Document-level signals (`coverage`, `title`,
    /// `consensus`, `length_prior`) still see all capped passages.
    pub scored_units: Option<&'a HashSet<UnitRef>>,
}

/// What the document layer did in one pass (WP-4.4, WP-4.6).
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentLayerReport {
    /// Signals the configuration enables; the rest are disabled (R26).
    pub enabled_signals: SignalMask,
    /// Documents the layer ordered.
    pub documents: usize,
    /// Passages dropped by the per-document cap over the whole set (R23).
    pub dropped_by_cap: usize,
    /// Per-bucket length-bias profile of the ordered document list the
    /// aggregation produced, before exact/near-duplicate collapse (R38).
    pub length: LengthBiasReport,
}

/// Min-max normalize one signal over the candidate documents (§5.4).
///
/// When every value is equal the signal normalizes to `1.0`, never `0.0`, so a
/// uniform candidate set does not zero every document score. Applying the
/// function to its own output changes nothing: a non-degenerate output spans
/// exactly `[0, 1]`, so `minmax(minmax(x)) == minmax(x)`.
#[must_use]
pub fn minmax(values: &[f64]) -> Vec<f64> {
    let Some((first, rest)) = values.split_first() else {
        return Vec::new();
    };
    let mut min = *first;
    let mut max = *first;
    for value in rest {
        min = min.min(*value);
        max = max.max(*value);
    }
    if max > min {
        values
            .iter()
            .map(|value| (value - min) / (max - min))
            .collect()
    } else {
        vec![1.0; values.len()]
    }
}

/// Raw (un-normalized) values of one document, in the fixed signal order.
#[derive(Clone, Copy, Debug)]
struct RawSignals {
    p_max: f64,
    p_topk: f64,
    coverage: f64,
    title: Option<f64>,
    consensus: f64,
    length_prior: f64,
}

/// Compute the §5.4 signals, score, and order of the document set.
///
/// The document score is `Σ w_s · signal_s` over the signals the config enables,
/// each in `[0, 1]`, reduced in [`DocumentSignal::ALL`] order. The output order is
/// score descending then document ID ascending (R8); the returned report says
/// which signals were enabled and how many passages the cap dropped.
#[must_use]
pub fn aggregate(
    documents: &mut [DocumentGroup],
    input: &AggregateInput<'_>,
) -> DocumentLayerReport {
    let mask = SignalMask::from_weights(&input.config.weights);
    let weights = input.config.weights;
    let ranking_bits = ranking_bits(input.rankings);
    let raw: Vec<RawSignals> = documents
        .iter()
        .map(|document| raw_signals(document, input, mask, &ranking_bits))
        .collect();
    let count = documents.len();

    // One min-max pass per enabled, non-degenerate signal over `D` (§5.4).
    let p_max = if mask.is_enabled(DocumentSignal::PMax) {
        minmax(&raw.iter().map(|signals| signals.p_max).collect::<Vec<_>>())
    } else {
        vec![0.0; count]
    };
    let p_topk = if mask.is_enabled(DocumentSignal::PTopk) {
        minmax(&raw.iter().map(|signals| signals.p_topk).collect::<Vec<_>>())
    } else {
        vec![0.0; count]
    };
    // `title` normalizes over the surfaced documents unless `absolute_title_signal` is enabled.
    let title = title_signal(&raw, mask, input.config.absolute_title_signal);

    for (index, document) in documents.iter_mut().enumerate() {
        let values = raw[index];
        let mut signals = DocumentSignals::default();
        if mask.is_enabled(DocumentSignal::PMax) {
            signals.p_max = p_max[index] as f32;
        }
        if mask.is_enabled(DocumentSignal::PTopk) {
            signals.p_topk = p_topk[index] as f32;
        }
        if mask.is_enabled(DocumentSignal::Coverage) {
            signals.coverage = values.coverage as f32;
        }
        if mask.is_enabled(DocumentSignal::Title) {
            signals.title = title[index] as f32;
        }
        if mask.is_enabled(DocumentSignal::Consensus) {
            signals.consensus = values.consensus as f32;
        }
        if mask.is_enabled(DocumentSignal::LengthPrior) {
            signals.length_prior = values.length_prior as f32;
        }
        let mut score = 0.0;
        for signal in mask.enabled() {
            let value = match signal {
                DocumentSignal::PMax => p_max[index],
                DocumentSignal::PTopk => p_topk[index],
                DocumentSignal::Coverage => values.coverage,
                DocumentSignal::Title => title[index],
                DocumentSignal::Consensus => values.consensus,
                DocumentSignal::LengthPrior => values.length_prior,
            };
            score += signal.weight(&weights) * value;
        }
        document.signals = signals;
        document.score = score;
    }
    order_documents(documents);
    DocumentLayerReport {
        enabled_signals: mask,
        documents: count,
        dropped_by_cap: documents
            .iter()
            .map(|document| document.dropped)
            .sum::<usize>(),
        length: length_bias(
            documents,
            |unit| input.evidence.get(&unit).map(|evidence| evidence.text),
            input.length,
        ),
    }
}

/// The report of the document layer for documents that the score of
/// SPEC-0010-R85 ordered: no signal of the layer takes part (R87).
pub(crate) fn report_without_signals<'a>(
    documents: &[DocumentGroup],
    text_of: impl Fn(UnitRef) -> Option<&'a str>,
    length: &LengthConfig,
) -> DocumentLayerReport {
    DocumentLayerReport {
        enabled_signals: SignalMask::none(),
        documents: documents.len(),
        dropped_by_cap: documents.iter().map(|document| document.dropped).sum(),
        length: length_bias(documents, text_of, length),
    }
}

/// Per-bucket length profile of the ordered document list (R38).
///
/// A document's token count is the sum over its capped candidates, the same
/// `tokens(d)` the length prior uses (§5.4); its rank ratio is its position in
/// the ordered list, so a positive bucket bias means that bucket ranks worse
/// than the pool average.
fn length_bias<'a>(
    documents: &[DocumentGroup],
    text_of: impl Fn(UnitRef) -> Option<&'a str>,
    config: &LengthConfig,
) -> LengthBiasReport {
    let count = documents.len();
    let samples = documents.iter().enumerate().map(|(index, document)| {
        let tokens: usize = document
            .candidates
            .iter()
            .filter_map(|candidate| text_of(candidate.unit))
            .map(length::tokens)
            .sum();
        let rank_ratio = if count > 1 {
            index as f64 / (count - 1) as f64
        } else {
            0.0
        };
        (tokens, rank_ratio)
    });
    length::bias_report(samples, config)
}

/// Order the document list by score descending, then document ID (R8).
pub fn order_documents(documents: &mut [DocumentGroup]) {
    documents.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.doc_id.cmp(&right.doc_id))
    });
}

/// The document-layer-disabled ordering: score by best fused (or reranked)
/// passage (R12, ADR-0081).
///
/// When `scored_units` is `Some`, passage-score selection is restricted to
/// scored passages so unscored sibling RRF scores never override a reranked
/// logit.
pub fn order_by_best_passage_scoped(
    documents: &mut [DocumentGroup],
    scored_units: Option<&HashSet<UnitRef>>,
) {
    for document in documents.iter_mut() {
        document.score = best_passage_score(document, scored_units);
    }
    order_documents(documents);
}

/// One bitmask of the rankings that surfaced each unit (R25).
fn ranking_bits(rankings: &[RankingEvidence]) -> BTreeMap<UnitRef, u64> {
    let mut bits: BTreeMap<UnitRef, u64> = BTreeMap::new();
    for (index, ranking) in rankings.iter().take(64).enumerate() {
        for unit in &ranking.units {
            *bits.entry(*unit).or_insert(0) |= 1 << index;
        }
    }
    bits
}

fn raw_signals(
    document: &DocumentGroup,
    input: &AggregateInput<'_>,
    mask: SignalMask,
    ranking_bits: &BTreeMap<UnitRef, u64>,
) -> RawSignals {
    let p_max = if mask.is_enabled(DocumentSignal::PMax) {
        best_passage_score(document, input.scored_units)
    } else {
        0.0
    };
    let p_topk = if mask.is_enabled(DocumentSignal::PTopk) {
        top_k_mean(document, input.config.topk_k, input.scored_units)
    } else {
        0.0
    };
    let coverage = if mask.is_enabled(DocumentSignal::Coverage) {
        coverage(document, input)
    } else {
        0.0
    };
    let title = if mask.is_enabled(DocumentSignal::Title) {
        document
            .candidates
            .iter()
            .find_map(|candidate| {
                input
                    .evidence
                    .get(&candidate.unit)
                    .and_then(|evidence| evidence.filename_score)
            })
            .map(f64::from)
    } else {
        None
    };
    let consensus = if mask.is_enabled(DocumentSignal::Consensus) {
        consensus(document, input.rankings, ranking_bits)
    } else {
        0.0
    };
    let length_prior = if mask.is_enabled(DocumentSignal::LengthPrior) {
        length_prior(document, input)
    } else {
        0.0
    };
    RawSignals {
        p_max,
        p_topk,
        coverage,
        title,
        consensus,
        length_prior,
    }
}

/// Best fused (or reranked) passage score of the document.
fn best_passage_score(document: &DocumentGroup, scored_units: Option<&HashSet<UnitRef>>) -> f64 {
    if let Some(scored) = scored_units {
        let mut best = f64::NEG_INFINITY;
        let mut found = false;
        for candidate in &document.candidates {
            if scored.contains(&candidate.unit) {
                best = best.max(candidate.score);
                found = true;
            }
        }
        if found {
            return best;
        }
    }
    document
        .candidates
        .iter()
        .map(|candidate| candidate.score)
        .fold(f64::MIN, f64::max)
}

/// Mean of the best `k` fused (or reranked) passage scores (§5.4).
fn top_k_mean(document: &DocumentGroup, k: usize, scored_units: Option<&HashSet<UnitRef>>) -> f64 {
    let mut scores: Vec<f64> = match scored_units {
        Some(scored) => {
            let filtered: Vec<f64> = document
                .candidates
                .iter()
                .filter(|candidate| scored.contains(&candidate.unit))
                .map(|candidate| candidate.score)
                .collect();
            if filtered.is_empty() {
                document
                    .candidates
                    .iter()
                    .map(|candidate| candidate.score)
                    .collect()
            } else {
                filtered
            }
        }
        None => document
            .candidates
            .iter()
            .map(|candidate| candidate.score)
            .collect(),
    };
    let k = k.min(scores.len());
    if k == 0 {
        return 0.0;
    }
    scores.sort_by(|left, right| right.total_cmp(left));
    scores.truncate(k);
    scores.iter().sum::<f64>() / k as f64
}

/// Share of the concepts that some capped passage of the document has (§5.4).
fn coverage(document: &DocumentGroup, input: &AggregateInput<'_>) -> f64 {
    let concepts = input.words.concepts();
    if concepts == 0 {
        // No word to cover: no evidence is invented.
        return 0.0;
    }
    let covered = document
        .candidates
        .iter()
        .filter_map(|candidate| input.evidence.get(&candidate.unit))
        .fold(0_u64, |covered, evidence| {
            covered | input.words.concepts_in(evidence.text)
        });
    f64::from(covered.count_ones()) / concepts as f64
}

/// Distinct (retriever kind, channel) rankings that surfaced the document,
/// normalized by the number of enabled rankings and capped at 1 (R25).
fn consensus(
    document: &DocumentGroup,
    rankings: &[RankingEvidence],
    ranking_bits: &BTreeMap<UnitRef, u64>,
) -> f64 {
    if rankings.is_empty() {
        return 0.0;
    }
    let bits = document.candidates.iter().fold(0_u64, |bits, candidate| {
        bits | ranking_bits.get(&candidate.unit).copied().unwrap_or(0)
    });
    let mut identities: Vec<(RetrieverKind, &str)> = Vec::new();
    for (index, ranking) in rankings.iter().take(64).enumerate() {
        if bits & (1 << index) == 0 {
            continue;
        }
        let identity = ranking.identity();
        if !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    (identities.len() as f64 / rankings.len() as f64).min(1.0)
}

/// Length prior of the document's token count (§5.4, clamped to `[0, 1]`).
fn length_prior(document: &DocumentGroup, input: &AggregateInput<'_>) -> f64 {
    let tokens: usize = document
        .candidates
        .iter()
        .filter_map(|candidate| input.evidence.get(&candidate.unit))
        .map(|evidence| length::tokens(evidence.text))
        .sum();
    length::length_prior(tokens, input.length)
}

/// Normalized `title` values; documents without a filename hit stay 0.
///
/// By default (`absolute == false`), values are min-max normalized over the
/// surfaced documents (SPEC-0010-R25). When `absolute == true` (ADR-0083 S4.5),
/// the raw normalized filename score is clamped to `[0, 1]` directly so a lone
/// weak filename hit does not inflate to `1.0`.
fn title_signal(raw: &[RawSignals], mask: SignalMask, absolute: bool) -> Vec<f64> {
    let mut title = vec![0.0; raw.len()];
    if !mask.is_enabled(DocumentSignal::Title) {
        return title;
    }
    if absolute {
        for (slot, signals) in title.iter_mut().zip(raw.iter()) {
            if let Some(score) = signals.title {
                *slot = if score.is_finite() {
                    score.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
        }
        return title;
    }
    let surfaced: Vec<usize> = raw
        .iter()
        .enumerate()
        .filter(|(_, signals)| signals.title.is_some())
        .map(|(index, _)| index)
        .collect();
    if surfaced.is_empty() {
        return title;
    }
    let values: Vec<f64> = surfaced
        .iter()
        .map(|index| raw[*index].title.unwrap_or(0.0))
        .collect();
    for (index, value) in surfaced.iter().zip(minmax(&values)) {
        title[*index] = value;
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Candidate;
    use seeky_core::{ChannelId, Concept, ConceptKind, DocId, Modality, PassageId, WordStart};

    fn unit(passage: i64) -> UnitRef {
        UnitRef::Passage(PassageId(passage))
    }

    fn candidate(passage: i64, doc: &str, score: f64) -> Candidate {
        Candidate {
            unit: unit(passage),
            doc_id: DocId::from(doc),
            score,
            ranks: Vec::new(),
            content_hash: None,
        }
    }

    fn group(doc: &str, candidates: Vec<Candidate>) -> DocumentGroup {
        let score = candidates
            .iter()
            .map(|candidate| candidate.score)
            .fold(f64::MIN, f64::max);
        DocumentGroup {
            doc_id: DocId::from(doc),
            candidates,
            score,
            signals: DocumentSignals::default(),
            dropped: 0,
        }
    }

    fn tag(retriever: RetrieverKind) -> RankingTag {
        RankingTag {
            retriever,
            channel: ChannelId::text(),
            modality: Modality::Text,
        }
    }

    fn ranking(retriever: RetrieverKind, passages: &[i64]) -> RankingEvidence {
        RankingEvidence {
            tag: tag(retriever),
            units: passages.iter().map(|id| unit(*id)).collect(),
        }
    }

    fn passage(text: &str, filename_score: Option<f32>) -> PassageEvidence<'_> {
        PassageEvidence {
            text,
            filename_score,
        }
    }

    /// A query with one concept for each list of forms.
    fn concepts(forms: &[&[&str]]) -> QueryWords {
        let concepts: Vec<Concept> = forms
            .iter()
            .map(|forms| Concept {
                word: forms[0].to_string(),
                forms: forms.iter().map(|form| (*form).to_string()).collect(),
                kind: ConceptKind::Word,
                start: WordStart::Never,
            })
            .collect();
        QueryWords::new(&concepts, &[])
    }

    /// One concept with one form for each term.
    fn words(terms: &[String]) -> QueryWords {
        let forms: Vec<[&str; 1]> = terms.iter().map(|term| [term.as_str()]).collect();
        let forms: Vec<&[&str]> = forms.iter().map(<[&str; 1]>::as_slice).collect();
        concepts(&forms)
    }

    /// Three documents with distinct values in every signal.
    struct Fixture<'a> {
        documents: Vec<DocumentGroup>,
        terms: Vec<String>,
        rankings: Vec<RankingEvidence>,
        evidence: BTreeMap<UnitRef, PassageEvidence<'a>>,
    }

    fn fixture() -> Fixture<'static> {
        let mut evidence = BTreeMap::new();
        evidence.insert(unit(1), passage("alpha beta", Some(5.0)));
        evidence.insert(unit(2), passage("alpha", None));
        evidence.insert(unit(3), passage("alpha", None));
        evidence.insert(unit(4), passage("beta", None));
        evidence.insert(unit(5), passage("alpha beta", None));
        Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 4.0), candidate(2, "a", 2.0)]),
                group("b", vec![candidate(3, "b", 3.0)]),
                group("c", vec![candidate(4, "c", 1.0), candidate(5, "c", 1.0)]),
            ],
            terms: vec!["alpha".to_string(), "beta".to_string()],
            rankings: vec![
                ranking(RetrieverKind::Filename, &[1]),
                ranking(RetrieverKind::Lexical, &[1, 3, 4]),
                ranking(RetrieverKind::Dense, &[5]),
            ],
            evidence,
        }
    }

    fn run(fixture: &Fixture<'_>, config: &DocumentConfig) -> Vec<(String, DocumentSignals, f64)> {
        let length = LengthConfig::default();
        let mut documents = fixture.documents.clone();
        let _ = aggregate(
            &mut documents,
            &AggregateInput {
                config,
                length: &length,
                words: &words(&fixture.terms),
                rankings: &fixture.rankings,
                evidence: &fixture.evidence,
                scored_units: None,
            },
        );
        documents
            .into_iter()
            .map(|document| (document.doc_id, document.signals, document.score))
            .collect()
    }

    fn close(left: f64, right: f64) -> bool {
        // `DocumentSignals` are `f32`; compare them at their own precision.
        (left - right).abs() < 1e-6
    }

    #[test]
    fn document_score_matches_reference_formula() {
        // SPEC-0010-R24: hand-computed weighted sum of the §5.4 signals.
        let fixture = fixture();
        let config = DocumentConfig::default();
        let scored = run(&fixture, &config);

        let a = &scored[0];
        assert_eq!(a.0, "a");
        // p_max 4 -> 1; p_topk (4+2)/2 = 3 -> 1 (max 3); coverage 2/2;
        // title 1 (only surfaced document, all-equal); consensus 2/3.
        assert!(close(f64::from(a.1.p_max), 1.0));
        assert!(close(f64::from(a.1.p_topk), 1.0));
        assert!(close(f64::from(a.1.coverage), 1.0));
        assert!(close(f64::from(a.1.title), 1.0));
        assert!(close(f64::from(a.1.consensus), 2.0 / 3.0));
        assert!(close(f64::from(a.1.length_prior), 0.0));
        assert!(close(a.2, 1.0 + 1.0 + 1.0 + 1.0 + 2.0 / 3.0));

        let b = &scored[1];
        assert_eq!(b.0, "b");
        // p_max 3 -> (3-1)/(4-1) = 2/3; p_topk 3 -> 1; coverage 1/2;
        // title 0 (no filename hit); consensus 1/3.
        assert!(close(f64::from(b.1.p_max), 2.0 / 3.0));
        assert!(close(f64::from(b.1.p_topk), 1.0));
        assert!(close(f64::from(b.1.coverage), 0.5));
        assert!(close(f64::from(b.1.title), 0.0));
        assert!(close(f64::from(b.1.consensus), 1.0 / 3.0));
        assert!(close(b.2, 2.0 / 3.0 + 1.0 + 0.5 + 0.0 + 1.0 / 3.0));

        let c = &scored[2];
        assert_eq!(c.0, "c");
        // p4 is in the lexical ranking and p5 in the dense one, so the document
        // is surfaced by two distinct retrievers: consensus 2/3.
        assert!(close(f64::from(c.1.p_max), 0.0));
        assert!(close(f64::from(c.1.p_topk), 0.0));
        assert!(close(f64::from(c.1.coverage), 1.0));
        assert!(close(f64::from(c.1.consensus), 2.0 / 3.0));
        assert!(close(c.2, 0.0 + 0.0 + 1.0 + 0.0 + 2.0 / 3.0));
    }

    #[test]
    fn all_equal_signals_normalize_to_one() {
        // SPEC-0010-R24: a uniform candidate set does not zero every score.
        let mut evidence = BTreeMap::new();
        evidence.insert(unit(1), self::passage("alpha", Some(3.0)));
        evidence.insert(unit(2), self::passage("alpha", Some(3.0)));
        let fixture = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 2.0)]),
                group("b", vec![candidate(2, "b", 2.0)]),
            ],
            terms: vec!["alpha".to_string()],
            rankings: vec![ranking(RetrieverKind::Lexical, &[1, 2])],
            evidence,
        };
        let config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 1.0,
                p_topk: 1.0,
                coverage: 1.0,
                title: 1.0,
                consensus: 1.0,
                length: 0.0,
            },
            ..DocumentConfig::default()
        };
        let scored = run(&fixture, &config);
        for (doc_id, signals, score) in &scored {
            assert!(close(f64::from(signals.p_max), 1.0), "{doc_id} p_max");
            assert!(close(f64::from(signals.p_topk), 1.0), "{doc_id} p_topk");
            assert!(close(f64::from(signals.coverage), 1.0), "{doc_id} coverage");
            assert!(close(f64::from(signals.title), 1.0), "{doc_id} title");
            assert!(close(f64::from(signals.consensus), 1.0), "{doc_id}");
            assert!(close(*score, 5.0), "{doc_id} score");
        }
        // Equal scores fall back to document ID ascending (R8).
        assert_eq!(scored[0].0, "a");
        assert_eq!(scored[1].0, "b");
    }

    #[test]
    fn signal_mask_indexes_the_declaration_order() {
        // The mask stores one bool per signal; the declaration order is the
        // fixed reduction order of §5.4.
        for (index, signal) in DocumentSignal::ALL.into_iter().enumerate() {
            assert_eq!(signal as usize, index, "{signal:?}");
        }
        assert_eq!(
            SignalMask::every().enabled_labels(),
            DocumentSignal::ALL
                .iter()
                .map(|signal| signal.label())
                .collect::<Vec<_>>()
        );
        assert!(SignalMask::every().disabled_labels().is_empty());
        assert!(SignalMask::default().enabled().next().is_none());
        let mask = SignalMask::from_weights(&DocumentWeights::default());
        assert!(mask.is_enabled(DocumentSignal::PMax));
        assert!(!mask.is_enabled(DocumentSignal::LengthPrior));
    }

    #[test]
    fn minmax_is_idempotent_and_maps_all_equal_to_one() {
        // SPEC-0010 §5.4: normalization cannot change a normalized set.
        let input = [3.0, 1.0, 4.0, 1.0, 5.0];
        let once = minmax(&input);
        let twice = minmax(&once);
        assert_eq!(once, twice);
        assert!(close(once[1], 0.0));
        assert!(close(once[4], 1.0));
        assert_eq!(minmax(&[7.0, 7.0, 7.0]), vec![1.0, 1.0, 1.0]);
        assert!(minmax(&[]).is_empty());
        // A degenerate set is fixed as well.
        assert_eq!(minmax(&minmax(&[2.0, 2.0])), vec![1.0, 1.0]);
    }

    #[test]
    fn document_score_is_bounded_and_monotone_in_each_weight() {
        // SPEC-0010-R24 property: 0 <= score <= Σ enabled weights, and raising a
        // weight never lowers a document score.
        let fixture = fixture();
        let base = DocumentConfig::default();
        let base_scored = run(&fixture, &base);
        let weight_of = |config: &DocumentConfig, doc: &str| {
            run(&fixture, config)
                .into_iter()
                .find(|(id, _, _)| id == doc)
                .map(|(_, _, score)| score)
                .expect("document")
        };
        for signal in DocumentSignal::ALL {
            for doc in ["a", "b", "c"] {
                let before = weight_of(&base, doc);
                let mut raised = base.clone();
                match signal {
                    DocumentSignal::PMax => raised.weights.p_max = 3.0,
                    DocumentSignal::PTopk => raised.weights.p_topk = 3.0,
                    DocumentSignal::Coverage => raised.weights.coverage = 3.0,
                    DocumentSignal::Title => raised.weights.title = 3.0,
                    DocumentSignal::Consensus => raised.weights.consensus = 3.0,
                    DocumentSignal::LengthPrior => raised.weights.length = 3.0,
                }
                let after = weight_of(&raised, doc);
                assert!(
                    after >= before - 1e-12,
                    "{signal:?} on {doc}: {before} -> {after}"
                );
                let bound: f64 = DocumentSignal::ALL
                    .iter()
                    .map(|signal| signal.weight(&raised.weights))
                    .sum();
                assert!(
                    after <= bound + 1e-12,
                    "{signal:?} on {doc} exceeded {bound}"
                );
            }
        }
        for (_, signals, score) in &base_scored {
            assert!(*score >= 0.0);
            assert!(
                *score <= 5.0 + 1e-12,
                "the five enabled weights bound the score"
            );
            for signal in DocumentSignal::ALL {
                let value = match signal {
                    DocumentSignal::PMax => signals.p_max,
                    DocumentSignal::PTopk => signals.p_topk,
                    DocumentSignal::Coverage => signals.coverage,
                    DocumentSignal::Title => signals.title,
                    DocumentSignal::Consensus => signals.consensus,
                    DocumentSignal::LengthPrior => signals.length_prior,
                };
                assert!((0.0..=1.0).contains(&value), "{signal:?} = {value}");
            }
        }
    }

    #[test]
    fn consensus_counts_distinct_retrievers_and_normalizes_by_enabled_rankings() {
        // SPEC-0010-R25: distinct (kind, channel) over the enabled rankings.
        let mut evidence = BTreeMap::new();
        evidence.insert(unit(1), self::passage("alpha", None));
        evidence.insert(unit(2), self::passage("alpha", None));
        // A duplicated (kind, channel) ranking counts once in the numerator.
        let rankings = vec![
            ranking(RetrieverKind::Lexical, &[1]),
            ranking(RetrieverKind::Lexical, &[1]),
            ranking(RetrieverKind::Dense, &[1]),
            ranking(RetrieverKind::Filename, &[]),
        ];
        let fixture = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 1.0)]),
                group("b", vec![candidate(2, "b", 1.0)]),
            ],
            terms: Vec::new(),
            rankings,
            evidence,
        };
        let config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 0.0,
                p_topk: 0.0,
                coverage: 0.0,
                title: 0.0,
                consensus: 1.0,
                length: 0.0,
            },
            ..DocumentConfig::default()
        };
        let scored = run(&fixture, &config);
        let a = scored.iter().find(|(id, _, _)| id == "a").expect("a");
        // 2 distinct identities (lexical, dense) out of 4 enabled rankings.
        assert!(close(f64::from(a.1.consensus), 0.5));
        let b = scored.iter().find(|(id, _, _)| id == "b").expect("b");
        assert!(close(f64::from(b.1.consensus), 0.0));
    }

    #[test]
    fn coverage_counts_concepts_not_spellings() {
        // SPEC-0010-R25, R78: the singular and the plural are one word, and a
        // word that is missing lowers the share.
        let words = concepts(&[&["contrato", "contratos"], &["aluguel", "alugueis"]]);
        let document = group("a", vec![candidate(1, "a", 2.0), candidate(2, "a", 1.0)]);
        let mut documents = vec![document];
        let evidence = BTreeMap::from([
            (unit(1), passage("Os Contratos.", None)),
            (unit(2), passage("Um contrato, outro contrato.", None)),
        ]);
        let _ = aggregate(
            &mut documents,
            &AggregateInput {
                config: &DocumentConfig::default(),
                length: &LengthConfig::default(),
                words: &words,
                rankings: &[],
                evidence: &evidence,
                scored_units: None,
            },
        );
        assert!(close(f64::from(documents[0].signals.coverage), 0.5));
    }

    #[test]
    fn coverage_matches_analyzed_terms_and_is_capped() {
        // SPEC-0010-R25: union over the capped passages, fraction of terms.
        let mut evidence = BTreeMap::new();
        evidence.insert(unit(1), self::passage("Alpha beta", None));
        evidence.insert(unit(2), self::passage("gamma", None));
        evidence.insert(unit(3), self::passage("nothing here", None));
        let fixture = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 2.0), candidate(2, "a", 1.0)]),
                group("b", vec![candidate(3, "b", 3.0)]),
            ],
            terms: vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()],
            rankings: vec![ranking(RetrieverKind::Lexical, &[1, 3])],
            evidence,
        };
        let config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 0.0,
                p_topk: 0.0,
                coverage: 1.0,
                title: 0.0,
                consensus: 0.0,
                length: 0.0,
            },
            ..DocumentConfig::default()
        };
        let scored = run(&fixture, &config);
        let a = scored.iter().find(|(id, _, _)| id == "a").expect("a");
        assert!(close(f64::from(a.1.coverage), 1.0), "capped at 1");
        let b = scored.iter().find(|(id, _, _)| id == "b").expect("b");
        assert!(close(f64::from(b.1.coverage), 0.0));
    }

    #[test]
    fn title_signal_is_zero_without_filename_hit() {
        // SPEC-0010-R25: no filename hit means no title evidence.
        let mut evidence = BTreeMap::new();
        evidence.insert(unit(1), self::passage("alpha", Some(2.0)));
        evidence.insert(unit(2), self::passage("alpha", None));
        evidence.insert(unit(3), self::passage("alpha", Some(4.0)));
        let fixture = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 1.0)]),
                group("b", vec![candidate(2, "b", 1.0)]),
                group("c", vec![candidate(3, "c", 1.0)]),
            ],
            terms: vec!["alpha".to_string()],
            rankings: vec![ranking(RetrieverKind::Filename, &[1, 3])],
            evidence,
        };
        let config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 0.0,
                p_topk: 0.0,
                coverage: 0.0,
                title: 1.0,
                consensus: 0.0,
                length: 0.0,
            },
            ..DocumentConfig::default()
        };
        let scored = run(&fixture, &config);
        let title = |doc: &str| {
            scored
                .iter()
                .find(|(id, _, _)| id == doc)
                .map(|(_, signals, _)| signals.title)
                .expect("document")
        };
        // Min-max over {2, 4}: 2 -> 0, 4 -> 1; the unhit document stays 0.
        assert!(close(f64::from(title("a")), 0.0));
        assert!(close(f64::from(title("c")), 1.0));
        assert!(close(f64::from(title("b")), 0.0));
    }

    #[test]
    fn title_signal_uses_absolute_filename_score_when_enabled() {
        // ADR-0083 S4.5: absolute_title_signal keeps the normalized filename
        // score in [0, 1] directly instead of min-max inflating a lone weak hit.
        let mut single_evidence = BTreeMap::new();
        single_evidence.insert(unit(1), self::passage("alpha", Some(0.35)));
        single_evidence.insert(unit(2), self::passage("alpha", None));
        let single = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 1.0)]),
                group("b", vec![candidate(2, "b", 1.0)]),
            ],
            terms: vec!["alpha".to_string()],
            rankings: vec![ranking(RetrieverKind::Filename, &[1])],
            evidence: single_evidence,
        };
        let mut config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 0.0,
                p_topk: 0.0,
                coverage: 0.0,
                title: 1.0,
                consensus: 0.0,
                length: 0.0,
            },
            ..DocumentConfig::default()
        };
        let minmax_single = run(&single, &config);
        let title_of = |rows: &[(String, DocumentSignals, f64)], doc: &str| {
            rows.iter()
                .find(|(id, _, _)| id == doc)
                .map(|(_, signals, _)| signals.title)
                .expect("document")
        };
        // Under default min-max, a single surfaced hit inflates to 1.0.
        assert!(close(f64::from(title_of(&minmax_single, "a")), 1.0));
        assert!(close(f64::from(title_of(&minmax_single, "b")), 0.0));

        // Under absolute_title_signal, it keeps its absolute 0.35 score.
        config.absolute_title_signal = true;
        let abs_single = run(&single, &config);
        assert!(close(f64::from(title_of(&abs_single, "a")), 0.35));
        assert!(close(f64::from(title_of(&abs_single, "b")), 0.0));

        // Multiple hits keep their own clamped scores rather than remapping to {0, 1}.
        let mut multi_evidence = BTreeMap::new();
        multi_evidence.insert(unit(1), self::passage("alpha", Some(0.25)));
        multi_evidence.insert(unit(2), self::passage("alpha", Some(0.80)));
        multi_evidence.insert(unit(3), self::passage("alpha", Some(1.40)));
        multi_evidence.insert(unit(4), self::passage("alpha", None));
        let multi = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 1.0)]),
                group("b", vec![candidate(2, "b", 1.0)]),
                group("c", vec![candidate(3, "c", 1.0)]),
                group("d", vec![candidate(4, "d", 1.0)]),
            ],
            terms: vec!["alpha".to_string()],
            rankings: vec![ranking(RetrieverKind::Filename, &[1, 2, 3])],
            evidence: multi_evidence,
        };
        let abs_multi = run(&multi, &config);
        assert!(close(f64::from(title_of(&abs_multi, "a")), 0.25));
        assert!(close(f64::from(title_of(&abs_multi, "b")), 0.80));
        assert!(close(f64::from(title_of(&abs_multi, "c")), 1.0));
        assert!(close(f64::from(title_of(&abs_multi, "d")), 0.0));
    }

    #[test]
    fn each_signal_can_be_disabled_independently() {
        // SPEC-0010-R26: a zero weight removes the term and its min-max pass.
        let fixture = fixture();
        let base = DocumentConfig::default();
        let enabled = run(&fixture, &base);
        for signal in DocumentSignal::ALL {
            let mut config = base.clone();
            match signal {
                DocumentSignal::PMax => config.weights.p_max = 0.0,
                DocumentSignal::PTopk => config.weights.p_topk = 0.0,
                DocumentSignal::Coverage => config.weights.coverage = 0.0,
                DocumentSignal::Title => config.weights.title = 0.0,
                DocumentSignal::Consensus => config.weights.consensus = 0.0,
                DocumentSignal::LengthPrior => config.weights.length = 0.0,
            }
            let mask = SignalMask::from_weights(&config.weights);
            assert!(!mask.is_enabled(signal), "{signal:?} must be disabled");
            assert!(
                mask.disabled_labels().contains(&signal.label()),
                "{signal:?} must be listed as disabled"
            );
            let scored = run(&fixture, &config);
            for (doc_id, signals, _) in &scored {
                let value = match signal {
                    DocumentSignal::PMax => signals.p_max,
                    DocumentSignal::PTopk => signals.p_topk,
                    DocumentSignal::Coverage => signals.coverage,
                    DocumentSignal::Title => signals.title,
                    DocumentSignal::Consensus => signals.consensus,
                    DocumentSignal::LengthPrior => signals.length_prior,
                };
                assert_eq!(value, 0.0, "{signal:?} on {doc_id} must be absent");
                // Every other signal keeps the value the enabled pass computed.
                let reference = enabled
                    .iter()
                    .find(|(id, _, _)| id == doc_id)
                    .map(|(_, signals, _)| *signals)
                    .expect("document");
                for other in DocumentSignal::ALL {
                    if other == signal {
                        continue;
                    }
                    let (left, right) = match other {
                        DocumentSignal::PMax => (signals.p_max, reference.p_max),
                        DocumentSignal::PTopk => (signals.p_topk, reference.p_topk),
                        DocumentSignal::Coverage => (signals.coverage, reference.coverage),
                        DocumentSignal::Title => (signals.title, reference.title),
                        DocumentSignal::Consensus => (signals.consensus, reference.consensus),
                        DocumentSignal::LengthPrior => {
                            (signals.length_prior, reference.length_prior)
                        }
                    };
                    assert_eq!(left, right, "{other:?} changed with {signal:?} disabled");
                }
            }
        }
    }

    #[test]
    fn length_prior_uses_the_configured_reference_and_gamma() {
        // SPEC-0010 §5.4: the log curve, clamped to [0, 1].
        let mut evidence = BTreeMap::new();
        let thousand = "word ".repeat(1_000);
        let two_thousand = "word ".repeat(2_000);
        evidence.insert(unit(1), self::passage(&thousand, None));
        evidence.insert(unit(2), self::passage(&two_thousand, None));
        evidence.insert(unit(3), self::passage("", None));
        let fixture = Fixture {
            documents: vec![
                group("a", vec![candidate(1, "a", 1.0)]),
                group("b", vec![candidate(2, "b", 1.0)]),
                group("c", vec![candidate(3, "c", 1.0)]),
            ],
            terms: Vec::new(),
            rankings: vec![ranking(RetrieverKind::Lexical, &[1, 2, 3])],
            evidence,
        };
        let config = DocumentConfig {
            weights: DocumentWeights {
                p_max: 0.0,
                p_topk: 0.0,
                coverage: 0.0,
                title: 0.0,
                consensus: 0.0,
                length: 1.0,
            },
            ..DocumentConfig::default()
        };
        let scored = run(&fixture, &config);
        let prior = |doc: &str| {
            scored
                .iter()
                .find(|(id, _, _)| id == doc)
                .map(|(_, signals, _)| signals.length_prior)
                .expect("document")
        };
        assert!(close(f64::from(prior("a")), 1.0));
        assert!(close(f64::from(prior("c")), 1.0));
        let expected = 1.0 - 0.1 * ((2001.0_f64).ln() / (1001.0_f64).ln() - 1.0);
        assert!(close(f64::from(prior("b")), expected));
    }

    #[test]
    fn document_order_is_deterministic() {
        // SPEC-0010-R27: a fixed candidate set orders identically on every run.
        let fixture = fixture();
        let config = DocumentConfig::default();
        let first = run(&fixture, &config);
        let second = run(&fixture, &config);
        assert_eq!(first, second);
        // The order is score descending then document ID ascending (R8).
        for pair in first.windows(2) {
            assert!(pair[0].2 >= pair[1].2);
            if pair[0].2 == pair[1].2 {
                assert!(pair[0].0 < pair[1].0);
            }
        }
    }

    #[test]
    fn disabled_layer_scores_by_best_passage() {
        // SPEC-0010-R12: the fail-open form keeps the as-built document order.
        let mut documents = vec![
            group("b", vec![candidate(1, "b", 0.5)]),
            group("a", vec![candidate(2, "a", 0.5)]),
            group("c", vec![candidate(3, "c", 0.9)]),
        ];
        order_by_best_passage_scoped(&mut documents, None);
        let order: Vec<&str> = documents
            .iter()
            .map(|document| document.doc_id.as_str())
            .collect();
        assert_eq!(order, vec!["c", "a", "b"]);
        assert_eq!(documents[0].score, 0.9);
        assert_eq!(documents[0].signals, DocumentSignals::default());
    }
}
