//! Metric definitions, nominal aggregates, and document/passage evaluation
//! (SPEC-0003 R6–R10).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::dataset::{
    AnswerUnit, Dataset, EvaluationConfiguration, LanguageSlice, Query, QueryCategory, QueryId,
    QueryKind, Split,
};
use crate::error::{EvalError, Result};
use crate::run::{Run, RunRow, RunTarget};

/// One metric requested by a caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MetricKind {
    /// Document nDCG.
    Ndcg,
    /// Document condensed-list nDCG (SPEC-0003-R34, D-0105): drops unjudged
    /// documents before applying cutoff `k`. Secondary pool-completeness
    /// diagnostic only; never decides a gate.
    CondensedNdcg,
    /// Fraction of the top-`k` returned documents absent from the query's
    /// judgments (SPEC-0003-R34, D-0105).
    UnjudgedRate,
    /// Document MRR.
    Mrr,
    /// Document recall.
    Recall,
    /// Document success.
    Success,
    /// Passage nDCG.
    PassageNdcg,
    /// Passage MRR.
    PassageMrr,
    /// Passage recall.
    PassageRecall,
    /// Passage success.
    PassageSuccess,
    /// Document duplicate rate.
    DuplicateRate,
    /// Document collapsible duplicate rate (SPEC-0003-R33).
    CollapsibleDuplicateRate,
    /// Document family recall (SPEC-0003-R33).
    FamilyRecall,
    /// Distinct positive subtopics.
    DistinctRelevant,
    /// Fraction of positive subtopics covered.
    SubtopicRecall,
    /// Binary-subtopic α-nDCG.
    AlphaNdcg,
}

/// Metric plus cutoff.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct MetricSpec {
    /// Metric family.
    pub kind: MetricKind,
    /// Cutoff in 1..=1000.
    pub cutoff: u32,
}

impl MetricSpec {
    /// Construct a validated metric.
    pub fn new(kind: MetricKind, cutoff: u32) -> Result<Self> {
        if !(1..=1000).contains(&cutoff) {
            return Err(EvalError::data(
                "SCHEMA",
                "metric.cutoff",
                "metric cutoff must be in 1..=1000",
            ));
        }
        Ok(Self { kind, cutoff })
    }

    /// Stable report identifier (`ndcg_10`, `passage_ndcg_10`, …).
    #[must_use]
    pub fn id(self) -> String {
        let prefix = match self.kind {
            MetricKind::Ndcg => "ndcg",
            MetricKind::CondensedNdcg => "condensed_ndcg",
            MetricKind::UnjudgedRate => "unjudged_rate",
            MetricKind::Mrr => "mrr",
            MetricKind::Recall => "recall",
            MetricKind::Success => "success",
            MetricKind::PassageNdcg => "passage_ndcg",
            MetricKind::PassageMrr => "passage_mrr",
            MetricKind::PassageRecall => "passage_recall",
            MetricKind::PassageSuccess => "passage_success",
            MetricKind::DuplicateRate => "duplicate_rate",
            MetricKind::CollapsibleDuplicateRate => "collapsible_duplicate_rate",
            MetricKind::FamilyRecall => "family_recall",
            MetricKind::DistinctRelevant => "distinct_relevant",
            MetricKind::SubtopicRecall => "subtopic_recall",
            MetricKind::AlphaNdcg => "alpha_ndcg",
        };
        format!("{prefix}_{}", self.cutoff)
    }

    /// Whether the metric operates on canonical passages.
    #[must_use]
    pub const fn is_passage(self) -> bool {
        matches!(
            self.kind,
            MetricKind::PassageNdcg
                | MetricKind::PassageMrr
                | MetricKind::PassageRecall
                | MetricKind::PassageSuccess
        )
    }
}

/// Default and custom metric selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MetricSelection {
    /// Ordered unique metrics.
    pub metrics: Vec<MetricSpec>,
}

impl Default for MetricSelection {
    fn default() -> Self {
        Self {
            metrics: vec![
                MetricSpec {
                    kind: MetricKind::Ndcg,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::CondensedNdcg,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::UnjudgedRate,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::Mrr,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::Success,
                    cutoff: 1,
                },
                MetricSpec {
                    kind: MetricKind::Recall,
                    cutoff: 100,
                },
                MetricSpec {
                    kind: MetricKind::PassageNdcg,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::DuplicateRate,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::CollapsibleDuplicateRate,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::FamilyRecall,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::DistinctRelevant,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::SubtopicRecall,
                    cutoff: 10,
                },
                MetricSpec {
                    kind: MetricKind::AlphaNdcg,
                    cutoff: 10,
                },
            ],
        }
    }
}

impl MetricSelection {
    /// Parse report IDs such as `ndcg_10` and `passage_recall_100`.
    pub fn from_ids(ids: &[&str]) -> Result<Self> {
        let mut metrics = Vec::new();
        for id in ids {
            metrics.push(MetricSpec::from_id(id)?);
        }
        metrics.sort_unstable();
        metrics.dedup();
        Ok(Self { metrics })
    }

    /// Maximum cutoff requested.
    #[must_use]
    pub fn max_cutoff(&self) -> u32 {
        self.metrics
            .iter()
            .map(|metric| metric.cutoff)
            .max()
            .unwrap_or(1)
    }

    /// Metric IDs in deterministic order.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.metrics.iter().map(|metric| metric.id()).collect()
    }
}

impl MetricSpec {
    fn from_id(id: &str) -> Result<Self> {
        let (kind, cutoff) = if let Some(value) = id.strip_prefix("passage_") {
            let (name, cutoff) = split_metric_id(value)?;
            let kind = match name {
                "ndcg" => MetricKind::PassageNdcg,
                "mrr" => MetricKind::PassageMrr,
                "recall" => MetricKind::PassageRecall,
                "success" => MetricKind::PassageSuccess,
                _ => {
                    return Err(EvalError::data(
                        "SCHEMA",
                        "metric",
                        format!("unknown passage metric: {id}"),
                    ));
                }
            };
            (kind, cutoff)
        } else {
            let (name, cutoff) = split_metric_id(id)?;
            let kind = match name {
                "ndcg" => MetricKind::Ndcg,
                "condensed_ndcg" => MetricKind::CondensedNdcg,
                "unjudged_rate" => MetricKind::UnjudgedRate,
                "mrr" => MetricKind::Mrr,
                "recall" => MetricKind::Recall,
                "success" => MetricKind::Success,
                "duplicate_rate" => MetricKind::DuplicateRate,
                "collapsible_duplicate_rate" => MetricKind::CollapsibleDuplicateRate,
                "family_recall" => MetricKind::FamilyRecall,
                "distinct_relevant" => MetricKind::DistinctRelevant,
                "subtopic_recall" => MetricKind::SubtopicRecall,
                "alpha_ndcg" => MetricKind::AlphaNdcg,
                _ => {
                    return Err(EvalError::data(
                        "SCHEMA",
                        "metric",
                        format!("unknown metric: {id}"),
                    ));
                }
            };
            (kind, cutoff)
        };
        MetricSpec::new(kind, cutoff)
    }
}

fn split_metric_id(id: &str) -> Result<(&str, u32)> {
    let (name, cutoff) = id.rsplit_once('_').ok_or_else(|| {
        EvalError::data("SCHEMA", "metric", format!("metric has no cutoff: {id}"))
    })?;
    let cutoff = cutoff
        .parse::<u32>()
        .map_err(|_| EvalError::data("SCHEMA", "metric", format!("invalid metric cutoff: {id}")))?;
    Ok((name, cutoff))
}

/// Query reporting context retained for weighted and grouped statistics.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct QueryContext {
    /// Category.
    pub category: QueryCategory,
    /// Language slice.
    pub language_slice: LanguageSlice,
    /// Evaluation configuration.
    pub configuration: EvaluationConfiguration,
    /// How the person asked, where the set has kinds.
    pub kind: Option<QueryKind>,
}

/// Per-query and aggregate metrics for one dataset/run.
#[derive(Clone, Debug)]
pub struct EvaluationResult {
    /// Dataset fingerprint.
    pub dataset_fingerprint: String,
    /// Selected query-set hash.
    pub query_set_sha256: String,
    /// Split.
    pub split: Split,
    /// Configuration.
    pub configuration: EvaluationConfiguration,
    /// Query ID → metric ID → ratio.
    pub per_query: BTreeMap<QueryId, BTreeMap<String, f64>>,
    /// Query ID → category/language/configuration.
    pub query_contexts: BTreeMap<QueryId, QueryContext>,
    /// Macro metric values.
    pub macro_metrics: BTreeMap<String, f64>,
    /// Category → metric values.
    pub category_metrics: BTreeMap<String, BTreeMap<String, f64>>,
    /// Language slice → metric values.
    pub language_metrics: BTreeMap<String, BTreeMap<String, f64>>,
    /// Kind of question → metric values; empty where the set has no kinds.
    pub kind_metrics: BTreeMap<String, BTreeMap<String, f64>>,
    /// Weighted primary nDCG@10 when all four slices exist.
    pub weighted_primary: Option<f64>,
    /// Queries with no positive target-level judgment.
    pub queries_without_positive: usize,
    /// Requested metrics that could not be computed for this dataset/run.
    pub unavailable_metrics: BTreeSet<String>,
}

