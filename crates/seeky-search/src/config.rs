//! Bridges for the `seeky-core` ranking configuration (SPEC-0010 §4.1).
//!
//! The configuration type itself lives in `seeky-core`; this module only
//! derives a config from the v1 inputs so the as-built pipeline keeps its
//! behavior (SPEC-0010-R1).

use seeky_core::{
    CandidateDepths, ClassWeights, FilenameScoring, FusionKind, IdentifierContext, RankingConfig,
};

/// The as-built v1 pipeline as a [`RankingConfig`].
///
/// Candidate depths come from the caller's SPEC-0002 `CandidateDepths`, deeper
/// values stay at the §4.2 initial values, and the optional stages the as-built
/// path does not run yet are reported as disabled instead of pretending to
/// compute them. This is the bridge `seeky-engine` uses until it passes a
/// configured `RankingConfig` (a later integration).
#[must_use]
pub fn baseline_config(depths: CandidateDepths) -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = depths.filename;
    config.candidate.lexical = depths.lexical;
    config.candidate.dense = depths.dense;
    config.candidate.visual = 0;
    config.fusion.kind = FusionKind::Rrf;
    config.fusion.class_weights = ClassWeights::default();
    config.document.enabled = false;
    config.document.absolute_title_signal = false;
    config.document.order_non_reranked_by_document_score = false;
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config.diversity.enabled = false;
    config.filename_scoring = FilenameScoring::Substring;
    config.query.identifier_context = IdentifierContext::Required;
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_config_keeps_the_as_built_depths_and_rrf() {
        // SPEC-0010-R1: the v1 path keeps its depths and the ADR-0003 baseline.
        let config = baseline_config(CandidateDepths {
            filename: 40,
            lexical: 80,
            dense: 0,
        });
        assert_eq!(config.candidate.filename, 40);
        assert_eq!(config.candidate.lexical, 80);
        assert_eq!(config.candidate.dense, 0);
        assert_eq!(config.candidate.visual, 0);
        assert_eq!(config.fusion.k, 60.0);
        assert!(!config.document.enabled);
        assert!(!config.dedupe.enabled);
        assert!(!config.rerank.enabled);
        assert!(!config.diversity.enabled);
        assert!(config.snippets.enabled);
        config.validate().expect("the baseline config is valid");
    }

    #[test]
    fn baseline_config_keeps_substring_filename_scoring() {
        // SPEC-0010-R1: the frozen v1 path keeps the as-built `Substring`
        // filename scoring mode so the SPEC-0002 goldens and B0 do not move.
        let config = baseline_config(CandidateDepths {
            filename: 40,
            lexical: 200,
            dense: 200,
        });
        assert_eq!(config.filename_scoring, FilenameScoring::Substring);
        config.validate().expect("baseline config is valid");
    }

    #[test]
    fn baseline_config_keeps_required_identifier_context() {
        // SPEC-0010-R1, R70: the frozen v1 path keeps the as-built `Required`
        // identifier clause so the SPEC-0002 goldens and B0 do not move.
        let config = baseline_config(CandidateDepths {
            filename: 40,
            lexical: 200,
            dense: 200,
        });
        assert_eq!(config.query.identifier_context, IdentifierContext::Required);
        config.validate().expect("baseline config is valid");
    }
}
