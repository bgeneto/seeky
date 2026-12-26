//! MMR diversity and the final per-document passage limit (SPEC-0010 §5.6;
//! WP-4.9 owns the behavior).
//!
//! [`diversify`] is a pure function of an explicit input: the current document
//! ordering, the requested depth, the document vectors when the active
//! generation can hydrate them, the passage text for the configured fallback
//! similarity, the query aspects the per-document limit reads, and the
//! quoted-phrase matches the pipeline must never remove (R14). It returns the
//! selected MMR prefix and each document's shown passages.
//!
//! With `diversity.enabled = false` the stage is the identity of its input, so
//! the final ordering equals the previous stage exactly (R12, R54).

use crate::document::{Candidate, DocumentGroup};
use crate::query;
use crate::query::normalize;
use seeky_core::{
    DiversityConfig, DocId, MAX_CONCEPTS, PassageId, QueryWords, SimilarityFallback, UnitRef,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Similarity source the stage actually used (R51).
///
/// `Vector` means every document of the candidate list contributed a document
/// vector; `JaccardShingles` and `NoPenalty` name the configured fallback used
/// where vectors are missing; `Disabled` is the identity case.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SimilarityUsed {
    /// Mean of the document's passage vectors in the active text generation.
    Vector,
    /// Shingle Jaccard of the document's passage text.
    JaccardShingles,
    /// The `none` fallback: no penalty is applied.
    NoPenalty,
    /// Diversity is disabled by config; the stage is the identity.
    Disabled,
}

/// Inputs of one MMR pass.
pub struct DiversityInput<'a> {
    /// Documents in the previous stage's order (score descending, R8 tie-break).
    pub documents: Vec<DocumentGroup>,
    /// Requested result depth; MMR selects at most this many documents (R52).
    pub depth: usize,
    /// Passage vectors of the active text generation, when hydratable.
    pub vectors: Option<&'a HashMap<PassageId, Vec<f32>>>,
    /// Text by unit, for the shingle fallback.
    pub texts: &'a BTreeMap<UnitRef, &'a str>,
    /// The words of the query. Each concept is an aspect of it (R53).
    pub words: &'a QueryWords,
    /// The quoted phrases of the query. Each is an aspect of it too (R53).
    pub phrases: &'a [String],
    /// Documents containing a quoted-phrase match; never removed (R14).
    pub protected_documents: &'a HashSet<DocId>,
    /// Units containing a quoted-phrase match; never removed (R14).
    pub protected_units: &'a HashSet<UnitRef>,
}

/// Output of one MMR pass.
#[derive(Clone, Debug, PartialEq)]
pub struct DiversityOutcome {
    /// The selected documents in MMR order, each with its shown passages.
    pub documents: Vec<DocumentGroup>,
    /// Documents selected (may be fewer than `depth`, R52).
    pub selected: usize,
    /// Passages kept after the per-document limit.
    pub passages_shown: usize,
    /// Passages dropped by the per-document limit.
    pub passages_limited: usize,
    /// Distinct document-pair similarities computed (bound: `n·(n−1)/2`, R10).
    pub similarities: usize,
    /// Similarity source used.
    pub similarity: SimilarityUsed,
}

