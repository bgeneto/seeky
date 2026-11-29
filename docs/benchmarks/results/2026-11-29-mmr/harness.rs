//! MMR diversity and per-document limit bake-off (WP-4.9, SPEC-0010 R51-R54,
//! gate Q7).
//!
//! Offline measurement tooling, not part of the workspace build. It measures
//! the real `seeky_search::diversify` stage over one fixed candidate list per
//! `sdc-smoke` dev query:
//!
//! 1. **Fixed retrieval fixture.** Every passage of `sdc-smoke` is scored with
//!    a deterministic BM25 (k1 = 1.2, b = 0.75) over the folded tokens of the
//!    query the real analyzer produces. The harness is not the product's FTS5
//!    backend; it is a fixed input so both arms see exactly the same candidates
//!    and the only variable is the diversity stage.
//! 2. **Document groups.** Passages are grouped per document with the resident
//!    `DocumentGroup` shape (candidates by score descending with the R8
//!    tie-break, document score = best passage score), which is what the stage
//!    consumes.
//! 3. **Arms.** Diversity off, λ ∈ {0.5, 0.8, 1.0} with the `jaccard_shingles`
//!    fallback, the `none` fallback, and a one-passage-per-document arm that
//!    isolates the final limit. Document vectors are unavailable in
//!    `sdc-smoke`, so the fallback is the measured path; the vector path is
//!    covered by the stage's unit tests.
//! 4. **Metrics.** The real `seeky_eval::evaluate` with nDCG@10, MRR@10,
//!    Recall@10, Success@1, DuplicateRate@10, CollapsibleDuplicateRate@10,
//!    FamilyRecall@10, and DistinctRelevant@10 (the exploratory slice), and the
//!    real `seeky_eval::compare_many` paired bootstrap against the diversity-off
//!    arm.
//!
//! It never touches the `test` split: `load_sdc(..., Split::Dev, ...)` is the
//! only dataset call.

use seeky_core::{
    DiversityConfig, DocId, PassageId, RankingConfig, SimilarityFallback,
};
use seeky_eval::{
    EvaluationConfiguration, EvaluationResult, MetricKind, MetricSelection, MetricSpec, Run,
    RunRow, RunTarget, Split, StatsOptions, compare_many, evaluate, load_sdc, write_trec_run,
};
use seeky_search::{Candidate, DiversityInput, DocumentGroup, analyze};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

/// Result depth of every arm (Q7's nDCG@10 / distinct-relevant@10 cutoff).
const DEPTH: usize = 10;
/// Candidate depth fed to the document grouping, matching the §4.2 lexical
/// target and deep enough that MMR has a pool to diversify.
const CANDIDATES: usize = 200;
/// Passages kept per document before the diversity stage (document layer cap).
const DOCUMENT_CAP: usize = 8;

// ---------------------------------------------------------------------------
// Fixture
// ---------------------------------------------------------------------------

struct PassageRow {
    id: i64,
    document_id: String,
    text: String,
}

/// One query's fixed passage candidate list.
struct QueryFixture {
    id: String,
    text: String,
    candidates: Vec<Candidate>,
}

fn read_passages(path: &Path) -> Result<Vec<PassageRow>, Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let mut rows = Vec::new();
    for line in content.lines().filter(|line| !line.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let id = u32::try_from(rows.len()).unwrap_or(u32::MAX);
        rows.push(PassageRow {
            id: i64::from(id),
            document_id: value["document_id"]
                .as_str()
                .ok_or("passage document_id")?
                .to_string(),
            text: value["text"].as_str().ok_or("passage text")?.to_string(),
        });
    }
    Ok(rows)
}

/// Fold and split text into the v1 lexical token shape (alphanumeric runs of at
/// least two characters).
fn tokens(text: &str) -> Vec<String> {
    let mut folded = String::with_capacity(text.len());
    for character in text.chars() {
        let lowered: String = character.to_lowercase().collect();
        for character in lowered.chars() {
            let mapped = match character {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
                'ç' => 'c',
                'è' | 'é' | 'ê' | 'ë' => 'e',
                'ì' | 'í' | 'î' | 'ï' => 'i',
                'ñ' => 'n',
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
                'ù' | 'ú' | 'û' | 'ü' => 'u',
                other => other,
            };
            if mapped.is_alphanumeric() {
                folded.push(mapped);
            } else {
                folded.push(' ');
            }
        }
    }
    folded
        .split_whitespace()
        .filter(|token| token.chars().count() >= 2)
        .map(str::to_string)
        .collect()
}

