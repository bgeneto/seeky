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
/// one-based. A unit absent from a ranking contributes nothing; a unit listed
/// twice in one ranking keeps its best rank and adds once (R43). The reduction
/// walks the rankings in their given (fixed) order, so the floating-point sum is
/// reproducible (§5.7).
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
    let mut accumulated: BTreeMap<UnitRef, (f64, Vec<RetrieverRank>)> = BTreeMap::new();
    for ranking in rankings {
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
        let weight = weights.map_or(1.0, |table| table.for_retriever(ranking.tag.retriever));
        for (unit, (rank, _)) in &best {
            let contribution = match &normalized {
                Some(normalized) => weight * normalized.get(unit).copied().unwrap_or(0.0),
                None => weight / (config.k + *rank as f64),
            };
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
        ChannelId, Modality, PassageId, RankingTag, RetrieverKind, Scored, VisualUnitId,
    };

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
        // SPEC-0010-R42: every strategy is selectable and the default is RRF.
        let config = FusionConfig::default();
        assert_eq!(config.kind, FusionKind::Rrf);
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
}