/// Select the diverse document set and apply the final per-document limit.
///
/// `rel` is the min-max normalization of the document score over the current
/// candidate list, with all-equal scores normalizing to 1.0 (§5.6). The MMR
/// objective is `λ·rel(d) − (1−λ)·max sim(d, selected)`, with cosine of the
/// document vectors when available and the configured fallback otherwise. The
/// selection stops when the candidate pool is exhausted or the best remaining
/// candidate's normalized relevance falls below `min_rel_ratio` times the best
/// candidate's relevance (R52); the caller reports the resulting shortfall.
#[must_use]
pub fn diversify(input: &DiversityInput<'_>, config: &DiversityConfig) -> DiversityOutcome {
    let passages_in: usize = input
        .documents
        .iter()
        .map(|document| document.candidates.len())
        .sum();
    if !config.enabled || input.documents.is_empty() {
        return DiversityOutcome {
            selected: input.documents.len(),
            passages_shown: passages_in,
            passages_limited: 0,
            similarities: 0,
            similarity: SimilarityUsed::Disabled,
            documents: input.documents.clone(),
        };
    }
    if input.depth == 0 {
        return DiversityOutcome {
            selected: 0,
            passages_shown: 0,
            passages_limited: passages_in,
            similarities: 0,
            similarity: SimilarityUsed::Disabled,
            documents: Vec::new(),
        };
    }

    let relevance = min_max_relevance(&input.documents);
    let vectors = document_vectors(&input.documents, input.vectors);
    let vector_complete = vectors.iter().all(Option::is_some);
    let similarity = if vector_complete {
        SimilarityUsed::Vector
    } else {
        match config.fallback_similarity {
            SimilarityFallback::JaccardShingles => SimilarityUsed::JaccardShingles,
            SimilarityFallback::NoPenalty => SimilarityUsed::NoPenalty,
        }
    };
    let shingles = if vector_complete || config.fallback_similarity == SimilarityFallback::NoPenalty
    {
        Vec::new()
    } else {
        input
            .documents
            .iter()
            .map(|document| document_shingles(document, input.texts))
            .collect()
    };

    let cap = input.depth.min(input.documents.len());
    let best_relevance = relevance.iter().copied().fold(0.0_f64, f64::max);
    let floor = config.min_rel_ratio * best_relevance;
    let selected = select_mmr(
        &input.documents,
        &relevance,
        floor,
        cap,
        config,
        &vectors,
        &shingles,
        input.protected_documents,
    );

    let mut limited = 0;
    let mut shown = 0;
    let mut documents = Vec::with_capacity(selected.order.len());
    for index in &selected.order {
        let mut document = input.documents[*index].clone();
        let before = document.candidates.len();
        document.candidates = limit_passages(
            &document.candidates,
            config.passages_per_document,
            input.words,
            input.phrases,
            input.protected_units,
            input.texts,
        );
        let dropped = before.saturating_sub(document.candidates.len());
        document.dropped = document.dropped.saturating_add(dropped);
        limited += dropped;
        shown += document.candidates.len();
        documents.push(document);
    }

    DiversityOutcome {
        selected: documents.len(),
        passages_shown: shown,
        passages_limited: limited,
        similarities: selected.similarities,
        similarity,
        documents,
    }
}

/// MMR selection result.
struct Selection {
    order: Vec<usize>,
    similarities: usize,
}

/// The MMR loop (R51, R52).
#[allow(clippy::too_many_arguments)]
fn select_mmr(
    documents: &[DocumentGroup],
    relevance: &[f64],
    floor: f64,
    cap: usize,
    config: &DiversityConfig,
    vectors: &[Option<Vec<f32>>],
    shingles: &[BTreeSet<u64>],
    protected_documents: &HashSet<DocId>,
) -> Selection {
    let mut order: Vec<usize> = Vec::with_capacity(cap);
    let mut remaining: Vec<usize> = (0..documents.len()).collect();
    let mut similarities = Similarities {
        vectors,
        shingles,
        fallback: config.fallback_similarity,
        cache: HashMap::new(),
        computed: 0,
    };

    // R14: a quoted-phrase match is a constraint, never a score. Such documents
    // are selected first, in relevance order, so no later selection step can
    // remove one inside the requested depth.
    let mut protected: Vec<usize> = remaining
        .iter()
        .copied()
        .filter(|index| protected_documents.contains(&documents[*index].doc_id))
        .collect();
    protected.sort_by(|left, right| {
        relevance[*right]
            .total_cmp(&relevance[*left])
            .then_with(|| documents[*left].doc_id.cmp(&documents[*right].doc_id))
    });
    for index in protected {
        if order.len() == cap {
            break;
        }
        order.push(index);
        remaining.retain(|candidate| *candidate != index);
    }

    let one_minus = 1.0 - config.lambda;
    while order.len() < cap {
        let mut best: Option<(usize, f64, f64)> = None;
        for index in &remaining {
            // R52: the floor is a property of the candidate, not of the MMR
            // objective, so a low-relevance document is never selected.
            if relevance[*index] < floor {
                continue;
            }
            let max_similarity = order
                .iter()
                .map(|chosen| similarities.get(*index, *chosen))
                .fold(0.0_f64, f64::max);
            let mmr = config.lambda * relevance[*index] - one_minus * max_similarity;
            let candidate = (*index, mmr, relevance[*index]);
            let better = match best {
                None => true,
                Some((best_index, best_mmr, best_relevance)) => match mmr.total_cmp(&best_mmr) {
                    std::cmp::Ordering::Greater => true,
                    std::cmp::Ordering::Less => false,
                    std::cmp::Ordering::Equal => {
                        match relevance[*index].total_cmp(&best_relevance) {
                            std::cmp::Ordering::Greater => true,
                            std::cmp::Ordering::Less => false,
                            std::cmp::Ordering::Equal => {
                                documents[*index].doc_id < documents[best_index].doc_id
                            }
                        }
                    }
                },
            };
            if better {
                best = Some(candidate);
            }
        }
        let Some((index, _, _)) = best else {
            break;
        };
        order.push(index);
        remaining.retain(|candidate| *candidate != index);
    }

    Selection {
        order,
        similarities: similarities.computed,
    }
}

