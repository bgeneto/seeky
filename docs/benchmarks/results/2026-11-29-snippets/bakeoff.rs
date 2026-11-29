//! Snippet-scorer bake-off harness (WP-4.10, SPEC-0011 §6.2, R28).
//!
//! Offline measurement tooling, not part of the workspace build. It computes the
//! two snippet metrics SPEC-0011 §6.2 defines — evidence-hit rate and span F1 —
//! for the deployed heuristic snippet engine and a model-free ablation, on the
//! frozen `sdc-smoke` dev split, plus the latency of one snippet pass at depth
//! 50.
//!
//! No snippet model is provisioned in this tree (SPEC-0005/SPEC-0013 own
//! provisioning and ADR-0022 forbids committing weights), so the bi-encoder and
//! cross-encoder challengers are **not evaluable here**: they are implemented
//! behind `SnippetScorer` and measured by this harness the day a model exists.
//! What this run does establish:
//!
//! 1. the absolute quality of the heuristic on evidence spans (the gate's
//!    heuristic row), and that the metric implementation discriminates (the
//!    uniform-scorer ablation must lose);
//! 2. the cost of the snippet pass, as a fraction of S3.
//!
//! It never touches the `test` split: `load_sdc(..., Split::Dev, ...)` is the
//! only dataset call.
//!
//! Inputs (repository-relative, hashed into `raw/inputs.sha256` by `run.ps1`):
//! - `bench/corpora/sdc/sdc-smoke/` (corpus + passages)
//! - `bench/qrels/sdc/sdc-smoke-v1/` (dev queries and qrels with evidence spans)
//! - `docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec` (the
//!   returned document set; the corpus has no passage-level run)

use seeky_core::{
    CancelToken, InferError, Locator, PassageSpan, SnippetConfig, SnippetEngineKind, SnippetOptions,
    SnippetRequest, SnippetScorer, SnippetScorerId,
};
use seeky_eval::{
    Dataset, EvaluationConfiguration, Run, Split, load_sdc, read_trec_run,
};
use seeky_search::{ExtractOptions, HeuristicScorer, SnippetPassClock, extract};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Depth of the returned set and of the timed snippet pass (ADR-0027 depth 50).
const DEPTH: u32 = 50;
/// Latency repeats of one snippet pass over a 50-result fixture.
const LATENCY_REPEATS: usize = 200;
/// Bootstrap and randomization resamples (§6.2, methodology §6).
const RESAMPLES: usize = 10_000;
/// Pre-registered minimum effect, fixed before the run (see report.md §1).
const MIN_EFFECT: f64 = 0.02;
/// S3 budget of the Refined emission, milliseconds (ADR-0027).
const S3_MS: f64 = 400.0;

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// One gold evidence span, in document bytes.
type Span = (u64, u64);

struct Pair {
    query_id: String,
    query: String,
    slice: String,
    category: String,
    document_id: String,
    passage_id: String,
    document_text: String,
    passage_start_char: u32,
    passage_end_char: u32,
    gold: Vec<Span>,
    /// Whether the document is in the returned set at depth 50.
    returned: bool,
}

#[derive(serde::Deserialize)]
struct QrelRow {
    query_id: String,
    document_id: String,
    passage_id: String,
    grade: u8,
    #[serde(default)]
    evidence_spans: Vec<QrelSpan>,
}

#[derive(serde::Deserialize, Clone, Copy)]
struct QrelSpan {
    start_utf8: u64,
    end_utf8: u64,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut repo_root = PathBuf::from(".");
    let mut output = PathBuf::from(".");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--repo-root" => repo_root = PathBuf::from(args.next().ok_or("missing value")?),
            "--output" => output = PathBuf::from(args.next().ok_or("missing value")?),
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    fs::create_dir_all(output.join("raw"))?;

    let corpus = repo_root.join("bench/corpora/sdc/sdc-smoke");
    let judgments = repo_root.join("bench/qrels/sdc/sdc-smoke-v1");
    let lexical_run = repo_root.join("docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec");

    let dataset = load_sdc(&corpus, &judgments, Split::Dev, EvaluationConfiguration::Default)?;
    let run = read_trec_run(&lexical_run, &dataset)?;
    let qrels = read_qrels(&judgments.join("qrels.dev.passages.jsonl"))?;
    let returned = returned_documents(&run, DEPTH);