/// Evaluate one document or passage run.
pub fn evaluate(
    dataset: &Dataset,
    run: &Run,
    selection: &MetricSelection,
) -> Result<EvaluationResult> {
    validate_run_for_dataset(dataset, run)?;
    let is_passage = run.rows.first().is_some_and(|row| row.target.is_passage());
    let mut per_query: BTreeMap<QueryId, BTreeMap<String, f64>> = BTreeMap::new();
    let mut query_contexts = BTreeMap::new();
    let mut requested = BTreeSet::new();
    for metric in &selection.metrics {
        requested.insert(metric.id());
    }

    let mut has_exploratory = false;
    let mut exploratory_missing_labels = false;
    for query in dataset.queries() {
        query_contexts.insert(
            query.id.clone(),
            QueryContext {
                category: query.category,
                language_slice: query.language_slice,
                configuration: query.configuration,
                kind: query.kind,
            },
        );
        if query.category == QueryCategory::Exploratory {
            has_exploratory = true;
            let positive_labels = dataset
                .document_judgments(&query.id)
                .iter()
                .filter(|judgment| judgment.grade > 0)
                .flat_map(|judgment| judgment.subtopic_labels.iter())
                .collect::<BTreeSet<_>>();
            if positive_labels.is_empty() {
                exploratory_missing_labels = true;
            }
        }
    }
    let has_diversity = has_exploratory && !exploratory_missing_labels;
    if has_exploratory && exploratory_missing_labels {
        let wants_diversity = selection.metrics.iter().any(|metric| {
            matches!(
                metric.kind,
                MetricKind::DistinctRelevant | MetricKind::SubtopicRecall | MetricKind::AlphaNdcg
            )
        });
        if wants_diversity {
            return Err(EvalError::data(
                "UNSUPPORTED_METRIC",
                "metrics",
                "exploratory queries must have positive subtopic labels",
            ));
        }
    }

    let mut rows_by_query: BTreeMap<&str, Vec<&RunRow>> = BTreeMap::new();
    for row in &run.rows {
        rows_by_query
            .entry(row.query_id.as_str())
            .or_default()
            .push(row);
    }

    let mut queries_without_positive = 0;
    for query in dataset.queries() {
        let rows = rows_by_query
            .get(query.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let concepts = if is_passage {
            TargetConcepts::from_passages(dataset, query)
        } else {
            TargetConcepts::from_documents(dataset, query)
        };
        if concepts.positive.is_empty() {
            queries_without_positive += 1;
        }
        let returned = returned_targets(dataset, query, rows);
        let mut metrics = BTreeMap::new();
        for spec in &selection.metrics {
            if spec.is_passage() != is_passage {
                continue;
            }
            if let Some(value) = compute_metric(spec, &concepts, &returned, dataset, &query.id) {
                metrics.insert(spec.id(), value);
            }
        }
        if !is_passage && has_diversity && query.category == QueryCategory::Exploratory {
            for spec in &selection.metrics {
                if matches!(
                    spec.kind,
                    MetricKind::DistinctRelevant
                        | MetricKind::SubtopicRecall
                        | MetricKind::AlphaNdcg
                ) && let Some(value) = compute_diversity_metric(spec, &returned, &concepts)
                {
                    metrics.insert(spec.id(), value);
                }
            }
        }
        per_query.insert(query.id.clone(), metrics);
    }

    let mut macro_metrics = aggregate_queries(&per_query, dataset.queries().iter(), None);
    let mut unavailable_metrics = BTreeSet::new();
    for metric in &requested {
        if !macro_metrics.contains_key(metric) {
            unavailable_metrics.insert(metric.clone());
        }
    }
    let mut category_metrics = BTreeMap::new();
    for category in QueryCategory::ALL {
        let values = aggregate_queries(
            &per_query,
            dataset
                .queries()
                .iter()
                .filter(|query| query.category == category),
            None,
        );
        if !values.is_empty() {
            category_metrics.insert(category.as_str().to_owned(), values);
        }
    }
    let mut language_metrics = BTreeMap::new();
    for slice in LanguageSlice::ALL {
        let values = aggregate_queries(
            &per_query,
            dataset
                .queries()
                .iter()
                .filter(|query| query.language_slice == slice),
            None,
        );
        if !values.is_empty() {
            language_metrics.insert(slice.as_str().to_owned(), values);
        }
    }
    let mut kind_metrics = BTreeMap::new();
    for kind in QueryKind::ALL {
        let values = aggregate_queries(
            &per_query,
            dataset
                .queries()
                .iter()
                .filter(|query| query.kind == Some(kind)),
            None,
        );
        if !values.is_empty() {
            kind_metrics.insert(kind.as_str().to_owned(), values);
        }
    }
    if !is_passage
        && !macro_metrics.contains_key("ndcg_10")
        && selection
            .metrics
            .iter()
            .any(|metric| metric.id() == "ndcg_10")
    {
        unavailable_metrics.insert("ndcg_10".to_owned());
    }

    let weighted_primary = if is_passage {
        None
    } else {
        let default_queries: Vec<_> = dataset
            .queries()
            .iter()
            .filter(|query| query.configuration == EvaluationConfiguration::Default)
            .collect();
        let mut slice_values = BTreeMap::new();
        for slice in LanguageSlice::ALL {
            let values: Vec<f64> = default_queries
                .iter()
                .filter(|query| query.language_slice == slice)
                .filter_map(|query| {
                    per_query
                        .get(&query.id)
                        .and_then(|metrics| metrics.get("ndcg_10").copied())
                })
                .collect();
            if !values.is_empty() {
                slice_values.insert(slice, values.iter().sum::<f64>() / values.len() as f64);
            }
        }
        weighted_primary(&slice_values).ok()
    };

    macro_metrics.retain(|metric, _| !unavailable_metrics.contains(metric));
    Ok(EvaluationResult {
        dataset_fingerprint: dataset.fingerprint.clone(),
        query_set_sha256: dataset.query_set_sha256().to_owned(),
        split: dataset.split,
        configuration: dataset.configuration,
        per_query,
        query_contexts,
        macro_metrics,
        category_metrics,
        language_metrics,
        kind_metrics,
        weighted_primary,
        queries_without_positive,
        unavailable_metrics,
    })
}

/// Compute the fixed-weight primary score. Every language slice is required.
pub fn weighted_primary(slice_means: &BTreeMap<LanguageSlice, f64>) -> Result<f64> {
    let mut total = 0.0;
    for (slice, weight) in [
        (LanguageSlice::Pt, 0.35),
        (LanguageSlice::En, 0.35),
        (LanguageSlice::CrossLingual, 0.15),
        (LanguageSlice::Other, 0.15),
    ] {
        let value = slice_means.get(&slice).ok_or_else(|| {
            EvalError::data(
                "UNSUPPORTED_METRIC",
                "weighted_primary",
                format!("missing language slice: {}", slice.as_str()),
            )
        })?;
        total += weight * value;
    }
    Ok(total)
}

fn aggregate_queries<'a>(
    per_query: &BTreeMap<QueryId, BTreeMap<String, f64>>,
    queries: impl Iterator<Item = &'a crate::dataset::Query>,
    metric_filter: Option<&BTreeSet<String>>,
) -> BTreeMap<String, f64> {
    let mut sums: BTreeMap<String, (f64, usize)> = BTreeMap::new();
    for query in queries {
        if let Some(metrics) = per_query.get(&query.id) {
            for (metric, value) in metrics {
                if metric_filter.is_some_and(|filter| !filter.contains(metric)) {
                    continue;
                }
                let entry = sums.entry(metric.clone()).or_insert((0.0, 0));
                entry.0 += value;
                entry.1 += 1;
            }
        }
    }
    sums.into_iter()
        .filter(|(_, (_, count))| *count > 0)
        .map(|(metric, (sum, count))| (metric, sum / count as f64))
        .collect()
}

/// What one place of a list is an answer of.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Target<'a> {
    /// The document or the passage with this ID.
    One(&'a str),
    /// A file, whatever place of it is returned.
    File(&'a str),
    /// The passage of this kind at these offsets of a file, in whatever place.
    PassageOfFile(&'a str, u64, u64, &'a str),
}

/// One place of a list.
#[derive(Clone, Copy, Debug)]
struct Returned<'a> {
    id: &'a str,
    target: Target<'a>,
    /// Whether an earlier place already gave this target.
    repeated: bool,
}

impl Returned<'_> {
    /// The grade that this place adds to the list.
    fn grade(&self, grades: &BTreeMap<Target<'_>, u8>) -> u8 {
        if self.repeated {
            return 0;
        }
        grades.get(&self.target).copied().unwrap_or(0)
    }
}

/// What a returned or judged ID stands for in this query (SPEC-0003-R49).
fn target_of<'a>(dataset: &'a Dataset, query: &Query, id: &'a str, is_passage: bool) -> Target<'a> {
    if query.answer.unwrap_or_default() == AnswerUnit::File {
        return Target::One(id);
    }
    if !is_passage {
        return dataset
            .exact_family(id)
            .map_or(Target::One(id), Target::File);
    }
    dataset
        .passage(id)
        .and_then(|passage| {
            let family = dataset.exact_family(&passage.document_id)?;
            Some(Target::PassageOfFile(
                family,
                passage.start_utf8,
                passage.end_utf8,
                &passage.kind,
            ))
        })
        .unwrap_or(Target::One(id))
}

fn returned_targets<'a>(
    dataset: &'a Dataset,
    query: &Query,
    rows: &[&'a RunRow],
) -> Vec<Returned<'a>> {
    let mut seen = BTreeSet::new();
    rows.iter()
        .map(|row| {
            let id = row.target.id();
            let target = target_of(dataset, query, id, row.target.is_passage());
            Returned {
                id,
                target,
                repeated: !seen.insert(target),
            }
        })
        .collect()
}