/// Lazily evaluated document-pair similarity with an exact work bound.
struct Similarities<'a> {
    vectors: &'a [Option<Vec<f32>>],
    shingles: &'a [BTreeSet<u64>],
    fallback: SimilarityFallback,
    cache: HashMap<(usize, usize), f64>,
    computed: usize,
}

impl Similarities<'_> {
    fn get(&mut self, left: usize, right: usize) -> f64 {
        let key = if left <= right {
            (left, right)
        } else {
            (right, left)
        };
        if let Some(value) = self.cache.get(&key) {
            return *value;
        }
        let value = match (&self.vectors[key.0], &self.vectors[key.1]) {
            (Some(left), Some(right)) => cosine(left, right),
            _ => match self.fallback {
                SimilarityFallback::JaccardShingles => {
                    jaccard(&self.shingles[key.0], &self.shingles[key.1])
                }
                SimilarityFallback::NoPenalty => 0.0,
            },
        };
        self.computed += 1;
        self.cache.insert(key, value);
        value
    }
}

/// Min-max relevance normalization over the candidate list, all-equal → 1.0.
fn min_max_relevance(documents: &[DocumentGroup]) -> Vec<f64> {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for document in documents {
        min = min.min(document.score);
        max = max.max(document.score);
    }
    if (max - min).abs() <= f64::EPSILON {
        return vec![1.0; documents.len()];
    }
    documents
        .iter()
        .map(|document| ((document.score - min) / (max - min)).clamp(0.0, 1.0))
        .collect()
}

/// Mean of each document's hydratable passage vectors (R51).
fn document_vectors(
    documents: &[DocumentGroup],
    vectors: Option<&HashMap<PassageId, Vec<f32>>>,
) -> Vec<Option<Vec<f32>>> {
    let Some(vectors) = vectors else {
        return vec![None; documents.len()];
    };
    documents
        .iter()
        .map(|document| {
            let mut sum: Vec<f64> = Vec::new();
            let mut count = 0_usize;
            for candidate in &document.candidates {
                let Some(vector) = candidate
                    .unit
                    .passage()
                    .and_then(|passage| vectors.get(&passage))
                else {
                    continue;
                };
                if sum.is_empty() {
                    sum.resize(vector.len(), 0.0);
                }
                if vector.len() != sum.len() {
                    continue;
                }
                for (slot, value) in sum.iter_mut().zip(vector) {
                    *slot += f64::from(*value);
                }
                count += 1;
            }
            if count == 0 {
                return None;
            }
            let divisor = count as f64;
            Some(
                sum.into_iter()
                    .map(|value| (value / divisor) as f32)
                    .collect(),
            )
        })
        .collect()
}

/// Cosine similarity clamped to `[0, 1]` (§5.6).
fn cosine(left: &[f32], right: &[f32]) -> f64 {
    if left.len() != right.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut left_norm = 0.0_f64;
    let mut right_norm = 0.0_f64;
    for (a, b) in left.iter().zip(right) {
        let a = f64::from(*a);
        let b = f64::from(*b);
        dot += a * b;
        left_norm += a * a;
        right_norm += b * b;
    }
    if left_norm <= 0.0 || right_norm <= 0.0 {
        return 0.0;
    }
    (dot / (left_norm.sqrt() * right_norm.sqrt())).clamp(0.0, 1.0)
}

/// A document's shingle set: word 3-grams of its candidate passages.
///
/// A passage shorter than three words contributes its folded token run as one
/// shingle, so two short passages still compare. Shingles are hashed with
/// FNV-1a, which is deterministic across platforms and processes.
fn document_shingles(document: &DocumentGroup, texts: &BTreeMap<UnitRef, &str>) -> BTreeSet<u64> {
    let mut shingles = BTreeSet::new();
    for candidate in &document.candidates {
        let Some(text) = texts.get(&candidate.unit) else {
            continue;
        };
        shingles.extend(passage_shingles(text));
    }
    shingles
}