    let pairs = build_pairs(&dataset, &qrels, &returned)?;
    let pairs_with_gold = pairs.iter().filter(|pair| !pair.gold.is_empty()).count();
    let returned_pairs = pairs.iter().filter(|pair| pair.returned).count();

    // Systems. `heuristic` is the deployed default; `uniform` is a model-free
    // ablation that scores every sentence equally (the pre-window baseline), so
    // the metrics are shown to discriminate rather than to agree by accident.
    let uniform = UniformScorer;
    let systems: Vec<(&str, System)> = vec![
        (
            "heuristic",
            System {
                engine: SnippetEngineKind::Heuristic,
                scorer: None,
            },
        ),
        (
            "uniform",
            System {
                engine: SnippetEngineKind::BiEncoder,
                scorer: Some(&uniform),
            },
        ),
    ];

    let mut per_system: BTreeMap<String, Vec<PairScore>> = BTreeMap::new();
    let mut windows: BTreeMap<String, (u32, u32, u32)> = BTreeMap::new();
    for (name, system) in &systems {
        let scores = evaluate_system(&pairs, system)?;
        windows.insert(name.to_string(), window_stats(&scores));
        per_system.insert((*name).to_string(), scores);
    }

    write_pairs(&output, &pairs, &per_system)?;
    write_metrics(&output, &pairs, &per_system, &windows)?;
    write_paired(&output, &pairs, &per_system)?;
    write_latency(&output, &pairs)?;
    write_window_fixture(&output, &systems)?;
    write_setup(
        &output,
        &dataset,
        &pairs,
        pairs_with_gold,
        returned_pairs,
        &windows,
    )?;
    println!(
        "snippet bake-off: {} pairs ({} with gold spans, {} returned at depth {})",
        pairs.len(),
        pairs_with_gold,
        returned_pairs,
        DEPTH
    );
    Ok(())
}

fn read_qrels(path: &Path) -> Result<Vec<QrelRow>, Box<dyn Error>> {
    let content = fs::read_to_string(path)?;
    let mut rows = Vec::new();
    for line in content.lines() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(serde_json::from_str::<QrelRow>(line)?);
    }
    Ok(rows)
}

/// Query → returned document IDs inside the depth.
fn returned_documents(run: &Run, depth: u32) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in &run.rows {
        if row.rank <= depth {
            out.entry(row.query_id.clone())
                .or_default()
                .insert(row.target.id().to_string());
        }
    }
    out
}

fn build_pairs(
    dataset: &Dataset,
    qrels: &[QrelRow],
    returned: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Vec<Pair>, Box<dyn Error>> {
    // Passage qrels: gold spans in document bytes, keyed by (query, document).
    let mut gold: BTreeMap<(String, String), Vec<Span>> = BTreeMap::new();
    let mut graded: BTreeMap<(String, String), u8> = BTreeMap::new();
    for row in qrels {
        if row.evidence_spans.is_empty() {
            continue;
        }
        let Some(passage) = dataset.passage(&row.passage_id) else {
            continue;
        };
        if passage.document_id != row.document_id {
            continue;
        }
        let key = (row.query_id.clone(), row.document_id.clone());
        for span in &row.evidence_spans {
            gold.entry(key.clone()).or_default().push((
                passage.start_utf8 + span.start_utf8,
                passage.start_utf8 + span.end_utf8,
            ));
        }
        graded.insert(key.clone(), row.grade);
    }

    let mut pairs = Vec::new();
    for query in dataset.queries() {
        let is_returned = returned.get(&query.id);
        for judgment in dataset.document_judgments(&query.id) {
            if judgment.grade < 2 {
                continue;
            }
            let key = (query.id.clone(), judgment.document_id.clone());
            let Some(spans) = gold.get(&key) else {
                continue;
            };
            if graded.get(&key).is_some_and(|grade| *grade == 0) {
                continue;
            }
            let Some(document) = dataset.document(&judgment.document_id) else {
                continue;
            };
            // §6.2 wants the highest-ranked returned passage of the document;
            // this corpus has no passage-level run, so the harness uses the
            // document's judged evidence passage with the best query-term
            // coverage, identical for every system.
            let Some(passage) = best_passage(dataset, &judgment.document_id, &query.text) else {
                continue;
            };
            let (start_char, end_char) = char_span(&document.text, passage.start_utf8, passage.end_utf8);
            pairs.push(Pair {
                query_id: query.id.clone(),
                query: query.text.clone(),
                slice: query.language_slice.as_str().to_string(),
                category: format!("{:?}", query.category),
                document_id: judgment.document_id.clone(),
                passage_id: passage.id.clone(),
                document_text: document.text.clone(),
                passage_start_char: start_char,
                passage_end_char: end_char,
                gold: merge(spans),
                returned: is_returned.is_some_and(|docs| docs.contains(&judgment.document_id)),
            });
        }
    }
    Ok(pairs)
}

fn best_passage<'a>(
    dataset: &'a Dataset,
    document_id: &str,
    query: &str,
) -> Option<&'a seeky_eval::Passage> {
    let terms: Vec<String> = query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect();
    let mut best: Option<(&seeky_eval::Passage, usize)> = None;
    for passage in dataset.passages_for_document(document_id) {
        let folded = passage.text.to_lowercase();
        let covered = terms.iter().filter(|term| folded.contains(*term)).count();
        if best.is_none_or(|(_, score)| covered > score) {
            best = Some((passage, covered));
        }
    }
    best.map(|(passage, _)| passage)
}

