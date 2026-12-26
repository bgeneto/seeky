//! Rank fusion (SPEC-0010 §5.3; ADR-0003 baseline, WP-4.7 measures challengers).
//!
//! Fusion consumes ranks, never raw cross-ranking scores. The only exception is
//! [`FusionKind::Convex`], which normalizes each ranking's scores to `[0, 1]`
//! inside that ranking before the weighted sum, exactly as §5.3 allows (R41).

use crate::retrieve::FusionRanking;
use seeky_core::{
    FusionConfig, FusionKind, FusionWeights, QueryClass, RetrieverRank, TaggedRanking, UnitRef,
};
use std::collections::BTreeMap;

/// One fused unit with its per-retriever provenance (R43).
#[derive(Clone, Debug, PartialEq)]
pub struct FusedUnit {
    /// Fused retrieval unit.
    pub unit: UnitRef,
    /// Fused score; higher is better and equal scores order by unit (R8).
    pub score: f64,
    /// Rank and kind of every ranking that surfaced the unit.
    pub ranks: Vec<RetrieverRank>,
}

/// Fuse a variable-length list of tagged rankings (R40).
///
/// `Σ w_r / (k + rank_r)`, with `w_r` from the configured strategy and `rank_r`
/// one-based. A file without a passage that a ranking lists in `every_word`
/// adds `w_max / (k + rank_r)` there, with `w_max` the highest weight among the
/// other rankings that hold a unit, and 0 when none does: its name is all that
/// it has (R71). A unit absent from a ranking contributes nothing; a unit listed
/// twice in one ranking keeps its best rank and adds once (R43). A disabled
/// retriever never produces a ranking (its configured depth is zero), so its
/// candidates cannot enter the fusion at all. The reduction walks the rankings
/// in their given (fixed) order, so the floating-point sum is reproducible
/// (§5.7).
#[must_use]
pub fn fuse(
    rankings: &[FusionRanking],
    config: &FusionConfig,
    class: QueryClass,
) -> Vec<FusedUnit> {
    let weights: Option<&FusionWeights> = match config.kind {
        FusionKind::Rrf => None,
        FusionKind::WeightedRrf | FusionKind::Convex => Some(&config.weights),
        FusionKind::QueryClassWeighted => Some(config.class_weights.for_class(class)),
    };
    let weight_of = |ranking: &FusionRanking| {
        weights.map_or(1.0, |table| table.for_retriever(ranking.tag.retriever))
    };
    let mut accumulated: BTreeMap<UnitRef, (f64, Vec<RetrieverRank>)> = BTreeMap::new();
    for (position, ranking) in rankings.iter().enumerate() {
        let mut best: BTreeMap<UnitRef, (usize, f32)> = BTreeMap::new();
        for (index, unit) in ranking.units.iter().enumerate() {
            let rank = index + 1;
            let raw = ranking.scores.get(index).copied().unwrap_or(0.0);
            best.entry(*unit)
                .and_modify(|slot| {
                    if rank < slot.0 {
                        *slot = (rank, raw);
                    }
                })
                .or_insert((rank, raw));
        }
        let normalized = (config.kind == FusionKind::Convex).then(|| min_max(&best));
        let weight = weight_of(ranking);
        let heaviest_other = rankings
            .iter()
            .enumerate()
            .filter(|(other, ranking)| *other != position && !ranking.units.is_empty())
            .map(|(_, ranking)| weight_of(ranking))
            .fold(0.0, f64::max);
        for (unit, (rank, _)) in &best {
            let mut contribution = match &normalized {
                Some(normalized) => weight * normalized.get(unit).copied().unwrap_or(0.0),
                None => weight / (config.k + *rank as f64),
            };
            if unit.file().is_some() && ranking.every_word.contains(unit) {
                contribution += heaviest_other / (config.k + *rank as f64);
            }
            let slot = accumulated
                .entry(*unit)
                .or_insert_with(|| (0.0, Vec::new()));
            slot.0 += contribution;
            slot.1.push(RetrieverRank {
                kind: ranking.tag.retriever,
                rank: u32::try_from(*rank).unwrap_or(u32::MAX),
            });
        }
    }
    let mut fused: Vec<FusedUnit> = accumulated
        .into_iter()
        .map(|(unit, (score, ranks))| FusedUnit { unit, score, ranks })
        .collect();
    fused.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.unit.cmp(&right.unit))
    });
    fused
}

