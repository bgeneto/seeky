//! Passage and document near-duplicate handling (SPEC-0010 §5.4, R28–R33;
//! WP-4.5).
//!
//! Three rules run in the document layer's fixed order:
//!
//! 1. [`dedupe_passages`] collapses passages that share a recorded content hash
//!    and, when the caller can hydrate vectors, passages whose cosine is at or
//!    above the configured threshold (R31). It is idempotent and keeps the
//!    best-scored member.
//! 2. [`down_weight_boilerplate`] multiplies the score of a passage whose
//!    recorded hash occurs in at least `dedupe.boilerplate_df_threshold`
//!    distinct documents; it never removes the passage (R32).
//! 3. [`collapse_documents`] collapses exact duplicates by recorded content
//!    hash and near duplicates by SimHash within the extension and size-ratio
//!    guards, choosing the canonical member by score, freshness, path quality,
//!    then document ID (R28, R29); a collapsed alternate stays reachable
//!    through the cluster on its canonical result (R33).
//!
//! A missing digest is never guessed: the document is unique and counted
//! (R30), and the cosine rule is skipped and counted when no vector is
//! available (R31). A disabled stage is a pure passthrough with zero counters
//! (R12).

use super::group::Candidate;
use seeky_core::{DedupeConfig, DocId, DocumentDigest, PassageId};
use std::collections::{HashMap, HashSet};

/// Why a document was collapsed into a canonical result (R33).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollapseReason {
    /// The pair recorded the same content hash (R28).
    Exact,
    /// The pair's recorded SimHashes are within the Hamming threshold (R29).
    Near,
}

impl CollapseReason {
    /// Stable label for the diagnostics and the report.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Near => "near",
        }
    }
}

/// One canonical result with the alternates it hides (R33).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateCluster {
    /// Result that is returned.
    pub canonical: DocId,
    /// Collapsed results, reachable through this cluster.
    pub alternates: Vec<DocId>,
    /// What merged the alternates into the canonical.
    pub reason: CollapseReason,
}

/// One ranked document as the collapse sees it.
#[derive(Clone, Copy, Debug)]
pub struct ScoredDocument<'a> {
    /// Document identifier.
    pub doc_id: &'a str,
    /// Aggregated document score used for the canonical choice.
    pub score: f64,
}

/// Counters of one document-collapse pass.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CollapseReport {
    /// Documents hidden by an equal content hash.
    pub exact_collapsed: usize,
    /// Documents hidden by SimHash.
    pub near_collapsed: usize,
    /// Documents whose identity records neither digest.
    pub missing_digest: usize,
}

/// Result of one document-collapse pass.
#[derive(Clone, Debug, PartialEq)]
pub struct CollapseOutcome {
    /// Canonical document IDs in the caller's (ranked) order. A collapsed
    /// alternate never appears here (R33).
    pub kept: Vec<DocId>,
    /// Canonical results with their hidden alternates.
    pub clusters: Vec<DuplicateCluster>,
    /// Counters by reason.
    pub report: CollapseReport,
}

impl CollapseOutcome {
    /// The canonical document IDs that are not in `ranked`'s order, for the
    /// pipeline's hit filter.
    #[must_use]
    pub fn hidden(&self, ranked: &[ScoredDocument<'_>]) -> HashSet<DocId> {
        let kept: HashSet<&str> = self.kept.iter().map(String::as_str).collect();
        ranked
            .iter()
            .filter(|document| !kept.contains(document.doc_id))
            .map(|document| document.doc_id.to_string())
            .collect()
    }
}

/// Result of one passage-dedupe pass.
#[derive(Clone, Debug, PartialEq)]
pub struct DedupeOutcome {
    /// Surviving candidates, in their input order, with the best-scored
    /// member of each duplicate cluster.
    pub candidates: Vec<Candidate>,
    /// Passage counters for the diagnostics.
    pub passage_collapsed: usize,
    /// Passages whose cosine rule was skipped because no vector was available.
    pub passage_vector_unavailable: usize,
}

/// Collapse passages that share a recorded content hash or a hydrated vector
/// at or above `dedupe.passage_cosine_threshold`, keeping the best-scored
/// member (R31).
///
/// Duplicate clusters are the transitive closure of both rules, so the output
/// carries at most one member per cluster and a second pass collapses nothing.
/// `vectors` is the active text generation's hydrated vectors keyed by
/// passage; `None` or a missing entry makes the cosine rule inapplicable and
/// is counted, never guessed.
#[must_use]
pub fn dedupe_passages(
    candidates: &[Candidate],
    config: &DedupeConfig,
    vectors: Option<&HashMap<PassageId, Vec<f32>>>,
) -> DedupeOutcome {
    let mut passage_collapsed = 0;
    let mut passage_vector_unavailable = 0;
    if !config.enabled || candidates.len() < 2 {
        return DedupeOutcome {
            candidates: candidates.to_vec(),
            passage_collapsed,
            passage_vector_unavailable,
        };
    }

    let mut parent: Vec<usize> = (0..candidates.len()).collect();
    let mut by_hash: HashMap<[u8; 32], usize> = HashMap::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if let Some(hash) = candidate.content_hash
            && let Some(first) = by_hash.insert(hash, index)
        {
            union(&mut parent, first, index);
        }
    }