fn char_span(text: &str, start_utf8: u64, end_utf8: u64) -> (u32, u32) {
    let start = text
        .char_indices()
        .take_while(|(byte, _)| (*byte as u64) < start_utf8)
        .count();
    let end = text
        .char_indices()
        .take_while(|(byte, _)| (*byte as u64) < end_utf8)
        .count();
    (
        u32::try_from(start).unwrap_or(u32::MAX),
        u32::try_from(end).unwrap_or(u32::MAX),
    )
}

fn merge(spans: &[Span]) -> Vec<Span> {
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut merged: Vec<Span> = Vec::new();
    for (start, end) in sorted {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
            continue;
        }
        merged.push((start, end));
    }
    merged
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

struct System<'a> {
    engine: SnippetEngineKind,
    scorer: Option<&'a dyn SnippetScorer>,
}

impl System<'_> {
    fn config(&self) -> SnippetConfig {
        SnippetConfig {
            engine: self.engine,
            max_results: 1000,
            ..SnippetConfig::default()
        }
    }
}

/// Scores every sentence equally, so the window falls back to the leading
/// sentence. It is a `SnippetScorer` with a fixed outcome and no model.
struct UniformScorer;

impl SnippetScorer for UniformScorer {
    fn id(&self) -> &SnippetScorerId {
        static ID: std::sync::OnceLock<SnippetScorerId> = std::sync::OnceLock::new();
        ID.get_or_init(|| SnippetScorerId::Model(Box::new(seeky_core::ActiveModelDescriptor {
            role: seeky_core::ModelRole::Snippet,
            id: "bakeoff-uniform".to_string(),
            revision: "0".to_string(),
            component: "none".to_string(),
            modality: seeky_core::Modality::Text,
            variant_id: "none".to_string(),
            precision: seeky_core::Precision::Fp32,
            provider: seeky_core::ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: None,
            tokenizer_revision: None,
            preprocessing: "none".to_string(),
            sha256: "0".repeat(64),
        })))
    }

    fn score_sentences(
        &self,
        _query: &str,
        sentences: &[&str],
        _options: SnippetOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        Ok(vec![0.5; sentences.len()])
    }
}

#[derive(Clone, Copy, Debug)]
struct PairScore {
    hit: f64,
    precision: f64,
    recall: f64,
    f1: f64,
    overlap: f64,
    snippet_len: f64,
    gold_len: f64,
    window: u32,
    returned: bool,
}

