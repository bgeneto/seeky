//! Length-bias correction (SPEC-0010 §5.4, R34–R39; WP-4.6).
//!
//! Every correction this module computes reads its numbers from
//! [`LengthConfig`]: the dense gate and the shared bucket table, the document
//! prior's reference and curve, and the BM25 parameters the lexical backend
//! consumes. Nothing here defaults to a constant, and a neutral configuration
//! (all bucket factors `1.0`, `dense_min_tokens` unset, `document.weights.length`
//! at `0`) is the identity, which is why the as-built v1 path does not change
//! (R38).
//!
//! The rules of §5.4/§5.1:
//!
//! - **Dense (R35).** The bucket factor multiplies each candidate's *raw* dense
//!   score inside the dense retriever, before the ranking fusion consumes is
//!   formed, so the calibration can change the dense rank order. It is gated by
//!   `length.dense_min_tokens`: `None` means off. Fusion still sees only ranks
//!   (R40), so the within-ranking operation stays legal (R41).
//! - **Cross-encoder (R36).** The bucket factor of a passage's token count
//!   multiplies its cross-encoder score before re-aggregation.
//! - **Document prior (R37).** `length_prior` is the §5.4 log curve over the
//!   document's token count, clamped to `[0, 1]`; the aggregation computes it
//!   only when `document.weights.length` is positive.
//! - **Invariants (R39).** No correction may produce a non-finite or negative
//!   score. [`calibrate`] returns [`RankingError::NonFiniteScore`] instead of
//!   clamping, so a defect is visible rather than hidden.
//!
//! [`bias_report`] is the evaluation view R38 asks for: one row per configured
//! bucket with the bucket's exposure (how often its candidates reach the result
//! list) and its bias relative to the whole candidate set, so a pipeline can be
//! compared against itself with each correction disabled.

use crate::RankingError;
use seeky_core::{DocumentWeights, LengthConfig};

/// Token count of one passage, the unit every length rule uses.
///
/// This is the same definition the document aggregation uses for `tokens(d)`
/// (§5.4): whitespace-separated tokens of the hydrated passage text.
#[must_use]
pub fn tokens(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Bucket factor of one token count (R35, R36, R38).
///
/// The first configured bucket whose upper bound is at least the token count
/// wins; the last bucket also covers every larger count. A neutral table (every
/// factor `1.0`) returns `1.0`, so the rule is the identity when off.
#[must_use]
pub fn bucket_factor(tokens: usize, config: &LengthConfig) -> f64 {
    for bucket in &config.buckets {
        if tokens <= bucket.tokens {
            return bucket.factor;
        }
    }
    config.buckets.last().map_or(1.0, |bucket| bucket.factor)
}

/// Apply one bucket factor to one score (R39).
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] naming the stage when the product is not a
/// finite, non-negative score. A correction that would produce one is a defect,
/// never a value to clamp.
pub fn calibrate(score: f64, factor: f64, retriever: &'static str) -> Result<f64, RankingError> {
    let calibrated = score * factor;
    if !calibrated.is_finite() || calibrated < 0.0 {
        return Err(RankingError::NonFiniteScore { retriever });
    }
    Ok(calibrated)
}

/// Dense calibration of one raw dense score (R35).
///
/// The rule is off unless `length.dense_min_tokens` is set; when it is, the
/// bucket factor of the passage's token count multiplies the score. The
/// multiplier is applied before the dense ranking (order and depth truncation)
/// is formed, so it can change which candidates fusion sees.
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] with retriever `dense` (R39).
pub fn dense_calibrate(
    score: f64,
    tokens: usize,
    config: &LengthConfig,
) -> Result<f64, RankingError> {
    if config.dense_min_tokens.is_none() {
        return Ok(score);
    }
    calibrate(score, bucket_factor(tokens, config), "dense")
}

/// Cross-encoder calibration of one passage score (R36).
///
/// A neutral bucket table is the identity; there is no separate gate because
/// §5.4 makes the bucket table itself the switch (all factors `1.0` ship as the
/// off state, R38). Cross-encoders with `output_activation: none` emit signed
/// raw logits, so negative finite scores are preserved before downstream
/// min-max normalization; only non-finite products are rejected (R39).
///
/// # Errors
///
/// [`RankingError::NonFiniteScore`] with retriever `rerank` (R39).
pub fn rerank_calibrate(
    score: f64,
    tokens: usize,
    config: &LengthConfig,
) -> Result<f64, RankingError> {
    let calibrated = score * bucket_factor(tokens, config);
    if !calibrated.is_finite() {
        return Err(RankingError::NonFiniteScore {
            retriever: "rerank",
        });
    }
    Ok(calibrated)
}

