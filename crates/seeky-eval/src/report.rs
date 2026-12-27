//! Versioned report object and Markdown writer (SPEC-0003 R12/R13).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dataset::{
    Dataset, EvaluationConfiguration, LanguageSlice, QueryCategory, QueryKind, Split,
};
use crate::error::{EvalError, Result};
use crate::groups::{GroupReading, Q2_MAX_LOSS_POINTS, Q2_MIN_QUESTIONS};
use crate::metrics::EvaluationResult;
use crate::stats::Comparison;

/// Report schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Report payload kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    /// Quality evaluation.
    Quality,
    /// Performance measurement.
    Performance,
    /// Baseline/candidate comparison.
    Comparison,
    /// WP-1.8 smoke gate.
    SmokeGate,
}

/// Template metadata.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReportMetadata {
    /// Implementing work package.
    pub work_package: String,
    /// Spec identifier.
    pub spec: String,
    /// Area/title prefix.
    pub area: String,
    /// Short title.
    pub title: String,
    /// Tested hypothesis.
    pub hypothesis: String,
    /// Gate IDs.
    pub gate_ids: Vec<String>,
}

/// Tool identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolInfo {
    /// Tool name.
    pub name: String,
    /// Tool version.
    pub version: String,
    /// Evaluator version.
    pub eval_version: String,
}

/// Git state recorded by the run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommitInfo {
    /// Commit SHA.
    pub sha: String,
    /// Whether the tree was dirty.
    pub dirty: bool,
}

/// Dataset identity and hashes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DatasetInfo {
    /// Dataset ID.
    pub id: String,
    /// Split.
    pub split: Split,
    /// Evaluation configuration.
    pub configuration: EvaluationConfiguration,
    /// Corpus hash.
    pub corpus_hash: String,
    /// Dataset fingerprint.
    pub fingerprint: String,
    /// Judgment-set ID.
    pub judgment_set_id: String,
    /// Judgment-set hash.
    pub judgment_set_hash: String,
    /// The judgment sets that this one replaces, the newest first
    /// (SPEC-0003-R44).
    #[serde(default)]
    pub supersedes: Vec<String>,
    /// Selected query count.
    pub query_count: u64,
    /// Number of distinct questions. A record from before SPEC-0003 v0.9 does
    /// not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distinct_questions: Option<u64>,
    /// Number of distinct questions of each kind; empty where the set has no
    /// kinds.
    #[serde(default)]
    pub kinds: BTreeMap<QueryKind, u64>,
    /// Query set hash.
    pub query_set_sha256: String,
    /// Public/private visibility.
    pub visibility: String,
}

impl DatasetInfo {
    /// What a record says about the questions of a run.
    #[must_use]
    pub fn of(dataset: &Dataset, visibility: &str) -> Self {
        let questions = dataset.queries();
        let mut kinds = BTreeMap::new();
        for kind in questions.iter().filter_map(|query| query.kind) {
            *kinds.entry(kind).or_default() += 1;
        }
        Self {
            id: dataset.id.clone(),
            split: dataset.split,
            configuration: dataset.configuration,
            corpus_hash: dataset.corpus_hash.clone(),
            fingerprint: dataset.fingerprint.clone(),
            judgment_set_id: dataset.judgment_set_id.clone(),
            judgment_set_hash: dataset.judgment_set_hash.clone(),
            supersedes: dataset.supersedes.clone(),
            query_count: questions.len() as u64,
            // The loaders refuse a set that holds a query ID twice.
            distinct_questions: Some(questions.len() as u64),
            kinds,
            query_set_sha256: dataset.query_set_sha256().to_owned(),
            visibility: visibility.to_owned(),
        }
    }
}

/// Model variant identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Model ID.
    pub id: String,
    /// Role.
    pub task: String,
    /// Variant.
    pub variant: String,
    /// File hash.
    pub sha256: String,
    /// Execution provider.
    pub provider: String,
}

/// System and config identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemInfo {
    /// System ID.
    pub system_id: String,
    /// Configuration hash.
    pub config_hash: String,
    /// Ordered model variants.
    pub models: Vec<ModelInfo>,
    /// Execution provider.
    pub provider: String,
    /// The search that the run measured. A record from before SPEC-0003 v0.9
    /// has none: its pipeline is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<PipelineInfo>,
}

/// Whether a run used the ranking that ships.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankingOrigin {
    /// Every knob has the value that ships.
    Shipped,
    /// Some knobs have another value.
    Variant,
}

/// The rules that made one derived set of the index (SPEC-0002-R70).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DerivedSetInfo {
    /// Name of the set, such as `common_terms`.
    pub name: String,
    /// SHA-256 of the rules, not of the members.
    pub version: String,
}

/// What an index has read besides plain documents (SPEC-0003-R43).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct IndexReaders {
    /// The text of PDF files.
    pub pdf: bool,
    /// The text of scanned pages, by recognition; of pictures only with
    /// `images`.
    pub ocr: bool,
    /// The picture files are in the index. A record without it has none: no
    /// command could index pictures then.
    #[serde(default)]
    pub images: bool,
    /// The model that recognized the text of the index, as
    /// `<engine id>@<engine revision>/<preprocessing version>`; all of them,
    /// sorted and joined with `, `, when there is more than one. Absent when no
    /// file of the index has recognized text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognizer: Option<String>,
}

/// The search that a run measured (SPEC-0003-R43).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineInfo {
    /// `app`, the search of the application.
    pub name: String,
    /// The number that a change of the order of results raises (SPEC-0002-R4).
    pub version: u32,
    /// Whether the ranking is the one that ships.
    pub ranking: RankingOrigin,
    /// The knobs that differ from the ranking that ships, by their path
    /// (`fusion.k`), with the value of this run.
    pub changed: BTreeMap<String, Value>,
    /// Version of the ranking configuration.
    pub ranking_version: u32,
    /// SHA-256 of its canonical JSON (SPEC-0010-R4).
    pub ranking_sha256: String,
    /// The whole ranking configuration, with every knob.
    pub ranking_config: Value,
    /// Hash of the configuration without what the ranking decides and without
    /// the name of the run: two rankings of one search share it.
    pub base_config_hash: String,
    /// The derived sets of the index, sorted by name.
    pub derived_sets: Vec<DerivedSetInfo>,
    /// What the searched index has read.
    pub readers: IndexReaders,
}

/// One query's metrics.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryMetrics {
    /// Query ID.
    pub query_id: String,
    /// Category.
    pub category: QueryCategory,
    /// How the person asked; null where the set has no kinds.
    #[serde(default)]
    pub kind: Option<QueryKind>,
    /// Language slice.
    pub language_slice: LanguageSlice,
    /// Metric ratios.
    pub metrics: BTreeMap<String, f64>,
}

/// Metrics for one category/language slice.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SliceMetrics {
    /// Query count in the slice.
    pub query_count: u64,
    /// Metric values.
    pub metrics: BTreeMap<String, Option<f64>>,
}

/// Language/category groups.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SliceGroups {
    /// Group name → metrics.
    pub groups: BTreeMap<String, SliceMetrics>,
}

/// Duplicate summary.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DuplicateSummary {
    /// Duplicate-rate@10 when available.
    pub duplicate_rate_10: Option<f64>,
    /// Number of queries in the duplicate-heavy slice.
    pub query_count: u64,
}

/// Diversity summary.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiversitySummary {
    /// α-nDCG@10 when available.
    pub alpha_ndcg_10: Option<f64>,
    /// Number of eligible exploratory queries.
    pub query_count: u64,
}

/// What a system shows for the questions that no file answers
/// (SPEC-0004-R32). They have no judgments, so these are counts and not metrics:
/// no average, no test, and no gate reads them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WithoutAnswer {
    /// Number of such questions.
    pub questions: u64,
    /// Questions for which nothing is shown.
    pub empty_lists: u64,
    /// Mean number of files shown for a question.
    pub files_shown: f64,
    /// Mean number of shown files that have none of the words of the question.
    pub files_without_a_word: f64,
}

/// The list of one question without an answer, as numbers of files.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UnansweredList {
    /// Files in the list.
    pub files: u64,
    /// Those of them with none of the words of the question.
    pub files_without_a_word: u64,
}

impl WithoutAnswer {
    /// Add up the lists of the questions; `None` when the set has none.
    #[must_use]
    pub fn of(lists: &[UnansweredList]) -> Option<Self> {
        if lists.is_empty() {
            return None;
        }
        let questions = lists.len() as u64;
        let mean = |count: fn(&UnansweredList) -> u64| {
            lists.iter().map(count).sum::<u64>() as f64 / questions as f64
        };
        Some(Self {
            questions,
            empty_lists: lists.iter().filter(|list| list.files == 0).count() as u64,
            files_shown: mean(|list| list.files),
            files_without_a_word: mean(|list| list.files_without_a_word),
        })
    }
}

