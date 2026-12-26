//! Fixed-seed paired randomization, bootstrap, and Holm adjustment
//! (SPEC-0003 R11).

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::dataset::{EvaluationConfiguration, LanguageSlice};
use crate::error::{EvalError, Result};
use crate::groups::{GroupComparison, compare_groups};
use crate::metrics::{EvaluationResult, QueryContext, weighted_primary};

/// The metric of the weighted primary and of the groups of gate Q2.
const PRIMARY_METRIC: &str = "ndcg_10";

/// Paired statistics options.
#[derive(Clone, Debug)]
pub struct StatsOptions {
    /// Deterministic seed.
    pub seed: String,
    /// Number of resamples.
    pub resamples: usize,
    /// Two-sided alpha.
    pub alpha: f64,
}

impl Default for StatsOptions {
    fn default() -> Self {
        Self {
            seed: "seeky-eval-v1".to_owned(),
            resamples: 10_000,
            alpha: 0.05,
        }
    }
}

/// Statistical interpretation of a paired difference.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Significance {
    /// Significant at the configured alpha with an interval excluding zero.
    Significant,
    /// Not significant.
    NotSignificant,
    /// The p-value and interval disagree, or the interval is unavailable.
    Inconclusive,
}

/// Result of one paired metric comparison.
#[derive(Clone, Debug)]
pub struct PairedStatistic {
    /// Candidate minus baseline difference.
    pub delta: f64,
    /// Difference in points.
    pub delta_points: f64,
    /// Lower 95% confidence bound.
    pub ci95_low: f64,
    /// Upper 95% confidence bound.
    pub ci95_high: f64,
    /// Two-sided randomization p-value.
    pub p_value: f64,
    /// Holm-adjusted p-value when part of a family.
    pub holm_p: Option<f64>,
    /// Interpretation.
    pub significance: Significance,
}

/// Paired comparison result.
#[derive(Clone, Debug)]
pub struct Comparison {
    /// Baseline system ID.
    pub baseline_system_id: String,
    /// Candidate system ID(s).
    pub candidate_system_ids: Vec<String>,
    /// Number of paired queries.
    pub paired_queries: usize,
    /// Seed used.
    pub seed: String,
    /// Metric ID → paired statistic.
    pub metrics: BTreeMap<String, PairedStatistic>,
    /// The paired nDCG@10 of each group of questions (SPEC-0003-R45).
    pub groups: Vec<GroupComparison>,
}

/// Compare one baseline/candidate pair.
pub fn compare(
    baseline: &EvaluationResult,
    candidate: &EvaluationResult,
    options: &StatsOptions,
) -> Result<Comparison> {
    compare_many(baseline, &[("candidate", candidate)], options, "baseline")?
        .into_iter()
        .next()
        .ok_or_else(|| EvalError::data("STATS_INPUT_MISMATCH", "compare", "no candidate"))
}

/// Compare a baseline with one or more candidates and apply Holm adjustment
/// across each metric's candidate family.
pub fn compare_many(
    baseline: &EvaluationResult,
    candidates: &[(&str, &EvaluationResult)],
    options: &StatsOptions,
    baseline_name: &str,
) -> Result<Vec<Comparison>> {
    validate_options(options)?;
    if candidates.is_empty() {
        return Err(EvalError::data(
            "STATS_INPUT_MISMATCH",
            "compare",
            "at least one candidate is required",
        ));
    }
    validate_compatible(baseline, candidates)?;
    let draws = Draws::of(baseline.per_query.keys(), options);
    let mut comparisons = Vec::new();
    for (name, candidate) in candidates {
        comparisons.push(compare_questions(
            &question_rows(baseline, candidate)?,
            baseline.weighted_primary.zip(candidate.weighted_primary),
            &draws,
            options,
            baseline_name,
            name,
        )?);
    }
    adjust_family(&mut comparisons)?;
    Ok(comparisons)
}

/// Apply Holm to each metric of one family of comparisons.
pub(crate) fn adjust_family(comparisons: &mut [Comparison]) -> Result<()> {
    let metric_ids: BTreeSet<String> = comparisons
        .iter()
        .flat_map(|comparison| comparison.metrics.keys().cloned())
        .collect();
    for metric in metric_ids {
        let raw: Vec<(String, f64)> = comparisons
            .iter()
            .filter_map(|comparison| {
                comparison.metrics.get(&metric).map(|statistic| {
                    (
                        comparison.candidate_system_ids[0].clone(),
                        statistic.p_value,
                    )
                })
            })
            .collect();
        let adjusted = holm_adjust(&raw)?;
        for comparison in &mut *comparisons {
            if let Some(statistic) = comparison.metrics.get_mut(&metric) {
                statistic.holm_p = adjusted.get(&comparison.candidate_system_ids[0]).copied();
            }
        }
    }
    Ok(())
}