fn compute_metric(
    spec: &MetricSpec,
    concepts: &TargetConcepts,
    list: &[Returned<'_>],
    dataset: &Dataset,
    query_id: &str,
) -> Option<f64> {
    let cutoff = usize::try_from(spec.cutoff).unwrap_or(usize::MAX);
    let returned = &list[..cutoff.min(list.len())];
    let ids = || returned.iter().map(|place| place.id).collect::<Vec<_>>();
    match spec.kind {
        MetricKind::Ndcg | MetricKind::PassageNdcg => {
            Some(ndcg(returned, &concepts.grades, cutoff))
        }
        MetricKind::CondensedNdcg => {
            let judged: Vec<Returned<'_>> = list
                .iter()
                .filter(|place| concepts.grades.contains_key(&place.target))
                .take(cutoff)
                .copied()
                .collect();
            Some(ndcg(&judged, &concepts.grades, cutoff))
        }
        MetricKind::UnjudgedRate => Some(unjudged_rate(returned, &concepts.grades)),
        MetricKind::Mrr | MetricKind::PassageMrr => Some(mrr(returned, &concepts.grades)),
        MetricKind::Recall | MetricKind::PassageRecall => {
            Some(recall(returned, &concepts.positive))
        }
        MetricKind::Success | MetricKind::PassageSuccess => {
            Some(success(returned, &concepts.grades))
        }
        MetricKind::DuplicateRate => {
            if spec.is_passage() || !dataset.duplicate_metrics_available() {
                None
            } else {
                Some(duplicate_rate(dataset, &ids()))
            }
        }
        MetricKind::CollapsibleDuplicateRate => {
            if spec.is_passage() || !dataset.duplicate_metrics_available() {
                None
            } else {
                Some(collapsible_duplicate_rate(dataset, &ids()))
            }
        }
        MetricKind::FamilyRecall => {
            if spec.is_passage() || !dataset.duplicate_metrics_available() {
                None
            } else {
                Some(family_recall(dataset, query_id, &ids()))
            }
        }
        MetricKind::DistinctRelevant | MetricKind::SubtopicRecall | MetricKind::AlphaNdcg => None,
    }
}

fn compute_diversity_metric(
    spec: &MetricSpec,
    list: &[Returned<'_>],
    concepts: &TargetConcepts,
) -> Option<f64> {
    let cutoff = usize::try_from(spec.cutoff).unwrap_or(usize::MAX);
    let returned = &list[..cutoff.min(list.len())];
    let total_labels = concepts
        .labels
        .values()
        .flatten()
        .collect::<BTreeSet<_>>()
        .len();
    if total_labels == 0 {
        return None;
    }
    match spec.kind {
        MetricKind::DistinctRelevant => Some(covered_labels(returned, concepts) as f64),
        MetricKind::SubtopicRecall => {
            Some(covered_labels(returned, concepts) as f64 / total_labels as f64)
        }
        MetricKind::AlphaNdcg => Some(alpha_ndcg(returned, concepts, cutoff)),
        _ => None,
    }
}

fn ndcg(returned: &[Returned<'_>], grades: &BTreeMap<Target<'_>, u8>, cutoff: usize) -> f64 {
    let actual: f64 = returned
        .iter()
        .enumerate()
        .map(|(index, place)| f64::from(place.grade(grades)) / discount(index + 1))
        .sum();
    let ideal = ideal_gain(grades, cutoff);
    if ideal == 0.0 { 0.0 } else { actual / ideal }
}

/// The discounted gain of the best list of `cutoff` places.
fn ideal_gain(grades: &BTreeMap<Target<'_>, u8>, cutoff: usize) -> f64 {
    let mut ideal_grades: Vec<u8> = grades
        .values()
        .copied()
        .filter(|grade| *grade > 0)
        .collect();
    ideal_grades.sort_unstable_by(|left, right| right.cmp(left));
    ideal_grades
        .iter()
        .take(cutoff)
        .enumerate()
        .map(|(index, grade)| f64::from(*grade) / discount(index + 1))
        .sum()
}

/// nDCG of one question for a run that orders the same documents many times,
/// such as a fit. The gains, the copies of a file, and the ideal are those of
/// [`evaluate`].
#[derive(Clone, Debug)]
pub struct QuestionNdcg {
    /// For each document, the number of what it stands for, and its grade.
    places: Vec<(usize, u8)>,
    ideal: f64,
    cutoff: usize,
}

impl QuestionNdcg {
    /// The question `query` of `dataset`, over the documents `documents`.
    #[must_use]
    pub fn new(dataset: &Dataset, query: &Query, documents: &[&str], cutoff: usize) -> Self {
        let concepts = TargetConcepts::from_documents(dataset, query);
        let mut numbers: BTreeMap<Target<'_>, usize> = BTreeMap::new();
        let places = documents
            .iter()
            .map(|id| {
                let target = target_of(dataset, query, id, false);
                let next = numbers.len();
                let grade = concepts.grades.get(&target).copied().unwrap_or(0);
                (*numbers.entry(target).or_insert(next), grade)
            })
            .collect();
        Self {
            places,
            ideal: ideal_gain(&concepts.grades, cutoff),
            cutoff,
        }
    }

    /// The nDCG of a list, given as places in `documents`, best first.
    #[must_use]
    pub fn of(&self, ranked: &[u32]) -> f64 {
        if self.ideal == 0.0 {
            return 0.0;
        }
        let ranked = &ranked[..ranked.len().min(self.cutoff)];
        let target = |document: &u32| self.places[*document as usize].0;
        let gain: f64 = ranked
            .iter()
            .enumerate()
            .filter(|&(at, document)| {
                !ranked[..at]
                    .iter()
                    .any(|one| target(one) == target(document))
            })
            .map(|(at, document)| f64::from(self.places[*document as usize].1) / discount(at + 1))
            .sum();
        gain / self.ideal
    }
}

fn unjudged_rate(returned: &[Returned<'_>], grades: &BTreeMap<Target<'_>, u8>) -> f64 {
    if returned.is_empty() {
        return 0.0;
    }
    let unjudged = returned
        .iter()
        .filter(|place| !grades.contains_key(&place.target))
        .count();
    unjudged as f64 / returned.len() as f64
}

fn mrr(returned: &[Returned<'_>], grades: &BTreeMap<Target<'_>, u8>) -> f64 {
    returned
        .iter()
        .position(|place| place.grade(grades) > 0)
        .map_or(0.0, |index| 1.0 / (index + 1) as f64)
}

fn recall(returned: &[Returned<'_>], positive: &BTreeSet<Target<'_>>) -> f64 {
    if positive.is_empty() {
        return 0.0;
    }
    let retrieved = returned
        .iter()
        .filter(|place| !place.repeated && positive.contains(&place.target))
        .count();
    retrieved as f64 / positive.len() as f64
}

fn success(returned: &[Returned<'_>], grades: &BTreeMap<Target<'_>, u8>) -> f64 {
    f64::from(u8::from(
        returned.iter().any(|place| place.grade(grades) > 0),
    ))
}

fn duplicate_rate(dataset: &Dataset, returned: &[&str]) -> f64 {
    if returned.is_empty() {
        return 0.0;
    }
    let mut seen_families = BTreeSet::new();
    let mut redundant = 0;
    for document_id in returned {
        if let Some(family) = dataset.duplicate_family(document_id)
            && !seen_families.insert(family)
        {
            redundant += 1;
        }
    }
    redundant as f64 / returned.len() as f64
}

/// SPEC-0003-R33 / ADR-0036: a document is redundant when any earlier document
/// in the list forms a collapsible pair with it. Pairs are judged directly,
/// never through union-find transitivity.
fn collapsible_duplicate_rate(dataset: &Dataset, returned: &[&str]) -> f64 {
    if returned.is_empty() {
        return 0.0;
    }
    let mut redundant = 0;
    for (index, document_id) in returned.iter().enumerate() {
        if returned[..index]
            .iter()
            .any(|earlier| dataset.documents_form_collapsible_pair(earlier, document_id))
        {
            redundant += 1;
        }
    }
    redundant as f64 / returned.len() as f64
}

/// SPEC-0003-R33: each union-find family (or lone document) is one target with
/// its best grade; a positive target counts once when any member appears in the
/// first `k` unique documents.
fn family_recall(dataset: &Dataset, query_id: &str, returned: &[&str]) -> f64 {
    let mut target_grades: BTreeMap<&str, u8> = BTreeMap::new();
    for judgment in dataset.document_judgments(query_id) {
        let target = dataset
            .duplicate_family(&judgment.document_id)
            .unwrap_or(&judgment.document_id);
        let entry = target_grades.entry(target).or_insert(0);
        *entry = (*entry).max(judgment.grade);
    }
    let positive: BTreeSet<&str> = target_grades
        .iter()
        .filter(|(_, grade)| **grade > 0)
        .map(|(target, _)| *target)
        .collect();
    if positive.is_empty() {
        return 0.0;
    }
    let mut found = BTreeSet::new();
    for document_id in returned {
        let target = dataset.duplicate_family(document_id).unwrap_or(document_id);
        if positive.contains(target) {
            found.insert(target);
        }
    }
    found.len() as f64 / positive.len() as f64
}

fn covered_labels(returned: &[Returned<'_>], concepts: &TargetConcepts<'_>) -> usize {
    returned
        .iter()
        .filter_map(|place| concepts.labels.get(&place.target))
        .flatten()
        .collect::<BTreeSet<_>>()
        .len()
}

fn alpha_ndcg(returned: &[Returned<'_>], concepts: &TargetConcepts<'_>, cutoff: usize) -> f64 {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let actual: f64 = returned
        .iter()
        .enumerate()
        .map(|(index, place)| {
            let topics = (concepts.labels.get(&place.target))
                .filter(|_| !place.repeated)
                .map_or(&[][..], Vec::as_slice);
            let gain: f64 = topics
                .iter()
                .map(|topic| novelty(counts.get(topic).copied().unwrap_or(0)))
                .sum();
            for topic in topics {
                *counts.entry(topic).or_default() += 1;
            }
            gain / discount(index + 1)
        })
        .sum();

    let mut remaining: Vec<(Target<'_>, u8, &[&str])> = concepts
        .labels
        .iter()
        .map(|(target, topics)| (*target, concepts.grades[target], topics.as_slice()))
        .collect();
    let mut ideal_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ideal = 0.0;
    for index in 0..cutoff.min(remaining.len()) {
        let mut best_position = 0;
        let mut best_gain = -1.0;
        let mut best_grade = 0;
        for (position, (target, grade, topics)) in remaining.iter().enumerate() {
            let gain: f64 = topics
                .iter()
                .map(|topic| novelty(ideal_counts.get(topic).copied().unwrap_or(0)))
                .sum();
            let better = gain > best_gain
                || (gain == best_gain && *grade > best_grade)
                || (gain == best_gain
                    && *grade == best_grade
                    && *target < remaining[best_position].0);
            if position == 0 || better {
                best_position = position;
                best_gain = gain;
                best_grade = *grade;
            }
        }
        ideal += best_gain / discount(index + 1);
        let (_, _, topics) = remaining.remove(best_position);
        for topic in topics {
            *ideal_counts.entry(topic).or_default() += 1;
        }
    }
    if ideal == 0.0 { 0.0 } else { actual / ideal }
}

fn discount(rank: usize) -> f64 {
    ((rank + 1) as f64).log2()
}

fn novelty(count: usize) -> f64 {
    (1.0 - 0.5_f64).powi(i32::try_from(count).unwrap_or(i32::MAX))
}

/// The judged targets of one query.
#[derive(Default)]
struct TargetConcepts<'a> {
    /// The best grade that the set gives to a member of each target.
    grades: BTreeMap<Target<'a>, u8>,
    positive: BTreeSet<Target<'a>>,
    /// The topics of each positive target, sorted, each one once.
    labels: BTreeMap<Target<'a>, Vec<&'a str>>,
}

impl<'a> TargetConcepts<'a> {
    fn from_documents(dataset: &'a Dataset, query: &Query) -> Self {
        let mut concepts = Self::default();
        for judgment in dataset.document_judgments(&query.id) {
            let target = target_of(dataset, query, &judgment.document_id, false);
            concepts.add(target, judgment.grade);
            if judgment.grade > 0 {
                let labels = concepts.labels.entry(target).or_default();
                labels.extend(judgment.subtopic_labels.iter().map(String::as_str));
                labels.sort_unstable();
                labels.dedup();
            }
        }
        concepts
    }

    fn from_passages(dataset: &'a Dataset, query: &Query) -> Self {
        let mut concepts = Self::default();
        for judgment in dataset.passage_judgments(&query.id) {
            let target = target_of(dataset, query, &judgment.passage_id, true);
            concepts.add(target, judgment.grade);
        }
        concepts
    }

    fn add(&mut self, target: Target<'a>, grade: u8) {
        let best = self.grades.entry(target).or_insert(0);
        *best = (*best).max(grade);
        if grade > 0 {
            self.positive.insert(target);
        }
    }
}

fn validate_run_for_dataset(dataset: &Dataset, run: &Run) -> Result<()> {
    let mut by_query: BTreeMap<&str, Vec<&RunRow>> = BTreeMap::new();
    let mut target_type = None;
    for row in &run.rows {
        if !dataset.contains_query(&row.query_id) {
            return Err(EvalError::data(
                "DANGLING_REFERENCE",
                "run",
                "row references a query outside the selected split",
            ));
        }
        if !row.score.is_finite() || !(1..=1000).contains(&row.rank) {
            return Err(EvalError::data("SCHEMA", "run", "invalid rank or score"));
        }
        let is_passage = row.target.is_passage();
        if let Some(existing) = target_type
            && existing != is_passage
        {
            return Err(EvalError::data("SCHEMA", "run", "mixed run target types"));
        }
        target_type = Some(is_passage);
        match &row.target {
            RunTarget::Document(id) => {
                if dataset.document(id).is_none() {
                    return Err(EvalError::data(
                        "DANGLING_REFERENCE",
                        "run",
                        "unknown document target",
                    ));
                }
            }
            RunTarget::Passage(id) => {
                if dataset.passage(id).is_none() {
                    return Err(EvalError::data(
                        "DANGLING_REFERENCE",
                        "run",
                        "unknown passage target",
                    ));
                }
            }
        }
        by_query.entry(row.query_id.as_str()).or_default().push(row);
    }
    for rows in by_query.values_mut() {
        rows.sort_by_key(|row| row.rank);
        let mut targets = BTreeSet::new();
        for (index, row) in rows.iter().enumerate() {
            if row.rank != u32::try_from(index + 1).unwrap_or(u32::MAX) {
                return Err(EvalError::data("SCHEMA", "run", "non-contiguous ranks"));
            }
            if !targets.insert(row.target.clone()) {
                return Err(EvalError::data(
                    "DUPLICATE_ID",
                    "run",
                    "duplicate target for query",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{
        AnswerUnit, DatasetBuilder, EvaluationConfiguration as Config, LanguageSlice as Slice,
        QueryCategory as Cat, QueryKind, Split,
    };

    fn fixture() -> Dataset {
        DatasetBuilder::new()
            .document("d1", "d1", false)
            .document("d2", "d2", false)
            .document("d3", "d3", false)
            .document("d4", "d4", false)
            .document("d5", "d5", false)
            .document("d6", "d6", false)
            .document("d7", "d7", false)
            .document("d8", "d8", false)
            .document("d9", "d9", false)
            .query(
                "q1",
                "a",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .query(
                "q2",
                "b",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .query(
                "q3",
                "c",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d1", 3, &[], &[])
            .document_judgment("q1", "d2", 1, &[], &[])
            .document_judgment("q1", "d3", 2, &[], &[])
            .document_judgment("q1", "d4", 0, &[], &[])
            .document_judgment("q1", "d5", 3, &[], &[])
            .document_judgment("q2", "d6", 0, &[], &[])
            .document_judgment("q2", "d7", 0, &[], &[])
            .document_judgment("q2", "d8", 2, &[], &[])
            .document_judgment("q3", "d9", 0, &[], &[])
            .build()
    }

    fn run() -> Run {
        Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                row("q1", "d2", 1),
                row("q1", "d1", 2),
                row("q1", "d3", 3),
                row("q1", "d4", 4),
                row("q2", "d6", 1),
                row("q2", "d7", 2),
                row("q3", "d9", 1),
            ],
        }
    }

    fn row(query: &str, document: &str, rank: u32) -> RunRow {
        RunRow {
            query_id: query.to_owned(),
            target: RunTarget::Document(document.to_owned()),
            rank,
            score: 10.0 - f64::from(rank),
        }
    }

    /// One file in three places, a file that is almost the same, and another
    /// one. Two passages in each place.
    fn copies(answer: Option<AnswerUnit>) -> DatasetBuilder {
        let mut builder = DatasetBuilder::new();
        for id in ["a", "a-second", "a-third"] {
            builder = builder
                .document(id, "alpha beta. gamma delta.", false)
                .passage(&format!("{id}:p1"), id, "alpha beta.", "paragraph")
                .passage(&format!("{id}:p2"), id, "gamma delta.", "paragraph");
        }
        builder = builder
            .document("almost", "alpha beta. gamma.", false)
            .document("other", "epsilon", false)
            .passage("other:p1", "other", "epsilon", "paragraph")
            .cluster("exact_byte", "bytes", &["a", "a-second", "a-third"])
            .cluster("near_duplicate", "near", &["a", "almost"])
            .query(
                "q",
                "alpha",
                Cat::Exploratory,
                Slice::En,
                Split::Dev,
                Config::Default,
            );
        match answer {
            Some(answer) => builder.answer(answer),
            None => builder,
        }
    }

    fn documents(ids: &[&str]) -> Run {
        targets(ids, RunTarget::Document)
    }

    fn passages(ids: &[&str]) -> Run {
        targets(ids, RunTarget::Passage)
    }

    fn targets(ids: &[&str], target: fn(String) -> RunTarget) -> Run {
        Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: (1..)
                .zip(ids)
                .map(|(rank, id)| RunRow {
                    query_id: "q".to_owned(),
                    target: target((*id).to_owned()),
                    rank,
                    score: -f64::from(rank),
                })
                .collect(),
        }
    }

    fn measure(dataset: &Dataset, run: &Run, ids: &[&str]) -> Vec<f64> {
        let selection = MetricSelection::from_ids(ids).unwrap();
        let result = evaluate(dataset, run, &selection).unwrap();
        ids.iter().map(|id| result.per_query["q"][*id]).collect()
    }

    fn assert_near(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len());
        for (index, (got, want)) in got.iter().zip(want).enumerate() {
            assert!((got - want).abs() < 1e-12, "{index}: {got} is not {want}");
        }
    }

    const DOCUMENT_METRICS: [&str; 6] = [
        "ndcg_10",
        "condensed_ndcg_10",
        "mrr_10",
        "success_1",
        "recall_10",
        "unjudged_rate_10",
    ];

    /// SPEC-0003-R49
    #[test]
    fn a_copy_counts_as_the_file_it_copies() {
        let dataset = copies(Some(AnswerUnit::Family))
            .document_judgment("q", "a", 1, &[], &["x"])
            .document_judgment("q", "a-second", 3, &[], &["y"])
            .document_judgment("q", "other", 1, &[], &["z"])
            .passage_judgment("q", "a", "a:p2", 3)
            .build();
        // Any place of the file is the whole answer, with the best grade of
        // the family, and with the topics of each judged member.
        for place in ["a", "a-second", "a-third"] {
            let run = documents(&[place, "other"]);
            assert_near(
                &measure(&dataset, &run, &DOCUMENT_METRICS),
                &[1.0, 1.0, 1.0, 1.0, 1.0, 0.0],
            );
            assert_near(
                &measure(
                    &dataset,
                    &run,
                    &[
                        "distinct_relevant_10",
                        "subtopic_recall_10",
                        "alpha_ndcg_10",
                    ],
                ),
                &[3.0, 1.0, 1.0],
            );
        }
        // A file that is almost the same is another file.
        let second = 1.0 / 3.0_f64.log2();
        assert_near(
            &measure(
                &dataset,
                &documents(&["almost", "other"]),
                &DOCUMENT_METRICS,
            ),
            &[
                second / (3.0 + second),
                1.0 / (3.0 + second),
                0.5,
                0.0,
                0.5,
                0.5,
            ],
        );
        // A passage of a copy is the one at the same offsets of the judged file.
        let ids = ["passage_ndcg_10", "passage_recall_10", "passage_success_1"];
        for (passage, value) in [("a:p2", 1.0), ("a-third:p2", 1.0), ("a-third:p1", 0.0)] {
            assert_near(&measure(&dataset, &passages(&[passage]), &ids), &[value; 3]);
        }
    }

    /// SPEC-0003-R49
    #[test]
    fn a_second_copy_takes_a_place_and_gives_nothing() {
        let dataset = copies(Some(AnswerUnit::Family))
            .document_judgment("q", "a", 3, &[], &["x"])
            .document_judgment("q", "other", 1, &[], &["z"])
            .passage_judgment("q", "a", "a:p2", 3)
            .passage_judgment("q", "other", "other:p1", 1)
            .build();
        let run = documents(&["a-third", "a", "other"]);
        // `other` is third, where it would be second without the copy.
        let value = (3.0 + 1.0 / 2.0) / (3.0 + 1.0 / 3.0_f64.log2());
        assert_near(
            &measure(&dataset, &run, &DOCUMENT_METRICS),
            &[value, value, 1.0, 1.0, 1.0, 0.0],
        );
        assert_near(
            &measure(&dataset, &run, &["recall_2", "duplicate_rate_10"]),
            &[0.5, 1.0 / 3.0],
        );
        let diversity = 1.0 + 1.0 / 2.0;
        assert_near(
            &measure(&dataset, &run, &["alpha_ndcg_10"]),
            &[diversity / (1.0 + 1.0 / 3.0_f64.log2())],
        );
        assert_near(
            &measure(
                &dataset,
                &passages(&["a-second:p2", "a:p2", "other:p1"]),
                &["passage_ndcg_10", "passage_recall_2"],
            ),
            &[value, 0.5],
        );
    }

    /// SPEC-0003-R49: which place of a file is returned never matters.
    #[test]
    fn property_the_places_of_a_file_are_equal() {
        let dataset = copies(Some(AnswerUnit::Family))
            .document_judgment("q", "a-second", 2, &[], &["x"])
            .document_judgment("q", "other", 1, &[], &["z"])
            .build();
        let ids = ["a", "a-second", "a-third", "almost", "other"];
        let next = |id: &str| match id {
            "a" => "a-second",
            "a-second" => "a-third",
            "a-third" => "a",
            other => ids[ids.iter().position(|id| *id == other).unwrap()],
        };
        let mut metrics = DOCUMENT_METRICS.to_vec();
        metrics.extend(["recall_1", "recall_2", "alpha_ndcg_10", "duplicate_rate_10"]);
        for number in 0..5_usize.pow(3) {
            let mut run: Vec<&str> = Vec::new();
            for digit in [number % 5, number / 5 % 5, number / 25] {
                if !run.contains(&ids[digit]) {
                    run.push(ids[digit]);
                }
            }
            let moved: Vec<&str> = run.iter().map(|id| next(id)).collect();
            let values = measure(&dataset, &documents(&run), &metrics);
            assert_eq!(
                values,
                measure(&dataset, &documents(&moved), &metrics),
                "{run:?} {moved:?}"
            );
            assert!(
                values
                    .iter()
                    .all(|value| (0.0..=1.0 + 1e-12).contains(value))
            );
        }
    }

    /// SPEC-0003-R49: the numbers of the published sets stay as they are.
    #[test]
    fn metrics_without_an_answer_field_do_not_change() {
        for answer in [None, Some(AnswerUnit::File)] {
            let dataset = copies(answer)
                .document_judgment("q", "a", 3, &[], &["x"])
                .document_judgment("q", "a-second", 3, &[], &["x"])
                .document_judgment("q", "a-third", 3, &[], &["x"])
                .passage_judgment("q", "a", "a:p2", 3)
                .build();
            // A perfect answer with one of three copies.
            let ideal = 1.0 + 1.0 / 3.0_f64.log2() + 1.0 / 2.0;
            assert_near(
                &measure(&dataset, &documents(&["a", "other"]), &DOCUMENT_METRICS),
                &[1.0 / ideal, 1.0 / ideal, 1.0, 1.0, 1.0 / 3.0, 0.5],
            );
            // Three copies in the first three places are the ideal list.
            assert_near(
                &measure(
                    &dataset,
                    &documents(&["a-third", "a", "a-second"]),
                    &DOCUMENT_METRICS,
                ),
                &[1.0, 1.0, 1.0, 1.0, 1.0, 0.0],
            );
            assert_near(
                &measure(&dataset, &passages(&["a-third:p2"]), &["passage_ndcg_10"]),
                &[0.0],
            );
        }
    }

    /// SPEC-0003-R44: the kind of a question is part of its result, and the
    /// kinds have their own averages.
    #[test]
    fn every_kind_has_its_own_average() {
        let mut builder = DatasetBuilder::new()
            .document("d1", "d1", false)
            .document("d2", "d2", false);
        for (id, kind) in [
            ("q1", QueryKind::Title),
            ("q2", QueryKind::Title),
            ("q3", QueryKind::Content),
        ] {
            builder = builder
                .query(
                    id,
                    "a",
                    Cat::KnownItem,
                    Slice::En,
                    Split::Dev,
                    Config::Default,
                )
                .kind(kind)
                .document_judgment(id, "d1", 3, &[], &[]);
        }
        let answers = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![row("q1", "d1", 1), row("q3", "d2", 1), row("q3", "d1", 2)],
        };
        let selection = MetricSelection::from_ids(&["mrr_10"]).unwrap();
        let result = evaluate(&builder.build(), &answers, &selection).unwrap();
        assert_eq!(result.query_contexts["q3"].kind, Some(QueryKind::Content));
        assert_eq!(result.kind_metrics["title"]["mrr_10"], 0.5);
        assert_eq!(result.kind_metrics["content"]["mrr_10"], 0.5);
        assert_eq!(result.kind_metrics.len(), 2);
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        assert!(result.kind_metrics.is_empty());
        assert_eq!(result.query_contexts["q1"].kind, None);
    }

    /// A fit reads the same nDCG as an evaluation, copies included.
    #[test]
    fn a_question_gives_the_ndcg_of_the_evaluation() {
        let dataset = fixture();
        let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
        let run = run();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        for query in dataset.queries() {
            let ids: Vec<&str> = run
                .rows
                .iter()
                .filter(|row| row.query_id == query.id)
                .map(|row| row.target.id())
                .collect();
            let order: Vec<u32> = (0..ids.len() as u32).collect();
            let one = QuestionNdcg::new(&dataset, query, &ids, 10);
            assert_eq!(one.of(&order), result.per_query[&query.id]["ndcg_10"]);
        }

        let dataset = copies(Some(AnswerUnit::Family))
            .document_judgment("q", "a", 3, &[], &[])
            .document_judgment("q", "other", 1, &[], &[])
            .build();
        let ids = ["other", "a-third", "a", "almost", "a-second"];
        let one = QuestionNdcg::new(&dataset, &dataset.queries()[0], &ids, 10);
        assert_eq!(
            vec![one.of(&[0, 1, 2, 3, 4])],
            measure(&dataset, &documents(&ids), &["ndcg_10"])
        );
    }

    #[test]
    fn ndcg_matches_reference_values() {
        let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        assert!((result.per_query["q1"]["ndcg_10"] - 0.615_610_074_011_697).abs() < 1e-12);
        assert!((result.macro_metrics["ndcg_10"] - 0.205_203_358_003_899).abs() < 1e-12);
    }

    #[test]
    fn mrr_recall_success_match_reference_values() {
        let selection = MetricSelection::from_ids(&["mrr_10", "recall_10", "success_1"]).unwrap();
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        assert!((result.per_query["q1"]["mrr_10"] - 1.0).abs() < 1e-12);
        assert!((result.per_query["q1"]["recall_10"] - 0.75).abs() < 1e-12);
        assert!((result.per_query["q1"]["success_1"] - 1.0).abs() < 1e-12);
        assert!((result.macro_metrics["recall_10"] - 0.25).abs() < 1e-12);
        assert!((result.macro_metrics["success_1"] - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn document_metrics_match_reference_values() {
        let selection = MetricSelection::from_ids(&["ndcg_10", "mrr_10"]).unwrap();
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        assert!((result.per_query["q2"]["ndcg_10"]).abs() < 1e-12);
        assert!((result.per_query["q2"]["mrr_10"]).abs() < 1e-12);
        assert_eq!(result.queries_without_positive, 1);
    }

    #[test]
    fn queries_without_positive_judgments_are_retained() {
        let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        assert!(result.per_query.contains_key("q3"));
        assert_eq!(result.per_query["q3"]["ndcg_10"], 0.0);
        assert_eq!(result.queries_without_positive, 1);
    }

    #[test]
    fn property_metric_domains_and_unretrieved_positive_rules() {
        let selection = MetricSelection::from_ids(&["ndcg_10", "recall_10", "success_1"]).unwrap();
        let result = evaluate(&fixture(), &run(), &selection).unwrap();
        for metrics in result.per_query.values() {
            for (id, value) in metrics {
                if id == "success_1" {
                    assert!(*value == 0.0 || *value == 1.0);
                } else {
                    assert!((0.0..=1.0).contains(value));
                }
            }
        }
        let ideal_run = Run {
            run_id: "ideal".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                row("q1", "d1", 1),
                row("q1", "d5", 2),
                row("q1", "d3", 3),
                row("q1", "d2", 4),
            ],
        };
        let ideal_result = evaluate(&fixture(), &ideal_run, &selection).unwrap();
        assert!((ideal_result.per_query["q1"]["ndcg_10"] - 1.0).abs() < 1e-12);
        let with_unretrieved = DatasetBuilder::new()
            .document("d1", "d1", false)
            .document("d5", "d5", false)
            .document("d3", "d3", false)
            .document("d2", "d2", false)
            .document("dX", "dX", false)
            .query(
                "q1",
                "a",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d1", 3, &[], &[])
            .document_judgment("q1", "d5", 3, &[], &[])
            .document_judgment("q1", "d3", 2, &[], &[])
            .document_judgment("q1", "d2", 1, &[], &[])
            .document_judgment("q1", "dX", 3, &[], &[])
            .build();
        let smaller = evaluate(&with_unretrieved, &ideal_run, &selection).unwrap();
        assert!(smaller.per_query["q1"]["ndcg_10"] < 1.0);
    }

    #[test]
    fn passage_metrics_use_canonical_passage_judgments() {
        let dataset = DatasetBuilder::new()
            .id("passage-fixture")
            .document("d1", "alpha beta gamma", false)
            .passage("d1:p:1", "d1", "alpha beta", "paragraph")
            .passage("d1:p:2", "d1", "gamma", "paragraph")
            .query(
                "q1",
                "alpha",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .passage_judgment("q1", "d1", "d1:p:1", 3)
            .build();
        assert_eq!(dataset.id, "passage-fixture");
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Passage("d1:p:1".to_owned()),
                    rank: 1,
                    score: 1.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Passage("d1:p:2".to_owned()),
                    rank: 2,
                    score: 0.5,
                },
            ],
        };
        let selection = MetricSelection::from_ids(&["passage_ndcg_10"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert!((result.per_query["q1"]["passage_ndcg_10"] - 1.0).abs() < 1e-12);
    }

    fn duplicate_fixture() -> (Dataset, Run) {
        let mut builder = DatasetBuilder::new()
            .document("a", "a", false)
            .document("b", "b", false)
            .document("c", "c", false)
            .document("d", "d", false)
            .document("e", "e", false)
            .document("f", "f", false)
            .document("g", "g", false)
            .query(
                "qdup",
                "a",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qclean",
                "f",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .duplicate("a", "a")
            .duplicate("b", "a")
            .duplicate("c", "a")
            .duplicate("d", "d")
            .duplicate("e", "d");
        for doc in ["a", "b", "c", "d", "e"] {
            builder =
                builder.document_judgment("qdup", doc, if doc == "a" { 1 } else { 0 }, &[], &[]);
        }
        let dataset = builder.build();
        let ranking = Run {
            run_id: "d".to_owned(),
            system_id: "d".to_owned(),
            rows: vec![
                row("qdup", "a", 1),
                row("qdup", "b", 2),
                row("qdup", "c", 3),
                row("qdup", "d", 4),
                row("qdup", "e", 5),
                row("qclean", "f", 1),
                row("qclean", "g", 2),
            ],
        };
        (dataset, ranking)
    }

    #[test]
    fn duplicate_rate_matches_reference_value() {
        let (dataset, ranking) = duplicate_fixture();
        let selection = MetricSelection::from_ids(&["duplicate_rate_5"]).unwrap();
        let result = evaluate(&dataset, &ranking, &selection).unwrap();
        assert!((result.per_query["qdup"]["duplicate_rate_5"] - 0.6).abs() < 1e-12);
        assert!((result.macro_metrics["duplicate_rate_5"] - 0.3).abs() < 1e-12);
        assert_eq!(dataset.duplicate_heavy_query_ids(), ["qdup"]);
    }

    #[test]
    fn duplicate_slice_is_derived_from_judged_clusters() {
        let mut builder = DatasetBuilder::new()
            .document("a", "a", false)
            .document("b", "b", false)
            .document("clean", "clean", false)
            .query(
                "qdup",
                "a",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qclean",
                "clean",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("qdup", "a", 1, &[], &[])
            .document_judgment("qclean", "clean", 1, &[], &[])
            .duplicate("a", "a")
            .duplicate("b", "a");
        builder = builder.document_judgment("qdup", "b", 0, &[], &[]);
        let dataset = builder.build();
        assert_eq!(dataset.duplicate_heavy_query_ids(), ["qdup"]);
    }

    #[test]
    fn missing_clusters_report_metric_unavailable() {
        let dataset = DatasetBuilder::new()
            .document("d1", "d1", false)
            .query(
                "q1",
                "q",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d1", 1, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![row("q1", "d1", 1)],
        };
        let selection = MetricSelection::from_ids(&[
            "duplicate_rate_10",
            "collapsible_duplicate_rate_10",
            "family_recall_10",
        ])
        .unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        for metric in [
            "duplicate_rate_10",
            "collapsible_duplicate_rate_10",
            "family_recall_10",
        ] {
            assert!(
                result.unavailable_metrics.contains(metric),
                "SPEC-0003-R33: {metric} must be unavailable without cluster labels"
            );
            assert!(!result.macro_metrics.contains_key(metric));
        }
    }

    /// SPEC-0003 §5.8 B: the collapsible/family fixture.
    ///
    /// `qcol` ranks `[a.md, b.md, c.pdf, d.md, e.md, f.rtf]` with `k = 6`.
    /// Clusters: `exact_byte {a,b}`, `scanned_variant {a,c}`,
    /// `version {d,e}`, `near_duplicate {d,e}`, `exact_text {b,f}`.
    /// Qrels: `a=2`, `b=2`, `d=3`, `e=1`, `g=1` (unretrieved, no family).
    fn collapsible_fixture() -> (Dataset, Run) {
        let dataset = DatasetBuilder::new()
            .document_with_path("a", "a", "files/documents/a.md")
            .document_with_path("b", "b", "files/documents/b.md")
            .document_with_path("c", "c", "files/documents/c.pdf")
            .document_with_path("d", "d", "files/documents/d.md")
            .document_with_path("e", "e", "files/documents/e.md")
            .document_with_path("f", "f", "files/documents/f.rtf")
            .document_with_path("g", "g", "files/documents/g.md")
            .query(
                "qcol",
                "col",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .cluster("exact_byte", "c-exact", &["a", "b"])
            .cluster("scanned_variant", "c-scan", &["a", "c"])
            .cluster("version", "c-version", &["d", "e"])
            .cluster("near_duplicate", "c-near", &["d", "e"])
            .cluster("exact_text", "c-text", &["b", "f"])
            .document_judgment("qcol", "a", 2, &[], &[])
            .document_judgment("qcol", "b", 2, &[], &[])
            .document_judgment("qcol", "d", 3, &[], &[])
            .document_judgment("qcol", "e", 1, &[], &[])
            .document_judgment("qcol", "g", 1, &[], &[])
            .build();
        let run = Run {
            run_id: "collapsible".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                row("qcol", "a", 1),
                row("qcol", "b", 2),
                row("qcol", "c", 3),
                row("qcol", "d", 4),
                row("qcol", "e", 5),
                row("qcol", "f", 6),
            ],
        };
        (dataset, run)
    }

    #[test]
    fn collapsible_duplicate_rate_matches_reference_value() {
        let (dataset, run) = collapsible_fixture();
        let selection =
            MetricSelection::from_ids(&["collapsible_duplicate_rate_6", "duplicate_rate_6"])
                .unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(
            result.per_query["qcol"]["collapsible_duplicate_rate_6"],
            1.0 / 6.0,
            "spec 5.8 B collapsible_duplicate_rate_6",
        );
        // R33 keeps the all-kinds rate reported beside the new metric.
        assert_close(
            result.per_query["qcol"]["duplicate_rate_6"],
            4.0 / 6.0,
            "spec 5.8 B duplicate_rate_6",
        );
    }

    #[test]
    fn family_recall_matches_reference_value() {
        let (dataset, mut run) = collapsible_fixture();
        let selection = MetricSelection::from_ids(&["family_recall_6", "recall_6"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(
            result.per_query["qcol"]["family_recall_6"],
            2.0 / 3.0,
            "spec 5.8 B family_recall_6",
        );
        assert_close(
            result.per_query["qcol"]["recall_6"],
            4.0 / 5.0,
            "spec 5.8 B recall_6",
        );

        // Removing `b` leaves family recall at 2/3 but lowers literal recall.
        run.rows.retain(|row| row.target.id() != "b");
        for (index, row) in run.rows.iter_mut().enumerate() {
            row.rank = u32::try_from(index + 1).unwrap_or(u32::MAX);
        }
        let reduced = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(
            reduced.per_query["qcol"]["family_recall_6"],
            2.0 / 3.0,
            "spec 5.8 B family_recall_6 without b",
        );
        assert_close(
            reduced.per_query["qcol"]["recall_6"],
            3.0 / 5.0,
            "spec 5.8 B recall_6 without b",
        );
    }

    #[test]
    fn collapsible_pairs_never_cross_extension_version_or_scan() {
        let (dataset, _) = collapsible_fixture();
        assert!(dataset.documents_form_collapsible_pair("a", "b"));
        assert!(dataset.documents_form_collapsible_pair("b", "a"));
        // Same extension but a scan, not a collapsible kind.
        assert!(!dataset.documents_form_collapsible_pair("a", "c"));
        // A `version` cluster blocks an otherwise collapsible near pair.
        assert!(!dataset.documents_form_collapsible_pair("d", "e"));
        // Same text, different recorded extension.
        assert!(!dataset.documents_form_collapsible_pair("b", "f"));
        // A document never forms a pair with itself.
        assert!(!dataset.documents_form_collapsible_pair("a", "a"));

        // Pairs are direct, not transitive: `x-y` and `y-z` are collapsible,
        // but `x-z` shares no cluster, so in rank order `[x, z, y]` only `y`
        // is redundant. A union-find family would wrongly count `z` too.
        let transitive = DatasetBuilder::new()
            .document_with_path("x", "x", "files/x.md")
            .document_with_path("y", "y", "files/y.md")
            .document_with_path("z", "z", "files/z.md")
            .query(
                "q",
                "q",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .cluster("exact_byte", "c1", &["x", "y"])
            .cluster("exact_text", "c2", &["y", "z"])
            .document_judgment("q", "x", 1, &[], &[])
            .build();
        assert!(transitive.documents_form_collapsible_pair("x", "y"));
        assert!(transitive.documents_form_collapsible_pair("y", "z"));
        assert!(!transitive.documents_form_collapsible_pair("x", "z"));
        let run = Run {
            run_id: "t".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![row("q", "x", 1), row("q", "z", 2), row("q", "y", 3)],
        };
        let selection = MetricSelection::from_ids(&["collapsible_duplicate_rate_3"]).unwrap();
        let result = evaluate(&transitive, &run, &selection).unwrap();
        assert_close(
            result.per_query["q"]["collapsible_duplicate_rate_3"],
            1.0 / 3.0,
            "collapsible pairs are judged directly",
        );
    }

    fn diversity_fixture() -> (Dataset, Run) {
        let dataset = DatasetBuilder::new()
            .document("dA", "dA", false)
            .document("dB", "dB", false)
            .document("dC", "dC", false)
            .document("dD", "dD", false)
            .document("dE", "dE", false)
            .query(
                "qexp",
                "q",
                Cat::Exploratory,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("qexp", "dA", 3, &[], &["x"])
            .document_judgment("qexp", "dB", 2, &[], &["x"])
            .document_judgment("qexp", "dC", 2, &[], &["y"])
            .document_judgment("qexp", "dD", 1, &[], &["z"])
            .document_judgment("qexp", "dE", 3, &[], &["y", "z"])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                row("qexp", "dA", 1),
                row("qexp", "dB", 2),
                row("qexp", "dC", 3),
                row("qexp", "dD", 4),
            ],
        };
        (dataset, run)
    }

    #[test]
    fn alpha_ndcg_matches_reference_value() {
        let (dataset, run) = diversity_fixture();
        let selection =
            MetricSelection::from_ids(&["alpha_ndcg_10", "distinct_relevant_4"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert!(
            (result.per_query["qexp"]["alpha_ndcg_10"] - 0.682_781_175_699_810_9).abs() < 1e-12
        );
        assert!((result.per_query["qexp"]["distinct_relevant_4"] - 3.0).abs() < 1e-12);
    }

    #[test]
    fn distinct_and_subtopic_recall_match_reference_values() {
        let (dataset, run) = diversity_fixture();
        let selection = MetricSelection::from_ids(&[
            "distinct_relevant_2",
            "subtopic_recall_2",
            "subtopic_recall_4",
        ])
        .unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert!((result.per_query["qexp"]["distinct_relevant_2"] - 1.0).abs() < 1e-12);
        assert!((result.per_query["qexp"]["subtopic_recall_2"] - 1.0 / 3.0).abs() < 1e-12);
        assert!((result.per_query["qexp"]["subtopic_recall_4"] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn missing_subtopic_labels_are_typed_errors() {
        let dataset = DatasetBuilder::new()
            .document("d1", "d1", false)
            .query(
                "qexp",
                "q",
                Cat::Exploratory,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("qexp", "d1", 2, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![row("qexp", "d1", 1)],
        };
        let selection = MetricSelection::from_ids(&["alpha_ndcg_10"]).unwrap();
        let error = evaluate(&dataset, &run, &selection).unwrap_err();
        assert_eq!(error.code(), "UNSUPPORTED_METRIC");
    }

    #[test]
    fn weighted_primary_matches_hand_calculation() {
        let slices = BTreeMap::from([
            (Slice::Pt, 0.8),
            (Slice::En, 0.6),
            (Slice::CrossLingual, 0.4),
            (Slice::Other, 0.2),
        ]);
        assert!((weighted_primary(&slices).unwrap() - 0.58).abs() < 1e-12);
    }

    #[test]
    fn missing_language_slice_is_not_silently_reweighted() {
        let slices = BTreeMap::from([(Slice::Pt, 0.8)]);
        assert_eq!(
            weighted_primary(&slices).unwrap_err().code(),
            "UNSUPPORTED_METRIC"
        );
    }

    #[test]
    fn default_aggregate_excludes_code_search() {
        let dataset = DatasetBuilder::new()
            .configuration(Config::CodeEnabled)
            .document("d1", "d1", false)
            .document("d2", "d2", false)
            .query(
                "qd",
                "d1",
                Cat::Conceptual,
                Slice::Pt,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qc",
                "d2",
                Cat::CodeSearch,
                Slice::En,
                Split::Dev,
                Config::CodeEnabled,
            )
            .document_judgment("qd", "d1", 1, &[], &[])
            .document_judgment("qc", "d2", 1, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![row("qd", "d1", 1), row("qc", "d2", 1)],
        };
        let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_eq!(result.category_metrics["code_search"]["ndcg_10"], 1.0);
        assert!(result.weighted_primary.is_none());
    }

    #[test]
    fn code_enabled_aggregate_is_separate() {
        let dataset = DatasetBuilder::new()
            .configuration(Config::CodeEnabled)
            .document("dpt", "dpt", false)
            .document("den", "den", false)
            .document("dx", "dx", false)
            .document("dother", "dother", false)
            .document("dcode", "dcode", false)
            .query(
                "qpt",
                "dpt",
                Cat::Conceptual,
                Slice::Pt,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qen",
                "den",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qx",
                "dx",
                Cat::CrossLanguage,
                Slice::CrossLingual,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qother",
                "dother",
                Cat::Conceptual,
                Slice::Other,
                Split::Dev,
                Config::Default,
            )
            .query(
                "qcode",
                "dcode",
                Cat::CodeSearch,
                Slice::En,
                Split::Dev,
                Config::CodeEnabled,
            )
            .document_judgment("qpt", "dpt", 1, &[], &[])
            .document_judgment("qen", "den", 1, &[], &[])
            .document_judgment("qx", "dx", 1, &[], &[])
            .document_judgment("qother", "dother", 1, &[], &[])
            .document_judgment("qcode", "dcode", 1, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                row("qpt", "dpt", 1),
                row("qen", "den", 1),
                row("qx", "dx", 1),
                row("qother", "dother", 1),
            ],
        };
        let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert!((result.macro_metrics["ndcg_10"] - 0.8).abs() < 1e-12);
        assert_eq!(result.category_metrics["code_search"]["ndcg_10"], 0.0);
        assert!((result.weighted_primary.unwrap() - 1.0).abs() < 1e-12);
    }

    /// SPEC-0004-R17: the non-Latin sample has its own line in a report. It
    /// moves neither the weighted primary nor its comparison.
    #[test]
    fn non_latin_queries_are_non_regression_only() {
        let slices = [
            ("qpt", Slice::Pt),
            ("qen", Slice::En),
            ("qx", Slice::CrossLingual),
            ("qother", Slice::Other),
            ("qja", Slice::NonLatinNonRegression),
        ];
        let mut builder = DatasetBuilder::new();
        for (id, slice) in slices {
            builder = builder
                .document(id, id, false)
                .query(id, id, Cat::Conceptual, slice, Split::Dev, Config::Default)
                .document_judgment(id, id, 1, &[], &[]);
        }
        let dataset = builder.build();
        let score = |found: &[&str]| {
            let run = Run {
                run_id: "r".to_owned(),
                system_id: "s".to_owned(),
                rows: found.iter().map(|id| row(id, id, 1)).collect(),
            };
            let selection = MetricSelection::from_ids(&["ndcg_10"]).unwrap();
            evaluate(&dataset, &run, &selection).unwrap()
        };
        let with = score(&["qpt", "qen", "qx", "qother", "qja"]);
        let without = score(&["qpt", "qen", "qx", "qother"]);

        assert_eq!(
            without.language_metrics["non_latin_non_regression"]["ndcg_10"],
            0.0
        );
        assert!((with.weighted_primary.unwrap() - 1.0).abs() < 1e-12);
        assert!((without.weighted_primary.unwrap() - 1.0).abs() < 1e-12);

        let options = crate::stats::StatsOptions {
            seed: "fixed".to_owned(),
            resamples: 200,
            alpha: 0.05,
        };
        let comparison = crate::stats::compare(&with, &without, &options).unwrap();
        let weighted = &comparison.metrics["weighted_primary"];
        assert_eq!(
            (weighted.delta, weighted.ci95_low, weighted.ci95_high),
            (0.0, 0.0, 0.0)
        );
    }

    fn reference_expected() -> serde_json::Value {
        serde_json::from_str(include_str!("../tests/fixtures/reference-v1/expected.json"))
            .expect("committed reference fixture must parse")
    }

    fn committed_metrics_dataset() -> Dataset {
        let qrels = include_str!("../tests/fixtures/reference-v1/qrels.tsv");
        let mut builder = DatasetBuilder::new();
        for document in ["d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9"] {
            builder = builder.document(document, document, false);
        }
        for (query, text) in [("q1", "a"), ("q2", "b"), ("q3", "c")] {
            builder = builder.query(
                query,
                text,
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            );
        }
        let mut lines = qrels.lines();
        assert_eq!(
            lines.next(),
            Some("query-id\tcorpus-id\tscore"),
            "committed qrels header changed"
        );
        for (index, line) in lines.enumerate() {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                fields.len(),
                3,
                "malformed committed qrels line {index}: {line}"
            );
            let grade: u8 = fields[2]
                .parse()
                .unwrap_or_else(|_| panic!("noninteger grade on committed line {index}: {line}"));
            builder = builder.document_judgment(fields[0], fields[1], grade, &[], &[]);
        }
        builder.build()
    }

    fn assert_close(got: f64, want: f64, label: &str) {
        assert!((got - want).abs() < 1e-12, "{label}: {got} != {want}");
    }

    #[test]
    fn committed_reference_fixtures_match_expected_json() {
        let expected = reference_expected();

        // SPEC-0003-R6: the committed qrels.tsv and run.trec produce §5.8 A.
        let dataset = committed_metrics_dataset();
        let run_path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/reference-v1/run.trec"
        ));
        let run = crate::run::read_trec_run(run_path, &dataset)
            .expect("committed run.trec must load through the TREC reader");
        let selection =
            MetricSelection::from_ids(&["ndcg_10", "mrr_10", "recall_10", "success_1"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        let metrics = &expected["metrics-v1"];
        for metric in ["ndcg_10", "mrr_10", "recall_10", "success_1"] {
            for query in ["q1", "q2", "q3"] {
                assert_close(
                    result.per_query[query][metric],
                    metrics[metric][query].as_f64().unwrap(),
                    &format!("metrics-v1 {metric}/{query}"),
                );
            }
            assert_close(
                result.macro_metrics[metric],
                metrics[metric]["macro"].as_f64().unwrap(),
                &format!("metrics-v1 {metric}/macro"),
            );
        }

        // SPEC-0003-R8: §5.8 B.
        let (duplicate_dataset, duplicate_run) = duplicate_fixture();
        let duplicate_selection = MetricSelection::from_ids(&["duplicate_rate_5"]).unwrap();
        let duplicate_result =
            evaluate(&duplicate_dataset, &duplicate_run, &duplicate_selection).unwrap();
        let duplicates = &expected["duplicates-v1"];
        assert_close(
            duplicate_result.per_query["qdup"]["duplicate_rate_5"],
            duplicates["duplicate_rate_5_qdup"].as_f64().unwrap(),
            "duplicates-v1 qdup",
        );
        assert_close(
            duplicate_result.per_query["qclean"]["duplicate_rate_5"],
            duplicates["duplicate_rate_5_qclean"].as_f64().unwrap(),
            "duplicates-v1 qclean",
        );
        assert_close(
            duplicate_result.macro_metrics["duplicate_rate_5"],
            duplicates["macro"].as_f64().unwrap(),
            "duplicates-v1 macro",
        );

        // SPEC-0003-R33: the §5.8 B collapsible/family reference example.
        let (collapsible_dataset, collapsible_run) = collapsible_fixture();
        let collapsible_selection = MetricSelection::from_ids(&[
            "collapsible_duplicate_rate_6",
            "duplicate_rate_6",
            "family_recall_6",
            "recall_6",
        ])
        .unwrap();
        let collapsible_result = evaluate(
            &collapsible_dataset,
            &collapsible_run,
            &collapsible_selection,
        )
        .unwrap();
        assert_close(
            collapsible_result.per_query["qcol"]["collapsible_duplicate_rate_6"],
            duplicates["collapsible_duplicate_rate_6_qcol"]
                .as_f64()
                .unwrap(),
            "duplicates-v1 collapsible_duplicate_rate_6_qcol",
        );
        assert_close(
            collapsible_result.per_query["qcol"]["duplicate_rate_6"],
            duplicates["duplicate_rate_6_qcol"].as_f64().unwrap(),
            "duplicates-v1 duplicate_rate_6_qcol",
        );
        assert_close(
            collapsible_result.per_query["qcol"]["family_recall_6"],
            duplicates["family_recall_6_qcol"].as_f64().unwrap(),
            "duplicates-v1 family_recall_6_qcol",
        );
        assert_close(
            collapsible_result.per_query["qcol"]["recall_6"],
            duplicates["recall_6_qcol"].as_f64().unwrap(),
            "duplicates-v1 recall_6_qcol",
        );

        // SPEC-0003-R9: §5.8 C.
        let (diversity_dataset, diversity_run) = diversity_fixture();
        let diversity_selection = MetricSelection::from_ids(&[
            "alpha_ndcg_10",
            "distinct_relevant_2",
            "distinct_relevant_4",
            "subtopic_recall_2",
            "subtopic_recall_4",
        ])
        .unwrap();
        let diversity_result =
            evaluate(&diversity_dataset, &diversity_run, &diversity_selection).unwrap();
        let diversity = &expected["diversity-v1"];
        for metric in [
            "alpha_ndcg_10",
            "distinct_relevant_2",
            "distinct_relevant_4",
            "subtopic_recall_2",
            "subtopic_recall_4",
        ] {
            assert_close(
                diversity_result.per_query["qexp"][metric],
                diversity[metric].as_f64().unwrap(),
                &format!("diversity-v1 {metric}"),
            );
        }
        let positives: std::collections::BTreeSet<&str> = diversity_dataset
            .document_judgments("qexp")
            .iter()
            .filter(|judgment| judgment.grade > 0)
            .flat_map(|judgment| judgment.subtopic_labels.iter().map(String::as_str))
            .collect();
        assert_eq!(
            positives.len() as u64,
            diversity["total_positive_subtopics"].as_u64().unwrap()
        );
    }

    // SPEC-0003-R34
    #[test]
    fn condensed_ndcg_drops_unjudged_and_matches_reference_value() {
        let dataset = DatasetBuilder::new()
            .document("u1", "unjudged 1", false)
            .document("u2", "unjudged 2", false)
            .document("d_rel", "relevant", false)
            .document("d_zero", "judged zero", false)
            .document("d_rel2", "relevant 2", false)
            .query(
                "q1",
                "query",
                Cat::CrossLanguage,
                Slice::CrossLingual,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d_rel", 3, &[], &[])
            .document_judgment("q1", "d_zero", 0, &[], &[])
            .document_judgment("q1", "d_rel2", 2, &[], &[])
            .build();
        // Top-2 are unjudged; judged docs appear at ranks 3, 4, 5.
        // At cutoff=2: standard ndcg@2 = 0.0, condensed_ndcg@2 keeps [d_rel (3), d_zero (0)].
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("u1".to_owned()),
                    rank: 1,
                    score: 5.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("u2".to_owned()),
                    rank: 2,
                    score: 4.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d_rel".to_owned()),
                    rank: 3,
                    score: 3.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d_zero".to_owned()),
                    rank: 4,
                    score: 2.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d_rel2".to_owned()),
                    rank: 5,
                    score: 1.0,
                },
            ],
        };
        let selection = MetricSelection::from_ids(&["ndcg_2", "condensed_ndcg_2"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(result.per_query["q1"]["ndcg_2"], 0.0, "standard ndcg_2");
        let expected_dcg = 3.0 / discount(1) + 0.0 / discount(2);
        let expected_idcg = 3.0 / discount(1) + 2.0 / discount(2);
        assert_close(
            result.per_query["q1"]["condensed_ndcg_2"],
            expected_dcg / expected_idcg,
            "condensed_ndcg_2",
        );
    }

    // SPEC-0003-R34
    #[test]
    fn condensed_ndcg_equals_ndcg_when_all_returned_are_judged() {
        let dataset = DatasetBuilder::new()
            .document("d1", "doc 1", false)
            .document("d2", "doc 2", false)
            .document("d3", "doc 3", false)
            .query(
                "q1",
                "query",
                Cat::Conceptual,
                Slice::En,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d1", 1, &[], &[])
            .document_judgment("q1", "d2", 0, &[], &[])
            .document_judgment("q1", "d3", 3, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d1".to_owned()),
                    rank: 1,
                    score: 3.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d2".to_owned()),
                    rank: 2,
                    score: 2.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d3".to_owned()),
                    rank: 3,
                    score: 1.0,
                },
            ],
        };
        let selection =
            MetricSelection::from_ids(&["ndcg_10", "condensed_ndcg_10", "unjudged_rate_10"])
                .unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(
            result.per_query["q1"]["condensed_ndcg_10"],
            result.per_query["q1"]["ndcg_10"],
            "condensed equals ndcg when all judged",
        );
        assert_close(
            result.per_query["q1"]["unjudged_rate_10"],
            0.0,
            "unjudged_rate_10 is 0 when all judged",
        );
    }

    // SPEC-0003-R34
    #[test]
    fn unjudged_rate_counts_absent_qrels_at_cutoff() {
        let dataset = DatasetBuilder::new()
            .document("u1", "unjudged 1", false)
            .document("d1", "judged 1", false)
            .document("u2", "unjudged 2", false)
            .document("d2", "judged 2", false)
            .query(
                "q1",
                "query",
                Cat::CrossLanguage,
                Slice::CrossLingual,
                Split::Dev,
                Config::Default,
            )
            .document_judgment("q1", "d1", 3, &[], &[])
            .document_judgment("q1", "d2", 0, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("u1".to_owned()),
                    rank: 1,
                    score: 4.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d1".to_owned()),
                    rank: 2,
                    score: 3.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("u2".to_owned()),
                    rank: 3,
                    score: 2.0,
                },
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d2".to_owned()),
                    rank: 4,
                    score: 1.0,
                },
            ],
        };
        let selection = MetricSelection::from_ids(&["unjudged_rate_2", "unjudged_rate_4"]).unwrap();
        let result = evaluate(&dataset, &run, &selection).unwrap();
        assert_close(
            result.per_query["q1"]["unjudged_rate_2"],
            0.5,
            "unjudged_rate_2",
        );
        assert_close(
            result.per_query["q1"]["unjudged_rate_4"],
            0.5,
            "unjudged_rate_4",
        );
    }

    // SPEC-0003-R34
    #[test]
    fn condensed_ndcg_and_unjudged_rate_parse_from_metric_ids() {
        let selection = MetricSelection::from_ids(&["condensed_ndcg_10", "unjudged_rate_10"])
            .expect("valid R34 metric IDs");
        assert_eq!(
            selection.ids(),
            vec![
                "condensed_ndcg_10".to_owned(),
                "unjudged_rate_10".to_owned()
            ]
        );
        assert!(
            MetricSelection::default()
                .ids()
                .contains(&"condensed_ndcg_10".to_owned())
        );
        assert!(
            MetricSelection::default()
                .ids()
                .contains(&"unjudged_rate_10".to_owned())
        );
    }
}