/// Quality payload.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QualityReport {
    /// Filter application mode.
    pub filter_mode: String,
    /// Macro metrics; `None` means explicitly unavailable.
    #[serde(rename = "macro")]
    pub macro_metrics: BTreeMap<String, Option<f64>>,
    /// Weighted primary over the eight default categories.
    pub weighted_primary: Option<f64>,
    /// Language and category groups.
    pub slices: BTreeMap<String, SliceGroups>,
    /// Category summary.
    pub categories: BTreeMap<String, SliceMetrics>,
    /// Duplicate summary.
    pub duplicate: Option<DuplicateSummary>,
    /// Diversity summary.
    pub diversity: Option<DiversitySummary>,
    /// Queries with no positive judgment.
    pub queries_without_positive: u64,
    /// Chunks that mapped to no gold passage.
    pub unmapped_chunks: u64,
    /// Questions whose list passed a filter after its candidates had been cut,
    /// and shows fewer than the largest cutoff.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cut_before_filter: u64,
    /// What is shown for the questions without an answer; absent when the set
    /// has none. No other field reads them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub without_answer: Option<WithoutAnswer>,
    /// Per-query rows; omitted for private data.
    pub per_query: Vec<QueryMetrics>,
    /// Nonfatal warnings.
    pub warnings: Vec<String>,
}

impl QualityReport {
    /// Convert a validated evaluation into the report payload.
    #[must_use]
    pub fn from_evaluation(
        dataset: &Dataset,
        result: &EvaluationResult,
        filter_mode: &str,
        unmapped_chunks: u64,
    ) -> Self {
        let mut macro_metrics: BTreeMap<String, Option<f64>> = result
            .macro_metrics
            .iter()
            .map(|(id, value)| (id.clone(), Some(*value)))
            .collect();
        for metric in &result.unavailable_metrics {
            macro_metrics.insert(metric.clone(), None);
        }
        for required in ["ndcg_10", "mrr_10", "recall_100", "success_1"] {
            macro_metrics.entry(required.to_owned()).or_insert(None);
        }
        let mut language_groups = BTreeMap::new();
        for (name, values) in &result.language_metrics {
            let query_count = result
                .query_contexts
                .values()
                .filter(|context| context.language_slice.as_str() == name)
                .count();
            language_groups.insert(
                name.clone(),
                SliceMetrics {
                    query_count: u64::try_from(query_count).unwrap_or(u64::MAX),
                    metrics: values
                        .iter()
                        .map(|(id, value)| (id.clone(), Some(*value)))
                        .collect(),
                },
            );
        }
        let mut slices = BTreeMap::new();
        slices.insert(
            "language".to_owned(),
            SliceGroups {
                groups: language_groups,
            },
        );
        if !result.kind_metrics.is_empty() {
            let groups = result
                .kind_metrics
                .iter()
                .map(|(name, values)| {
                    let questions = result
                        .query_contexts
                        .values()
                        .filter(|context| context.kind.is_some_and(|kind| kind.as_str() == name));
                    let slice = SliceMetrics {
                        query_count: questions.count() as u64,
                        metrics: values
                            .iter()
                            .map(|(id, value)| (id.clone(), Some(*value)))
                            .collect(),
                    };
                    (name.clone(), slice)
                })
                .collect();
            slices.insert("kind".to_owned(), SliceGroups { groups });
        }
        let mut categories = BTreeMap::new();
        for (name, values) in &result.category_metrics {
            let query_count = dataset
                .queries()
                .iter()
                .filter(|query| query.category.as_str() == name)
                .count();
            categories.insert(
                name.clone(),
                SliceMetrics {
                    query_count: u64::try_from(query_count).unwrap_or(u64::MAX),
                    metrics: values
                        .iter()
                        .map(|(id, value)| (id.clone(), Some(*value)))
                        .collect(),
                },
            );
        }
        slices.insert(
            "category".to_owned(),
            SliceGroups {
                groups: categories.clone(),
            },
        );
        let per_query = result
            .per_query
            .iter()
            .filter_map(|(query_id, metrics)| {
                result
                    .query_contexts
                    .get(query_id)
                    .map(|context| QueryMetrics {
                        query_id: query_id.clone(),
                        category: context.category,
                        kind: context.kind,
                        language_slice: context.language_slice,
                        metrics: metrics.clone(),
                    })
            })
            .collect();
        let duplicate = if dataset.duplicate_metrics_available() {
            Some(DuplicateSummary {
                duplicate_rate_10: result.macro_metrics.get("duplicate_rate_10").copied(),
                query_count: u64::try_from(dataset.duplicate_heavy_query_ids().len())
                    .unwrap_or(u64::MAX),
            })
        } else {
            None
        };
        let diversity = if result.macro_metrics.contains_key("alpha_ndcg_10") {
            Some(DiversitySummary {
                alpha_ndcg_10: result.macro_metrics.get("alpha_ndcg_10").copied(),
                query_count: u64::try_from(
                    dataset
                        .queries()
                        .iter()
                        .filter(|query| query.category == QueryCategory::Exploratory)
                        .count(),
                )
                .unwrap_or(u64::MAX),
            })
        } else {
            None
        };
        Self {
            filter_mode: filter_mode.to_owned(),
            macro_metrics,
            weighted_primary: result.weighted_primary,
            slices,
            categories,
            duplicate,
            diversity,
            queries_without_positive: u64::try_from(result.queries_without_positive)
                .unwrap_or(u64::MAX),
            unmapped_chunks,
            cut_before_filter: 0,
            without_answer: None,
            per_query,
            warnings: result
                .unavailable_metrics
                .iter()
                .map(|metric| format!("metric unavailable: {metric}"))
                .collect(),
        }
    }
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// Latency percentile set.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LatencyMetrics {
    /// Median.
    pub p50: f64,
    /// 95th percentile.
    pub p95: f64,
    /// 99th percentile.
    pub p99: f64,
    /// Confidence intervals by percentile.
    pub ci95: BTreeMap<String, [f64; 2]>,
}

/// One search measurement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchMeasurement {
    /// Stage.
    pub stage: String,
    /// Warm/cold and idle/indexing condition.
    pub condition: String,
    /// Query executions.
    pub queries: u64,
    /// Fixed-set repetitions.
    pub repetitions: u64,
    /// Latency values.
    pub latency_ms: LatencyMetrics,
    /// Per-pipeline-stage latency of this measurement, keyed by the SPEC-0002
    /// section 10.4.4 stage label plus `query_embed`. `None` when the engine
    /// reported no telemetry for this run; absent from older reports.
    #[serde(default)]
    pub stage_latency_ms: Option<BTreeMap<String, StageLatency>>,
}

/// p50/p95 of one executed pipeline stage.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StageLatency {
    /// Measured executions that reported this stage.
    pub samples: u64,
    /// Median duration in milliseconds.
    pub p50: f64,
    /// 95th-percentile duration in milliseconds.
    pub p95: f64,
}

/// Batch-1 query-embedding latency (SPEC-0003 section 4.10).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueryEmbeddingMetrics {
    /// Embedding batch size; always 1.
    pub batch: u64,
    /// Measured embedding calls after warm-up.
    pub samples: u64,
    /// Latency values.
    pub latency_ms: LatencyMetrics,
}

/// Indexing throughput.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexingMetrics {
    /// Files per second.
    pub files_per_s: f64,
    /// Extraction MB/s.
    pub extract_mb_per_s: f64,
    /// Passages per second.
    pub passages_per_s: f64,
    /// Provider.
    pub provider: String,
    /// Samples.
    pub samples: u64,
}

/// Time-to-searchable pair.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchableLatency {
    /// Samples.
    pub samples: u64,
    /// Median milliseconds.
    pub p50: f64,
    /// 95th percentile milliseconds.
    pub p95: f64,
}

/// Time-to-searchable metrics.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimeToSearchable {
    /// Lexical availability.
    pub lexical_ms: SearchableLatency,
    /// Semantic availability.
    pub semantic_ms: SearchableLatency,
}

/// Interference ratio.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InterferenceRatio {
    /// Ratio.
    pub value: f64,
    /// Idle p95.
    pub idle_p95_ms: f64,
    /// Indexing p95.
    pub indexing_p95_ms: f64,
    /// Confidence interval.
    pub ci95: [f64; 2],
}

/// Resource metrics.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResourceMetrics {
    /// Idle RSS; null when the platform cannot sample process memory.
    pub idle_rss_bytes: Option<u64>,
    /// Peak RSS; null when the platform cannot sample process memory.
    pub peak_rss_bytes: Option<u64>,
    /// Page-cache bytes when measurable.
    pub page_cache_bytes: Option<u64>,
    /// Index bytes.
    pub index_bytes: u64,
    /// Disk per 1k passages.
    pub disk_bytes_per_1k_passages: f64,
    /// Measurement scope.
    pub scope: String,
    /// Sampling interval.
    pub sampling_interval_ms: u64,
}

/// Startup metrics.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartupMetrics {
    /// Whether this was a fresh process.
    pub cold: bool,
    /// OS cache status.
    pub os_cache: String,
    /// Time to Instant capability.
    pub instant_capable_ms: f64,
    /// Time to semantic capability.
    pub semantic_capable_ms: Option<f64>,
}