fn passage_shingles(text: &str) -> BTreeSet<u64> {
    let folded = normalize::fold(text);
    let mut words = folded
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let mut shingles = BTreeSet::new();
    let Some(mut w0) = words.next() else {
        return shingles;
    };
    let Some(mut w1) = words.next() else {
        shingles.insert(fnv1a_words(&[w0]));
        return shingles;
    };
    let Some(mut w2) = words.next() else {
        shingles.insert(fnv1a_words(&[w0, w1]));
        return shingles;
    };
    shingles.insert(fnv1a_words(&[w0, w1, w2]));
    for next in words {
        w0 = w1;
        w1 = w2;
        w2 = next;
        shingles.insert(fnv1a_words(&[w0, w1, w2]));
    }
    shingles
}

/// Deterministic 64-bit FNV-1a hash over space-separated words with no
/// intermediate string allocation.
fn fnv1a_words(words: &[&str]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            hash ^= u64::from(b' ');
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for byte in word.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// Jaccard similarity of two shingle sets; an empty set scores 0.
fn jaccard(left: &BTreeSet<u64>, right: &BTreeSet<u64>) -> f64 {
    if left.is_empty() && right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;
    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// The aspects of a query that a passage has: its concepts by their places,
/// then its phrases (R53).
fn aspects(words: &QueryWords, phrases: &[String], text: &str) -> BTreeSet<usize> {
    let concepts = words.concepts_in(text);
    let quoted = phrases.iter().enumerate().filter_map(|(place, phrase)| {
        query::phrase_matches(text, std::slice::from_ref(phrase)).then_some(MAX_CONCEPTS + place)
    });
    (0..words.concepts())
        .filter(|place| concepts & (1 << place) != 0)
        .chain(quoted)
        .collect()
}

/// At most `limit` passages per document, further ones only for a new aspect.
///
/// The first passage is always shown; a later passage is shown only when it
/// covers a query aspect that no already-shown passage covers (R53). A
/// quoted-phrase match is never removed (R14), so it is shown even when it adds
/// no new aspect. The shown list keeps score order with the R8 tie-break.
fn limit_passages(
    candidates: &[Candidate],
    limit: usize,
    words: &QueryWords,
    phrases: &[String],
    protected_units: &HashSet<UnitRef>,
    texts: &BTreeMap<UnitRef, &str>,
) -> Vec<Candidate> {
    let mut shown: Vec<Candidate> = Vec::with_capacity(limit.min(candidates.len()));
    let mut covered: BTreeSet<usize> = BTreeSet::new();
    let mut shown_units: BTreeSet<UnitRef> = BTreeSet::new();

    // R14 first: a phrase-matching passage is a constraint, not a preference.
    for candidate in candidates {
        if shown.len() >= limit {
            break;
        }
        if !protected_units.contains(&candidate.unit) {
            continue;
        }
        let cover = texts
            .get(&candidate.unit)
            .map_or_else(BTreeSet::new, |text| aspects(words, phrases, text));
        covered.extend(cover);
        shown_units.insert(candidate.unit);
        shown.push(candidate.clone());
    }

    for candidate in candidates {
        if shown.len() >= limit {
            break;
        }
        if shown_units.contains(&candidate.unit) {
            continue;
        }
        let Some(text) = texts.get(&candidate.unit) else {
            continue;
        };
        let cover = aspects(words, phrases, text);
        let adds_aspect = cover.difference(&covered).next().is_some();
        if !shown.is_empty() && !adds_aspect {
            continue;
        }
        covered.extend(cover);
        shown_units.insert(candidate.unit);
        shown.push(candidate.clone());
    }

    shown.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.unit.cmp(&right.unit))
    });
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{Concept, ConceptKind, DocumentSignals, WordStart};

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

    fn document(doc: &str, score: f64, passages: &[i64]) -> DocumentGroup {
        DocumentGroup {
            doc_id: DocId::from(doc),
            candidates: passages
                .iter()
                .map(|passage| candidate(*passage, doc, score))
                .collect(),
            score,
            signals: DocumentSignals::default(),
            dropped: 0,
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

    fn no_protection() -> (HashSet<DocId>, HashSet<UnitRef>) {
        (HashSet::new(), HashSet::new())
    }

    fn config(lambda: f64) -> DiversityConfig {
        DiversityConfig {
            enabled: true,
            lambda,
            min_rel_ratio: 0.0,
            passages_per_document: 3,
            fallback_similarity: SimilarityFallback::NoPenalty,
        }
    }

    fn run(
        documents: Vec<DocumentGroup>,
        config: &DiversityConfig,
        vectors: Option<&HashMap<PassageId, Vec<f32>>>,
        texts: &BTreeMap<UnitRef, &str>,
        depth: usize,
    ) -> DiversityOutcome {
        let (protected_documents, protected_units) = no_protection();
        diversify(
            &DiversityInput {
                documents,
                depth,
                vectors,
                texts,
                words: &QueryWords::new(&[], &[]),
                phrases: &[],
                protected_documents: &protected_documents,
                protected_units: &protected_units,
            },
            config,
        )
    }

    fn order(outcome: &DiversityOutcome) -> Vec<&str> {
        outcome
            .documents
            .iter()
            .map(|document| document.doc_id.as_str())
            .collect()
    }

    /// Four documents with exact 2-D unit vectors; see the hand computation in
    /// `mmr_matches_reference_selection`.
    fn reference_fixture() -> (Vec<DocumentGroup>, HashMap<PassageId, Vec<f32>>) {
        let documents = vec![
            document("a", 1.0, &[1]),
            document("b", 0.8, &[2]),
            document("c", 0.6, &[3]),
            document("d", 0.4, &[4]),
        ];
        let vectors = HashMap::from([
            (PassageId(1), vec![1.0, 0.0]),
            (PassageId(2), vec![0.6, 0.8]),
            (PassageId(3), vec![0.0, 1.0]),
            (PassageId(4), vec![0.8, 0.6]),
        ]);
        (documents, vectors)
    }

    #[test]
    fn disabled_diversity_preserves_previous_order() {
        // SPEC-0010-R54: disabling diversity keeps the previous ordering.
        let input = vec![document("a", 0.9, &[1]), document("b", 0.8, &[2])];
        let config = DiversityConfig {
            enabled: false,
            ..DiversityConfig::default()
        };
        let texts = BTreeMap::from([(unit(1), "alpha"), (unit(2), "beta")]);
        let output = run(input.clone(), &config, None, &texts, 10);
        assert_eq!(output.documents, input);
        assert_eq!(output.similarity, SimilarityUsed::Disabled);
        assert_eq!(output.passages_limited, 0);
    }

    #[test]
    fn mmr_matches_reference_selection() {
        // SPEC-0010-R51. Hand computation with λ = 0.5, K=4 and exact cosine:
        // rel = {a:1, b:2/3, c:1/3, d:0}; sim(a,b)=0.6, sim(a,d)=0.8.
        // step 1: a (0.5); step 2: b 0.0333, c 0.1667, d −0.4  -> c;
        // step 3: b −0.0667, d −0.4                        -> b;
        // step 4: d.
        let (documents, vectors) = reference_fixture();
        let texts = BTreeMap::new();
        let outcome = run(documents, &config(0.5), Some(&vectors), &texts, 4);
        assert_eq!(order(&outcome), vec!["a", "c", "b", "d"]);
        assert_eq!(outcome.similarity, SimilarityUsed::Vector);
        // Pairs actually computed: (a,b), (a,c), (a,d), (b,c), (c,d), (b,d)
        // = 6, exactly the n·(n−1)/2 bound of R10 and never more.
        assert_eq!(outcome.similarities, 6);
    }

    #[test]
    fn mmr_uses_vector_similarity_when_available() {
        // SPEC-0010-R51: the vector penalty moves the similar b behind c.
        let (documents, vectors) = reference_fixture();
        let texts = BTreeMap::new();
        let outcome = run(documents.clone(), &config(0.5), Some(&vectors), &texts, 4);
        assert_eq!(outcome.similarity, SimilarityUsed::Vector);
        assert_eq!(order(&outcome), vec!["a", "c", "b", "d"]);
        // Without the penalty the order is pure relevance.
        let fallback = run(documents, &config(0.5), None, &texts, 4);
        assert_eq!(order(&fallback), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn mmr_falls_back_without_vectors() {
        // SPEC-0010-R51: jaccard shingles makes the near-duplicate b lose to the
        // dissimilar d once a is selected (λ = 0.5, sim(a,b) = 1).
        let documents = vec![
            document("a", 1.0, &[1]),
            document("b", 0.8, &[2]),
            document("c", 0.6, &[3]),
            document("d", 0.4, &[4]),
        ];
        let texts = BTreeMap::from([
            (unit(1), "annual records management policy supply agreement"),
            (unit(2), "annual records management policy supply agreement"),
            (
                unit(3),
                "routine cleaning maintenance filter replacement schedule",
            ),
            (
                unit(4),
                "business continuity incident handling plan emergency",
            ),
        ]);
        let mut config = config(0.5);
        config.fallback_similarity = SimilarityFallback::JaccardShingles;
        let outcome = run(documents, &config, None, &texts, 4);
        assert_eq!(outcome.similarity, SimilarityUsed::JaccardShingles);
        assert_eq!(order(&outcome), vec!["a", "c", "d", "b"]);
    }

    #[test]
    fn mmr_none_fallback_skips_the_penalty() {
        // SPEC-0010-R51: `none` is pure relevance, never an implicit penalty.
        let (documents, _) = reference_fixture();
        let texts = BTreeMap::new();
        let outcome = run(documents, &config(0.5), None, &texts, 4);
        assert_eq!(outcome.similarity, SimilarityUsed::NoPenalty);
        assert_eq!(order(&outcome), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn mmr_never_selects_below_relevance_floor() {
        // SPEC-0010-R52: normalized rel d = 0 is below 0.5 × best.
        let documents = vec![
            document("a", 1.0, &[1]),
            document("b", 0.9, &[2]),
            document("c", 0.1, &[3]),
        ];
        let mut config = config(0.8);
        config.min_rel_ratio = 0.5;
        let texts = BTreeMap::new();
        let outcome = run(documents, &config, None, &texts, 10);
        assert_eq!(order(&outcome), vec!["a", "b"]);
        assert_eq!(outcome.selected, 2);
    }

    #[test]
    fn mmr_returns_short_list_instead_of_padding() {
        // SPEC-0010-R52: an exhausted pool is a short list, never padding.
        let documents = vec![document("only", 1.0, &[1])];
        let texts = BTreeMap::from([(unit(1), "alpha")]);
        let outcome = run(documents, &config(0.8), None, &texts, 10);
        assert_eq!(order(&outcome), vec!["only"]);
        assert!(outcome.selected < 10);
    }

    #[test]
    fn mmr_floor_zero_candidate_selects_every_positive_relevance_document() {
        // SPEC-0010-R52, R57: the WP-4.9 report's floor-0 arm is a selectable
        // value; the initial 0.25 stays the default and shortens the list.
        let documents = vec![
            document("a", 1.0, &[1]),
            document("b", 0.5, &[2]),
            document("c", 0.1, &[3]),
            document("d", 0.0, &[4]),
        ];
        let texts = BTreeMap::new();
        let default = DiversityConfig {
            enabled: true,
            fallback_similarity: SimilarityFallback::NoPenalty,
            ..DiversityConfig::default()
        };
        assert_eq!(default.min_rel_ratio, 0.25);
        // Rel is min-max over {1.0, 0.5, 0.1, 0.0}: c (0.1) is below 0.25 and
        // d (0.0) is below it as well.
        let shortened = run(documents.clone(), &default, None, &texts, 10);
        assert_eq!(order(&shortened), vec!["a", "b"]);
        let candidate = DiversityConfig::floor_zero_candidate();
        assert_eq!(candidate.min_rel_ratio, 0.0);
        let full = run(documents, &candidate, None, &texts, 10);
        assert_eq!(full.selected, 4);
        assert_eq!(order(&full), vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn mmr_floor_zero_never_drops_a_document_another_floor_selects() {
        // Property (R52): lowering the relevance floor only ever adds
        // candidates, so a floor-0 pass is a superset of any positive floor.
        let mut state = 0x5eed_f100_u64;
        for trial in 0..20 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let count = 2 + (state >> 40) % 6;
            let documents: Vec<DocumentGroup> = (0..count)
                .map(|index| {
                    let score = ((state >> (index * 3)) % 100) as f64 / 100.0;
                    document(&format!("d{index:02}"), score, &[index as i64 + 1])
                })
                .collect();
            let texts = BTreeMap::new();
            let mut candidate = DiversityConfig::floor_zero_candidate();
            candidate.fallback_similarity = SimilarityFallback::NoPenalty;
            let floor_zero = run(documents.clone(), &candidate, None, &texts, count as usize);
            for floor in [0.1_f64, 0.25, 0.5, 0.75] {
                let mut stricter = candidate.clone();
                stricter.min_rel_ratio = floor;
                let selected = run(documents.clone(), &stricter, None, &texts, count as usize);
                for document in &selected.documents {
                    assert!(
                        floor_zero
                            .documents
                            .iter()
                            .any(|kept| kept.doc_id == document.doc_id),
                        "trial {trial} floor {floor}: {} was dropped at floor 0",
                        document.doc_id
                    );
                }
            }
        }
    }

    #[test]
    fn all_equal_scores_normalize_to_one() {
        // SPEC-0010-R51: a uniform candidate set does not zero every document.
        let documents = vec![
            document("a", 0.5, &[1]),
            document("b", 0.5, &[2]),
            document("c", 0.5, &[3]),
        ];
        let mut config = config(0.8);
        config.min_rel_ratio = 0.9;
        let texts = BTreeMap::new();
        let outcome = run(documents, &config, None, &texts, 10);
        assert_eq!(outcome.selected, 3);
        assert_eq!(order(&outcome), vec!["a", "b", "c"]);
    }

    #[test]
    fn per_document_passage_limit_is_enforced() {
        // SPEC-0010-R53: at most `passages_per_document` passages are shown.
        let documents = vec![document("a", 1.0, &[1, 2, 3, 4, 5])];
        let texts = BTreeMap::from([
            (unit(1), "alpha"),
            (unit(2), "alpha beta"),
            (unit(3), "gamma"),
            (unit(4), "delta"),
            (unit(5), "epsilon"),
        ]);
        let words = concepts(&[&["alpha"], &["beta"], &["gamma"], &["delta"], &["epsilon"]]);
        let (protected_documents, protected_units) = no_protection();
        let mut config = config(0.8);
        config.passages_per_document = 3;
        let outcome = diversify(
            &DiversityInput {
                documents,
                depth: 10,
                vectors: None,
                texts: &texts,
                words: &words,
                phrases: &[],
                protected_documents: &protected_documents,
                protected_units: &protected_units,
            },
            &config,
        );
        assert_eq!(outcome.documents[0].candidates.len(), 3);
        assert_eq!(outcome.passages_limited, 2);
        assert_eq!(outcome.documents[0].dropped, 2);
    }

    #[test]
    fn additional_passage_requires_new_aspect() {
        // SPEC-0010-R53: a later passage is shown only for a new query aspect.
        let documents = vec![document("a", 1.0, &[1, 2, 3])];
        let texts = BTreeMap::from([
            (unit(1), "alpha"),
            (unit(2), "alpha again"),    // no new aspect -> hidden
            (unit(3), "beta and alpha"), // new aspect -> shown
        ]);
        let (protected_documents, protected_units) = no_protection();
        let words = concepts(&[&["alpha"], &["beta"]]);
        let mut config = config(0.8);
        config.passages_per_document = 2;
        let outcome = diversify(
            &DiversityInput {
                documents,
                depth: 10,
                vectors: None,
                texts: &texts,
                words: &words,
                phrases: &[],
                protected_documents: &protected_documents,
                protected_units: &protected_units,
            },
            &config,
        );
        assert_eq!(
            outcome.documents[0]
                .candidates
                .iter()
                .map(|candidate| candidate.unit.id())
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(outcome.passages_limited, 1);
    }

    #[test]
    fn an_aspect_is_a_concept() {
        // SPEC-0010-R53, R78: the plural of a word that is shown is no new
        // aspect; another word and a quoted phrase are.
        let documents = vec![document("a", 1.0, &[1, 2, 3, 4])];
        let texts = BTreeMap::from([
            (unit(1), "o contrato"),
            (unit(2), "os contratos"),
            (unit(3), "o aluguel"),
            (unit(4), "contrato de 12 meses"),
        ]);
        let words = concepts(&[&["contrato", "contratos"], &["aluguel"]]);
        let phrases = ["de 12 meses".to_string()];
        let (protected_documents, protected_units) = no_protection();
        let mut config = config(0.8);
        config.passages_per_document = 4;
        let outcome = diversify(
            &DiversityInput {
                documents,
                depth: 10,
                vectors: None,
                texts: &texts,
                words: &words,
                phrases: &phrases,
                protected_documents: &protected_documents,
                protected_units: &protected_units,
            },
            &config,
        );
        let shown: Vec<i64> = outcome.documents[0]
            .candidates
            .iter()
            .map(|candidate| candidate.unit.id())
            .collect();
        assert_eq!(shown, [1, 3, 4]);
    }

    #[test]
    fn mmr_is_deterministic() {
        // SPEC-0010-R54: fixed config and candidate list -> same output.
        let (documents, vectors) = reference_fixture();
        let texts = BTreeMap::new();
        let first = run(documents.clone(), &config(0.5), Some(&vectors), &texts, 4);
        let second = run(documents, &config(0.5), Some(&vectors), &texts, 4);
        assert_eq!(first, second);
    }

    #[test]
    fn tie_break_is_document_id_ascending() {
        // SPEC-0010-R54 / R8: equal relevance and similarity break by ID.
        let documents = vec![
            document("c", 1.0, &[3]),
            document("a", 1.0, &[1]),
            document("b", 1.0, &[2]),
        ];
        let texts = BTreeMap::new();
        let outcome = run(documents, &config(0.8), None, &texts, 3);
        assert_eq!(order(&outcome), vec!["a", "b", "c"]);
    }

    #[test]
    fn top_one_is_preserved_for_every_lambda() {
        // Property (R51/R54): λ > 0 keeps the best document first; λ = 0 still
        // breaks the initial MMR tie by relevance, so the top-1 holds.
        let scores = [1.0, 0.95, 0.9, 0.7, 0.5, 0.2];
        for lambda in [0.0_f64, 0.01, 0.25, 0.5, 0.8, 1.0] {
            let documents: Vec<DocumentGroup> = scores
                .iter()
                .enumerate()
                .map(|(index, score)| {
                    document(&format!("d{index:02}"), *score, &[index as i64 + 1])
                })
                .collect();
            let texts = BTreeMap::new();
            let outcome = run(documents, &config(lambda), None, &texts, 10);
            assert_eq!(
                outcome.documents[0].doc_id.as_str(),
                "d00",
                "lambda={lambda}"
            );
        }
    }

    #[test]
    fn output_is_bounded_by_depth_and_passage_limit() {
        // Property (R10, R52, R53): bounded output on a seeded synthetic set.
        let mut state = 0x5eed_1234_u64;
        for trial in 0..20 {
            let mut documents = Vec::new();
            for index in 0..(trial + 1) {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let score = (state >> 40) as f64 / 1.0e6;
                let passages = (1..=6)
                    .map(|slot| i64::from(index * 6 + slot))
                    .collect::<Vec<_>>();
                documents.push(document(
                    &format!("doc-{index:02}"),
                    score,
                    passages.as_slice(),
                ));
            }
            let texts = BTreeMap::new();
            let mut config = config(0.8);
            config.passages_per_document = 2;
            let depth = (trial % 4 + 1) as usize;
            let candidates = documents.len();
            let outcome = run(documents, &config, None, &texts, depth);
            assert!(outcome.selected <= depth, "depth bound");
            assert_eq!(outcome.documents.len(), outcome.selected);
            let mut seen = BTreeSet::new();
            for document in &outcome.documents {
                assert!(seen.insert(document.doc_id.clone()), "duplicate document");
                assert!(
                    document.candidates.len() <= 2,
                    "passage limit exceeded: {}",
                    document.candidates.len()
                );
            }
            assert!(outcome.similarities <= candidates * candidates.saturating_sub(1) / 2);
        }
    }

    #[test]
    fn lambda_one_is_relevance_order_and_zero_spreads_the_list() {
        // SPEC-0010-R51: λ extremes are the documented pure objectives.
        let (documents, vectors) = reference_fixture();
        let texts = BTreeMap::new();
        let pure = run(documents.clone(), &config(1.0), Some(&vectors), &texts, 4);
        assert_eq!(order(&pure), vec!["a", "b", "c", "d"]);
        let spread = run(documents, &config(0.0), Some(&vectors), &texts, 4);
        assert_eq!(order(&spread)[0], "a");
        // After a, the least similar candidate (c, cosine 0) is chosen.
        assert_eq!(order(&spread)[1], "c");
    }

    #[test]
    fn protected_documents_and_passages_survive() {
        // SPEC-0010-R14: a phrase match is never removed by diversity or the
        // per-document limit.
        let documents = vec![
            document("a", 1.0, &[1, 2, 3, 4, 5]),
            document("b", 0.1, &[6]),
        ];
        let texts = BTreeMap::from([
            (unit(1), "alpha"),
            (unit(2), "alpha beta"),
            (unit(3), "gamma"),
            (unit(4), "QUOTED PHRASE here"),
            (unit(5), "delta"),
            (unit(6), "epsilon"),
        ]);
        let protected_documents = HashSet::from([DocId::from("b")]);
        let protected_units = HashSet::from([unit(4)]);
        let words = concepts(&[&["alpha"]]);
        let mut config = config(0.8);
        config.passages_per_document = 2;
        config.min_rel_ratio = 0.0;
        let outcome = diversify(
            &DiversityInput {
                documents,
                depth: 10,
                vectors: None,
                texts: &texts,
                words: &words,
                phrases: &[],
                protected_documents: &protected_documents,
                protected_units: &protected_units,
            },
            &config,
        );
        assert!(order(&outcome).contains(&"b"));
        assert!(
            outcome
                .documents
                .iter()
                .find(|document| document.doc_id == "a")
                .expect("document a")
                .candidates
                .iter()
                .any(|candidate| candidate.unit.id() == 4)
        );
    }
}