/// Document frequencies and lengths for the BM25 fixture.
struct Bm25 {
    frequencies: Vec<HashMap<String, u32>>,
    lengths: Vec<usize>,
    average_length: f64,
}

impl Bm25 {
    fn new(passages: &[PassageRow]) -> Self {
        let mut frequencies = Vec::with_capacity(passages.len());
        let mut lengths = Vec::with_capacity(passages.len());
        for passage in passages {
            let tokens = tokens(&passage.text);
            lengths.push(tokens.len());
            let mut counts: HashMap<String, u32> = HashMap::new();
            for token in tokens {
                *counts.entry(token).or_default() += 1;
            }
            frequencies.push(counts);
        }
        let total: usize = lengths.iter().sum();
        let average_length = if lengths.is_empty() {
            1.0
        } else {
            total as f64 / lengths.len() as f64
        };
        Self {
            frequencies,
            lengths,
            average_length,
        }
    }

    fn document_frequency(&self, token: &str) -> usize {
        self.frequencies
            .iter()
            .filter(|counts| counts.contains_key(token))
            .count()
    }

    /// BM25 score of one passage for the analyzed query terms (k1 = 1.2,
    /// b = 0.75), in query-term order.
    fn score(&self, index: usize, query_terms: &[String], idf: &HashMap<String, f64>) -> f64 {
        const K1: f64 = 1.2;
        const B: f64 = 0.75;
        let length = self.lengths[index] as f64;
        let mut score = 0.0;
        for term in query_terms {
            let Some(tf) = self.frequencies[index].get(term).copied() else {
                continue;
            };
            let tf = f64::from(tf);
            let norm = K1 * (1.0 - B + B * (length / self.average_length));
            score += idf.get(term).copied().unwrap_or(0.0) * (tf * (K1 + 1.0)) / (tf + norm);
        }
        score
    }
}

fn fixtures(
    passages: &[PassageRow],
    queries: &[(String, String)],
) -> Result<Vec<QueryFixture>, Box<dyn Error>> {
    let bm25 = Bm25::new(passages);
    let count = bm25.frequencies.len() as f64;
    let mut fixtures = Vec::new();
    for (id, text) in queries {
        let analysis = analyze(
            text,
            &seeky_core::QueryConfig::default(),
            &seeky_search::QueryEnvironment::default(),
        );
        let mut terms = analysis.lexical_keys.clone();
        terms.dedup();
        let idf: HashMap<String, f64> = terms
            .iter()
            .map(|term| {
                let df = bm25.document_frequency(term) as f64;
                (
                    term.clone(),
                    (1.0 + (count - df + 0.5) / (df + 0.5)).ln(),
                )
            })
            .collect();
        let mut scored: Vec<(usize, f64)> = (0..passages.len())
            .filter_map(|index| {
                let score = bm25.score(index, &terms, &idf);
                (score > 0.0).then_some((index, score))
            })
            .collect();
        scored.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        scored.truncate(CANDIDATES);
        let mut candidates = Vec::with_capacity(scored.len());
        for (index, score) in scored {
            let passage = &passages[index];
            candidates.push(Candidate {
                passage: PassageId(passage.id),
                doc_id: DocId::from(passage.document_id.clone()),
                score,
                ranks: Vec::new(),
                content_hash: None,
            });
        }
        fixtures.push(QueryFixture {
            id: id.clone(),
            text: text.clone(),
            candidates,
        });
    }
    Ok(fixtures)
}

/// Leak the passage text map once so the fixture can borrow it for the whole
/// run (the process is a scratch harness; this is not a product path).
fn leak_texts(passages: &[PassageRow]) -> BTreeMap<i64, &'static str> {
    passages
        .iter()
        .map(|passage| (passage.id, Box::leak(passage.text.clone().into_boxed_str()) as &str))
        .collect()
}

/// Group candidates per document the way the document layer hands them to MMR:
/// score descending, R8 tie-break, document score = best passage score, capped.
fn groups(candidates: &[Candidate]) -> Vec<DocumentGroup> {
    let mut by_document: BTreeMap<DocId, Vec<Candidate>> = BTreeMap::new();
    for candidate in candidates {
        by_document
            .entry(candidate.doc_id.clone())
            .or_default()
            .push(candidate.clone());
    }
    let mut groups = Vec::new();
    for (doc_id, mut candidates) in by_document {
        candidates.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.passage.cmp(&right.passage))
        });
        candidates.truncate(DOCUMENT_CAP);
        let score = candidates[0].score;
        groups.push(DocumentGroup {
            doc_id,
            candidates,
            score,
            signals: seeky_core::DocumentSignals::default(),
            dropped: 0,
        });
    }
    groups.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.doc_id.cmp(&right.doc_id))
    });
    groups
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