    if let Some(threshold) = config.passage_cosine_threshold {
        let mut compared: Vec<usize> = Vec::with_capacity(candidates.len());
        for (index, candidate) in candidates.iter().enumerate() {
            let vector = vectors.and_then(|vectors| vectors.get(&candidate.passage));
            let Some(vector) = vector else {
                passage_vector_unavailable += 1;
                continue;
            };
            if vector.iter().any(|value| !value.is_finite()) {
                passage_vector_unavailable += 1;
                continue;
            }
            for &other in &compared {
                let other_vector = vectors
                    .and_then(|vectors| vectors.get(&candidates[other].passage))
                    .expect("only hydrated passages enter the comparison");
                if cosine(vector, other_vector) >= threshold {
                    union(&mut parent, other, index);
                }
            }
            compared.push(index);
        }
    }

    // Keep the best-scored member of each cluster: score descending, then
    // passage ID ascending (R8/R31).
    let mut best: HashMap<usize, usize> = HashMap::new();
    for index in 0..candidates.len() {
        let root = find(&mut parent, index);
        match best.get(&root) {
            Some(&current)
                if !better(
                    candidates[index].score,
                    candidates[index].passage,
                    candidates[current].score,
                    candidates[current].passage,
                ) => {}
            _ => {
                best.insert(root, index);
            }
        }
    }
    let winners: HashSet<usize> = best.values().copied().collect();
    let kept: Vec<Candidate> = candidates
        .iter()
        .enumerate()
        .filter(|(index, _)| winners.contains(index))
        .map(|(_, candidate)| candidate.clone())
        .collect();
    passage_collapsed = candidates.len() - kept.len();
    DedupeOutcome {
        candidates: kept,
        passage_collapsed,
        passage_vector_unavailable,
    }
}

/// Multiply the score of every boilerplate passage by
/// `dedupe.boilerplate_factor` and return how many were down-weighted (R32).
///
/// A passage is boilerplate when its recorded content hash occurs in at least
/// `dedupe.boilerplate_df_threshold` distinct documents. The rule only changes
/// the score; it never removes the passage. With the stage disabled, or with
/// no frequencies, nothing changes and zero is returned.
pub fn down_weight_boilerplate(
    candidates: &mut [Candidate],
    config: &DedupeConfig,
    frequencies: &HashMap<[u8; 32], u32>,
) -> usize {
    if !config.enabled {
        return 0;
    }
    let threshold = u32::try_from(config.boilerplate_df_threshold).unwrap_or(u32::MAX);
    let mut down_weighted = 0;
    for candidate in candidates.iter_mut() {
        let Some(hash) = candidate.content_hash else {
            continue;
        };
        if frequencies.get(&hash).copied().unwrap_or(0) >= threshold {
            candidate.score *= config.boilerplate_factor;
            down_weighted += 1;
        }
    }
    down_weighted
}