/// Performance payload.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PerformanceReport {
    /// Hardware tier.
    pub tier: String,
    /// Whether all sampling/tier conditions were met.
    pub qualifies_for_budget: bool,
    /// Search measurements.
    pub search: Vec<SearchMeasurement>,
    /// Query-embedding latency.
    pub query_embedding: Option<QueryEmbeddingMetrics>,
    /// Indexing throughput.
    pub indexing: Option<IndexingMetrics>,
    /// Time to searchable.
    pub time_to_searchable: Option<TimeToSearchable>,
    /// Interference ratio.
    pub interference_ratio: Option<InterferenceRatio>,
    /// Resource metrics.
    pub resources: Option<ResourceMetrics>,
    /// Startup metrics.
    pub startup: Option<StartupMetrics>,
    /// Distribution measurements.
    pub distribution: Option<serde_json::Value>,
    /// OCR metrics.
    pub ocr: Option<serde_json::Value>,
    /// Visual metrics.
    pub visual: Option<serde_json::Value>,
    /// Energy metrics.
    pub energy: Option<serde_json::Value>,
    /// One entry per unavailable, undersampled, or not-budget-eligible value.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// One paired comparison report row.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparisonMetric {
    /// Delta.
    pub delta: f64,
    /// Delta in points.
    pub delta_points: f64,
    /// CI low.
    pub ci95_low: f64,
    /// CI high.
    pub ci95_high: f64,
    /// Randomization p.
    pub p_value: f64,
    /// Holm-adjusted p.
    pub holm_p: Option<f64>,
    /// Significance.
    pub significance: String,
}

/// Paired comparison payload.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparisonReport {
    /// Baseline system.
    pub baseline_system_id: String,
    /// Candidate systems.
    pub candidate_system_ids: Vec<String>,
    /// Paired query count.
    pub paired_queries: u64,
    /// Seed.
    pub seed: String,
    /// Metrics.
    pub metrics: BTreeMap<String, ComparisonMetric>,
    /// The paired nDCG@10 of each group of questions, as gate Q2 reads it
    /// (SPEC-0003-R45).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupReport>,
    /// The judgment sets that were read as one (SPEC-0003-R44); empty for a
    /// comparison over one set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<JoinedSet>,
    /// The commits of the two records; those of joined sets are in `sets`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits: Option<ComparedCommits>,
    /// Each knob of the ranking that differs, by its path. `None` when a record
    /// does not name its ranking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranking_knobs: Option<BTreeMap<String, KnobValues>>,
    /// What both sides show for the questions without an answer, one entry for
    /// each set that has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub without_answer: Vec<ComparedWithoutAnswer>,
}

/// The questions without an answer of one set, as two records show them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparedWithoutAnswer {
    /// Judgment set.
    pub judgment_set_id: String,
    /// Baseline; null in a record that does not count them.
    pub baseline: Option<WithoutAnswer>,
    /// Candidate; null in a record that does not count them.
    pub candidate: Option<WithoutAnswer>,
}

/// The paired nDCG@10 of one group of questions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupReport {
    /// `all`, or the sort of group and its name: `category known_item`.
    pub group: String,
    /// Number of distinct questions.
    pub questions: u64,
    /// Candidate minus baseline, in points.
    pub delta_points: f64,
    /// CI low.
    pub ci95_low: f64,
    /// CI high.
    pub ci95_high: f64,
    /// Randomization p.
    pub p_value: f64,
    /// What gate Q2 reads here.
    pub reading: GroupReading,
    /// The larger group that decides for a small one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joined_with: Option<String>,
}

/// One of several judgment sets that a comparison reads as one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinedSet {
    /// Judgment set.
    pub judgment_set_id: String,
    /// Fingerprint of its dataset.
    pub fingerprint: String,
    /// Its number of questions.
    pub questions: u64,
    /// How many of them count here; the others count in a newer set.
    pub counted: u64,
    /// The commits of its two records.
    pub commits: ComparedCommits,
}

/// The commits of two compared records.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComparedCommits {
    /// Commit of the baseline.
    pub baseline: CommitInfo,
    /// Commit of the candidate.
    pub candidate: CommitInfo,
}

/// One knob of the ranking in two compared records; null in a record that does
/// not have the knob.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnobValues {
    /// Value of the baseline.
    pub baseline: Value,
    /// Value of the candidate.
    pub candidate: Value,
}

impl ComparisonReport {
    /// Convert from statistics output.
    #[must_use]
    pub fn from_comparison(comparison: &Comparison) -> Self {
        let metrics = comparison
            .metrics
            .iter()
            .map(|(id, statistic)| {
                (
                    id.clone(),
                    ComparisonMetric {
                        delta: statistic.delta,
                        delta_points: statistic.delta_points,
                        ci95_low: statistic.ci95_low,
                        ci95_high: statistic.ci95_high,
                        p_value: statistic.p_value,
                        holm_p: statistic.holm_p,
                        significance: format!("{:?}", statistic.significance).to_lowercase(),
                    },
                )
            })
            .collect();
        Self {
            baseline_system_id: comparison.baseline_system_id.clone(),
            candidate_system_ids: comparison.candidate_system_ids.clone(),
            paired_queries: u64::try_from(comparison.paired_queries).unwrap_or(u64::MAX),
            seed: comparison.seed.clone(),
            metrics,
            groups: comparison
                .groups
                .iter()
                .map(|group| GroupReport {
                    group: group.group.to_string(),
                    questions: group.questions as u64,
                    delta_points: group.statistic.delta_points,
                    ci95_low: group.statistic.ci95_low,
                    ci95_high: group.statistic.ci95_high,
                    p_value: group.statistic.p_value,
                    reading: group.reading(),
                    joined_with: group.joined_with.map(|parent| parent.to_string()),
                })
                .collect(),
            sets: Vec::new(),
            commits: None,
            ranking_knobs: None,
            without_answer: Vec::new(),
        }
    }

    /// Put what two records of one set show for its questions without an answer
    /// beside each other (SPEC-0004-R32). Nothing is added for a set without
    /// them.
    pub fn show_without_answer(
        &mut self,
        judgment_set_id: &str,
        baseline: Option<&QualityReport>,
        candidate: Option<&QualityReport>,
    ) {
        let counted = |quality: Option<&QualityReport>| quality.and_then(|q| q.without_answer);
        let (baseline, candidate) = (counted(baseline), counted(candidate));
        if baseline.is_some() || candidate.is_some() {
            self.without_answer.push(ComparedWithoutAnswer {
                judgment_set_id: judgment_set_id.to_owned(),
                baseline,
                candidate,
            });
        }
    }

    /// Read gate Q2 (SPEC-0003-R45): no group with enough distinct questions
    /// loses more than 2.0 points of nDCG@10. The row names the small groups
    /// with a clear loss, which do not decide.
    #[must_use]
    pub fn gate_q2(&self) -> GateResult {
        let named = |reading: GroupReading| -> Vec<&str> {
            self.groups
                .iter()
                .filter(|group| group.reading == reading)
                .map(|group| group.group.as_str())
                .collect()
        };
        let read: Vec<&GroupReport> = self
            .groups
            .iter()
            .filter(|group| matches!(group.reading, GroupReading::Holds | GroupReading::Fails))
            .collect();
        let worst = read
            .iter()
            .min_by(|left, right| left.delta_points.total_cmp(&right.delta_points));
        let fails = named(GroupReading::Fails);
        let status = match (read.is_empty(), fails.is_empty()) {
            (true, _) => GateStatus::NotApplicable,
            (false, true) => GateStatus::Pass,
            (false, false) => GateStatus::Fail,
        };
        GateResult {
            id: "Q2".to_owned(),
            status,
            threshold: format!(
                "no group of at least {Q2_MIN_QUESTIONS} distinct questions loses more than \
                 {Q2_MAX_LOSS_POINTS:.1} points of nDCG@10"
            ),
            observed: serde_json::json!({
                "candidate": self.candidate_system_ids.join(", "),
                "worst": worst.map(|group| serde_json::json!({
                    "group": group.group,
                    "questions": group.questions,
                    "delta_points": group.delta_points,
                })),
                "fails": fails,
                "small_with_clear_loss": named(GroupReading::SmallWithClearLoss),
            }),
            details: format!(
                "{} groups decide; {} smaller ones are read with a larger group",
                read.len(),
                self.groups.len() - read.len()
            ),
        }
    }
}

/// Gate status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    /// Gate passed.
    Pass,
    /// Gate failed.
    Fail,
    /// Gate did not apply.
    NotApplicable,
}

/// One gate result.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateResult {
    /// Gate ID.
    pub id: String,
    /// Status.
    pub status: GateStatus,
    /// Threshold text.
    pub threshold: String,
    /// Observed value.
    pub observed: serde_json::Value,
    /// Additional bounded details.
    pub details: String,
}

/// Decision status.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    /// Candidate adopted.
    Adopt,
    /// Candidate rejected.
    Reject,
    /// Inconclusive.
    Inconclusive,
    /// Evidence-only report.
    NotApplicable,
}

/// Report decision.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    /// Status.
    pub status: DecisionStatus,
    /// Bounded explanation.
    pub text: String,
}

/// Relative artifact names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Artifacts {
    /// Document run.
    pub run: Option<String>,
    /// Passage run.
    pub passage_run: Option<String>,
    /// Config snapshot.
    pub config_snapshot: Option<String>,
    /// Environment capture.
    pub environment: Option<String>,
    /// Checksums.
    pub checksums: Option<String>,
    /// Index sidecar.
    pub index: Option<String>,
    /// Exposure record.
    pub exposure: Option<String>,
    /// Pareto plot.
    pub pareto: Option<String>,
}