fn evaluate_system(pairs: &[Pair], system: &System<'_>) -> Result<Vec<PairScore>, Box<dyn Error>> {
    let config = system.config();
    let clock = SnippetPassClock::default();
    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        if !pair.returned {
            out.push(PairScore {
                hit: 0.0,
                precision: 0.0,
                recall: 0.0,
                f1: 0.0,
                overlap: 0.0,
                snippet_len: 0.0,
                gold_len: span_len(&pair.gold) as f64,
                window: 0,
                returned: false,
            });
            continue;
        }
        let passage = PassageSpan {
            start_char: pair.passage_start_char,
            end_char: pair.passage_end_char,
            locator: Locator::Line { line: 1 },
        };
        let outcome = extract(
            &SnippetRequest {
                query: &pair.query,
                lexical_keys: &keys(&pair.query),
                document_text: &pair.document_text,
                passage: &passage,
                passage_rank: 0,
            },
            &ExtractOptions {
                config: &config,
                scorer: system.scorer,
                clock: &clock,
                headroom_ms: None,
                cancel: None,
            },
        )?;
        let snippet = outcome.snippet;
        let range = (u64::from(snippet.start_utf8), u64::from(snippet.end_utf8));
        let snippet_len = (range.1 - range.0) as f64;
        let gold_len = span_len(&pair.gold) as f64;
        let overlap = intersection(range, &pair.gold) as f64;
        let precision = overlap / snippet_len.max(1.0);
        let recall = overlap / gold_len.max(1.0);
        let f1 = if precision + recall == 0.0 {
            0.0
        } else {
            2.0 * precision * recall / (precision + recall)
        };
        out.push(PairScore {
            hit: f64::from(u8::from(overlap >= 1.0)),
            precision,
            recall,
            f1,
            overlap,
            snippet_len,
            gold_len,
            window: u32::try_from(snippet.text.chars().count()).unwrap_or(u32::MAX),
            returned: true,
        });
    }
    Ok(out)
}

fn span_len(spans: &[Span]) -> u64 {
    spans.iter().map(|(start, end)| end - start).sum()
}

fn intersection(range: Span, gold: &[Span]) -> u64 {
    gold.iter()
        .map(|(start, end)| range.1.min(*end).saturating_sub(range.0.max(*start)))
        .sum()
}

fn keys(query: &str) -> Vec<String> {
    let mut keys: Vec<String> = query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect();
    keys.dedup();
    keys
}

// ---------------------------------------------------------------------------
// Aggregation, statistics, and output
// ---------------------------------------------------------------------------

fn micro(scores: &[PairScore]) -> (f64, f64, f64) {
    let n = scores.len() as f64;
    let hits: f64 = scores.iter().map(|score| score.hit).sum();
    let overlap: f64 = scores.iter().map(|score| score.overlap).sum();
    let snippet: f64 = scores.iter().map(|score| score.snippet_len).sum();
    let gold: f64 = scores.iter().map(|score| score.gold_len).sum();
    let precision = overlap / snippet.max(1.0);
    let recall = overlap / gold.max(1.0);
    let f1 = if precision + recall == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    };
    (hits / n.max(1.0), f1, overlap / snippet.max(1.0))
}

fn macro_scores(pairs: &[Pair], scores: &[PairScore]) -> (f64, f64) {
    let mut by_query: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, pair) in pairs.iter().enumerate() {
        by_query.entry(pair.query_id.as_str()).or_default().push(index);
    }
    let mut hits = 0.0_f64;
    let mut f1 = 0.0_f64;
    let mut count = 0.0_f64;
    for indices in by_query.values() {
        let subset: Vec<PairScore> = indices.iter().map(|index| scores[*index]).collect();
        let (hit, score, _) = micro(&subset);
        hits += hit;
        f1 += score;
        count += 1.0;
    }
    (hits / count.max(1.0), f1 / count.max(1.0))
}

fn window_stats(scores: &[PairScore]) -> (u32, u32, u32) {
    let windows: Vec<u32> = scores.iter().filter(|score| score.window > 0).map(|score| score.window).collect();
    if windows.is_empty() {
        return (0, 0, 0);
    }
    let min = *windows.iter().min().unwrap_or(&0);
    let max = *windows.iter().max().unwrap_or(&0);
    let mean = windows.iter().sum::<u32>() / u32::try_from(windows.len()).unwrap_or(1);
    (min, mean, max)
}