/// Collapse exact and near-duplicate documents into one canonical result each
/// (R28, R29, R30, R33).
///
/// `ranked` is the aggregated document order; `digests` is what the index
/// recorded for each document (an absent entry is a missing digest). The
/// canonical member of a cluster is chosen by score descending, indexed
/// modified time newest first, path quality (fewest relative-path components,
/// then shortest path in bytes, then byte-wise ascending), then document ID
/// ascending.
///
/// A document in `protected` (a quoted-phrase match, R14) is never hidden, and
/// a cluster that contains one is not collapsed at all, so the phrase rule
/// keeps precedence over dedupe.
#[must_use]
pub fn collapse_documents(
    ranked: &[ScoredDocument<'_>],
    digests: &HashMap<DocId, DocumentDigest>,
    config: &DedupeConfig,
    protected: &HashSet<DocId>,
) -> CollapseOutcome {
    let mut report = CollapseReport::default();
    if !config.enabled {
        return CollapseOutcome {
            kept: ranked
                .iter()
                .map(|document| document.doc_id.to_string())
                .collect(),
            clusters: Vec::new(),
            report,
        };
    }

    // One identity per ranked document; an absent row is the R30 missing
    // digest and can never collapse.
    let identities: Vec<DocumentDigest> = ranked
        .iter()
        .map(|document| match digests.get(document.doc_id) {
            Some(digest) => digest.clone(),
            None => DocumentDigest {
                doc_id: document.doc_id.to_string(),
                content_hash: None,
                simhash: None,
                ext: String::new(),
                size: 0,
                modified_ns: 0,
                rel_path: String::new(),
                version_group: None,
                duplicate_cluster: None,
            },
        })
        .collect();

    // Canonical order: the R28 key over the ranked set.
    let mut order: Vec<usize> = (0..ranked.len()).collect();
    order.sort_by(|&left, &right| {
        canonical_order(
            ranked[left],
            &identities[left],
            ranked[right],
            &identities[right],
        )
    });

    let mut cluster_of: Vec<Option<usize>> = vec![None; ranked.len()];
    let mut clusters: Vec<DuplicateCluster> = Vec::new();
    let mut exact: Vec<usize> = Vec::new();

    for &index in &order {
        let identity = &identities[index];
        if identity.content_hash.is_none() && identity.simhash.is_none() {
            report.missing_digest += 1;
            continue;
        }
        if protected.contains(ranked[index].doc_id) {
            continue;
        }
        let Some(hash) = identity.content_hash else {
            continue;
        };
        match exact
            .iter()
            .copied()
            .find(|&canonical| identities[canonical].content_hash == Some(hash))
        {
            Some(canonical) if same_identity(&identities[canonical], identity) => {
                let cluster = cluster_of[canonical].unwrap_or_else(|| {
                    clusters.push(DuplicateCluster {
                        canonical: ranked[canonical].doc_id.to_string(),
                        alternates: Vec::new(),
                        reason: CollapseReason::Exact,
                    });
                    let position = clusters.len() - 1;
                    cluster_of[canonical] = Some(position);
                    position
                });
                clusters[cluster]
                    .alternates
                    .push(ranked[index].doc_id.to_string());
                cluster_of[index] = Some(cluster);
                report.exact_collapsed += 1;
            }
            _ => exact.push(index),
        }
    }

    // Near duplicates: compare the remaining documents with each canonical
    // that precedes them in canonical order. Chaining is deliberately not
    // applied, so the guard is checked against a real recorded pair, not a
    // transitive closure.
    let mut position = vec![0_usize; ranked.len()];
    for (rank, &index) in order.iter().enumerate() {
        position[index] = rank;
    }
    if let Some(threshold) = config.simhash_hamming_threshold {
        for &index in &order {
            if cluster_of[index].is_some() || protected.contains(ranked[index].doc_id) {
                continue;
            }
            let Some(_simhash) = identities[index].simhash.filter(|value| *value != 0) else {
                continue;
            };
            for &canonical in &exact {
                if position[canonical] >= position[index] {
                    continue;
                }
                let candidate = &identities[canonical];
                if !near_pair_allowed(candidate, &identities[index], config, threshold) {
                    continue;
                }
                let cluster = cluster_of[canonical].unwrap_or_else(|| {
                    clusters.push(DuplicateCluster {
                        canonical: ranked[canonical].doc_id.to_string(),
                        alternates: Vec::new(),
                        reason: CollapseReason::Near,
                    });
                    let position = clusters.len() - 1;
                    cluster_of[canonical] = Some(position);
                    position
                });
                clusters[cluster]
                    .alternates
                    .push(ranked[index].doc_id.to_string());
                cluster_of[index] = Some(cluster);
                report.near_collapsed += 1;
                break;
            }
        }
    }

    let kept: Vec<DocId> = ranked
        .iter()
        .enumerate()
        .filter(|(index, document)| match cluster_of[*index] {
            None => true,
            Some(cluster) => clusters[cluster].canonical == document.doc_id,
        })
        .map(|(_, document)| document.doc_id.to_string())
        .collect();
    CollapseOutcome {
        kept,
        clusters,
        report,
    }
}

/// The R8/R28 total order: score, freshness, path quality, document ID.
fn canonical_order(
    left: ScoredDocument<'_>,
    left_identity: &DocumentDigest,
    right: ScoredDocument<'_>,
    right_identity: &DocumentDigest,
) -> std::cmp::Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| right_identity.modified_ns.cmp(&left_identity.modified_ns))
        .then_with(|| {
            path_components(&left_identity.rel_path).cmp(&path_components(&right_identity.rel_path))
        })
        .then_with(|| {
            left_identity
                .rel_path
                .len()
                .cmp(&right_identity.rel_path.len())
        })
        .then_with(|| left_identity.rel_path.cmp(&right_identity.rel_path))
        .then_with(|| left.doc_id.cmp(right.doc_id))
}

fn path_components(rel_path: &str) -> usize {
    rel_path
        .split('/')
        .filter(|component| !component.is_empty())
        .count()
}