/// The document length prior of §5.4 (R37).
///
/// `clamp(1 − γ · max(0, ln(1 + tokens) / ln(1 + ref) − 1), 0, 1)`, with
/// `ref = length.reference_tokens` and `γ = length.prior_gamma`. It is `1.0` for
/// a document at or below the reference length and decreases for longer ones;
/// the curve never leaves `[0, 1]` and is non-increasing in `tokens`.
#[must_use]
pub fn length_prior(tokens: usize, config: &LengthConfig) -> f64 {
    let reference = config.reference_tokens as f64;
    let ratio = (1.0 + tokens as f64).ln() / (1.0 + reference).ln();
    let prior = 1.0 - config.prior_gamma * (ratio - 1.0).max(0.0);
    prior.clamp(0.0, 1.0)
}

/// Whether any length correction is enabled (R38).
///
/// A pipeline with none of them on is the reference row every ablation compares
/// against.
#[must_use]
pub fn corrections_enabled(config: &LengthConfig, weights: &DocumentWeights) -> bool {
    weights.length > 0.0
        || config.dense_min_tokens.is_some()
        || config.buckets.iter().any(|bucket| bucket.factor != 1.0)
}

/// One bucket's length-bias row (R38).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LengthBucketRow {
    /// Upper token bound of the bucket; the last row also covers larger counts.
    pub tokens: usize,
    /// Documents whose token count fell in this bucket.
    pub documents: usize,
    /// Mean token count of the bucket's documents; `0.0` when it is empty.
    pub mean_tokens: f64,
    /// Mean normalized rank of the bucket's documents, `0.0` best, `1.0` worst;
    /// `0.0` for an empty bucket.
    pub mean_rank_ratio: f64,
    /// `mean_rank_ratio − pool_mean_rank_ratio`: positive means the bucket is
    /// ranked *worse* than the pool average. `0.0` when either is undefined.
    pub bias: f64,
}

/// Length-bias profile of one ordered document list, one row per bucket (R38).
///
/// The rows are always in the configured bucket order, including empty buckets,
/// so two runs with the same [`LengthConfig`] are directly comparable and the
/// evaluation never guesses a bucket boundary. A pipeline whose long documents
/// systematically rank above short ones shows a positive `bias` on its long
/// buckets and a negative one on its short bucket.
#[derive(Clone, Debug, PartialEq)]
pub struct LengthBiasReport {
    /// One row per configured bucket.
    pub rows: Vec<LengthBucketRow>,
    /// Documents the list contains.
    pub documents: usize,
    /// Mean normalized rank over the whole list (`0.5` for a uniform spread).
    pub pool_mean_rank_ratio: f64,
}

impl LengthBiasReport {
    /// The row of the bucket that covers `tokens`, if the table has one.
    #[must_use]
    pub fn row_for(&self, tokens: usize, config: &LengthConfig) -> Option<&LengthBucketRow> {
        let index = bucket_index(tokens, config)?;
        self.rows.get(index)
    }

    /// Whether the list contained no document.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents == 0
    }
}

/// Index of the bucket that covers `tokens`, with the same rule as
/// [`bucket_factor`].
fn bucket_index(tokens: usize, config: &LengthConfig) -> Option<usize> {
    if config.buckets.is_empty() {
        return None;
    }
    for (index, bucket) in config.buckets.iter().enumerate() {
        if tokens <= bucket.tokens {
            return Some(index);
        }
    }
    config.buckets.len().checked_sub(1)
}