/// Holm step-down adjustment. Returns candidate ID → adjusted p-value.
pub fn holm_adjust(raw: &[(String, f64)]) -> Result<BTreeMap<String, f64>> {
    if raw
        .iter()
        .any(|(id, p)| id.is_empty() || !(0.0..=1.0).contains(p))
    {
        return Err(EvalError::data(
            "STATS_INPUT_MISMATCH",
            "holm",
            "invalid candidate ID or p-value",
        ));
    }
    let mut sorted = raw.to_vec();
    sorted.sort_by(|left, right| {
        left.1
            .total_cmp(&right.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    let m = sorted.len();
    let mut result = BTreeMap::new();
    let mut running = 0.0_f64;
    for (index, (id, p)) in sorted.into_iter().enumerate() {
        let adjusted = ((m - index) as f64 * p).min(1.0).max(running);
        running = adjusted;
        result.insert(id, adjusted);
    }
    Ok(result)
}

pub(crate) fn validate_options(options: &StatsOptions) -> Result<()> {
    if options.seed.is_empty()
        || options.seed.len() > 64
        || !options.seed.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(EvalError::data(
            "SCHEMA",
            "stats.seed",
            "seed must be 1..=64 printable ASCII bytes",
        ));
    }
    if options.resamples == 0 {
        return Err(EvalError::data(
            "SCHEMA",
            "stats.resamples",
            "resamples must be positive",
        ));
    }
    if !(0.0..1.0).contains(&options.alpha) {
        return Err(EvalError::data(
            "SCHEMA",
            "stats.alpha",
            "alpha must be in (0, 1)",
        ));
    }
    Ok(())
}

pub(crate) fn validate_compatible(
    baseline: &EvaluationResult,
    candidates: &[(&str, &EvaluationResult)],
) -> Result<()> {
    for (name, candidate) in candidates {
        if name.trim().is_empty() {
            return Err(EvalError::data(
                "STATS_INPUT_MISMATCH",
                "compare",
                "candidate ID is empty",
            ));
        }
        if baseline.dataset_fingerprint != candidate.dataset_fingerprint
            || baseline.query_set_sha256 != candidate.query_set_sha256
            || baseline.split != candidate.split
            || baseline.configuration != candidate.configuration
        {
            return Err(EvalError::data(
                "STATS_INPUT_MISMATCH",
                "compare",
                "datasets, query sets, splits, or configurations differ",
            ));
        }
        if baseline.query_contexts != candidate.query_contexts {
            return Err(EvalError::data(
                "STATS_INPUT_MISMATCH",
                "compare",
                "query contexts differ",
            ));
        }
        let metrics = |result: &EvaluationResult| {
            result
                .per_query
                .values()
                .flat_map(|rows| rows.keys().cloned())
                .collect::<BTreeSet<_>>()
        };
        if metrics(baseline) != metrics(candidate) {
            return Err(EvalError::data(
                "STATS_INPUT_MISMATCH",
                "compare",
                "metric definitions differ",
            ));
        }
    }
    Ok(())
}

/// The metrics of two systems for one question.
pub(crate) struct QuestionRows<'a> {
    pub(crate) question: String,
    pub(crate) context: QueryContext,
    pub(crate) baseline: &'a BTreeMap<String, f64>,
    pub(crate) candidate: &'a BTreeMap<String, f64>,
}

/// One metric of two systems for one question.
#[derive(Clone, Debug)]
pub(crate) struct QuestionValues {
    pub(crate) question: String,
    pub(crate) baseline: f64,
    pub(crate) candidate: f64,
    pub(crate) context: QueryContext,
}

/// Pair two compatible results by question, sorted by query ID.
pub(crate) fn question_rows<'a>(
    baseline: &'a EvaluationResult,
    candidate: &'a EvaluationResult,
) -> Result<Vec<QuestionRows<'a>>> {
    let missing = |what: &str, query_id: &str| {
        EvalError::data(
            "STATS_INPUT_MISMATCH",
            "compare",
            format!("{what} missing for {query_id}"),
        )
    };
    baseline
        .per_query
        .iter()
        .map(|(query_id, rows)| {
            Ok(QuestionRows {
                question: query_id.clone(),
                context: *(baseline.query_contexts.get(query_id))
                    .ok_or_else(|| missing("query context is", query_id))?,
                baseline: rows,
                candidate: (candidate.per_query.get(query_id))
                    .ok_or_else(|| missing("candidate metrics are", query_id))?,
            })
        })
        .collect()
}