/// Whether two documents may collapse: a versioned document is never a
/// near-duplicate of another (R29's `version_group_members_never_collapse`),
/// and a recorded duplicate-cluster label must agree on both sides.
fn same_identity(left: &DocumentDigest, right: &DocumentDigest) -> bool {
    left.version_group.is_none()
        && right.version_group.is_none()
        && same_label(&left.duplicate_cluster, &right.duplicate_cluster)
}

/// The R29 near-duplicate guard: same recorded extension, size ratio at or
/// below the configured maximum, Hamming distance at or below the threshold,
/// and the same labeled identity.
fn near_pair_allowed(
    canonical: &DocumentDigest,
    candidate: &DocumentDigest,
    config: &DedupeConfig,
    threshold: u32,
) -> bool {
    let (Some(left), Some(right)) = (canonical.simhash, candidate.simhash) else {
        return false;
    };
    if !canonical.ext.eq_ignore_ascii_case(&candidate.ext) {
        return false;
    }
    let (small, large) = if canonical.size <= candidate.size {
        (canonical.size, candidate.size)
    } else {
        (candidate.size, canonical.size)
    };
    if small <= 0 {
        return false;
    }
    let ratio = (large as f64) / (small as f64);
    if !ratio.is_finite() || ratio > config.max_size_ratio {
        return false;
    }
    (left ^ right).count_ones() <= threshold && same_identity(canonical, candidate)
}

