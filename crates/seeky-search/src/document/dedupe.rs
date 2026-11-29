//! Passage dedupe (SPEC-0010 §5.4, R31; WP-4.5 completes it).
//!
//! WP-4.1 implements the recorded-content-hash rule and the counters; the
//! SimHash near-duplicate rule, the passage cosine rule, and boilerplate
//! down-weighting are WP-4.5's. Where the index records no digest the passage is
//! treated as unique and counted (R30's rule applied to passages), never
//! guessed.

use super::group::Candidate;
use seeky_core::{DedupeConfig, DedupeReport};
use std::collections::HashMap;

/// Result of one passage-dedupe pass.
#[derive(Clone, Debug, PartialEq)]
pub struct DedupeOutcome {
    /// Surviving candidates, in their input order.
    pub candidates: Vec<Candidate>,
    /// Counters for the diagnostics.
    pub report: DedupeReport,
}

/// Collapse passages that share a recorded content hash, keeping the
/// best-scored member (R31).
///
/// The pass is idempotent: its output carries at most one candidate per
/// recorded hash, so a second pass collapses nothing and returns the same list.
/// A disabled stage returns the input unchanged with zero counters.
#[must_use]
pub fn dedupe_passages(candidates: &[Candidate], config: &DedupeConfig) -> DedupeOutcome {
    let mut report = DedupeReport::default();
    if !config.enabled {
        return DedupeOutcome {
            candidates: candidates.to_vec(),
            report,
        };
    }
    let mut kept: Vec<Candidate> = Vec::with_capacity(candidates.len());
    let mut position_of: HashMap<u64, usize> = HashMap::new();
    for candidate in candidates {
        let Some(hash) = candidate.content_hash else {
            report.missing_digest += 1;
            kept.push(candidate.clone());
            continue;
        };
        match position_of.get(&hash) {
            Some(position) => {
                report.passage_collapsed += 1;
                let kept_candidate = &mut kept[*position];
                if candidate.score > kept_candidate.score {
                    *kept_candidate = candidate.clone();
                }
            }
            None => {
                position_of.insert(hash, kept.len());
                kept.push(candidate.clone());
            }
        }
    }
    // The cosine rule needs hydratable passage vectors, which this version
    // cannot supply; R31 requires counting the skip rather than guessing.
    if config.passage_cosine_threshold.is_some() {
        report.passage_vector_unavailable = candidates.len();
    }
    DedupeOutcome {
        candidates: kept,
        report,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::PassageId;

    fn candidate(passage: i64, doc: &str, score: f64, hash: Option<u64>) -> Candidate {
        Candidate {
            passage: PassageId(passage),
            doc_id: doc.to_string(),
            score,
            ranks: Vec::new(),
            content_hash: hash,
        }
    }

    #[test]
    fn passage_dedupe_is_idempotent() {
        // SPEC-0010-R31: applying the stage twice yields the same list.
        let config = DedupeConfig::default();
        let input = vec![
            candidate(1, "a", 0.9, Some(7)),
            candidate(2, "a", 0.8, Some(7)),
            candidate(3, "b", 0.7, Some(8)),
            candidate(4, "c", 0.6, None),
            candidate(5, "c", 0.5, Some(9)),
        ];
        let once = dedupe_passages(&input, &config);
        let twice = dedupe_passages(&once.candidates, &config);
        assert_eq!(once.candidates, twice.candidates);
        assert_eq!(twice.report.passage_collapsed, 0);
        assert_eq!(once.report.passage_collapsed, 1);
    }

    #[test]
    fn missing_digest_is_treated_as_unique_and_counted() {
        // SPEC-0010-R30: no digest is never a collapse.
        let config = DedupeConfig::default();
        let input = vec![candidate(1, "a", 0.9, None), candidate(2, "a", 0.8, None)];
        let outcome = dedupe_passages(&input, &config);
        assert_eq!(outcome.candidates.len(), 2);
        assert_eq!(outcome.report.missing_digest, 2);
        assert_eq!(outcome.report.passage_collapsed, 0);
    }

    #[test]
    fn best_scored_member_is_kept() {
        // SPEC-0010-R31: keep the best-scored member, not the first one.
        let config = DedupeConfig::default();
        let input = vec![
            candidate(1, "a", 0.2, Some(7)),
            candidate(2, "a", 0.8, Some(7)),
        ];
        let outcome = dedupe_passages(&input, &config);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(outcome.candidates[0].passage.0, 2);
        assert_eq!(outcome.report.passage_collapsed, 1);
    }

    #[test]
    fn disabled_dedupe_is_a_pure_passthrough() {
        // SPEC-0010-R12.
        let config = DedupeConfig {
            enabled: false,
            ..DedupeConfig::default()
        };
        let input = vec![
            candidate(1, "a", 0.9, Some(7)),
            candidate(2, "a", 0.8, Some(7)),
        ];
        let outcome = dedupe_passages(&input, &config);
        assert_eq!(outcome.candidates, input);
        assert_eq!(outcome.report, DedupeReport::default());
    }

    #[test]
    fn passage_cosine_rule_is_skipped_and_counted_without_vectors() {
        // SPEC-0010-R31: the rule is skipped and counted, never guessed.
        let config = DedupeConfig {
            passage_cosine_threshold: Some(0.95),
            ..DedupeConfig::default()
        };
        let input = vec![candidate(1, "a", 0.9, Some(7))];
        let outcome = dedupe_passages(&input, &config);
        assert_eq!(outcome.report.passage_vector_unavailable, 1);
        assert_eq!(outcome.candidates.len(), 1);
    }
}