/// Complete report object.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    /// Schema version.
    pub schema_version: u32,
    /// Unique run ID.
    pub run_id: String,
    /// Payload kind.
    pub kind: ReportKind,
    /// Generation timestamp.
    pub generated_at: String,
    /// Template metadata.
    pub report: ReportMetadata,
    /// Tool identity.
    pub tool: ToolInfo,
    /// Git state.
    pub commit: CommitInfo,
    /// Privacy-safe environment object.
    pub environment: serde_json::Value,
    /// Dataset identity.
    pub dataset: DatasetInfo,
    /// System identity.
    pub system: SystemInfo,
    /// Reproduction command.
    pub command: Vec<String>,
    /// Quality payload.
    pub quality: Option<QualityReport>,
    /// Performance payload.
    pub performance: Option<PerformanceReport>,
    /// Paired comparisons.
    pub comparisons: Vec<ComparisonReport>,
    /// Gate results.
    pub gates: Vec<GateResult>,
    /// Decision.
    pub decision: Decision,
    /// Artifact names.
    pub artifacts: Artifacts,
}

impl Report {
    /// Validate required schema semantics before writing.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(report_error("schema_version", "unsupported report schema"));
        }
        for (field, value) in [
            ("run_id", self.run_id.as_str()),
            ("generated_at", self.generated_at.as_str()),
            ("report.work_package", self.report.work_package.as_str()),
            ("report.spec", self.report.spec.as_str()),
            ("report.area", self.report.area.as_str()),
            ("report.title", self.report.title.as_str()),
            ("tool.name", self.tool.name.as_str()),
            ("tool.version", self.tool.version.as_str()),
            ("tool.eval_version", self.tool.eval_version.as_str()),
            ("commit.sha", self.commit.sha.as_str()),
            ("dataset.id", self.dataset.id.as_str()),
            ("dataset.corpus_hash", self.dataset.corpus_hash.as_str()),
            ("dataset.fingerprint", self.dataset.fingerprint.as_str()),
            (
                "dataset.judgment_set_hash",
                self.dataset.judgment_set_hash.as_str(),
            ),
            (
                "dataset.query_set_sha256",
                self.dataset.query_set_sha256.as_str(),
            ),
            ("system.system_id", self.system.system_id.as_str()),
            ("system.config_hash", self.system.config_hash.as_str()),
            ("decision.text", self.decision.text.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(report_error(field, "required value is empty"));
            }
        }
        if self.command.is_empty() || self.command.iter().any(|value| value.trim().is_empty()) {
            return Err(report_error("command", "reproduction command is empty"));
        }
        if !self.environment.is_object() {
            return Err(report_error("environment", "environment must be an object"));
        }
        if !matches!(self.dataset.visibility.as_str(), "public" | "private") {
            return Err(report_error("dataset.visibility", "unknown visibility"));
        }
        match self.kind {
            ReportKind::Quality | ReportKind::SmokeGate => {
                if self.quality.is_none() {
                    return Err(report_error("quality", "quality payload is required"));
                }
            }
            ReportKind::Performance => {
                if self.performance.is_none() {
                    return Err(report_error(
                        "performance",
                        "performance payload is required",
                    ));
                }
            }
            ReportKind::Comparison => {
                if self.comparisons.is_empty() {
                    return Err(report_error(
                        "comparisons",
                        "comparison payload is required",
                    ));
                }
            }
        }
        for artifact in [
            self.artifacts.run.as_deref(),
            self.artifacts.passage_run.as_deref(),
            self.artifacts.config_snapshot.as_deref(),
            self.artifacts.environment.as_deref(),
            self.artifacts.checksums.as_deref(),
            self.artifacts.index.as_deref(),
            self.artifacts.exposure.as_deref(),
            self.artifacts.pareto.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if Path::new(artifact).is_absolute() {
                return Err(report_error("artifacts", "artifact names must be relative"));
            }
        }
        if self.kind != ReportKind::Comparison {
            for (name, value) in [
                ("checksums", self.artifacts.checksums.as_deref()),
                ("environment", self.artifacts.environment.as_deref()),
                ("config_snapshot", self.artifacts.config_snapshot.as_deref()),
            ] {
                if value.is_none_or(str::is_empty) {
                    return Err(report_error(
                        "artifacts",
                        format!("missing required artifact: {name}"),
                    ));
                }
            }
            if matches!(self.kind, ReportKind::Quality | ReportKind::SmokeGate)
                && self.dataset.visibility == "public"
                && self.artifacts.run.is_none()
            {
                return Err(report_error("artifacts", "missing required run artifact"));
            }
        }
        if let Some(quality) = &self.quality {
            if !matches!(quality.filter_mode.as_str(), "none" | "pushdown" | "post") {
                return Err(report_error(
                    "quality.filter_mode",
                    "unknown filter application mode",
                ));
            }
            for required in ["ndcg_10", "mrr_10", "recall_100", "success_1"] {
                if !quality.macro_metrics.contains_key(required) {
                    return Err(report_error(
                        "quality.macro_metrics",
                        format!("missing required metric: {required}"),
                    ));
                }
            }
            if self.dataset.visibility == "private"
                && (!quality.per_query.is_empty()
                    || self.artifacts.run.is_some()
                    || self.artifacts.passage_run.is_some()
                    || self.artifacts.index.is_some()
                    || self.artifacts.exposure.is_some())
            {
                return Err(report_error(
                    "privacy",
                    "private report must omit per-query rows and local target artifacts",
                ));
            }
            for value in quality
                .macro_metrics
                .values()
                .filter_map(|value| *value)
                .chain(quality.weighted_primary)
            {
                if !value.is_finite() {
                    return Err(report_error("quality", "metric is not finite"));
                }
            }
        }
        if self.kind != ReportKind::Comparison && !self.comparisons.is_empty() {
            // A quality run may include `--baseline` paired evidence, so this
            // is intentionally allowed.
        }
        Ok(())
    }
}

/// Write the deterministic JSON representation.
pub fn write_report_json(report: &Report, path: &Path) -> Result<()> {
    report.validate()?;
    let mut json = serde_json::to_string_pretty(report)
        .map_err(|error| report_error("results.json", error.to_string()))?;
    json.push('\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| EvalError::io(parent, error))?;
    }
    std::fs::write(path, json).map_err(|error| EvalError::io(path, error))
}

/// Render the report template.
pub fn write_report_markdown(report: &Report, path: &Path) -> Result<()> {
    report.validate()?;
    let markdown = render_markdown(report);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| EvalError::io(parent, error))?;
    }
    std::fs::write(path, markdown).map_err(|error| EvalError::io(path, error))
}