/// Build the per-bucket length-bias profile of one ordered document list (R38).
///
/// `samples` pairs each document's token count with its normalized rank in the
/// list (`0.0` for the first document, `1.0` for the last). The profile is a
/// deterministic function of the multiset of samples: the configured bucket
/// order fixes the rows, and no hash iteration order is involved.
#[must_use]
pub fn bias_report(
    samples: impl IntoIterator<Item = (usize, f64)>,
    config: &LengthConfig,
) -> LengthBiasReport {
    struct Bucket {
        documents: usize,
        token_sum: u64,
        rank_sum: f64,
    }
    let mut buckets: Vec<Bucket> = config
        .buckets
        .iter()
        .map(|_| Bucket {
            documents: 0,
            token_sum: 0,
            rank_sum: 0.0,
        })
        .collect();
    let mut documents = 0_usize;
    let mut rank_total = 0.0;
    for (tokens, rank_ratio) in samples {
        documents += 1;
        rank_total += rank_ratio;
        let Some(index) = bucket_index(tokens, config) else {
            continue;
        };
        let Some(bucket) = buckets.get_mut(index) else {
            continue;
        };
        bucket.documents += 1;
        bucket.token_sum = bucket.token_sum.saturating_add(tokens as u64);
        bucket.rank_sum += rank_ratio;
    }
    let pool_mean_rank_ratio = if documents == 0 {
        0.0
    } else {
        rank_total / documents as f64
    };
    let rows = buckets
        .into_iter()
        .zip(&config.buckets)
        .map(|(bucket, configured)| {
            let mean_tokens = if bucket.documents == 0 {
                0.0
            } else {
                bucket.token_sum as f64 / bucket.documents as f64
            };
            let mean_rank_ratio = if bucket.documents == 0 {
                0.0
            } else {
                bucket.rank_sum / bucket.documents as f64
            };
            let bias = if bucket.documents == 0 {
                0.0
            } else {
                mean_rank_ratio - pool_mean_rank_ratio
            };
            LengthBucketRow {
                tokens: configured.tokens,
                documents: bucket.documents,
                mean_tokens,
                mean_rank_ratio,
                bias,
            }
        })
        .collect();
    LengthBiasReport {
        rows,
        documents,
        pool_mean_rank_ratio,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seeky_core::{DocumentWeights, LengthBucket};

    fn table(factors: &[(usize, f64)]) -> LengthConfig {
        LengthConfig {
            buckets: factors
                .iter()
                .map(|(tokens, factor)| LengthBucket {
                    tokens: *tokens,
                    factor: *factor,
                })
                .collect(),
            ..LengthConfig::default()
        }
    }

    #[test]
    fn bucket_factor_matches_the_configured_boundaries() {
        // SPEC-0010-R35/R36: first upper bound that covers the count wins, and
        // the last bucket also covers everything above it.
        let config = table(&[(16, 0.5), (64, 1.0), (256, 0.8)]);
        assert_eq!(bucket_factor(0, &config), 0.5);
        assert_eq!(bucket_factor(16, &config), 0.5);
        assert_eq!(bucket_factor(17, &config), 1.0);
        assert_eq!(bucket_factor(64, &config), 1.0);
        assert_eq!(bucket_factor(65, &config), 0.8);
        assert_eq!(bucket_factor(256, &config), 0.8);
        assert_eq!(bucket_factor(1_000_000, &config), 0.8);
    }

    #[test]
    fn neutral_configuration_is_the_identity() {
        // SPEC-0010-R38: all factors 1.0 and the dense gate unset change nothing.
        let config = LengthConfig::default();
        assert_eq!(config.dense_min_tokens, None);
        assert!(config.buckets.iter().all(|bucket| bucket.factor == 1.0));
        for tokens in [0, 1, 32, 64, 129, 2048, 100_000] {
            assert_eq!(bucket_factor(tokens, &config), 1.0);
            assert_eq!(
                dense_calibrate(2.5, tokens, &config).expect("identity is finite"),
                2.5
            );
            assert_eq!(
                rerank_calibrate(0.25, tokens, &config).expect("identity is finite"),
                0.25
            );
        }
        assert!(!corrections_enabled(&config, &DocumentWeights::default()));
    }

    #[test]
    fn dense_calibration_precedes_the_ranking() {
        // SPEC-0010-R35, R39: the calibrated score is what the dense ranking
        // sorts on, so two candidates can flip order, and the factor only moves
        // the score of the candidate it applies to.
        let config = LengthConfig {
            dense_min_tokens: Some(1),
            ..table(&[(32, 0.5), (4096, 1.0)])
        };
        let short = dense_calibrate(4.0, 10, &config).expect("finite");
        let long = dense_calibrate(5.0, 1_000, &config).expect("finite");
        assert!((short - 2.0).abs() < 1e-12, "short: {short}");
        assert!((long - 5.0).abs() < 1e-12, "long: {long}");
        assert!(short < long);
        // Without the gate the rule is off even with a non-neutral table.
        let gated_off = LengthConfig {
            dense_min_tokens: None,
            ..config.clone()
        };
        assert_eq!(dense_calibrate(4.0, 10, &gated_off).expect("finite"), 4.0);
    }

    #[test]
    fn correction_keeps_scores_finite_and_non_negative() {
        // SPEC-0010-R39: over a generated grid of finite, non-negative inputs,
        // every correction output is finite and non-negative.
        struct Lcg(u64);
        impl Lcg {
            fn next(&mut self) -> u64 {
                self.0 = self
                    .0
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                self.0 >> 11
            }
        }
        let mut rng = Lcg(0x1e17_4b1a);
        for _ in 0..256 {
            let score = (rng.next() % 10_000) as f64 / 10.0;
            let factor = (rng.next() % 2_001) as f64 / 1_000.0;
            let tokens = (rng.next() % 5_000) as usize;
            let config = LengthConfig {
                dense_min_tokens: Some(1),
                prior_gamma: factor.min(1.0),
                bm25_k1: 1.2,
                bm25_b: 0.75,
                ..table(&[(32, factor), (1_024, factor * 0.5), (4_096, 1.0)])
            };
            let dense = dense_calibrate(score, tokens, &config).expect("finite input");
            let rerank = rerank_calibrate(score, tokens, &config).expect("finite input");
            for value in [dense, rerank] {
                assert!(value.is_finite(), "{value}");
                assert!(value >= 0.0, "{value}");
            }
            let prior = length_prior(tokens, &config);
            assert!(prior.is_finite());
            assert!((0.0..=1.0).contains(&prior), "{prior}");
        }
    }

    #[test]
    fn non_finite_correction_is_typed_error() {
        // SPEC-0010-R39: an overflow or a negative product is a typed defect,
        // never a clamped value.
        let config = LengthConfig {
            dense_min_tokens: Some(1),
            ..table(&[(4_096, 2.0)])
        };
        let error = dense_calibrate(f64::MAX, 10, &config).expect_err("overflow");
        assert!(matches!(
            error,
            RankingError::NonFiniteScore { retriever: "dense" }
        ));
        let negative = dense_calibrate(-1.0, 10, &config).expect_err("negative");
        assert!(matches!(
            negative,
            RankingError::NonFiniteScore { retriever: "dense" }
        ));
        let rerank = rerank_calibrate(f64::MAX, 10, &config).expect_err("overflow");
        assert!(matches!(
            rerank,
            RankingError::NonFiniteScore {
                retriever: "rerank"
            }
        ));
    }

    #[test]
    fn rerank_calibrate_accepts_negative_cross_encoder_logits() {
        // Cross-encoders with `output_activation: none` (e.g. hs-rerank-1) emit
        // signed raw logits; finite negative logits must pass calibration.
        let config = LengthConfig::default();
        let calibrated = rerank_calibrate(-4.25, 128, &config).expect("negative logit is finite");
        assert!((calibrated - (-4.25)).abs() < 1e-12);
    }

    #[test]
    fn length_prior_matches_reference_curve() {
        // SPEC-0010-R37: table of token counts against the §5.4 curve.
        let config = LengthConfig {
            reference_tokens: 1_000,
            prior_gamma: 0.1,
            ..LengthConfig::default()
        };
        let reference = (1_001.0_f64).ln();
        for tokens in [0, 1, 10, 999, 1_000, 2_000, 10_000, 1_000_000] {
            let expected = (1.0 - 0.1 * ((1.0 + tokens as f64).ln() / reference - 1.0).max(0.0))
                .clamp(0.0, 1.0);
            let observed = length_prior(tokens, &config);
            assert!(
                (observed - expected).abs() < 1e-12,
                "{tokens}: {observed} != {expected}"
            );
            assert!((0.0..=1.0).contains(&observed), "{tokens}: {observed}");
        }
        // At or below the reference the prior is 1.0, and it is non-increasing.
        assert_eq!(length_prior(0, &config), 1.0);
        assert_eq!(length_prior(1_000, &config), 1.0);
        let mut previous = 1.0;
        for tokens in (1_000..20_000).step_by(137) {
            let value = length_prior(tokens, &config);
            assert!(value <= previous + 1e-12, "{tokens}: {value} > {previous}");
            previous = value;
        }
        // A gamma of zero is flat at 1.0, and gamma is bounded by validation.
        let flat = LengthConfig {
            prior_gamma: 0.0,
            ..config.clone()
        };
        for tokens in [0, 10, 1_000, 100_000] {
            assert_eq!(length_prior(tokens, &flat), 1.0);
        }
    }

    #[test]
    fn length_prior_is_absent_with_zero_weight() {
        // SPEC-0010-R37/R38: the prior term belongs to the aggregation only when
        // its weight is positive; zero weight is disabled, not a zero-valued term.
        let weights = DocumentWeights::default();
        assert_eq!(weights.length, 0.0);
        let config = LengthConfig::default();
        // The curve itself is still defined; the aggregation is what skips it.
        let prior = length_prior(10_000, &config);
        assert!((0.0..=1.0).contains(&prior));
        assert!(!corrections_enabled(&config, &weights));
        let mut enabled = config.clone();
        enabled.dense_min_tokens = Some(64);
        assert!(corrections_enabled(&enabled, &weights));
    }

    #[test]
    fn length_report_has_one_row_per_bucket() {
        // SPEC-0010-R38: one row per configured bucket, in configured order,
        // including an empty bucket, and long buckets show the positive bias of
        // a list that ranks long documents last.
        let config = table(&[(8, 1.0), (32, 1.0), (128, 1.0), (1_024, 1.0)]);
        let samples = [(3, 0.0), (5, 0.2), (20, 0.4), (200, 0.6), (5_000, 1.0)];
        let report = bias_report(samples, &config);
        assert_eq!(report.rows.len(), config.buckets.len());
        assert_eq!(
            report.rows.iter().map(|row| row.tokens).collect::<Vec<_>>(),
            vec![8, 32, 128, 1_024]
        );
        assert_eq!(report.documents, 5);
        let pool = (0.0 + 0.2 + 0.4 + 0.6 + 1.0) / 5.0;
        assert!((report.pool_mean_rank_ratio - pool).abs() < 1e-12);
        let row = |tokens: usize| {
            report
                .rows
                .iter()
                .find(|row| row.tokens == tokens)
                .expect("row")
        };
        // The short bucket is ranked better than the pool: negative bias.
        assert_eq!(row(8).documents, 2);
        assert!((row(8).mean_rank_ratio - 0.1).abs() < 1e-12);
        assert!((row(8).bias - (0.1 - pool)).abs() < 1e-12);
        // The long bucket is ranked worse: positive bias.
        assert_eq!(row(1_024).documents, 2);
        assert!((row(1_024).mean_rank_ratio - 0.8).abs() < 1e-12);
        assert!((row(1_024).bias - (0.8 - pool)).abs() < 1e-12);
        // An empty bucket is still reported and has no bias.
        assert_eq!(row(128).documents, 0);
        assert_eq!(row(128).mean_rank_ratio, 0.0);
        assert_eq!(row(128).bias, 0.0);
        // Every row is bounded.
        for row in &report.rows {
            assert!((0.0..=1.0).contains(&row.mean_rank_ratio));
            assert!(row.bias.is_finite());
            assert!(row.bias.abs() <= 1.0);
        }
        // The lookup uses the same bucket rule as the correction.
        assert_eq!(
            report.row_for(100, &config).map(|row| row.tokens),
            Some(128)
        );
        assert_eq!(
            report.row_for(9_999, &config).map(|row| row.tokens),
            Some(1_024)
        );
    }

    #[test]
    fn length_report_is_deterministic_and_empty_safe() {
        // SPEC-0010-R38: sample order does not matter and no document is an
        // all-zero profile rather than a panic.
        let config = table(&[(16, 1.0), (64, 0.5)]);
        let samples = [(1, 0.0), (40, 0.5), (100, 1.0)];
        let first = bias_report(samples, &config);
        let mut reversed = samples;
        reversed.reverse();
        let second = bias_report(reversed, &config);
        assert_eq!(first, second);
        let empty = bias_report(Vec::new(), &config);
        assert!(empty.is_empty());
        assert_eq!(empty.rows.len(), 2);
        assert_eq!(empty.pool_mean_rank_ratio, 0.0);
        assert!(
            bias_report(
                Vec::new(),
                &LengthConfig {
                    buckets: Vec::new(),
                    ..LengthConfig::default()
                }
            )
            .rows
            .is_empty()
        );
    }
}