struct System {
    id: &'static str,
    label: &'static str,
    config: DiversityConfig,
}

fn systems() -> [System; 9] {
    let base = DiversityConfig::default();
    [
        System {
            id: "mmr-off",
            label: "diversity disabled (previous order)",
            config: DiversityConfig {
                enabled: false,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l060",
            label: "λ = 0.6, jaccard shingles",
            config: DiversityConfig {
                enabled: true,
                lambda: 0.6,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l080",
            label: "λ = 0.8, jaccard shingles (initial value)",
            config: base.clone(),
        },
        System {
            id: "mmr-l080-floor0",
            label: "λ = 0.8, jaccard shingles, no relevance floor",
            config: DiversityConfig {
                enabled: true,
                min_rel_ratio: 0.0,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l090",
            label: "λ = 0.9, jaccard shingles",
            config: DiversityConfig {
                enabled: true,
                lambda: 0.9,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l100",
            label: "λ = 1.0, jaccard shingles (pure relevance)",
            config: DiversityConfig {
                enabled: true,
                lambda: 1.0,
                ..base.clone()
            },
        },
        System {
            id: "mmr-none",
            label: "λ = 0.8, none fallback",
            config: DiversityConfig {
                enabled: true,
                fallback_similarity: SimilarityFallback::NoPenalty,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l080-p1",
            label: "λ = 0.8, one passage per document",
            config: DiversityConfig {
                passages_per_document: 1,
                ..base.clone()
            },
        },
        System {
            id: "mmr-l050",
            label: "λ = 0.5, jaccard shingles",
            config: DiversityConfig {
                enabled: true,
                lambda: 0.5,
                ..base.clone()
            },
        },
    ]
}

fn run_for_system(
    system: &System,
    fixtures: &[QueryFixture],
    passages: &BTreeMap<i64, &'static str>,
    dataset: &seeky_eval::Dataset,
) -> Result<(Run, u64, u64, Vec<(String, usize)>), Box<dyn Error>> {
    let protected_documents = HashSet::new();
    let protected_passages = HashSet::new();
    let mut rows = Vec::new();
    let mut shown_passages = 0_u64;
    let mut selected_documents = 0_u64;
    let mut relevant_at_ten: Vec<(String, usize)> = Vec::new();
    for fixture in fixtures {
        let analysis = analyze(
            &fixture.text,
            &seeky_core::QueryConfig::default(),
            &seeky_search::QueryEnvironment::default(),
        );
        let aspects: Vec<String> = analysis
            .lexical_keys
            .iter()
            .cloned()
            .chain(analysis.phrases.iter().cloned())
            .collect();
        let outcome = seeky_search::diversify(
            &DiversityInput {
                documents: groups(&fixture.candidates),
                depth: DEPTH,
                vectors: None,
                texts: passages,
                aspects: &aspects,
                protected_documents: &protected_documents,
                protected_passages: &protected_passages,
            },
            &system.config,
        );
        shown_passages += outcome.passages_shown as u64;
        selected_documents += outcome.selected as u64;
        // The product's final hit list is score-first (SPEC-0010-R8); the
        // diversity stage decides *which* documents reach it.
        let mut documents = outcome.documents;
        documents.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.doc_id.cmp(&right.doc_id))
        });
        let grades: HashMap<&str, u8> = dataset
            .document_judgments(&fixture.id)
            .iter()
            .map(|judgment| (judgment.document_id.as_str(), judgment.grade))
            .collect();
        let mut relevant = 0;
        for (index, document) in documents.iter().take(DEPTH).enumerate() {
            if grades.get(document.doc_id.as_str()).copied().unwrap_or(0) > 0 {
                relevant += 1;
            }
            rows.push(RunRow {
                query_id: fixture.id.clone(),
                target: RunTarget::Document(document.doc_id.clone()),
                rank: u32::try_from(index + 1)?,
                // A finite, monotone score keeps the TREC artifact readable;
                // ranks are authoritative for the metrics.
                score: document.score,
            });
        }
        relevant_at_ten.push((fixture.id.clone(), relevant));
    }
    rows.sort_by(|left, right| {
        left.query_id
            .cmp(&right.query_id)
            .then_with(|| left.rank.cmp(&right.rank))
    });
    Ok((
        Run {
            run_id: system.id.to_string(),
            system_id: system.id.to_string(),
            rows,
        },
        shown_passages,
        selected_documents,
        relevant_at_ten,
    ))
}

/// Deterministic paired bootstrap of a per-query average difference.
///
/// 10,000 resamples of the query set with a fixed LCG seed, so the interval is
/// reproducible byte-for-byte from the same rows.
fn paired_interval(baseline: &[(String, usize)], candidate: &[(String, usize)]) -> (f64, f64, f64) {
    let deltas: Vec<f64> = baseline
        .iter()
        .zip(candidate)
        .map(|((_, base), (_, arm))| *arm as f64 - *base as f64)
        .collect();
    bootstrap_delta(&deltas)
}

/// Paired bootstrap over a delta sample: mean, 2.5th, 97.5th percentile.
fn bootstrap_delta(deltas: &[f64]) -> (f64, f64, f64) {
    if deltas.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mean = deltas.iter().sum::<f64>() / deltas.len() as f64;
    let mut state = 0x5eed_1234_9abc_def0_u64;
    let mut means = Vec::with_capacity(10_000);
    for _ in 0..10_000 {
        let mut total = 0.0;
        for _ in 0..deltas.len() {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let index = (state >> 33) as usize % deltas.len();
            total += deltas[index];
        }
        means.push(total / deltas.len() as f64);
    }
    means.sort_by(f64::total_cmp);
    let low = means[(0.025 * means.len() as f64) as usize];
    let high = means[((0.975 * means.len() as f64) as usize).min(means.len() - 1)];
    (mean, low, high)
}

/// Pair a metric over the exploratory queries, arm minus baseline.
fn exploratory_deltas(
    dataset: &seeky_eval::Dataset,
    baseline: &EvaluationResult,
    candidate: &EvaluationResult,
    metric: &str,
) -> Vec<f64> {
    dataset
        .queries()
        .iter()
        .filter(|query| query.category == seeky_eval::QueryCategory::Exploratory)
        .filter_map(|query| {
            let base = baseline
                .per_query
                .get(&query.id)?
                .get(metric)
                .copied()?;
            let arm = candidate.per_query.get(&query.id)?.get(metric).copied()?;
            Some(arm - base)
        })
        .collect()
}

fn metric_selection() -> Result<MetricSelection, Box<dyn Error>> {
    Ok(MetricSelection {
        metrics: vec![
            MetricSpec::new(MetricKind::Ndcg, 10)?,
            MetricSpec::new(MetricKind::Mrr, 10)?,
            MetricSpec::new(MetricKind::Recall, 10)?,
            MetricSpec::new(MetricKind::Success, 1)?,
            MetricSpec::new(MetricKind::DuplicateRate, 10)?,
            MetricSpec::new(MetricKind::CollapsibleDuplicateRate, 10)?,
            MetricSpec::new(MetricKind::FamilyRecall, 10)?,
            MetricSpec::new(MetricKind::DistinctRelevant, 10)?,
            MetricSpec::new(MetricKind::SubtopicRecall, 10)?,
        ],
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut repo_root = None;
    let mut output = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--repo-root" => repo_root = args.next(),
            "--output" => output = args.next(),
            other => return Err(format!("unexpected argument: {other}").into()),
        }
    }
    let repo_root = PathBuf::from(repo_root.ok_or("--repo-root is required")?);
    let output = PathBuf::from(output.ok_or("--output is required")?);
    let corpus = repo_root.join("bench/corpora/sdc/sdc-smoke");
    let judgments = repo_root.join("bench/qrels/sdc/sdc-smoke-v1");

    let dataset = load_sdc(
        &corpus,
        &judgments,
        Split::Dev,
        EvaluationConfiguration::Default,
    )?;
    // The `default` evaluation configuration excludes source-code documents
    // (they belong to the `code_enabled` query set); a run row must name a
    // document of the selected dataset, so the fixture does the same.
    let passages: Vec<PassageRow> = read_passages(&corpus.join("passages.jsonl"))?
        .into_iter()
        .filter(|passage| dataset.document(&passage.document_id).is_some())
        .collect();
    let queries: Vec<(String, String)> = dataset
        .queries()
        .iter()
        .map(|query| (query.id.clone(), query.text.clone()))
        .collect();
    let fixtures = fixtures(&passages, &queries)?;
    let text_map = leak_texts(&passages);

    let selection = metric_selection()?;
    fs::create_dir_all(output.join("raw"))?;
    let mut results: Vec<(&'static str, EvaluationResult)> = Vec::new();
    let mut systems_meta = String::new();
    let mut relevant_runs: Vec<(&'static str, Vec<(String, usize)>)> = Vec::new();
    for system in systems() {
        let (run, shown, selected, relevant) =
            run_for_system(&system, &fixtures, &text_map, &dataset)?;
        write_trec_run(&run, &output.join("raw").join(format!("{}.trec", system.id)))?;
        systems_meta.push_str(&format!(
            "{}\t{}\tshown_passages={shown}\tselected_documents={selected}\n",
            system.id, system.label
        ));
        results.push((system.id, evaluate(&dataset, &run, &selection)?));
        relevant_runs.push((system.id, relevant));
    }

    // Distinct judged-relevant documents in the top 10 (grade > 0). This is the
    // plain-language reading of Q7's "distinct relevant@10"; the SPEC-0003
    // subtopic metric (`distinct_relevant_10`) is above and is saturated on
    // this five-query exploratory slice.
    let mut relevant_table = String::from(
        "| system | relevant_documents@10 | paired delta | ci95_low | ci95_high |\n|---|---:|---:|---:|---:|\n",
    );
    let baseline_relevant = &relevant_runs[0].1;
    let baseline_mean = baseline_relevant
        .iter()
        .map(|(_, count)| *count as f64)
        .sum::<f64>()
        / baseline_relevant.len() as f64;
    for (id, counts) in &relevant_runs {
        let mean =
            counts.iter().map(|(_, count)| *count as f64).sum::<f64>() / counts.len() as f64;
        let (delta, low, high) = if *id == "mmr-off" {
            (0.0, 0.0, 0.0)
        } else {
            paired_interval(baseline_relevant, counts)
        };
        relevant_table.push_str(&format!(
            "| {id} | {mean:.4} | {delta:+.4} | {low:+.4} | {high:+.4} |\n"
        ));
    }
    relevant_table.push_str(&format!(
        "\nbaseline_relevant_documents@10={baseline_mean:.4} bootstrap=10000 seed=0x5eed12349abcdef0\n"
    ));

    let options = StatsOptions::default();
    let baseline = &results[0].1;
    let candidates: Vec<(&str, &EvaluationResult)> = results[1..]
        .iter()
        .map(|(id, result)| (*id, result))
        .collect();
    let comparisons = compare_many(baseline, &candidates, &options, "mmr-off")?;

    let mut table = String::from(
        "| system | nDCG@10 | MRR@10 | Recall@10 | Success@1 | Duplicate@10 | Collapsible@10 | FamilyRecall@10 | DistinctRelevant@10 | SubtopicRecall@10 |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    for (id, result) in &results {
        let metric = |name: &str| result.macro_metrics.get(name).copied().unwrap_or(f64::NAN);
        table.push_str(&format!(
            "| {id} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} | {:.4} |\n",
            metric("ndcg_10"),
            metric("mrr_10"),
            metric("recall_10"),
            metric("success_1"),
            metric("duplicate_rate_10"),
            metric("collapsible_duplicate_rate_10"),
            metric("family_recall_10"),
            metric("distinct_relevant_10"),
            metric("subtopic_recall_10"),
        ));
    }

    let mut paired = String::from(
        "paired bootstrap vs mmr-off (candidate minus baseline, 95% CI, Holm-adjusted p)\n\
         | system | metric | delta | ci95_low | ci95_high | p | holm_p | significance |\n|---|---|---:|---:|---:|---:|---:|---|\n",
    );
    for comparison in &comparisons {
        for metric in [
            "ndcg_10",
            "mrr_10",
            "distinct_relevant_10",
            "subtopic_recall_10",
            "duplicate_rate_10",
            "collapsible_duplicate_rate_10",
            "family_recall_10",
        ] {
            if let Some(statistic) = comparison.metrics.get(metric) {
                paired.push_str(&format!(
                    "| {} | {metric} | {:+.6} | {:+.6} | {:+.6} | {:.6} | {} | {:?} |\n",
                    comparison.candidate_system_ids.join(","),
                    statistic.delta,
                    statistic.ci95_low,
                    statistic.ci95_high,
                    statistic.p_value,
                    statistic
                        .holm_p
                        .map_or_else(|| "-".to_string(), |value| format!("{value:.6}")),
                    statistic.significance,
                ));
            }
        }
    }

    // Q7's gate slice: the five exploratory dev queries, paired and bootstrapped.
    let mut exploratory = String::from(
        "exploratory slice (5 dev queries): arm minus mmr-off, 95% bootstrap CI\n\
         | system | metric | baseline | arm | delta | ci95_low | ci95_high |\n|---|---|---:|---:|---:|---:|---:|\n",
    );
    let baseline_result = &results[0].1;
    for (id, result) in &results[1..] {
        for metric in ["ndcg_10", "mrr_10", "distinct_relevant_10"] {
            let deltas = exploratory_deltas(&dataset, baseline_result, result, metric);
            if deltas.is_empty() {
                continue;
            }
            let exploratory_queries: Vec<_> = dataset
                .queries()
                .iter()
                .filter(|query| query.category == seeky_eval::QueryCategory::Exploratory)
                .collect();
            let baseline_mean = exploratory_queries
                .iter()
                .filter_map(|query| {
                    baseline_result
                        .per_query
                        .get(&query.id)
                        .and_then(|metrics| metrics.get(metric).copied())
                })
                .sum::<f64>()
                / deltas.len() as f64;
            let arm_mean = exploratory_queries
                .iter()
                .filter_map(|query| {
                    result
                        .per_query
                        .get(&query.id)
                        .and_then(|metrics| metrics.get(metric).copied())
                })
                .sum::<f64>()
                / deltas.len() as f64;
            let (delta, low, high) = bootstrap_delta(&deltas);
            exploratory.push_str(&format!(
                "| {id} | {metric} | {baseline_mean:.4} | {arm_mean:.4} | {delta:+.4} | {low:+.4} | {high:+.4} |\n"
            ));
        }
    }

    // Per-category nDCG@10 of every arm: descriptive, never a gate claim (Q2 is
    // reported by WP-4.12).
    let mut categories = String::from(
        "per-category nDCG@10 (descriptive, Q2 guard for WP-4.12)\n| system | category | ndcg_10 |\n|---|---|---:|\n",
    );
    for (id, result) in &results {
        for (category, metrics) in &result.category_metrics {
            if let Some(value) = metrics.get("ndcg_10") {
                categories.push_str(&format!("| {id} | {category} | {value:.4} |\n"));
            }
        }
    }

    let mut setup = String::new();
    setup.push_str(&format!("corpus={}\n", dataset.id));
    setup.push_str(&format!("corpus_hash={}\n", dataset.corpus_hash));
    setup.push_str(&format!("judgment_set={}\n", dataset.judgment_set_id));
    setup.push_str(&format!("judgment_hash={}\n", dataset.judgment_set_hash));
    setup.push_str("split=dev\n");
    setup.push_str(&format!("queries={}\n", dataset.queries().len()));
    let documents: BTreeSet<&str> = passages
        .iter()
        .map(|passage| passage.document_id.as_str())
        .collect();
    setup.push_str(&format!("documents={}\n", documents.len()));
    setup.push_str(&format!("passages={}\n", passages.len()));
    setup.push_str(&format!(
        "retriever=fixture BM25 k1=1.2 b=0.75, candidates={CANDIDATES}, document_cap={DOCUMENT_CAP}, depth={DEPTH}\n"
    ));
    setup.push_str("vectors=none (sdc-smoke has no embeddings; fallback similarity measured)\n");
    setup.push_str(&format!(
        "ranking_config_default_hash={}\n",
        RankingConfig::default().config_hash()
    ));
    setup.push_str("systems\n");
    setup.push_str(&systems_meta);

    fs::write(output.join("raw").join("metrics.txt"), &table)?;
    fs::write(output.join("raw").join("relevant.txt"), &relevant_table)?;
    fs::write(output.join("raw").join("paired.txt"), &paired)?;
    fs::write(output.join("raw").join("exploratory.txt"), &exploratory)?;
    fs::write(output.join("raw").join("categories.txt"), &categories)?;
    fs::write(output.join("raw").join("setup.txt"), &setup)?;
    print!("{table}\n{paired}\n{setup}");
    Ok(())
}