/// The random draws of a comparison. They depend on the question or on its
/// position alone (SPEC-0003 §4.5), so every metric, every group, and every
/// candidate reads the same ones.
pub(crate) struct Draws {
    /// For each question, whether each resample turns its difference around.
    turned: BTreeMap<String, Vec<bool>>,
    /// For each resample, the value of each position.
    positions: Vec<Vec<f64>>,
}

impl Draws {
    pub(crate) fn of<'a>(
        questions: impl Iterator<Item = &'a String>,
        options: &StatsOptions,
    ) -> Self {
        let draw = |purpose: &str, resample: usize, key: &dyn std::fmt::Display| {
            unit(&options.seed, purpose, &format!("{resample}:{key}"))
        };
        let turned: BTreeMap<_, _> = questions
            .map(|question| {
                let turned = (0..options.resamples)
                    .map(|resample| draw("paired-randomization", resample, question) < 0.5)
                    .collect();
                (question.clone(), turned)
            })
            .collect();
        let positions = (0..options.resamples)
            .map(|resample| {
                (0..turned.len())
                    .map(|position| draw("paired-bootstrap", resample, &position))
                    .collect()
            })
            .collect();
        Self { turned, positions }
    }

    /// The draw of a resample for one position, among `len` choices.
    fn pick(&self, resample: usize, position: usize, len: usize) -> usize {
        ((self.positions[resample][position] * len as f64) as usize).min(len - 1)
    }
}