/// Render Markdown without writing.
#[must_use]
pub fn render_markdown(report: &Report) -> String {
    let date = report.generated_at.get(..10).unwrap_or("unknown-date");
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# {date} — {}: {}\n\n| Field | Value |\n|---|---|\n| Work package / spec | {} / {} |\n| Hypothesis | {} |\n| Gate(s) | {} |\n| Decision | {:?} |\n| Commit | `{}` |\n| Config hash | `{}` |\n| Hardware tier | {} |\n",
        escape(&report.report.area),
        escape(&report.report.title),
        escape(&report.report.work_package),
        escape(&report.report.spec),
        escape(&report.report.hypothesis),
        escape(&report.report.gate_ids.join(", ")),
        report.decision.status,
        escape(&report.commit.sha),
        escape(&report.system.config_hash),
        escape(
            report
                .performance
                .as_ref()
                .map_or("not measured", |performance| performance.tier.as_str())
        ),
    );
    let _ = writeln!(
        out,
        "## 1. Setup\n\n- Dataset: `{}`; split `{}`; configuration `{}`.\n- Corpus hash: `{}`; judgment set: `{}`; fingerprint: `{}`.\n{}- System: `{}`; provider: `{}`.\n{}- Command: `{}`.\n",
        escape(&report.dataset.id),
        match report.dataset.split {
            Split::Dev => "dev",
            Split::Test => "test",
        },
        report.dataset.configuration.as_str(),
        escape(&report.dataset.corpus_hash),
        escape(&report.dataset.judgment_set_id),
        escape(&report.dataset.fingerprint),
        render_questions(&report.dataset),
        escape(&report.system.system_id),
        escape(&report.system.provider),
        report
            .system
            .pipeline
            .as_ref()
            .map_or_else(String::new, render_pipeline),
        escape(&report.command.join(" ")),
    );
    let _ = writeln!(out, "## 2. Results\n");
    if let Some(quality) = &report.quality {
        let _ = writeln!(out, "### Quality\n");
        let _ = writeln!(
            out,
            "| System | Questions | Macro nDCG@10 | Weighted nDCG@10 | pt | en | cross-lingual | other | Recall@100 | MRR@10 |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            escape(&report.system.system_id),
            report.dataset.query_count,
            format_metric(quality.macro_metrics.get("ndcg_10").copied().flatten()),
            format_metric(quality.weighted_primary),
            language_metric(quality, "pt", "ndcg_10"),
            language_metric(quality, "en", "ndcg_10"),
            language_metric(quality, "cross_lingual", "ndcg_10"),
            language_metric(quality, "other", "ndcg_10"),
            format_metric(quality.macro_metrics.get("recall_100").copied().flatten()),
            format_metric(quality.macro_metrics.get("mrr_10").copied().flatten()),
        );
        let _ = writeln!(out, "| Category | nDCG@10 |\n|---|---:|");
        for (category, values) in &quality.categories {
            let _ = writeln!(
                out,
                "| {} | {} |",
                escape(category),
                format_metric(values.metrics.get("ndcg_10").copied().flatten())
            );
        }
        if let Some(kinds) = quality.slices.get("kind") {
            let _ = writeln!(
                out,
                "\n| Kind | Questions | nDCG@10 | MRR@10 | Success@1 |\n|---|---:|---:|---:|---:|"
            );
            for (kind, values) in &kinds.groups {
                let metric = |id| format_metric(values.metrics.get(id).copied().flatten());
                let _ = writeln!(
                    out,
                    "| {} | {} | {} | {} | {} |",
                    escape(kind),
                    values.query_count,
                    metric("ndcg_10"),
                    metric("mrr_10"),
                    metric("success_1"),
                );
            }
        }
        if let Some(without) = &quality.without_answer {
            let _ = writeln!(
                out,
                "\nQuestions without an answer, which are in no average:\n\n| Questions | Empty lists | Files shown per question | Files without a word per question |\n|---:|---:|---:|---:|\n| {} | {} | {:.6} | {:.6} |",
                without.questions,
                without.empty_lists,
                without.files_shown,
                without.files_without_a_word,
            );
        }
        render_comparisons(&mut out, &report.comparisons);
        let _ = writeln!(out);
    } else {
        let _ = writeln!(out, "### Quality\n\nNot measured in this run.");
        render_comparisons(&mut out, &report.comparisons);
        let _ = writeln!(out);
    }
    if let Some(performance) = &report.performance {
        let _ = writeln!(
            out,
            "### Performance\n\n| System | S1 p95 | S2 p95 | S3 p95 | passages/s | RSS idle | RSS peak | disk/1M | download |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|"
        );
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | — |",
            escape(&report.system.system_id),
            stage_p95(performance, "instant"),
            stage_p95(performance, "hybrid"),
            stage_p95(performance, "refined"),
            format_metric(
                performance
                    .indexing
                    .as_ref()
                    .map(|value| value.passages_per_s)
            ),
            format_metric(
                performance
                    .resources
                    .as_ref()
                    .and_then(|value| value.idle_rss_bytes)
                    .map(|value| value as f64)
            ),
            format_metric(
                performance
                    .resources
                    .as_ref()
                    .and_then(|value| value.peak_rss_bytes)
                    .map(|value| value as f64)
            ),
            format_metric(
                performance
                    .resources
                    .as_ref()
                    .map(|value| value.disk_bytes_per_1k_passages * 1000.0)
            )
        );
        let _ = writeln!(out);
        // Per-stage breakdown of the measured search: the evidence that says
        // where a latency budget is spent (SPEC-0003-R27).
        for measurement in &performance.search {
            let Some(stages) = &measurement.stage_latency_ms else {
                continue;
            };
            if stages.is_empty() {
                continue;
            }
            let _ = writeln!(
                out,
                "#### Stage latency — {} / {}\n\n| Stage | samples | p50 (ms) | p95 (ms) |\n|---|---:|---:|---:|",
                escape(&measurement.stage),
                escape(&measurement.condition)
            );
            for (stage, latency) in stages {
                let _ = writeln!(
                    out,
                    "| {} | {} | {:.3} | {:.3} |",
                    escape(stage),
                    latency.samples,
                    latency.p50,
                    latency.p95
                );
            }
            let _ = writeln!(out);
        }
        for warning in &performance.warnings {
            let _ = writeln!(out, "- Warning: {}", escape(warning));
        }
        if !performance.warnings.is_empty() {
            let _ = writeln!(out);
        }
    } else {
        let _ = writeln!(out, "### Performance\n\nNot measured in this run.\n");
    }
    let _ = writeln!(
        out,
        "### Pareto view\n\n{}\n",
        report.artifacts.pareto.as_ref().map_or_else(
            || "Not generated".to_owned(),
            |path| format!("Plot: `{path}`")
        )
    );
    let _ = writeln!(out, "## 3. Analysis\n");
    if let Some(quality) = &report.quality {
        for warning in &quality.warnings {
            let _ = writeln!(out, "- {}", escape(warning));
        }
        if quality.queries_without_positive > 0 {
            let _ = writeln!(
                out,
                "- {} queries have no positive judgment.",
                quality.queries_without_positive
            );
        }
        if quality.unmapped_chunks > 0 {
            let _ = writeln!(
                out,
                "- {} engine chunks mapped to no canonical passage.",
                quality.unmapped_chunks
            );
        }
        if quality.cut_before_filter > 0 {
            let _ = writeln!(
                out,
                "- In {} questions a typed filter acted after the candidates were cut: \
                 a match beyond the cut counts as not found.",
                quality.cut_before_filter
            );
        }
    }
    let _ = writeln!(
        out,
        "\n## 4. Decision and follow-ups\n\n- Status: `{:?}`.\n- {}",
        report.decision.status,
        escape(&report.decision.text)
    );
    if !report.gates.is_empty() {
        let _ = writeln!(
            out,
            "\n| Gate | Status | Threshold | Observed |\n|---|---|---|---|"
        );
        for gate in &report.gates {
            let _ = writeln!(
                out,
                "| {} | {:?} | {} | {} |",
                escape(&gate.id),
                gate.status,
                escape(&gate.threshold),
                escape(&gate.observed.to_string())
            );
        }
    }
    let _ = writeln!(
        out,
        "\n## 5. Reproduction\n\n- Run: `{}`.\n- Commit: `{}`.\n- Config hash: `{}`.\n- Artifacts: {}.\n",
        escape(&report.command.join(" ")),
        escape(&report.commit.sha),
        escape(&report.system.config_hash),
        artifact_list(&report.artifacts)
    );
    out
}

fn language_metric(quality: &QualityReport, language: &str, metric: &str) -> String {
    quality
        .slices
        .get("language")
        .and_then(|groups| groups.groups.get(language))
        .and_then(|values| values.metrics.get(metric))
        .copied()
        .flatten()
        .map_or_else(|| "—".to_owned(), |value| format!("{value:.6}"))
}

fn format_metric(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |value| format!("{value:.6}"))
}

fn stage_p95(performance: &PerformanceReport, stage: &str) -> String {
    performance
        .search
        .iter()
        .find(|measurement| measurement.stage == stage)
        .map_or_else(
            || "—".to_owned(),
            |measurement| format!("{:.6}", measurement.latency_ms.p95),
        )
}

fn artifact_list(artifacts: &Artifacts) -> String {
    let mut items = Vec::new();
    for (name, value) in [
        ("run", &artifacts.run),
        ("passage_run", &artifacts.passage_run),
        ("config_snapshot", &artifacts.config_snapshot),
        ("environment", &artifacts.environment),
        ("checksums", &artifacts.checksums),
        ("index", &artifacts.index),
        ("exposure", &artifacts.exposure),
        ("pareto", &artifacts.pareto),
    ] {
        if let Some(path) = value {
            items.push(format!("{name}=`{path}`"));
        }
    }
    if items.is_empty() {
        "—".to_owned()
    } else {
        items.join(", ")
    }
}

/// The questions of a run, as an item of the setup list.
fn render_questions(dataset: &DatasetInfo) -> String {
    let Some(questions) = dataset.distinct_questions else {
        return String::new();
    };
    let mut line = format!("- Distinct questions: {questions}");
    if !dataset.kinds.is_empty() {
        let kinds: Vec<_> = dataset
            .kinds
            .iter()
            .map(|(kind, count)| format!("`{}` {count}", kind.as_str()))
            .collect();
        let _ = write!(line, "; by kind: {}", kinds.join(", "));
    }
    if !dataset.supersedes.is_empty() {
        let sets: Vec<_> = dataset
            .supersedes
            .iter()
            .map(|set| format!("`{}`", escape(set)))
            .collect();
        let _ = write!(line, "; the set replaces {}", sets.join(", "));
    }
    line.push_str(".\n");
    line
}

/// The search that a run measured, as two items of the setup list.
fn render_pipeline(pipeline: &PipelineInfo) -> String {
    let ranking = if pipeline.changed.is_empty() {
        "the one that ships".to_owned()
    } else {
        let knobs: Vec<_> = pipeline
            .changed
            .iter()
            .map(|(knob, value)| format!("`{knob}` {value}"))
            .collect();
        format!("as it ships, but with {}", knobs.join(", "))
    };
    let sets: Vec<_> = pipeline
        .derived_sets
        .iter()
        .map(|set| format!("`{}` `{}`", set.name, set.version))
        .collect();
    let yes = |read: bool| if read { "yes" } else { "no" };
    format!(
        "- Pipeline: `{}` version {}; ranking: {}; the index read: text of PDFs {}, text of scanned pages {}, pictures {}, recognizer {}.\n- Derived sets: {}; configuration without the ranking: `{}`.\n",
        escape(&pipeline.name),
        pipeline.version,
        escape(&ranking),
        yes(pipeline.readers.pdf),
        yes(pipeline.readers.ocr),
        yes(pipeline.readers.images),
        pipeline
            .readers
            .recognizer
            .as_ref()
            .map_or_else(|| "none".to_owned(), |name| format!("`{}`", escape(name))),
        escape(&sets.join(", ")),
        escape(&pipeline.base_config_hash),
    )
}