/// Per-ranking min-max normalization to `[0, 1]`; all-equal inputs map to `1.0`
/// (§5.4 convention, used here only inside one ranking).
fn min_max(best: &BTreeMap<UnitRef, (usize, f32)>) -> BTreeMap<UnitRef, f64> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for (_, raw) in best.values() {
        min = min.min(*raw);
        max = max.max(*raw);
    }
    best.iter()
        .map(|(unit, (_, raw))| {
            let normalized = if max > min {
                f64::from((raw - min) / (max - min))
            } else {
                1.0
            };
            (*unit, normalized)
        })
        .collect()
}

/// Reciprocal rank fusion over tagged rankings (SPEC-0006-R30, ADR-0023).
///
/// Every ranking contributes `1 / (k + rank + 1)` per unit; raw backend scores
/// never enter the computation, so rankings from different instances or
/// modalities are fused on rank alone. Ties break by unit, so the output is
/// deterministic. This is the v1 public entry point and keeps its signature.
#[must_use]
pub fn fuse_tagged_rankings(rankings: &[TaggedRanking], k: f64) -> Vec<(UnitRef, f64)> {
    let inputs: Vec<FusionRanking> = rankings
        .iter()
        .map(|ranking| FusionRanking {
            tag: ranking.tag.clone(),
            units: ranking.units.clone(),
            scores: Vec::new(),
            every_word: Vec::new(),
        })
        .collect();
    let config = FusionConfig {
        k,
        kind: FusionKind::Rrf,
        ..FusionConfig::default()
    };
    fuse(&inputs, &config, QueryClass::Mixed)
        .into_iter()
        .map(|unit| (unit.unit, unit.score))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{
        ChannelId, ClassWeights, FileId, Modality, PassageId, RankingTag, RetrieverKind, Scored,
        VisualUnitId,
    };
    use std::collections::BTreeSet;

    fn tag(retriever: RetrieverKind) -> RankingTag {
        RankingTag {
            retriever,
            channel: ChannelId::text(),
            modality: Modality::Text,
        }
    }

    fn ranking(retriever: RetrieverKind, ids: &[i64]) -> FusionRanking {
        let units: Vec<UnitRef> = ids
            .iter()
            .map(|id| UnitRef::Passage(PassageId(*id)))
            .collect();
        FusionRanking {
            tag: tag(retriever),
            scores: vec![1.0; units.len()],
            units,
            every_word: Vec::new(),
        }
    }

    #[test]
    fn rrf_matches_reference_values() {
        // SPEC-0010-R40: hand-computed RRF over three rankings.
        let fused = fuse(
            &[
                ranking(RetrieverKind::Filename, &[3]),
                ranking(RetrieverKind::Lexical, &[1, 3]),
                ranking(RetrieverKind::Dense, &[2]),
            ],
            &FusionConfig::default(),
            QueryClass::Mixed,
        );
        assert_eq!(fused.len(), 3);
        assert_eq!(fused[0].unit, UnitRef::Passage(PassageId(3)));
        assert!((fused[0].score - (1.0 / 61.0 + 1.0 / 62.0)).abs() < 1e-12);
        assert_eq!(fused[1].unit, UnitRef::Passage(PassageId(1)));
        // Equal scores order by unit, ascending (R8).
        assert_eq!(fused[2].unit, UnitRef::Passage(PassageId(2)));
        assert!((fused[1].score - 1.0 / 61.0).abs() < 1e-12);
        assert!((fused[2].score - 1.0 / 61.0).abs() < 1e-12);
        assert_eq!(fused[0].ranks.len(), 2);
        assert_eq!(
            fused[0].ranks[0],
            RetrieverRank {
                kind: RetrieverKind::Filename,
                rank: 1
            }
        );
    }

    #[test]
    fn rescaling_a_retriever_score_changes_nothing() {
        // SPEC-0010-R40: RRF uses ranks only.
        let mut lexical_a = ranking(RetrieverKind::Lexical, &[1, 2]);
        lexical_a.scores = vec![100.0, 1.0];
        let mut lexical_b = ranking(RetrieverKind::Lexical, &[1, 2]);
        lexical_b.scores = vec![0.001, 9.0e6];
        let config = FusionConfig::default();
        assert_eq!(
            fuse(&[lexical_a], &config, QueryClass::Mixed),
            fuse(&[lexical_b], &config, QueryClass::Mixed)
        );
    }

    #[test]
    fn duplicate_unit_in_one_ranking_keeps_best_rank() {
        // SPEC-0010-R43.
        let mut duplicated = ranking(RetrieverKind::Lexical, &[7, 8, 7]);
        duplicated.scores = vec![0.1, 0.2, 0.3];
        let fused = fuse(&[duplicated], &FusionConfig::default(), QueryClass::Mixed);
        let unit = fused
            .iter()
            .find(|unit| unit.unit == UnitRef::Passage(PassageId(7)))
            .expect("unit 7");
        assert_eq!(unit.ranks.len(), 1);
        assert_eq!(unit.ranks[0].rank, 1);
        assert!((unit.score - 1.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn fusion_strategy_enum_is_closed() {
        // SPEC-0010-R42 / ADR-0054: every strategy is selectable and the
        // progressive default is `QueryClassWeighted` (`u0b-cand-b`).
        let config = FusionConfig::default();
        assert_eq!(config.kind, FusionKind::QueryClassWeighted);
        assert_eq!(config.weights, FusionWeights::default());
        let inputs = [
            ranking(RetrieverKind::Filename, &[3, 1]),
            ranking(RetrieverKind::Lexical, &[1, 2]),
        ];
        for kind in [
            FusionKind::Rrf,
            FusionKind::WeightedRrf,
            FusionKind::Convex,
            FusionKind::QueryClassWeighted,
        ] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            let fused = fuse(&inputs, &config, QueryClass::Mixed);
            assert_eq!(fused.len(), 3, "{kind:?} must fuse every unit once");
            assert!(
                fused.windows(2).all(|pair| pair[0].score >= pair[1].score),
                "{kind:?} must order by score descending"
            );
        }
        // Weighted RRF scales the filename ranking's contribution.
        let config = FusionConfig {
            kind: FusionKind::WeightedRrf,
            weights: FusionWeights {
                filename: 2.0,
                ..FusionWeights::default()
            },
            ..FusionConfig::default()
        };
        let weighted = fuse(&inputs, &config, QueryClass::Mixed);
        let unit = weighted
            .iter()
            .find(|unit| unit.unit == UnitRef::Passage(PassageId(3)))
            .expect("filename unit");
        assert!((unit.score - 2.0 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn identifier_emphasis_candidate_down_weights_the_filename_channel() {
        // SPEC-0010-R15, R42, R57 / ADR-0054: the WP-4.7 candidate activates
        // the class table and lowers only the identifier class's filename
        // contribution; every other class keeps the equal-weight RRF baseline.
        let filename = ranking(RetrieverKind::Filename, &[1]);
        let lexical = ranking(RetrieverKind::Lexical, &[2]);
        let inputs = [filename, lexical];
        let equal_rrf = FusionConfig {
            kind: FusionKind::Rrf,
            ..FusionConfig::default()
        };
        let baseline = fuse(&inputs, &equal_rrf, QueryClass::Identifier);
        assert_eq!(order_of(&baseline), vec![1, 2]);
        let candidate = FusionConfig::identifier_emphasis_candidate();
        let emphasized = fuse(&inputs, &candidate, QueryClass::Identifier);
        assert_eq!(order_of(&emphasized), vec![2, 1]);
        assert!((score_of(&emphasized, 2) - 1.0 / 61.0).abs() < 1e-12);
        assert!((score_of(&emphasized, 1) - 0.1 / 61.0).abs() < 1e-12);
        for class in [
            QueryClass::Navigational,
            QueryClass::Conceptual,
            QueryClass::Mixed,
        ] {
            assert_eq!(
                fuse(&inputs, &candidate, class),
                fuse(&inputs, &equal_rrf, class),
                "{class:?}"
            );
        }
    }

    #[test]
    fn convex_normalizes_inside_one_ranking_only() {
        // SPEC-0010-R41: normalization never compares two rankings' scales.
        let mut lexical = ranking(RetrieverKind::Lexical, &[1, 2]);
        lexical.scores = vec![10.0, 4.0];
        let mut dense = ranking(RetrieverKind::Dense, &[2, 3]);
        dense.scores = vec![0.9, 0.1];
        let config = FusionConfig {
            kind: FusionKind::Convex,
            weights: FusionWeights {
                lexical: 1.0,
                dense: 0.0,
                ..FusionWeights::default()
            },
            ..FusionConfig::default()
        };
        let fused = fuse(&[lexical, dense], &config, QueryClass::Mixed);
        let score = |id: i64| {
            fused
                .iter()
                .find(|unit| unit.unit == UnitRef::Passage(PassageId(id)))
                .map(|unit| unit.score)
                .expect("unit")
        };
        // Lexical min-max: 10 -> 1.0, 4 -> 0.0; unit 2 is also in the zero-weight
        // dense ranking, so its score stays 0.0.
        assert!((score(1) - 1.0).abs() < 1e-12);
        assert!((score(2) - 0.0).abs() < 1e-12);
        assert!((score(3) - 0.0).abs() < 1e-12);
    }

    #[test]
    fn fusion_keeps_a_visual_ranking_separate() {
        // SPEC-0010-R41, ADR-0023: a visual ranking is one more tagged input.
        let visual = FusionRanking {
            tag: RankingTag {
                retriever: RetrieverKind::Dense,
                channel: ChannelId::visual(),
                modality: Modality::Image,
            },
            units: vec![UnitRef::Visual(VisualUnitId(9))],
            scores: vec![0.5],
            every_word: Vec::new(),
        };
        let fused = fuse(
            &[visual, ranking(RetrieverKind::Lexical, &[1])],
            &FusionConfig::default(),
            QueryClass::Mixed,
        );
        assert_eq!(
            fused.iter().map(|unit| unit.unit).collect::<Vec<_>>(),
            vec![
                UnitRef::Passage(PassageId(1)),
                UnitRef::Visual(VisualUnitId(9))
            ]
        );
    }

    #[test]
    fn tagged_rankings_keep_the_v1_fusion_values() {
        // SPEC-0006-R30: the public entry point keeps its as-built values.
        let lexical_a = vec![
            Scored {
                unit: UnitRef::Passage(PassageId(1)),
                score: 100.0,
            },
            Scored {
                unit: UnitRef::Passage(PassageId(2)),
                score: 1.0,
            },
        ];
        let lexical_b = vec![
            Scored {
                unit: UnitRef::Passage(PassageId(1)),
                score: 0.001,
            },
            Scored {
                unit: UnitRef::Passage(PassageId(2)),
                score: 9.0e6,
            },
        ];
        let ranking_a = TaggedRanking::from_scored(tag(RetrieverKind::Lexical), &lexical_a);
        let ranking_b = TaggedRanking::from_scored(tag(RetrieverKind::Lexical), &lexical_b);
        assert_eq!(
            fuse_tagged_rankings(std::slice::from_ref(&ranking_a), 60.0),
            fuse_tagged_rankings(&[ranking_b], 60.0)
        );
        assert!(fuse_tagged_rankings(&[], 60.0).is_empty());
        let fused = fuse_tagged_rankings(std::slice::from_ref(&ranking_a), 60.0);
        assert_eq!(fused[0].0, UnitRef::Passage(PassageId(1)));
        assert!((fused[0].1 - 1.0 / 61.0).abs() < 1e-12);
    }

    fn scored_ranking(retriever: RetrieverKind, pairs: &[(i64, f32)]) -> FusionRanking {
        FusionRanking {
            tag: tag(retriever),
            units: pairs
                .iter()
                .map(|(id, _)| UnitRef::Passage(PassageId(*id)))
                .collect(),
            scores: pairs.iter().map(|(_, score)| *score).collect(),
            every_word: Vec::new(),
        }
    }

    fn weights(filename: f64, lexical: f64, dense: f64, visual: f64) -> FusionWeights {
        FusionWeights {
            filename,
            lexical,
            dense,
            visual,
        }
    }

    /// The names of one file without a passage, which holds every word of the
    /// query when `every_word` says so.
    fn one_file_name(file: UnitRef, every_word: bool) -> FusionRanking {
        FusionRanking {
            tag: tag(RetrieverKind::Filename),
            units: vec![file],
            scores: vec![1.0],
            every_word: if every_word { vec![file] } else { Vec::new() },
        }
    }

    /// The weights of a question (SPEC-0010 section 5.2): a name counts little,
    /// the meaning much. The empty list of words has a weight of its own, which
    /// must count for nothing.
    fn weights_of_a_question() -> FusionConfig {
        FusionConfig {
            kind: FusionKind::WeightedRrf,
            weights: weights(0.1, 9.0, 3.0, 1.0),
            ..FusionConfig::default()
        }
    }

    #[test]
    fn a_name_with_every_word_is_not_behind_the_candidates_of_the_meaning() {
        // SPEC-0010-R71
        let file = UnitRef::File(FileId(500));
        let candidates: Vec<i64> = (1..=200).collect();
        let fused = fuse(
            &[
                one_file_name(file, true),
                ranking(RetrieverKind::Lexical, &[]),
                ranking(RetrieverKind::Dense, &candidates),
            ],
            &weights_of_a_question(),
            QueryClass::Conceptual,
        );
        assert_eq!(fused[0].unit, file);
        assert!((fused[0].score - (0.1 / 61.0 + 3.0 / 61.0)).abs() < 1e-12);
        assert_eq!(fused[0].ranks.len(), 1, "the name is its only evidence");

        // A passage is not counted twice, and a list alone has no other weight.
        let mut named = ranking(RetrieverKind::Filename, &[7]);
        named.every_word = named.units.clone();
        let passage = fuse(
            &[named, ranking(RetrieverKind::Dense, &candidates)],
            &weights_of_a_question(),
            QueryClass::Conceptual,
        );
        assert!((score_of(&passage, 7) - (0.1 / 61.0 + 3.0 / 67.0)).abs() < 1e-12);
        let alone = fuse(
            &[one_file_name(file, true)],
            &weights_of_a_question(),
            QueryClass::Conceptual,
        );
        assert!((alone[0].score - 0.1 / 61.0).abs() < 1e-12);
    }

    #[test]
    fn a_name_with_some_of_the_words_counts_as_a_name() {
        // SPEC-0010-R71
        let file = UnitRef::File(FileId(500));
        let candidates: Vec<i64> = (1..=200).collect();
        let fused = fuse(
            &[
                one_file_name(file, false),
                ranking(RetrieverKind::Dense, &candidates),
            ],
            &weights_of_a_question(),
            QueryClass::Conceptual,
        );
        let last = fused.last().expect("units");
        assert_eq!(last.unit, file);
        assert!((last.score - 0.1 / 61.0).abs() < 1e-12);
    }

    fn score_of(fused: &[FusedUnit], id: i64) -> f64 {
        fused
            .iter()
            .find(|unit| unit.unit == UnitRef::Passage(PassageId(id)))
            .map_or_else(|| panic!("unit {id} is missing"), |unit| unit.score)
    }

    fn order_of(fused: &[FusedUnit]) -> Vec<i64> {
        fused
            .iter()
            .filter_map(|unit| match unit.unit {
                UnitRef::Passage(id) => Some(id.0),
                UnitRef::Visual(_) | UnitRef::File(_) => None,
            })
            .collect()
    }

    /// Fixed-seed generator for the property tests (no external crate, no
    /// clock; the same seed always produces the same rankings).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn below(&mut self, bound: u64) -> u64 {
            self.next() % bound
        }
    }

    fn generated_rankings(seed: u64) -> Vec<FusionRanking> {
        let mut rng = Lcg(seed);
        let retrievers = [
            RetrieverKind::Filename,
            RetrieverKind::Lexical,
            RetrieverKind::Dense,
        ];
        (0..5)
            .map(|index| {
                let retriever = retrievers[index % retrievers.len()];
                let length = 1 + rng.below(5) as usize;
                let mut pairs: Vec<(i64, f32)> = (0..length)
                    .map(|_| {
                        let id = rng.below(10) as i64;
                        let score = rng.below(1_000) as f32 / 100.0;
                        (id, score)
                    })
                    .collect();
                pairs.sort_by(|left, right| {
                    right
                        .1
                        .total_cmp(&left.1)
                        .then_with(|| left.0.cmp(&right.0))
                });
                scored_ranking(retriever, &pairs)
            })
            .collect()
    }

    #[test]
    fn fusion_uses_ranks_not_raw_scores() {
        // SPEC-0010-R41: a rank-only strategy is invariant to any score change
        // that keeps the order, and `convex` is invariant to a per-ranking
        // positive affine transform because it normalizes inside the ranking.
        let lexical = scored_ranking(RetrieverKind::Lexical, &[(1, 10.0), (2, 4.0), (3, 1.0)]);
        let filename = scored_ranking(RetrieverKind::Filename, &[(2, 0.9), (3, 0.1)]);
        let rescaled_lexical = scored_ranking(
            RetrieverKind::Lexical,
            &[(1, 7_003.0), (2, 2_803.0), (3, 703.0)],
        );
        let rescaled_filename = scored_ranking(RetrieverKind::Filename, &[(2, 900.0), (3, 100.0)]);
        for kind in [
            FusionKind::Rrf,
            FusionKind::WeightedRrf,
            FusionKind::QueryClassWeighted,
        ] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            assert_eq!(
                fuse(
                    &[lexical.clone(), filename.clone()],
                    &config,
                    QueryClass::Mixed
                ),
                fuse(
                    &[rescaled_lexical.clone(), rescaled_filename.clone()],
                    &config,
                    QueryClass::Mixed
                ),
                "{kind:?} must read ranks only"
            );
        }
        let convex = FusionConfig {
            kind: FusionKind::Convex,
            ..FusionConfig::default()
        };
        let base = fuse(
            &[lexical.clone(), filename.clone()],
            &convex,
            QueryClass::Mixed,
        );
        let rescaled = fuse(
            &[rescaled_lexical, rescaled_filename],
            &convex,
            QueryClass::Mixed,
        );
        assert_eq!(order_of(&base), order_of(&rescaled));
        for unit in &base {
            let other = rescaled
                .iter()
                .find(|candidate| candidate.unit == unit.unit)
                .expect("same unit set");
            assert!(
                (unit.score - other.score).abs() < 1e-6,
                "convex normalizes per ranking, so a per-ranking rescale must not move a score"
            );
        }
    }

    #[test]
    fn fused_unit_keeps_per_retriever_ranks() {
        // SPEC-0010-R43: provenance is the tuple of (retriever kind, rank).
        let fused = fuse(
            &[
                scored_ranking(RetrieverKind::Filename, &[(5, 1.0), (2, 0.5)]),
                scored_ranking(RetrieverKind::Lexical, &[(2, 9.0), (7, 1.0)]),
                scored_ranking(RetrieverKind::Dense, &[(5, 0.4)]),
            ],
            &FusionConfig::default(),
            QueryClass::Mixed,
        );
        let unit = fused
            .iter()
            .find(|unit| unit.unit == UnitRef::Passage(PassageId(2)))
            .expect("unit 2");
        assert_eq!(
            unit.ranks,
            vec![
                RetrieverRank {
                    kind: RetrieverKind::Filename,
                    rank: 2
                },
                RetrieverRank {
                    kind: RetrieverKind::Lexical,
                    rank: 1
                }
            ]
        );
        let shared = fused
            .iter()
            .find(|unit| unit.unit == UnitRef::Passage(PassageId(5)))
            .expect("unit 5");
        assert_eq!(
            shared.ranks,
            vec![
                RetrieverRank {
                    kind: RetrieverKind::Filename,
                    rank: 1
                },
                RetrieverRank {
                    kind: RetrieverKind::Dense,
                    rank: 1
                }
            ]
        );
    }

    #[test]
    fn fusion_is_deterministic() {
        // SPEC-0010 §5.7: the same input always yields the same output.
        let rankings = generated_rankings(0x5eed_4f07);
        for kind in [
            FusionKind::Rrf,
            FusionKind::WeightedRrf,
            FusionKind::Convex,
            FusionKind::QueryClassWeighted,
        ] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            let first = fuse(&rankings, &config, QueryClass::Mixed);
            let second = fuse(&rankings, &config, QueryClass::Mixed);
            assert_eq!(first, second, "{kind:?} must be reproducible");
        }
    }

    #[test]
    fn fusion_never_invents_units() {
        // SPEC-0010-R6 analogue for fusion: every output unit came in.
        let rankings = generated_rankings(0xc0f_fee5);
        let allowed: BTreeSet<UnitRef> = rankings
            .iter()
            .flat_map(|ranking| ranking.units.iter().copied())
            .collect();
        for kind in [
            FusionKind::Rrf,
            FusionKind::WeightedRrf,
            FusionKind::Convex,
            FusionKind::QueryClassWeighted,
        ] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            let fused = fuse(&rankings, &config, QueryClass::Mixed);
            let mut seen = BTreeSet::new();
            for unit in &fused {
                assert!(allowed.contains(&unit.unit), "{kind:?} invented a unit");
                assert!(seen.insert(unit.unit), "{kind:?} repeated a unit");
            }
        }
    }

    #[test]
    fn fusion_is_monotone_in_a_retrievers_score() {
        // SPEC-0010-R41: raising a score without changing its rank never lowers
        // the fused score for convex; rank-only strategies are unaffected.
        let base = [
            scored_ranking(RetrieverKind::Lexical, &[(1, 10.0), (2, 5.0), (3, 1.0)]),
            scored_ranking(RetrieverKind::Filename, &[(3, 1.0), (2, 0.5)]),
        ];
        let raised = [
            scored_ranking(RetrieverKind::Lexical, &[(1, 10.0), (2, 9.0), (3, 4.0)]),
            base[1].clone(),
        ];
        let convex = FusionConfig {
            kind: FusionKind::Convex,
            ..FusionConfig::default()
        };
        let before = fuse(&base, &convex, QueryClass::Mixed);
        let after = fuse(&raised, &convex, QueryClass::Mixed);
        for id in [2, 3] {
            assert!(
                score_of(&after, id) >= score_of(&before, id),
                "unit {id} must not lose fused score when its own retriever score rises"
            );
        }
        assert!(
            score_of(&after, 2) > score_of(&before, 2),
            "the fixture must move the normalized score"
        );
        for kind in [FusionKind::Rrf, FusionKind::WeightedRrf] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            assert_eq!(
                fuse(&base, &config, QueryClass::Mixed),
                fuse(&raised, &config, QueryClass::Mixed),
                "{kind:?} reads ranks, so a score change with the same order is a no-op"
            );
        }
    }

    #[test]
    fn fusion_is_invariant_to_rank_padding() {
        // Appending worse-ranked units must not perturb the units already
        // present. The padded tail is in score range, so even convex keeps its
        // per-ranking normalization bounds.
        let base = [
            scored_ranking(RetrieverKind::Lexical, &[(1, 3.0), (2, 2.0), (3, 1.0)]),
            scored_ranking(RetrieverKind::Filename, &[(2, 1.0), (4, 0.5)]),
        ];
        let padded = [
            scored_ranking(
                RetrieverKind::Lexical,
                &[(1, 3.0), (2, 2.0), (3, 1.0), (7, 1.0), (8, 1.0)],
            ),
            base[1].clone(),
        ];
        for kind in [
            FusionKind::Rrf,
            FusionKind::WeightedRrf,
            FusionKind::Convex,
            FusionKind::QueryClassWeighted,
        ] {
            let config = FusionConfig {
                kind,
                ..FusionConfig::default()
            };
            let before = fuse(&base, &config, QueryClass::Mixed);
            let after = fuse(&padded, &config, QueryClass::Mixed);
            for unit in &before {
                let other = after
                    .iter()
                    .find(|candidate| candidate.unit == unit.unit)
                    .expect("padding never drops a unit");
                assert_eq!(
                    unit.score, other.score,
                    "{kind:?} changed a present unit's score under rank padding"
                );
            }
            let present: Vec<UnitRef> = after
                .iter()
                .map(|unit| unit.unit)
                .filter(|unit| before.iter().any(|kept| kept.unit == *unit))
                .collect();
            assert_eq!(
                present,
                before.iter().map(|unit| unit.unit).collect::<Vec<_>>(),
                "{kind:?} changed the relative order of present units"
            );
        }
    }

    #[test]
    fn query_class_weighting_uses_the_class_table() {
        // SPEC-0010-R42 / §5.2: the class table decides which retriever leads.
        let class_weights = ClassWeights {
            navigational: weights(3.0, 0.25, 1.0, 1.0),
            conceptual: weights(0.25, 3.0, 1.0, 1.0),
            ..ClassWeights::default()
        };
        let config = FusionConfig {
            kind: FusionKind::QueryClassWeighted,
            class_weights,
            ..FusionConfig::default()
        };
        let rankings = [
            scored_ranking(RetrieverKind::Filename, &[(1, 2.0)]),
            scored_ranking(RetrieverKind::Lexical, &[(2, 1.0)]),
        ];
        assert_eq!(
            order_of(&fuse(&rankings, &config, QueryClass::Navigational)),
            vec![1, 2]
        );
        assert_eq!(
            order_of(&fuse(&rankings, &config, QueryClass::Conceptual)),
            vec![2, 1]
        );
        assert_eq!(
            order_of(&fuse(&rankings, &config, QueryClass::Identifier)),
            vec![1, 2],
            "a class with the default table keeps equal weights"
        );
    }

    #[test]
    fn rrf_k_variants_change_the_rank_emphasis() {
        // SPEC-0010 §5.3: k is config; a smaller k sharpens the top ranks. The
        // reference value stays `1 / (k + 1)`.
        let rankings = [scored_ranking(
            RetrieverKind::Lexical,
            &[(1, 3.0), (2, 2.0)],
        )];
        let mut previous_gap = 0.0;
        for k in [10.0, 30.0, 60.0, 100.0] {
            let config = FusionConfig {
                kind: FusionKind::Rrf,
                k,
                ..FusionConfig::default()
            };
            let fused = fuse(&rankings, &config, QueryClass::Mixed);
            assert!((score_of(&fused, 1) - 1.0 / (k + 1.0)).abs() < 1e-12);
            let gap = score_of(&fused, 1) - score_of(&fused, 2);
            assert!(
                gap < previous_gap || previous_gap == 0.0,
                "a larger k must not sharpen the rank gap"
            );
            assert!(gap > 0.0);
            previous_gap = gap;
        }
    }

    #[test]
    fn conceptual_class_fusion_promotes_dense_over_single_lexical_noise() {
        // SPEC-0010-R42 (ADR-0083 S3.3): for a Conceptual query, lowering the
        // lexical weight from 1.0 to 0.5 lets a cross-lingual dense #1 passage
        // (`3 / 61 = 0.0492`) beat a same-language lexical #1 + dense #20 noise
        // passage (`0.5 / 61 + 3 / 80 = 0.0457`), whereas `lexical = 1.0` lets
        // the noise passage win (`1 / 61 + 3 / 80 = 0.0539`).
        let mut dense_pairs: Vec<(i64, f32)> = vec![(1, 1.0)];
        for filler in 100..118 {
            dense_pairs.push((filler, 0.5));
        }
        dense_pairs.push((2, 0.1)); // rank 20 in dense
        assert_eq!(dense_pairs.len(), 20);
        let rankings = [
            scored_ranking(RetrieverKind::Lexical, &[(2, 10.0)]),
            scored_ranking(RetrieverKind::Dense, &dense_pairs),
        ];

        let mut at_one = FusionConfig::default();
        at_one.class_weights.conceptual = weights(0.1, 1.0, 3.0, 1.0);
        let fused_one = fuse(&rankings, &at_one, QueryClass::Conceptual);
        assert!(
            score_of(&fused_one, 2) > score_of(&fused_one, 1),
            "at lexical=1.0, lexical#1 + dense#20 noise outranks dense#1"
        );

        let mut at_half = FusionConfig::default();
        at_half.class_weights.conceptual = weights(0.1, 0.5, 3.0, 1.0);
        let fused_half = fuse(&rankings, &at_half, QueryClass::Conceptual);
        assert_eq!(
            order_of(&fused_half).first().copied(),
            Some(1),
            "at lexical=0.5, dense#1 strictly outranks lexical#1 + dense#20 noise"
        );
        assert!(score_of(&fused_half, 1) > score_of(&fused_half, 2));
    }
}
