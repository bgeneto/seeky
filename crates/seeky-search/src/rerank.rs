//! Reranker integration seam (SPEC-0010 §5.5; ADR-0027; WP-4.8 implements it).

use seeky_core::{
    DegradeReason, Emission, RankingEvent, RankingStage, RerankConfig, RerankOutcome, SkipReason,
    StageBudget,
};

/// Decide the reranked emission's outcome for this pass.
///
/// WP-4.1 does not construct a `CrossEncoderReranker` (the engine wires the
/// provisioned model in WP-4.8), so an enabled rerank stage reports the absent
/// model and keeps the previous ordering, exactly the fail-open path of R48.
/// Every returned event is informational; the ranking never changes here.
#[must_use]
pub fn outcome(
    config: &RerankConfig,
    budget: &StageBudget,
) -> (RerankOutcome, Option<RankingEvent>) {
    if !config.enabled || !budget.rerank_allowed {
        return (RerankOutcome::Disabled, None);
    }
    (
        RerankOutcome::Skipped {
            reason: SkipReason::NoModel,
        },
        Some(RankingEvent::Degraded {
            emission: Emission::Reranked,
            stage: RankingStage::Rerank,
            reason: DegradeReason::RerankerAbsent,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_rerank_is_recorded_and_keeps_the_order() {
        // SPEC-0010-R44, R48: no model means a typed skip, never an error.
        let (outcome, event) = outcome(&RerankConfig::default(), &StageBudget::full());
        assert_eq!(
            outcome,
            RerankOutcome::Skipped {
                reason: SkipReason::NoModel
            }
        );
        assert_eq!(
            event,
            Some(RankingEvent::Degraded {
                emission: Emission::Reranked,
                stage: RankingStage::Rerank,
                reason: DegradeReason::RerankerAbsent,
            })
        );
    }

    #[test]
    fn disabled_or_class_forbidden_rerank_reports_disabled() {
        // SPEC-0010-R19: a class may forbid the reranked emission.
        let disabled = RerankConfig {
            enabled: false,
            ..RerankConfig::default()
        };
        assert_eq!(
            outcome(&disabled, &StageBudget::full()),
            (RerankOutcome::Disabled, None)
        );
        let budget = StageBudget {
            max_stage: seeky_core::MaxStage::Hybrid,
            rerank_allowed: false,
        };
        assert_eq!(
            outcome(&RerankConfig::default(), &budget),
            (RerankOutcome::Disabled, None)
        );
    }
}