fn write_metrics(
    output: &Path,
    pairs: &[Pair],
    per_system: &BTreeMap<String, Vec<PairScore>>,
    windows: &BTreeMap<String, (u32, u32, u32)>,
) -> Result<(), Box<dyn Error>> {
    let mut out = String::new();
    out.push_str("system\tpairs\thit_micro\thit_macro\tf1_micro\tf1_macro\tprecision_micro\trecall_micro\tmisses\twindow_min\twindow_mean\twindow_max\n");
    for (name, scores) in per_system {
        let (hit_micro, f1_micro, precision) = micro(scores);
        let (hit_macro, f1_macro) = macro_scores(pairs, scores);
        let misses = scores.iter().filter(|score| score.hit == 0.0).count();
        let overlap: f64 = scores.iter().map(|score| score.overlap).sum();
        let gold: f64 = scores.iter().map(|score| score.gold_len).sum();
        let (min, mean, max) = windows.get(name).copied().unwrap_or((0, 0, 0));
        out.push_str(&format!(
            "{name}\t{}\t{hit_micro:.6}\t{hit_macro:.6}\t{f1_micro:.6}\t{f1_macro:.6}\t{precision:.6}\t{:.6}\t{misses}\t{min}\t{mean}\t{max}\n",
            scores.len(),
            overlap / gold.max(1.0),
        ));
    }

    // Per language slice and per query category, for the heuristic and the
    // ablation side by side.
    for (name, scores) in per_system {
        for dimension in ["slice", "category"] {
            let mut buckets: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (index, pair) in pairs.iter().enumerate() {
                let key = if dimension == "slice" {
                    pair.slice.clone()
                } else {
                    pair.category.clone()
                };
                buckets.entry(key).or_default().push(index);
            }
            for (bucket, indices) in buckets {
                let subset: Vec<PairScore> = indices.iter().map(|index| scores[*index]).collect();
                let (hit, f1, _) = micro(&subset);
                out.push_str(&format!(
                    "breakdown\t{name}\t{dimension}\t{bucket}\t{}\t{hit:.6}\t{f1:.6}\n",
                    subset.len()
                ));
            }
        }
    }
    fs::write(output.join("raw/metrics.txt"), out)?;
    Ok(())
}

fn write_pairs(
    output: &Path,
    pairs: &[Pair],
    per_system: &BTreeMap<String, Vec<PairScore>>,
) -> Result<(), Box<dyn Error>> {
    let mut out = String::from("system\tquery\tdocument\tpassage\treturned\thit\tf1\toverlap\tsnippet_len\tgold_len\twindow\n");
    for (name, scores) in per_system {
        for (pair, score) in pairs.iter().zip(scores) {
            out.push_str(&format!(
                "{name}\t{}\t{}\t{}\t{}\t{}\t{:.6}\t{:.0}\t{:.0}\t{:.0}\t{}\n",
                pair.query_id,
                pair.document_id,
                pair.passage_id,
                u8::from(pair.returned),
                score.hit,
                score.f1,
                score.overlap,
                score.snippet_len,
                score.gold_len,
                score.window
            ));
        }
    }
    fs::write(output.join("raw/pairs.tsv"), out)?;
    Ok(())
}

fn write_paired(
    output: &Path,
    pairs: &[Pair],
    per_system: &BTreeMap<String, Vec<PairScore>>,
) -> Result<(), Box<dyn Error>> {
    let Some(treatment) = per_system.get("heuristic") else {
        return Ok(());
    };
    let Some(baseline) = per_system.get("uniform") else {
        return Ok(());
    };
    let mut rng = Rng::new(0x5EED_5EED);
    let mut out = String::from("metric\tdelta\tdelta_bootstrap_ci_low\tdelta_bootstrap_ci_high\trandomization_p\n");
    let metrics: [(&str, fn(&PairScore) -> f64); 2] = [
        ("hit_micro", |score| score.hit),
        ("f1_micro", |score| score.f1),
    ];
    for (label, metric_fn) in metrics {
        let deltas: Vec<f64> = treatment
            .iter()
            .zip(baseline)
            .map(|(a, b)| metric_fn(a) - metric_fn(b))
            .collect();
        let observed = deltas.iter().sum::<f64>() / deltas.len().max(1) as f64;
        let mut means = Vec::with_capacity(RESAMPLES);
        for _ in 0..RESAMPLES {
            let mut sum = 0.0;
            for _ in 0..deltas.len() {
                sum += deltas[(rng.next() % deltas.len() as u64) as usize];
            }
            means.push(sum / deltas.len() as f64);
        }
        means.sort_by(f64::total_cmp);
        let low = means[RESAMPLES * 25 / 1000];
        let high = means[RESAMPLES * 975 / 1000];
        let mut extreme = 0_usize;
        for _ in 0..RESAMPLES {
            let mut sum = 0.0;
            for delta in &deltas {
                sum += if rng.next() % 2 == 0 { *delta } else { -*delta };
            }
            if (sum / deltas.len() as f64).abs() >= observed.abs() {
                extreme += 1;
            }
        }
        let p = extreme as f64 / RESAMPLES as f64;
        out.push_str(&format!(
            "{label}\t{observed:.6}\t{low:.6}\t{high:.6}\t{p:.6}\n"
        ));
        out.push_str(&format!(
            "# {label}: preregistered minimum effect {MIN_EFFECT:.3}, verdict {}\n",
            if observed >= MIN_EFFECT && low > 0.0 {
                "pass"
            } else {
                "tie/fail"
            }
        ));
    }
    // Miss accounting for the heuristic.
    let misses = treatment.iter().filter(|score| score.hit == 0.0).count();
    let unreturned = pairs.iter().filter(|pair| !pair.returned).count();
    out.push_str(&format!(
        "# heuristic misses {misses} of {}; not returned at depth {DEPTH}: {unreturned}\n",
        treatment.len()
    ));
    fs::write(output.join("raw/paired.txt"), out)?;
    Ok(())
}