/// The paired differences, and below them what changed between the two runs of
/// each comparison.
fn render_comparisons(out: &mut String, comparisons: &[ComparisonReport]) {
    if comparisons.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "\nPaired differences:\n\n| Metric | Delta (points) | 95% CI | p | Holm |\n|---|---:|---:|---:|---:|"
    );
    for comparison in comparisons {
        for (metric, statistic) in &comparison.metrics {
            let _ = writeln!(
                out,
                "| {} | {:.3} | [{:.3}, {:.3}] | {:.6} | {} |",
                escape(metric),
                statistic.delta_points,
                statistic.ci95_low * 100.0,
                statistic.ci95_high * 100.0,
                statistic.p_value,
                statistic
                    .holm_p
                    .map_or_else(|| "—".to_owned(), |value| format!("{value:.6}"))
            );
        }
    }
    for comparison in comparisons {
        render_groups(out, comparison);
    }
    render_without_answer(out, comparisons);
    let mut gap = "\n";
    for comparison in comparisons {
        let commits = match (&comparison.commits, comparison.sets.is_empty()) {
            (Some(commits), _) => format!(
                "`{}` at `{}` → `{}` at `{}`",
                escape(&comparison.baseline_system_id),
                escape(&commits.baseline.sha),
                escape(&comparison.candidate_system_ids.join(", ")),
                escape(&commits.candidate.sha),
            ),
            (None, false) => format!(
                "`{}` → `{}`, {} distinct questions of {} sets: {}",
                escape(&comparison.baseline_system_id),
                escape(&comparison.candidate_system_ids.join(", ")),
                comparison.paired_queries,
                comparison.sets.len(),
                comparison
                    .sets
                    .iter()
                    .map(|set| format!(
                        "`{}` {} of {} (`{}` → `{}`)",
                        escape(&set.judgment_set_id),
                        set.counted,
                        set.questions,
                        escape(&set.commits.baseline.sha),
                        escape(&set.commits.candidate.sha),
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            (None, true) => continue,
        };
        let changes = match &comparison.ranking_knobs {
            None => "not known, because a record does not name its ranking".to_owned(),
            Some(knobs) if knobs.is_empty() => "none".to_owned(),
            Some(knobs) => knobs
                .iter()
                .map(|(knob, values)| {
                    format!("`{knob}` {} → {}", values.baseline, values.candidate)
                })
                .collect::<Vec<_>>()
                .join(", "),
        };
        let _ = writeln!(
            out,
            "{gap}- {commits}. Changes of the ranking: {}.",
            escape(&changes),
        );
        gap = "";
    }
}

/// What both sides of each comparison show for the questions without an answer.
fn render_without_answer(out: &mut String, comparisons: &[ComparisonReport]) {
    if comparisons.iter().all(|c| c.without_answer.is_empty()) {
        return;
    }
    let _ = writeln!(
        out,
        "\nQuestions without an answer, baseline → candidate, without a test and without a gate:\n\n| Candidate | Set | Questions | Empty lists | Files shown per question | Files without a word per question |\n|---|---|---:|---:|---:|---:|"
    );
    for comparison in comparisons {
        let candidate = escape(&comparison.candidate_system_ids.join(", "));
        for set in &comparison.without_answer {
            let both = |value: fn(&WithoutAnswer) -> String| {
                let side = |side: &Option<WithoutAnswer>| {
                    side.as_ref().map_or_else(|| "—".to_owned(), value)
                };
                format!("{} → {}", side(&set.baseline), side(&set.candidate))
            };
            let _ = writeln!(
                out,
                "| {candidate} | {} | {} | {} | {} | {} |",
                escape(&set.judgment_set_id),
                both(|w| w.questions.to_string()),
                both(|w| w.empty_lists.to_string()),
                both(|w| format!("{:.6}", w.files_shown)),
                both(|w| format!("{:.6}", w.files_without_a_word)),
            );
        }
    }
}

/// What gate Q2 reads in each group of questions of one comparison.
fn render_groups(out: &mut String, comparison: &ComparisonReport) {
    if comparison.groups.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "\nGate Q2, `{}`, nDCG@10 by group of questions:\n\n| Group | Questions | Delta (points) | 95% CI | Reading |\n|---|---:|---:|---:|---|",
        escape(&comparison.candidate_system_ids.join(", ")),
    );
    for group in &comparison.groups {
        let decides = group.joined_with.as_ref().map_or_else(
            || "too few questions, and no larger group".to_owned(),
            |parent| format!("too few questions, read with {parent}"),
        );
        let reading = match group.reading {
            GroupReading::Holds => "holds".to_owned(),
            GroupReading::Fails => "fails".to_owned(),
            GroupReading::Small => decides,
            GroupReading::SmallWithClearLoss => format!("clear loss; {decides}"),
        };
        let _ = writeln!(
            out,
            "| {} | {} | {:.3} | [{:.3}, {:.3}] | {} |",
            escape(&group.group),
            group.questions,
            group.delta_points,
            group.ci95_low * 100.0,
            group.ci95_high * 100.0,
            escape(&reading),
        );
    }
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\n', '\r'], " ")
}

fn report_error(location: &str, message: impl Into<String>) -> EvalError {
    EvalError::data("REPORT_INVALID", location, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{
        DatasetBuilder, EvaluationConfiguration, LanguageSlice, QueryCategory, Split,
    };
    use crate::metrics::{MetricSelection, evaluate};
    use crate::run::{Run, RunRow, RunTarget};

    /// SPEC-0003-R43
    #[test]
    fn a_record_without_pictures_and_recognizer_says_it_has_none() {
        let old: IndexReaders = serde_json::from_str(r#"{"pdf":true,"ocr":true}"#).unwrap();
        assert!(!old.images);
        assert_eq!(old.recognizer, None);
        assert_eq!(
            serde_json::to_string(&old).unwrap(),
            r#"{"pdf":true,"ocr":true,"images":false}"#
        );
    }

    fn quality_report() -> Report {
        let dataset = DatasetBuilder::new()
            .document("d1", "d1", false)
            .document("d2", "d2", false)
            .query(
                "q1",
                "q",
                QueryCategory::Conceptual,
                LanguageSlice::Pt,
                Split::Dev,
                EvaluationConfiguration::Default,
            )
            .query(
                "q2",
                "q",
                QueryCategory::Conceptual,
                LanguageSlice::En,
                Split::Dev,
                EvaluationConfiguration::Default,
            )
            .document_judgment("q1", "d1", 1, &[], &[])
            .document_judgment("q2", "d2", 1, &[], &[])
            .build();
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: vec![
                RunRow {
                    query_id: "q1".to_owned(),
                    target: RunTarget::Document("d1".to_owned()),
                    rank: 1,
                    score: 1.0,
                },
                RunRow {
                    query_id: "q2".to_owned(),
                    target: RunTarget::Document("d2".to_owned()),
                    rank: 1,
                    score: 1.0,
                },
            ],
        };
        let selection =
            MetricSelection::from_ids(&["ndcg_10", "mrr_10", "recall_100", "success_1"]).unwrap();
        let evaluation = evaluate(&dataset, &run, &selection).unwrap();
        let quality = QualityReport::from_evaluation(&dataset, &evaluation, "none", 0);
        Report {
            schema_version: SCHEMA_VERSION,
            run_id: "run-1".to_owned(),
            kind: ReportKind::Quality,
            generated_at: "2026-11-27T12:00:00Z".to_owned(),
            report: ReportMetadata {
                work_package: "WP-1.1".to_owned(),
                spec: "SPEC-0003".to_owned(),
                area: "quality".to_owned(),
                title: "Fixture".to_owned(),
                hypothesis: "Metrics render".to_owned(),
                gate_ids: vec!["Q1".to_owned()],
            },
            tool: ToolInfo {
                name: "seeky-eval".to_owned(),
                version: "0.1.0".to_owned(),
                eval_version: "0.1.0".to_owned(),
            },
            commit: CommitInfo {
                sha: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                dirty: false,
            },
            environment: serde_json::json!({"tier": "T2"}),
            dataset: DatasetInfo::of(&dataset, "public"),
            system: SystemInfo {
                system_id: "system".to_owned(),
                config_hash: "a".repeat(64),
                models: Vec::new(),
                provider: "cpu".to_owned(),
                pipeline: None,
            },
            command: vec!["seeky-eval".to_owned()],
            quality: Some(quality),
            performance: None,
            comparisons: Vec::new(),
            gates: Vec::new(),
            decision: Decision {
                status: DecisionStatus::NotApplicable,
                text: "Evidence only".to_owned(),
            },
            artifacts: Artifacts {
                run: Some("run.trec".to_owned()),
                config_snapshot: Some("config.snapshot.json".to_owned()),
                environment: Some("environment.json".to_owned()),
                checksums: Some("checksums.sha256".to_owned()),
                ..Artifacts::default()
            },
        }
    }

    #[test]
    fn report_json_round_trip_and_schema_validation() {
        let report = quality_report();
        report.validate().unwrap();
        let text = serde_json::to_string(&report).unwrap();
        let parsed: Report = serde_json::from_str(&text).unwrap();
        parsed.validate().unwrap();
    }

    /// SPEC-0004-R32: a count of files for each question, not a metric.
    #[test]
    fn what_is_shown_for_questions_without_an_answer_is_counted() {
        let list = |files, files_without_a_word| UnansweredList {
            files,
            files_without_a_word,
        };
        assert_eq!(WithoutAnswer::of(&[]), None);
        assert_eq!(
            WithoutAnswer::of(&[list(0, 0), list(3, 0), list(0, 0), list(5, 3)]),
            Some(WithoutAnswer {
                questions: 4,
                empty_lists: 2,
                files_shown: 2.0,
                files_without_a_word: 0.75,
            })
        );
    }

    /// SPEC-0004-R32: a record of a set without such questions has no trace of
    /// them, and the summary shows one small table for a set that has them.
    #[test]
    fn the_summary_shows_the_questions_without_an_answer() {
        let mut report = quality_report();
        let plain = serde_json::to_string(&report).unwrap();
        assert!(!plain.contains("without_answer"), "{plain}");
        assert!(!render_markdown(&report).contains("without an answer"));

        report.quality.as_mut().unwrap().without_answer = some_without_answer(4, 1, 2.5, 0.25);
        let parsed: Report =
            serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();
        assert_eq!(
            parsed.quality.unwrap().without_answer,
            some_without_answer(4, 1, 2.5, 0.25)
        );
        let summary = render_markdown(&report);
        assert!(
            summary.contains(
                "Questions without an answer, which are in no average:\n\n\
                 | Questions | Empty lists | Files shown per question | \
                 Files without a word per question |\n\
                 |---:|---:|---:|---:|\n\
                 | 4 | 1 | 2.500000 | 0.250000 |\n"
            ),
            "{summary}"
        );
    }

    /// SPEC-0004-R32: a comparison shows both sides, each set on its own line,
    /// and reads nothing from them.
    #[test]
    fn a_comparison_shows_the_questions_without_an_answer_of_both_sides() {
        let mut comparison = ComparisonReport::from_comparison(&Comparison {
            baseline_system_id: "old".to_owned(),
            candidate_system_ids: vec!["new".to_owned()],
            paired_queries: 2,
            seed: "seed".to_owned(),
            metrics: BTreeMap::new(),
            groups: Vec::new(),
        });
        let plain = serde_json::to_string(&comparison).unwrap();
        let quality = |without_answer| {
            let mut quality = quality_report().quality.unwrap();
            quality.without_answer = without_answer;
            quality
        };
        let gate = serde_json::to_string(&comparison.gate_q2()).unwrap();

        comparison.show_without_answer("none", Some(&quality(None)), Some(&quality(None)));
        assert_eq!(serde_json::to_string(&comparison).unwrap(), plain);

        comparison.show_without_answer(
            "desk-v1",
            Some(&quality(some_without_answer(4, 1, 2.5, 0.25))),
            Some(&quality(some_without_answer(4, 3, 0.5, 0.0))),
        );
        comparison.show_without_answer(
            "desk-v2",
            Some(&quality(None)),
            Some(&quality(some_without_answer(2, 0, 7.0, 1.0))),
        );
        assert_eq!(serde_json::to_string(&comparison.gate_q2()).unwrap(), gate);

        let mut report = quality_report();
        report.comparisons = vec![comparison];
        let summary = render_markdown(&report);
        assert!(
            summary.contains(
                "Questions without an answer, baseline → candidate, \
                 without a test and without a gate:\n\n\
                 | Candidate | Set | Questions | Empty lists | Files shown per question | \
                 Files without a word per question |\n\
                 |---|---|---:|---:|---:|---:|\n\
                 | new | desk-v1 | 4 → 4 | 1 → 3 | 2.500000 → 0.500000 | 0.250000 → 0.000000 |\n\
                 | new | desk-v2 | — → 2 | — → 0 | — → 7.000000 | — → 1.000000 |\n"
            ),
            "{summary}"
        );
    }

    fn some_without_answer(
        questions: u64,
        empty_lists: u64,
        files_shown: f64,
        files_without_a_word: f64,
    ) -> Option<WithoutAnswer> {
        Some(WithoutAnswer {
            questions,
            empty_lists,
            files_shown,
            files_without_a_word,
        })
    }

    #[test]
    fn malformed_report_is_rejected() {
        let mut report = quality_report();
        report
            .quality
            .as_mut()
            .unwrap()
            .macro_metrics
            .remove("ndcg_10");
        assert_eq!(report.validate().unwrap_err().code(), "REPORT_INVALID");
    }

    #[test]
    fn report_json_is_deterministic() {
        let report = quality_report();
        let first = serde_json::to_string_pretty(&report).unwrap();
        let second = serde_json::to_string_pretty(&report).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn markdown_report_matches_golden() {
        let report = quality_report();
        let markdown = render_markdown(&report);
        let expected = include_str!("../tests/fixtures/report-v1/expected.md");
        assert_eq!(markdown, expected);
    }

    /// SPEC-0003-R44: the record counts its questions, by kind as well, and
    /// names the sets that its own replaces.
    #[test]
    fn the_record_counts_the_questions_of_each_kind() {
        let mut builder = DatasetBuilder::new().document("d1", "d1", false);
        for (id, kind) in [
            ("q1", QueryKind::Title),
            ("q2", QueryKind::Title),
            ("q3", QueryKind::Content),
        ] {
            builder = builder
                .query(
                    id,
                    "q",
                    QueryCategory::KnownItem,
                    LanguageSlice::Pt,
                    Split::Dev,
                    EvaluationConfiguration::Default,
                )
                .kind(kind)
                .document_judgment(id, "d1", 3, &[], &[]);
        }
        let mut dataset = builder.build();
        dataset.supersedes = vec!["desk-v2".to_owned(), "desk-v1".to_owned()];
        let run = Run {
            run_id: "r".to_owned(),
            system_id: "s".to_owned(),
            rows: Vec::new(),
        };
        let evaluation = evaluate(&dataset, &run, &MetricSelection::default()).unwrap();
        let mut report = quality_report();
        report.dataset = DatasetInfo::of(&dataset, "public");
        report.quality = Some(QualityReport::from_evaluation(
            &dataset,
            &evaluation,
            "none",
            0,
        ));
        let record = serde_json::to_value(&report).unwrap();
        assert_eq!(record["dataset"]["distinct_questions"], 3);
        assert_eq!(
            record["dataset"]["kinds"],
            serde_json::json!({"content": 1, "title": 2})
        );
        assert_eq!(
            record["dataset"]["supersedes"],
            serde_json::json!(["desk-v2", "desk-v1"])
        );
        assert_eq!(record["quality"]["per_query"][2]["kind"], "content");
        let kinds = &record["quality"]["slices"]["kind"]["groups"];
        assert_eq!(kinds["title"]["query_count"], 2);
        assert_eq!(kinds["title"]["metrics"]["mrr_10"], 0.0);
        let text = render_markdown(&report);
        assert!(text.contains(
            "- Distinct questions: 3; by kind: `title` 2, `content` 1; the set replaces \
             `desk-v2`, `desk-v1`."
        ));
        assert!(text.contains("| title | 2 | 0.000000 | 0.000000 | 0.000000 |"));

        // A set without kinds says so, and an older record can still be read.
        let mut record = serde_json::to_value(quality_report()).unwrap();
        assert_eq!(record["dataset"]["kinds"], serde_json::json!({}));
        assert!(record["quality"]["per_query"][0]["kind"].is_null());
        assert!(record["quality"]["slices"].get("kind").is_none());
        for field in ["supersedes", "distinct_questions", "kinds"] {
            record["dataset"].as_object_mut().unwrap().remove(field);
        }
        let older: Report = serde_json::from_value(record).unwrap();
        assert_eq!(older.dataset.distinct_questions, None);
        assert!(!render_markdown(&older).contains("Distinct questions"));
    }

    /// SPEC-0003-R45: the gate reads the groups with enough questions, and names
    /// the small ones with a clear loss.
    #[test]
    fn gate_q2_reads_the_large_groups_and_names_the_small_ones() {
        let group =
            |name: &str, questions, delta_points, reading, joined: Option<&str>| GroupReport {
                group: name.to_owned(),
                questions,
                delta_points,
                ci95_low: delta_points / 100.0 - 0.01,
                ci95_high: delta_points / 100.0 + 0.01,
                p_value: 0.01,
                reading,
                joined_with: joined.map(str::to_owned),
            };
        let mut comparison = ComparisonReport {
            baseline_system_id: "old".to_owned(),
            candidate_system_ids: vec!["new".to_owned()],
            paired_queries: 80,
            seed: "seed".to_owned(),
            metrics: BTreeMap::new(),
            groups: vec![
                group("all", 80, 0.5, GroupReading::Holds, None),
                group("language pt", 60, -1.5, GroupReading::Holds, None),
                group(
                    "category conceptual",
                    20,
                    -9.0,
                    GroupReading::SmallWithClearLoss,
                    Some("all"),
                ),
                group("kind title", 10, -1.0, GroupReading::Small, Some("all")),
            ],
            sets: Vec::new(),
            commits: None,
            ranking_knobs: None,
            without_answer: Vec::new(),
        };
        let gate = comparison.gate_q2();
        assert_eq!((gate.id.as_str(), gate.status), ("Q2", GateStatus::Pass));
        assert_eq!(gate.observed["worst"]["group"], "language pt");
        assert_eq!(
            gate.observed["small_with_clear_loss"],
            serde_json::json!(["category conceptual"])
        );
        let mut text = String::new();
        render_comparisons(&mut text, std::slice::from_ref(&comparison));
        assert!(text.contains("| language pt | 60 | -1.500 | [-2.500, -0.500] | holds |"));
        assert!(text.contains("| clear loss; too few questions, read with all |"));

        comparison.groups[1].reading = GroupReading::Fails;
        let gate = comparison.gate_q2();
        assert_eq!(gate.status, GateStatus::Fail);
        assert_eq!(gate.observed["fails"], serde_json::json!(["language pt"]));

        comparison.groups.drain(..2);
        assert_eq!(comparison.gate_q2().status, GateStatus::NotApplicable);
    }

    #[test]
    fn missing_measurements_are_not_invented() {
        let mut report = quality_report();
        report
            .quality
            .as_mut()
            .unwrap()
            .macro_metrics
            .insert("recall_100".to_owned(), None);
        assert!(render_markdown(&report).contains("| system |"));
        assert!(render_markdown(&report).contains("—"));
    }

    #[test]
    fn performance_payload_keeps_unavailable_values_null_with_warnings() {
        // SPEC-0003-R27: unavailable values are null with a warning, never zero.
        let performance = PerformanceReport {
            tier: "T2".to_owned(),
            qualifies_for_budget: false,
            search: Vec::new(),
            query_embedding: Some(QueryEmbeddingMetrics {
                batch: 1,
                samples: 10,
                latency_ms: LatencyMetrics {
                    p50: 1.0,
                    p95: 2.0,
                    p99: 3.0,
                    ci95: BTreeMap::new(),
                },
            }),
            indexing: None,
            time_to_searchable: None,
            interference_ratio: None,
            resources: Some(ResourceMetrics {
                idle_rss_bytes: None,
                peak_rss_bytes: None,
                page_cache_bytes: None,
                index_bytes: 2_500,
                disk_bytes_per_1k_passages: 2_500.0,
                scope: "engine_headless".to_owned(),
                sampling_interval_ms: 50,
            }),
            startup: None,
            distribution: None,
            ocr: None,
            visual: None,
            energy: None,
            warnings: vec!["resources.idle_rss_bytes unavailable".to_owned()],
        };
        let value = serde_json::to_value(&performance).unwrap();
        assert_eq!(value["query_embedding"]["batch"], 1);
        assert_eq!(value["query_embedding"]["samples"], 10);
        assert!(value["resources"]["idle_rss_bytes"].is_null());
        assert!(value["resources"]["page_cache_bytes"].is_null());
        let mut legacy = value.clone();
        legacy.as_object_mut().unwrap().remove("warnings");
        let parsed: PerformanceReport = serde_json::from_value(legacy).unwrap();
        assert!(parsed.warnings.is_empty());

        let mut report = quality_report();
        report.performance = Some(performance);
        let markdown = render_markdown(&report);
        assert!(markdown.contains("- Warning: resources.idle_rss_bytes unavailable"));
    }

    #[test]
    fn markdown_renders_per_stage_latency_breakdown() {
        // SPEC-0003-R27: the per-stage breakdown reaches summary.md, and a
        // report written before the field existed still parses.
        let mut measurement = SearchMeasurement {
            stage: "reranked".to_owned(),
            condition: "warm_idle".to_owned(),
            queries: 30,
            repetitions: 1,
            latency_ms: LatencyMetrics {
                p50: 12.0,
                p95: 20.0,
                p99: 21.0,
                ci95: BTreeMap::new(),
            },
            stage_latency_ms: Some(BTreeMap::from([
                (
                    "query_embed".to_owned(),
                    StageLatency {
                        samples: 30,
                        p50: 3.5,
                        p95: 4.25,
                    },
                ),
                (
                    "rerank".to_owned(),
                    StageLatency {
                        samples: 30,
                        p50: 6.0,
                        p95: 9.5,
                    },
                ),
            ])),
        };
        let mut report = quality_report();
        report.performance = Some(PerformanceReport {
            tier: "T2".to_owned(),
            qualifies_for_budget: false,
            search: vec![measurement.clone()],
            query_embedding: None,
            indexing: None,
            time_to_searchable: None,
            interference_ratio: None,
            resources: None,
            startup: None,
            distribution: None,
            ocr: None,
            visual: None,
            energy: None,
            warnings: Vec::new(),
        });
        let markdown = render_markdown(&report);
        assert!(markdown.contains("#### Stage latency — reranked / warm_idle"));
        assert!(markdown.contains("| query_embed | 30 | 3.500 | 4.250 |"));
        assert!(markdown.contains("| rerank | 30 | 6.000 | 9.500 |"));

        // An older report without the field keeps loading; the breakdown is then
        // absent rather than zero.
        let mut legacy = serde_json::to_value(&measurement).unwrap();
        legacy.as_object_mut().unwrap().remove("stage_latency_ms");
        let parsed: SearchMeasurement = serde_json::from_value(legacy).unwrap();
        assert!(parsed.stage_latency_ms.is_none());
        measurement.stage_latency_ms = None;
        report.performance.as_mut().unwrap().search = vec![measurement];
        assert!(!render_markdown(&report).contains("#### Stage latency"));
    }

    #[test]
    fn a_report_that_names_ended_stages_is_still_read() {
        // ADR-0118 ended the stages `length` and `diversify`. The reports of
        // before name them, and `report` and `compare` still read those.
        let stages = ["length", "diversify"].map(|stage| {
            let latency = StageLatency {
                samples: 30,
                p50: 1.0,
                p95: 2.0,
            };
            (stage.to_owned(), latency)
        });
        let mut report = quality_report();
        report.performance = Some(PerformanceReport {
            tier: "T2".to_owned(),
            qualifies_for_budget: false,
            search: vec![SearchMeasurement {
                stage: "refined".to_owned(),
                condition: "warm_idle".to_owned(),
                queries: 30,
                repetitions: 1,
                latency_ms: LatencyMetrics {
                    p50: 12.0,
                    p95: 20.0,
                    p99: 21.0,
                    ci95: BTreeMap::new(),
                },
                stage_latency_ms: Some(BTreeMap::from(stages)),
            }],
            query_embedding: None,
            indexing: None,
            time_to_searchable: None,
            interference_ratio: None,
            resources: None,
            startup: None,
            distribution: None,
            ocr: None,
            visual: None,
            energy: None,
            warnings: Vec::new(),
        });
        let written = serde_json::to_string(&report).unwrap();
        let read: Report = serde_json::from_str(&written).unwrap();
        read.validate().unwrap();
        let markdown = render_markdown(&read);
        assert!(markdown.contains("| length | 30 | 1.000 | 2.000 |"));
        assert!(markdown.contains("| diversify | 30 | 1.000 | 2.000 |"));
    }

    #[test]
    fn report_writers_write_valid_deterministic_artifacts() {
        let report = quality_report();
        let dir = tempfile::TempDir::new().unwrap();
        let json_path = dir.path().join("results.json");
        let markdown_path = dir.path().join("summary.md");
        write_report_json(&report, &json_path).unwrap();
        write_report_markdown(&report, &markdown_path).unwrap();
        let parsed: Report = serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
        parsed.validate().unwrap();
        assert_eq!(
            std::fs::read_to_string(&markdown_path).unwrap(),
            render_markdown(&report)
        );
    }

    #[test]
    fn report_reader_never_panics_on_arbitrary_bytes() {
        let mut state = 0xabcd_1234_u64;
        for index in 0..64 {
            let mut bytes = vec![0x7b];
            for _ in 0..(index * 5) {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                bytes.push((state >> 24) as u8);
            }
            assert!(serde_json::from_slice::<Report>(&bytes).is_err());
        }
    }

    #[test]
    fn private_report_omits_per_query_and_paths() {
        let mut report = quality_report();
        report.dataset.visibility = "private".to_owned();
        report.artifacts.run = None;
        report.quality.as_mut().unwrap().per_query.clear();
        report.validate().unwrap();
        report
            .quality
            .as_mut()
            .unwrap()
            .per_query
            .push(QueryMetrics {
                query_id: "private-query".to_owned(),
                category: QueryCategory::Conceptual,
                kind: None,
                language_slice: LanguageSlice::En,
                metrics: BTreeMap::new(),
            });
        assert_eq!(report.validate().unwrap_err().code(), "REPORT_INVALID");
    }
}