/// Compare two systems over distinct questions, sorted. `weighted` holds the
/// weighted primary of both, where the results already have it.
pub(crate) fn compare_questions(
    questions: &[QuestionRows<'_>],
    weighted: Option<(f64, f64)>,
    draws: &Draws,
    options: &StatsOptions,
    baseline_name: &str,
    candidate_name: &str,
) -> Result<Comparison> {
    let metric_ids: BTreeSet<&String> = questions
        .iter()
        .flat_map(|question| question.baseline.keys())
        .collect();
    let mut metrics = BTreeMap::new();
    let mut paired_queries = 0;
    let mut groups = Vec::new();
    for metric in metric_ids {
        let values = values_of(questions, metric)?;
        paired_queries = paired_queries.max(values.len());
        metrics.insert(
            metric.clone(),
            paired_statistic(&values, draws, options, false)?,
        );
        if metric == PRIMARY_METRIC {
            groups = compare_groups(&values, draws, options)?;
            let values: Vec<_> = values
                .into_iter()
                .filter(|value| {
                    value.context.configuration == EvaluationConfiguration::Default
                        && slice_weight(value.context.language_slice).is_some()
                })
                .collect();
            let weighted = weighted.or_else(|| {
                let primary = |side| weighted_primary(&slice_means(&values, side)).ok();
                primary(|value| value.baseline).zip(primary(|value| value.candidate))
            });
            if let Some((baseline, candidate)) = weighted
                && !values.is_empty()
            {
                let mut statistic = paired_statistic(&values, draws, options, true)?;
                statistic.delta = candidate - baseline;
                statistic.delta_points = 100.0 * statistic.delta;
                metrics.insert("weighted_primary".to_owned(), statistic);
            }
        }
    }
    Ok(Comparison {
        baseline_system_id: baseline_name.to_owned(),
        candidate_system_ids: vec![candidate_name.to_owned()],
        paired_queries,
        seed: options.seed.clone(),
        metrics,
        groups,
    })
}

/// The values of one metric, for the questions that have it.
fn values_of(questions: &[QuestionRows<'_>], metric: &str) -> Result<Vec<QuestionValues>> {
    questions
        .iter()
        .filter_map(|rows| Some((rows, *rows.baseline.get(metric)?)))
        .map(|(rows, baseline)| {
            let candidate = rows.candidate.get(metric).ok_or_else(|| {
                EvalError::data(
                    "STATS_INPUT_MISMATCH",
                    "compare",
                    format!("metric {metric} is missing for {}", rows.question),
                )
            })?;
            Ok(QuestionValues {
                question: rows.question.clone(),
                baseline,
                candidate: *candidate,
                context: rows.context,
            })
        })
        .collect()
}

fn slice_means(
    values: &[QuestionValues],
    side: fn(&QuestionValues) -> f64,
) -> BTreeMap<LanguageSlice, f64> {
    let mut sums: BTreeMap<LanguageSlice, (f64, usize)> = BTreeMap::new();
    for value in values {
        let entry = sums.entry(value.context.language_slice).or_default();
        entry.0 += side(value);
        entry.1 += 1;
    }
    sums.into_iter()
        .map(|(slice, (sum, count))| (slice, sum / count as f64))
        .collect()
}

fn slice_weight(slice: LanguageSlice) -> Option<f64> {
    match slice {
        LanguageSlice::Pt => Some(0.35),
        LanguageSlice::En => Some(0.35),
        LanguageSlice::CrossLingual => Some(0.15),
        LanguageSlice::Other => Some(0.15),
        LanguageSlice::NonLatinNonRegression => None,
    }
}

pub(crate) fn paired_statistic(
    pairs: &[QuestionValues],
    draws: &Draws,
    options: &StatsOptions,
    weighted: bool,
) -> Result<PairedStatistic> {
    let differences: Vec<f64> = pairs
        .iter()
        .map(|pair| pair.candidate - pair.baseline)
        .collect();
    let weights = if weighted {
        let counts = pair_slice_counts(pairs);
        pairs
            .iter()
            .map(|QuestionValues { context, .. }| {
                let weight = slice_weight(context.language_slice).ok_or_else(|| {
                    EvalError::data(
                        "STATS_INPUT_MISMATCH",
                        "compare",
                        "non-weighted query in weighted statistic",
                    )
                })?;
                let count = counts.get(&context.language_slice).copied().unwrap_or(1);
                Ok(weight / count as f64)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![1.0 / differences.len() as f64; differences.len()]
    };
    let observed: f64 = differences
        .iter()
        .zip(&weights)
        .map(|(difference, weight)| difference * weight)
        .sum();
    let turned = pairs
        .iter()
        .map(|pair| {
            draws.turned.get(&pair.question).ok_or_else(|| {
                EvalError::data(
                    "STATS_INPUT_MISMATCH",
                    "compare",
                    format!("{} is not a question of this comparison", pair.question),
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut sampled = vec![0.0_f64; options.resamples];
    for ((difference, weight), turned) in differences.iter().zip(&weights).zip(turned) {
        for (sum, turned) in sampled.iter_mut().zip(turned) {
            let sign = if *turned { -1.0 } else { 1.0 };
            *sum += sign * difference * weight;
        }
    }
    let extreme = sampled
        .iter()
        .filter(|sampled| sampled.abs() >= observed.abs() - 1e-15)
        .count();
    let p_value = (1.0 + extreme as f64) / (options.resamples as f64 + 1.0);
    let slice_positions = if weighted {
        let mut positions: BTreeMap<LanguageSlice, Vec<usize>> = BTreeMap::new();
        for (index, pair) in pairs.iter().enumerate() {
            positions
                .entry(pair.context.language_slice)
                .or_default()
                .push(index);
        }
        Some(positions)
    } else {
        None
    };
    let mut boot = Vec::with_capacity(options.resamples);
    for resample in 0..options.resamples {
        let sampled = if let Some(positions) = &slice_positions {
            let mut sum = 0.0;
            for (slice, indices) in positions {
                let weight = slice_weight(*slice).ok_or_else(|| {
                    EvalError::data(
                        "STATS_INPUT_MISMATCH",
                        "compare",
                        "non-weighted query in weighted statistic",
                    )
                })?;
                for global_index in indices {
                    let pick = draws.pick(resample, *global_index, indices.len());
                    sum += differences[indices[pick]] * weight / indices.len() as f64;
                }
            }
            sum
        } else {
            let mut sum = 0.0;
            for (index, weight) in weights.iter().enumerate() {
                sum += differences[draws.pick(resample, index, pairs.len())] * weight;
            }
            sum
        };
        boot.push(sampled);
    }
    boot.sort_by(f64::total_cmp);
    let ci95_low = quantile(&boot, 0.025);
    let ci95_high = quantile(&boot, 0.975);
    let significant = p_value < options.alpha && (ci95_low > 0.0 || ci95_high < 0.0);
    let significance = if significant {
        Significance::Significant
    } else if (ci95_low <= 0.0 && ci95_high >= 0.0) && p_value >= options.alpha {
        Significance::NotSignificant
    } else {
        Significance::Inconclusive
    };
    Ok(PairedStatistic {
        delta: observed,
        delta_points: 100.0 * observed,
        ci95_low,
        ci95_high,
        p_value,
        holm_p: None,
        significance,
    })
}

fn pair_slice_counts(pairs: &[QuestionValues]) -> BTreeMap<LanguageSlice, usize> {
    let mut counts = BTreeMap::new();
    for pair in pairs {
        *counts.entry(pair.context.language_slice).or_default() += 1;
    }
    counts
}

fn unit(seed: &str, purpose: &str, key: &str) -> f64 {
    let input = format!("SDC1\0{seed}\0{purpose}\0{key}");
    let digest = Sha256::digest(input.as_bytes());
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes) as f64 / 18_446_744_073_709_551_616.0
}

fn quantile(values: &[f64], probability: f64) -> f64 {
    if values.len() == 1 {
        return values[0];
    }
    let position = (values.len() - 1) as f64 * probability;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    let fraction = position - lower as f64;
    values[lower] + (values[upper] - values[lower]) * fraction
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::QueryCategory;

    const CONTEXT: QueryContext = QueryContext {
        category: QueryCategory::Conceptual,
        language_slice: LanguageSlice::En,
        configuration: EvaluationConfiguration::Default,
        kind: None,
    };

    fn pair(question: &str, baseline: f64, candidate: f64) -> QuestionValues {
        QuestionValues {
            question: question.to_owned(),
            baseline,
            candidate,
            context: CONTEXT,
        }
    }

    fn statistic(
        pairs: &[QuestionValues],
        options: &StatsOptions,
        weighted: bool,
    ) -> Result<PairedStatistic> {
        let draws = Draws::of(pairs.iter().map(|pair| &pair.question), options);
        paired_statistic(pairs, &draws, options, weighted)
    }

    #[test]
    fn randomization_and_bootstrap_match_fixed_seed_reference() {
        let pairs: Vec<_> = [0.00, 0.02, 0.04, 0.06, 0.08, 0.10, 0.12, 0.16]
            .into_iter()
            .enumerate()
            .map(|(index, difference)| pair(&format!("q{:02}", index + 1), 0.0, difference))
            .collect();
        let options = StatsOptions {
            seed: "seeky-eval-reference-v1".to_owned(),
            resamples: 10_000,
            alpha: 0.05,
        };
        let stat = statistic(&pairs, &options, false).unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/reference-v1/expected.json"))
                .unwrap();
        let statistics = &expected["statistics-v1"];
        let ci = statistics["bootstrap_ci95"].as_array().unwrap();
        assert!(
            (stat.delta - statistics["observed_mean_difference"].as_f64().unwrap()).abs() < 1e-12
        );
        assert!(
            (stat.p_value - statistics["randomization_p_two_sided"].as_f64().unwrap()).abs()
                < 1e-12
        );
        assert!((stat.ci95_low - ci[0].as_f64().unwrap()).abs() < 1e-12);
        assert!((stat.ci95_high - ci[1].as_f64().unwrap()).abs() < 1e-12);
        // p = (1 + n_extreme) / (10_000 + 1), so the count is recoverable.
        let extreme_count = (stat.p_value * 10_001.0 - 1.0).round();
        assert_eq!(
            extreme_count as u64,
            statistics["randomization_extreme_count"].as_u64().unwrap()
        );
        assert_eq!(stat.significance, Significance::Significant);
    }

    #[test]
    fn paired_statistics_are_seed_reproducible() {
        let pairs = ["q1", "q2", "q3"].map(|id| pair(id, 0.1, 0.2));
        let options = StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 100,
            alpha: 0.05,
        };
        let first = statistic(&pairs, &options, false).unwrap();
        let second = statistic(&pairs, &options, false).unwrap();
        assert_eq!(first.p_value, second.p_value);
        assert_eq!(first.ci95_low, second.ci95_low);
    }

    fn simple_result(offset: f64) -> EvaluationResult {
        let contexts = ["q1", "q2"]
            .into_iter()
            .map(|id| (id.to_owned(), CONTEXT))
            .collect();
        let per_query = ["q1", "q2"]
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                (
                    id.to_owned(),
                    BTreeMap::from([("ndcg_10".to_owned(), 0.5 + offset + index as f64 * 0.01)]),
                )
            })
            .collect();
        EvaluationResult {
            dataset_fingerprint: "f".to_owned(),
            query_set_sha256: "q".to_owned(),
            split: crate::dataset::Split::Dev,
            configuration: EvaluationConfiguration::Default,
            per_query,
            query_contexts: contexts,
            macro_metrics: BTreeMap::new(),
            category_metrics: BTreeMap::new(),
            language_metrics: BTreeMap::new(),
            kind_metrics: BTreeMap::new(),
            weighted_primary: None,
            queries_without_positive: 0,
            unavailable_metrics: BTreeSet::new(),
        }
    }

    #[test]
    fn compare_builds_paired_statistics_and_holm_family() {
        let baseline = simple_result(0.0);
        let candidate_a = simple_result(0.1);
        let candidate_b = simple_result(0.2);
        let options = StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 200,
            alpha: 0.05,
        };
        let comparisons = compare_many(
            &baseline,
            &[("a", &candidate_a), ("b", &candidate_b)],
            &options,
            "base",
        )
        .unwrap();
        assert_eq!(comparisons.len(), 2);
        assert!(comparisons[0].metrics["ndcg_10"].holm_p.is_some());
        assert!(comparisons[1].metrics["ndcg_10"].holm_p.is_some());
    }

    #[test]
    fn weighted_statistic_uses_fixed_slice_weights() {
        fn result(offset: f64) -> EvaluationResult {
            let entries = [
                ("qpt", LanguageSlice::Pt, 0.4),
                ("qen", LanguageSlice::En, 0.5),
                ("qx", LanguageSlice::CrossLingual, 0.6),
                ("qo", LanguageSlice::Other, 0.7),
            ];
            let contexts = entries
                .iter()
                .map(|(id, slice, _)| {
                    (
                        (*id).to_owned(),
                        QueryContext {
                            language_slice: *slice,
                            ..CONTEXT
                        },
                    )
                })
                .collect();
            let per_query = entries
                .iter()
                .map(|(id, _, value)| {
                    (
                        (*id).to_owned(),
                        BTreeMap::from([("ndcg_10".to_owned(), value + offset)]),
                    )
                })
                .collect();
            EvaluationResult {
                dataset_fingerprint: "f".to_owned(),
                query_set_sha256: "q".to_owned(),
                split: crate::dataset::Split::Dev,
                configuration: EvaluationConfiguration::Default,
                per_query,
                query_contexts: contexts,
                macro_metrics: BTreeMap::new(),
                category_metrics: BTreeMap::new(),
                language_metrics: BTreeMap::new(),
                kind_metrics: BTreeMap::new(),
                weighted_primary: Some(0.51 + offset),
                queries_without_positive: 0,
                unavailable_metrics: BTreeSet::new(),
            }
        }
        let comparison = compare(
            &result(0.0),
            &result(0.1),
            &StatsOptions {
                seed: "fixed".to_owned(),
                resamples: 200,
                alpha: 0.05,
            },
        )
        .unwrap();
        let weighted = &comparison.metrics["weighted_primary"];
        assert!((weighted.delta - 0.1).abs() < 1e-12);
        assert!((weighted.delta_points - 10.0).abs() < 1e-12);
    }

    #[test]
    fn holm_adjustment_matches_reference() {
        let raw = vec![
            ("cand-a".to_owned(), 0.04),
            ("cand-b".to_owned(), 0.01),
            ("cand-c".to_owned(), 0.03),
        ];
        let adjusted = holm_adjust(&raw).unwrap();
        assert!((adjusted["cand-b"] - 0.03).abs() < 1e-12);
        assert!((adjusted["cand-c"] - 0.06).abs() < 1e-12);
        assert!((adjusted["cand-a"] - 0.06).abs() < 1e-12);
    }

    #[test]
    fn property_sign_symmetry_and_query_permutation() {
        let mut pairs = [("q1", 0.1), ("q2", 0.2), ("q3", -0.05)]
            .map(|(id, difference)| pair(id, 0.0, difference));
        let options = StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 1000,
            alpha: 0.05,
        };
        let first = statistic(&pairs, &options, false).unwrap();
        pairs.reverse();
        let permuted = statistic(&pairs, &options, false).unwrap();
        assert!((first.delta - permuted.delta).abs() < 1e-12);
        assert!((first.p_value - permuted.p_value).abs() < 1e-12);
        for pair in &mut pairs {
            pair.candidate = -pair.candidate;
        }
        let reversed = statistic(&pairs, &options, false).unwrap();
        assert!((first.p_value - reversed.p_value).abs() < 1e-12);
    }
}