fn write_latency(output: &Path, pairs: &[Pair]) -> Result<(), Box<dyn Error>> {
    // One pass over 50 fixed results, repeated; the fixture is the first 50
    // pairs' passages (synthetic-free: real corpus text).
    let config = SnippetConfig {
        max_results: 1000,
        ..SnippetConfig::default()
    };
    let clock = SnippetPassClock::default();
    let mut items: Vec<(String, String, u32, u32, String)> = Vec::new();
    for pair in pairs.iter().take(DEPTH as usize) {
        items.push((
            pair.document_text.clone(),
            pair.query.clone(),
            pair.passage_start_char,
            pair.passage_end_char,
            pair.passage_id.clone(),
        ));
    }
    while items.len() < DEPTH as usize {
        let pair = &pairs[items.len() % pairs.len()];
        items.push((
            pair.document_text.clone(),
            pair.query.clone(),
            pair.passage_start_char,
            pair.passage_end_char,
            pair.passage_id.clone(),
        ));
    }
    let mut samples = Vec::with_capacity(LATENCY_REPEATS);
    for _ in 0..LATENCY_REPEATS {
        let started = Instant::now();
        for (text, query, start, end, _) in &items {
            let passage = PassageSpan {
                start_char: *start,
                end_char: *end,
                locator: Locator::Line { line: 1 },
            };
            let _ = extract(
                &SnippetRequest {
                    query,
                    lexical_keys: &keys(query),
                    document_text: text,
                    passage: &passage,
                    passage_rank: 0,
                },
                &ExtractOptions {
                    config: &config,
                    scorer: Some(&HeuristicScorer::new()),
                    clock: &clock,
                    headroom_ms: None,
                    cancel: None,
                },
            );
        }
        samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    samples.sort_by(f64::total_cmp);
    let p50 = samples[samples.len() / 2];
    let p95 = samples[samples.len() * 95 / 100];
    let mut sample_out = String::from("pass_ms\n");
    for sample in &samples {
        sample_out.push_str(&format!("{sample:.6}\n"));
    }
    fs::write(output.join("raw/latency-samples.txt"), sample_out)?;
    fs::write(
        output.join("raw/latency.txt"),
        format!(
            "results\t{DEPTH}\nrepeats\t{LATENCY_REPEATS}\np50_ms\t{p50:.6}\np95_ms\t{p95:.6}\ns3_ms\t{S3_MS:.1}\np95_pct_of_s3\t{:.4}\n",
            p95 / S3_MS * 100.0
        ),
    )?;
    Ok(())
}

fn write_setup(
    output: &Path,
    dataset: &Dataset,
    pairs: &[Pair],
    with_gold: usize,
    returned: usize,
    windows: &BTreeMap<String, (u32, u32, u32)>,
) -> Result<(), Box<dyn Error>> {
    let config = SnippetConfig::default();
    let mut out = String::new();
    out.push_str(&format!("corpus_id\t{}\n", dataset.id));
    out.push_str(&format!("corpus_hash\t{}\n", dataset.corpus_hash));
    out.push_str(&format!("judgment_set_id\t{}\n", dataset.judgment_set_id));
    out.push_str(&format!("judgment_set_hash\t{}\n", dataset.judgment_set_hash));
    out.push_str(&format!("split\tdev\n"));
    out.push_str(&format!("queries\t{}\n", dataset.queries().len()));
    out.push_str(&format!("pairs\t{}\n", pairs.len()));
    out.push_str(&format!("pairs_with_gold\t{with_gold}\n"));
    out.push_str(&format!("pairs_returned_at_depth\t{returned}\n"));
    out.push_str(&format!("depth\t{DEPTH}\n"));
    out.push_str(&format!(
        "snippet_config\tengine={:?} window={}..{} max_sentences={} max_results={} cap={} highlight_folded={} budget_ms={}\n",
        config.engine,
        config.window_min_chars,
        config.window_max_chars,
        config.max_sentences_examined,
        config.max_results,
        config.max_results_cap,
        config.highlight_folded,
        config.scorer_time_budget_ms
    ));
    out.push_str("heuristic_version\t1\n");
    out.push_str("model_scorers\tnot evaluable: no snippet model is provisioned in this tree\n");
    for (name, (min, mean, max)) in windows {
        out.push_str(&format!("window_{name}\t{min}/{mean}/{max}\n"));
    }
    fs::write(output.join("raw/setup.txt"), out)?;
    Ok(())
}

/// A synthetic long-passage fixture: window selection only matters when a
/// passage is longer than `window_max_chars`.
///
/// The corpus fixture above cannot discriminate (every judged passage fits in
/// one window), so this fixture builds long passages with a known evidence
/// sentence and reports the same two metrics. It is a measurement of the
/// window/scorer machinery, not a claim about corpus quality.
fn window_fixture() -> Vec<Pair> {
    let filler = "O relatório descreve processos internos sem relação com o pedido apresentado. ";
    let mut pairs = Vec::new();
    for (index, (query, evidence)) in [
        (
            "orçamento aprovado conselho",
            "O orçamento anual foi aprovado pelo conselho depois da revisão final.",
        ),
        (
            "renovação contrato engenharia",
            "A renovação do contrato de engenharia foi assinada na semana anterior.",
        ),
        (
            "prazo entrega módulos",
            "O prazo de entrega dos módulos ficou dentro do calendário planeado.",
        ),
        (
            "índice consultas rápidas",
            "O índice de consultas rápidas reduziu a latência média do sistema.",
        ),
        (
            "equipa formação segurança",
            "A equipa concluiu a formação de segurança antes do lançamento.",
        ),
        (
            "cliente suporte resposta",
            "O cliente avaliou a resposta do suporte como satisfatória e rápida.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        // Evidence sentence deep in a ~1,200-character passage: a leading window
        // cannot reach it, so the choice of sentence is observable.
        let text = format!(
            "{filler}{filler}{filler}{filler}{filler}{filler}{filler}{filler}{evidence} {filler}{filler}{filler}{filler}{filler}{filler}{filler}{filler}"
        );
        let start = text.find(evidence).expect("evidence is present") as u64;
        let end = start + evidence.len() as u64;
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        pairs.push(Pair {
            query_id: format!("fixture-{index:02}"),
            query: query.to_string(),
            slice: "window-fixture".to_string(),
            category: "SyntheticWindow".to_string(),
            document_id: format!("fixture-doc-{index:02}"),
            passage_id: format!("fixture-doc-{index:02}:p:b-0001"),
            document_text: text,
            passage_start_char: 0,
            passage_end_char: chars,
            gold: vec![(start, end)],
            returned: true,
        });
    }
    pairs
}

fn write_window_fixture(
    output: &Path,
    systems: &[(&str, System<'_>)],
) -> Result<(), Box<dyn Error>> {
    let pairs = window_fixture();
    let mut out = String::from("system\tpairs\thit_micro\tf1_micro\tprecision_micro\trecall_micro\twindow_mean\n");
    for (name, system) in systems {
        let scores = evaluate_system(&pairs, system)?;
        let (hit, f1, precision) = micro(&scores);
        let overlap: f64 = scores.iter().map(|score| score.overlap).sum();
        let gold: f64 = scores.iter().map(|score| score.gold_len).sum();
        let windows: Vec<u32> = scores.iter().map(|score| score.window).collect();
        let mean = windows.iter().sum::<u32>() / u32::try_from(windows.len().max(1)).unwrap_or(1);
        out.push_str(&format!(
            "{name}\t{}\t{hit:.6}\t{f1:.6}\t{precision:.6}\t{:.6}\t{mean}\n",
            scores.len(),
            overlap / gold.max(1.0)
        ));
    }
    fs::write(output.join("raw/window-fixture.txt"), out)?;
    Ok(())
}

/// xorshift64*: deterministic resampling without a crate.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}