/// A labeled version group or duplicate cluster must agree on both sides; one
/// labeled side against an unlabeled one is a difference, never a match.
fn same_label(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn better(score: f64, passage: PassageId, other_score: f64, other_passage: PassageId) -> bool {
    score
        .total_cmp(&other_score)
        .then_with(|| other_passage.cmp(&passage))
        .is_gt()
}

fn cosine(left: &[f32], right: &[f32]) -> f64 {
    if left.len() != right.len() {
        return f64::NEG_INFINITY;
    }
    let mut dot = 0.0_f64;
    let mut left_norm = 0.0_f64;
    let mut right_norm = 0.0_f64;
    for (left, right) in left.iter().zip(right) {
        let left = f64::from(*left);
        let right = f64::from(*right);
        dot += left * right;
        left_norm += left * left;
        right_norm += right * right;
    }
    let denominator = left_norm.sqrt() * right_norm.sqrt();
    if denominator == 0.0 || !denominator.is_finite() {
        return f64::NEG_INFINITY;
    }
    dot / denominator
}

fn find(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn union(parent: &mut [usize], left: usize, right: usize) {
    let left_root = find(parent, left);
    let right_root = find(parent, right);
    if left_root != right_root {
        parent[right_root] = left_root;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(value: u8) -> [u8; 32] {
        [value; 32]
    }

    fn candidate(passage: i64, doc: &str, score: f64, hash: Option<[u8; 32]>) -> Candidate {
        Candidate {
            passage: PassageId(passage),
            doc_id: doc.to_string(),
            score,
            ranks: Vec::new(),
            content_hash: hash,
        }
    }

    fn digest(
        doc: &str,
        content_hash: Option<[u8; 32]>,
        simhash: Option<u64>,
        ext: &str,
        size: i64,
        modified_ns: i64,
        rel_path: &str,
    ) -> DocumentDigest {
        DocumentDigest {
            doc_id: doc.to_string(),
            content_hash,
            simhash,
            ext: ext.to_string(),
            size,
            modified_ns,
            rel_path: rel_path.to_string(),
            version_group: None,
            duplicate_cluster: None,
        }
    }

    fn digests(entries: Vec<DocumentDigest>) -> HashMap<DocId, DocumentDigest> {
        entries
            .into_iter()
            .map(|digest| (digest.doc_id.clone(), digest))
            .collect()
    }

    fn near_config(threshold: u32) -> DedupeConfig {
        DedupeConfig {
            simhash_hamming_threshold: Some(threshold),
            ..DedupeConfig::default()
        }
    }

    fn scored(doc_id: &str, score: f64) -> ScoredDocument<'_> {
        ScoredDocument { doc_id, score }
    }

    // --- Passage rules (R31, R32) -----------------------------------------

    #[test]
    fn passage_dedupe_is_idempotent() {
        // SPEC-0010-R31: applying the stage twice yields the same list.
        let config = DedupeConfig::default();
        let input = vec![
            candidate(1, "a", 0.9, Some(hash(7))),
            candidate(2, "a", 0.8, Some(hash(7))),
            candidate(3, "b", 0.7, Some(hash(8))),
            candidate(4, "c", 0.6, None),
            candidate(5, "c", 0.5, Some(hash(9))),
        ];
        let once = dedupe_passages(&input, &config, None);
        let twice = dedupe_passages(&once.candidates, &config, None);
        assert_eq!(once.candidates, twice.candidates);
        assert_eq!(once.passage_collapsed, 1);
        assert_eq!(twice.passage_collapsed, 0);
    }

    #[test]
    fn passage_dedupe_keeps_the_best_scored_member() {
        // SPEC-0010-R31: keep the best-scored member, not the first one.
        let config = DedupeConfig::default();
        let input = vec![
            candidate(1, "a", 0.2, Some(hash(7))),
            candidate(2, "a", 0.8, Some(hash(7))),
        ];
        let outcome = dedupe_passages(&input, &config, None);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(outcome.candidates[0].passage.0, 2);
        assert_eq!(outcome.passage_collapsed, 1);
    }

    #[test]
    fn unhashed_passages_stay_unique_and_are_not_documents() {
        // SPEC-0010-R31: no recorded hash is never a collapse. R30's counted
        // missing digest is the document rule, not a passage counter.
        let config = DedupeConfig::default();
        let input = vec![candidate(1, "a", 0.9, None), candidate(2, "a", 0.8, None)];
        let outcome = dedupe_passages(&input, &config, None);
        assert_eq!(outcome.candidates.len(), 2);
        assert_eq!(outcome.passage_collapsed, 0);
    }

    #[test]
    fn passage_cosine_threshold_is_enforced() {
        // SPEC-0010-R31 with fake vector hydration.
        let config = DedupeConfig {
            passage_cosine_threshold: Some(0.95),
            ..DedupeConfig::default()
        };
        let input = vec![
            candidate(1, "a", 0.6, None),
            candidate(2, "a", 0.9, None),
            candidate(3, "b", 0.7, None),
        ];
        let vectors = HashMap::from([
            (PassageId(1), vec![1.0, 0.0, 0.0]),
            (PassageId(2), vec![2.0, 0.0, 0.0]),
            (PassageId(3), vec![0.0, 1.0, 0.0]),
        ]);
        let outcome = dedupe_passages(&input, &config, Some(&vectors));
        assert_eq!(outcome.candidates.len(), 2);
        assert_eq!(
            outcome.candidates[0].passage.0, 2,
            "the best-scored similar member survives"
        );
        assert_eq!(outcome.passage_collapsed, 1);
        assert_eq!(outcome.passage_vector_unavailable, 0);
    }

    #[test]
    fn passage_cosine_rule_is_skipped_and_counted_without_vectors() {
        // SPEC-0010-R31: the rule is skipped and counted, never guessed.
        let config = DedupeConfig {
            passage_cosine_threshold: Some(0.95),
            ..DedupeConfig::default()
        };
        let input = vec![
            candidate(1, "a", 0.9, Some(hash(7))),
            candidate(2, "a", 0.8, Some(hash(8))),
        ];
        let outcome = dedupe_passages(&input, &config, None);
        assert_eq!(outcome.passage_vector_unavailable, 2);
        assert_eq!(outcome.candidates.len(), 2);
        assert_eq!(outcome.passage_collapsed, 0);
    }

    #[test]
    fn boilerplate_passage_is_down_weighted_not_removed() {
        // SPEC-0010-R32.
        let config = DedupeConfig {
            boilerplate_df_threshold: 3,
            boilerplate_factor: 0.5,
            ..DedupeConfig::default()
        };
        let mut input = vec![
            candidate(1, "a", 1.0, Some(hash(7))),
            candidate(2, "b", 1.0, Some(hash(8))),
        ];
        let frequencies = HashMap::from([(hash(7), 3_u32), (hash(8), 2_u32)]);
        let count = down_weight_boilerplate(&mut input, &config, &frequencies);
        assert_eq!(count, 1);
        assert_eq!(input.len(), 2, "the rule never removes a passage");
        assert!((input[0].score - 0.5).abs() < f64::EPSILON);
        assert!((input[1].score - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn boilerplate_down_weight_never_increases_score() {
        // SPEC-0010-R32, property style: a seeded sweep of factors and
        // frequencies never raises a score and never drops a candidate.
        let factors = [0.0, 0.25, 0.5, 0.75, 1.0];
        let mut seed = 0x5eed_u64;
        for factor in factors {
            for _ in 0..32 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let frequency = u32::try_from(seed % 16).unwrap_or(0);
                let threshold = usize::try_from(seed % 12).unwrap_or(0) + 1;
                let config = DedupeConfig {
                    boilerplate_df_threshold: threshold,
                    boilerplate_factor: factor,
                    ..DedupeConfig::default()
                };
                let score = f64::from(u32::try_from(seed % 1000).unwrap_or(0)) / 1000.0;
                let mut input = vec![candidate(1, "a", score, Some(hash(1)))];
                let frequencies = HashMap::from([(hash(1), frequency)]);
                down_weight_boilerplate(&mut input, &config, &frequencies);
                assert_eq!(input.len(), 1);
                assert!(input[0].score <= score, "down-weight never raises a score");
                assert!(input[0].score >= 0.0);
            }
        }
    }

    #[test]
    fn disabled_dedupe_is_a_pure_passthrough() {
        // SPEC-0010-R12.
        let config = DedupeConfig {
            enabled: false,
            ..DedupeConfig::default()
        };
        let input = vec![
            candidate(1, "a", 0.9, Some(hash(7))),
            candidate(2, "a", 0.8, Some(hash(7))),
        ];
        let outcome = dedupe_passages(&input, &config, None);
        assert_eq!(outcome.candidates, input);
        assert_eq!(outcome.passage_collapsed, 0);
        assert_eq!(outcome.passage_vector_unavailable, 0);
        let ranked = vec![scored("a", 0.9), scored("b", 0.8)];
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(1), "md", 10, 1, "a.md"),
            digest("b", Some(hash(2)), Some(1), "md", 10, 1, "b.md"),
        ]);
        let collapse = collapse_documents(&ranked, &entries, &config, &HashSet::new());
        assert_eq!(collapse.kept, vec!["a".to_string(), "b".to_string()]);
        assert!(collapse.clusters.is_empty());
        assert_eq!(collapse.report, CollapseReport::default());
    }

    // --- Document rules (R28-R30, R33) ------------------------------------

    #[test]
    fn exact_duplicates_collapse_to_one_result() {
        // SPEC-0010-R28.
        let ranked = vec![scored("a", 0.9), scored("b", 0.8), scored("c", 0.7)];
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(1), "md", 10, 1, "a.md"),
            digest("b", Some(hash(1)), Some(1), "md", 10, 1, "b.md"),
            digest("c", Some(hash(2)), Some(2), "md", 10, 1, "c.md"),
        ]);
        let outcome =
            collapse_documents(&ranked, &entries, &DedupeConfig::default(), &HashSet::new());
        assert_eq!(outcome.kept, vec!["a", "c"]);
        assert_eq!(outcome.report.exact_collapsed, 1);
        assert_eq!(outcome.report.near_collapsed, 0);
    }

    #[test]
    fn canonical_choice_order_is_score_freshness_path_id() {
        // SPEC-0010-R28: score, freshness, component count, path bytes,
        // byte-wise path, then document ID.
        let config = DedupeConfig::default();
        let cases: Vec<(Vec<DocumentDigest>, &str)> = vec![
            (
                vec![
                    digest("old", Some(hash(1)), Some(1), "md", 10, 100, "a.md"),
                    digest("new", Some(hash(1)), Some(1), "md", 10, 200, "a.md"),
                ],
                "new",
            ),
            (
                vec![
                    digest("deep", Some(hash(1)), Some(1), "md", 10, 100, "x/y/z.md"),
                    digest("shallow", Some(hash(1)), Some(1), "md", 10, 100, "z.md"),
                ],
                "shallow",
            ),
            (
                vec![
                    digest(
                        "long",
                        Some(hash(1)),
                        Some(1),
                        "md",
                        10,
                        100,
                        "reports/a.md",
                    ),
                    digest("short", Some(hash(1)), Some(1), "md", 10, 100, "a/b.md"),
                ],
                "short",
            ),
            (
                vec![
                    digest("z", Some(hash(1)), Some(1), "md", 10, 100, "b.md"),
                    digest("a", Some(hash(1)), Some(1), "md", 10, 100, "a.md"),
                ],
                "a",
            ),
            (
                vec![
                    digest("z", Some(hash(1)), Some(1), "md", 10, 100, "same.md"),
                    digest("a", Some(hash(1)), Some(1), "md", 10, 100, "same.md"),
                ],
                "a",
            ),
        ];
        for (entries, expected) in cases {
            let map: HashMap<DocId, DocumentDigest> = entries
                .iter()
                .map(|entry| (entry.doc_id.clone(), entry.clone()))
                .collect();
            let ranked: Vec<ScoredDocument<'_>> = entries
                .iter()
                .map(|entry| ScoredDocument {
                    doc_id: &entry.doc_id,
                    score: 1.0,
                })
                .collect();
            let outcome = collapse_documents(&ranked, &map, &config, &HashSet::new());
            assert_eq!(
                outcome.kept,
                vec![expected.to_string()],
                "canonical choice must follow the R28 key"
            );
        }
    }

    #[test]
    fn simhash_within_threshold_collapses() {
        // SPEC-0010-R29.
        let config = near_config(4);
        let ranked = vec![scored("a", 1.0), scored("b", 0.9)];
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(0b1010), "md", 10, 1, "a.md"),
            digest("b", Some(hash(2)), Some(0b1000), "md", 10, 1, "b.md"),
        ]);
        let outcome = collapse_documents(&ranked, &entries, &config, &HashSet::new());
        assert_eq!(outcome.report.near_collapsed, 1);
        assert_eq!(outcome.kept, vec!["a"]);
    }

    #[test]
    fn simhash_below_threshold_does_not_collapse() {
        // SPEC-0010-R29.
        let config = near_config(2);
        let ranked = vec![scored("a", 1.0), scored("b", 0.9)];
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(0b1010_1010), "md", 10, 1, "a.md"),
            digest("b", Some(hash(2)), Some(0b0101_0101), "md", 10, 1, "b.md"),
        ]);
        let outcome = collapse_documents(&ranked, &entries, &config, &HashSet::new());
        assert_eq!(outcome.report.near_collapsed, 0);
        assert_eq!(outcome.kept, vec!["a", "b"]);
    }

    #[test]
    fn collapse_never_crosses_extension_or_size_ratio() {
        // SPEC-0010-R29: the ratio is max(size) / min(size), so the guard is
        // symmetric and always at or above 1.
        let config = near_config(64);
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(7), "md", 100, 1, "a.md"),
            digest("b", Some(hash(2)), Some(7), "txt", 100, 1, "b.txt"),
            digest("c", Some(hash(3)), Some(7), "md", 200, 1, "c.md"),
            digest("d", Some(hash(4)), Some(7), "md", 101, 1, "d.md"),
        ]);
        let ranked = vec![
            scored("a", 1.0),
            scored("b", 0.9),
            scored("c", 0.8),
            scored("d", 0.7),
        ];
        let outcome = collapse_documents(&ranked, &entries, &config, &HashSet::new());
        // b differs in extension; c is a 2.0 ratio; d is within 1.01.
        assert_eq!(outcome.kept, vec!["a", "b", "c"]);
        assert_eq!(outcome.report.near_collapsed, 1);
        assert!((200.0_f64 / 100.0) > config.max_size_ratio);
    }

    #[test]
    fn version_group_members_never_collapse() {
        // SPEC-0010-R29: a labeled version is never a near-duplicate, even
        // inside the same group; an unlabeled document against a versioned one
        // is a different identity too.
        let config = near_config(64);
        let mut first = digest("v1", Some(hash(1)), Some(7), "md", 100, 1, "v1.md");
        first.version_group = Some("group".to_string());
        let mut second = digest("v2", Some(hash(2)), Some(7), "md", 100, 1, "v2.md");
        second.version_group = Some("group".to_string());
        let third = digest("v3", Some(hash(3)), Some(7), "md", 100, 1, "v3.md");
        let ranked = vec![scored("v1", 1.0), scored("v2", 0.9), scored("v3", 0.8)];
        let outcome = collapse_documents(
            &ranked,
            &digests(vec![first, second, third]),
            &config,
            &HashSet::new(),
        );
        assert_eq!(outcome.kept, vec!["v1", "v2", "v3"]);
        assert_eq!(outcome.report.near_collapsed, 0);

        let mut other = digest("v1", Some(hash(1)), Some(7), "md", 100, 1, "v1.md");
        other.version_group = Some("group".to_string());
        let mut different = digest("v2", Some(hash(1)), Some(7), "md", 100, 1, "v2.md");
        different.version_group = Some("other".to_string());
        let outcome = collapse_documents(
            &[scored("v1", 1.0), scored("v2", 0.9)],
            &digests(vec![other, different]),
            &config,
            &HashSet::new(),
        );
        assert_eq!(outcome.kept, vec!["v1", "v2"]);
        assert_eq!(outcome.report.exact_collapsed, 0);
        assert_eq!(outcome.report.near_collapsed, 0);
    }

    #[test]
    fn missing_digest_is_treated_as_unique_and_counted() {
        // SPEC-0010-R30: no content hash and no SimHash is never a collapse.
        let ranked = vec![scored("a", 1.0), scored("b", 0.9)];
        let outcome =
            collapse_documents(&ranked, &HashMap::new(), &near_config(64), &HashSet::new());
        assert_eq!(outcome.kept, vec!["a", "b"]);
        assert_eq!(outcome.report.missing_digest, 2);
        assert_eq!(outcome.report.exact_collapsed, 0);
        assert_eq!(outcome.report.near_collapsed, 0);
    }

    #[test]
    fn collapsed_alternates_are_hidden_and_reachable() {
        // SPEC-0010-R33.
        let ranked = vec![scored("a", 0.9), scored("a-copy", 0.8)];
        let entries = digests(vec![
            digest("a", Some(hash(1)), Some(1), "md", 10, 1, "a.md"),
            digest("a-copy", Some(hash(1)), Some(1), "md", 10, 1, "copies/a.md"),
        ]);
        let outcome =
            collapse_documents(&ranked, &entries, &DedupeConfig::default(), &HashSet::new());
        assert!(
            !outcome.kept.contains(&"a-copy".to_string()),
            "the alternate is not a result"
        );
        let cluster = outcome
            .clusters
            .iter()
            .find(|cluster| cluster.canonical == "a")
            .expect("the canonical carries the cluster");
        assert_eq!(cluster.alternates, vec!["a-copy"]);
        assert!(
            outcome.hidden(&ranked).contains("a-copy"),
            "the pipeline hides exactly the alternate"
        );
    }

    #[test]
    fn collapse_counts_are_reported_by_reason() {
        // SPEC-0010-R33.
        let config = near_config(0);
        let mut first = digest("a1", Some(hash(1)), Some(1), "md", 10, 1, "a1.md");
        first.duplicate_cluster = Some("c1".to_string());
        let mut second = digest("a2", Some(hash(1)), Some(1), "md", 10, 1, "a2.md");
        second.duplicate_cluster = Some("c1".to_string());
        let mut third = digest("b1", Some(hash(2)), Some(9), "md", 10, 1, "b1.md");
        third.duplicate_cluster = Some("c2".to_string());
        let mut fourth = digest("b2", Some(hash(3)), Some(9), "md", 10, 1, "b2.md");
        fourth.duplicate_cluster = Some("c2".to_string());
        let ranked = vec![
            scored("a1", 1.0),
            scored("a2", 0.9),
            scored("b1", 0.8),
            scored("b2", 0.7),
        ];
        let outcome = collapse_documents(
            &ranked,
            &digests(vec![first, second, third, fourth]),
            &config,
            &HashSet::new(),
        );
        assert_eq!(outcome.report.exact_collapsed, 1);
        assert_eq!(outcome.report.near_collapsed, 1);
        assert_eq!(outcome.report.missing_digest, 0);
        let reasons: Vec<&str> = outcome
            .clusters
            .iter()
            .map(|cluster| cluster.reason.label())
            .collect();
        assert_eq!(reasons, vec!["exact", "near"]);
    }

    #[test]
    fn collapse_is_deterministic_and_keeps_one_result_per_document() {
        // SPEC-0010-R9, R27, R33: a fixed input collapses identically, keeps
        // the top result, and never repeats a document ID.
        let config = near_config(8);
        let mut seed = 7_u64;
        for _ in 0..64 {
            let mut owned: Vec<(String, f64)> = Vec::new();
            let mut entries = Vec::new();
            for index in 0..12_u8 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let id = format!("d{index}");
                let score = f64::from(u32::try_from(seed % 1000).unwrap_or(0)) / 1000.0;
                entries.push(digest(
                    &id,
                    Some(hash(seed as u8)),
                    Some(seed),
                    if index % 3 == 0 { "md" } else { "txt" },
                    i64::try_from(seed % 200).unwrap_or(1) + 1,
                    i64::try_from(seed % 50).unwrap_or(0),
                    &format!("dir/{id}.md"),
                ));
                owned.push((id, score));
            }
            owned.sort_by(|left, right| right.1.total_cmp(&left.1));
            let ranked: Vec<ScoredDocument<'_>> = owned
                .iter()
                .map(|(doc_id, score)| ScoredDocument {
                    doc_id,
                    score: *score,
                })
                .collect();
            let map = digests(entries);
            let first = collapse_documents(&ranked, &map, &config, &HashSet::new());
            let second = collapse_documents(&ranked, &map, &config, &HashSet::new());
            assert_eq!(first, second, "collapse is deterministic");
            let top = ranked
                .iter()
                .max_by(|left, right| left.score.total_cmp(&right.score))
                .expect("a candidate")
                .doc_id;
            assert_eq!(first.kept[0], top, "the top result is never removed");
            let unique: HashSet<&String> = first.kept.iter().collect();
            assert_eq!(unique.len(), first.kept.len(), "no duplicate documents");
            let mut seen = HashSet::new();
            for cluster in &first.clusters {
                assert!(seen.insert(cluster.canonical.clone()));
                for alternate in &cluster.alternates {
                    assert!(seen.insert(alternate.clone()));
                    assert!(!first.kept.contains(alternate));
                }
            }
        }
    }

    #[test]
    fn phrase_protected_document_is_never_hidden() {
        // SPEC-0010-R14 keeps precedence over dedupe: a protected document is
        // never a collapsed alternate.
        let ranked = vec![scored("plain", 1.0), scored("phrase", 0.9)];
        let entries = digests(vec![
            digest("plain", Some(hash(1)), Some(1), "md", 10, 1, "plain.md"),
            digest("phrase", Some(hash(1)), Some(1), "md", 10, 1, "phrase.md"),
        ]);
        let protected = HashSet::from(["phrase".to_string()]);
        let outcome = collapse_documents(&ranked, &entries, &DedupeConfig::default(), &protected);
        assert!(
            outcome.kept.contains(&"phrase".to_string()),
            "a quoted-phrase match survives dedupe"
        );
        assert_eq!(outcome.report.exact_collapsed, 0);
    }
}
