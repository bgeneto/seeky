// Q1 MMR/fusion candidate comparison on sdc-v2 dev.
//
// Reads the four `seeky-bench eval` TREC runs, evaluates them with the real
// `seeky-eval`, and prints paired bootstrap deltas. The ranking config differs
// by design (a ranking ablation), so the command-level config-hash guard is not
// used; corpus, judgments, query set, and vector space are identical.
use seeky_eval::{
    EvaluationConfiguration, EvaluationResult, MetricKind, MetricSelection, MetricSpec, QueryCategory,
    Split, StatsOptions, compare_many, evaluate, load_sdc, read_trec_run,
};
use std::error::Error;
use std::fs;
use std::path::PathBuf;

const SYSTEMS: [&str; 11] = [
    "q1-mmr-off",
    "q1-control-rrf-025",
    "q1-mmr-floor0",
    "q1-fusion-ident-emphasis",
    "q1-fusion-ident-mmr-off",
    "q1-doc-off-mmr-off",
    "q1-pmax-mmr-off",
    "stage-c-v1",
    "structure-384-48",
    "structure-256-32",
    "chars-1200-200",
];
const METRICS: [&str; 6] = [
    "ndcg_10",
    "mrr_10",
    "recall_10",
    "recall_100",
    "success_1",
    "weighted_primary",
];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let repo = PathBuf::from(args.get(1).ok_or("repo root")?);
    let runs = PathBuf::from(args.get(2).ok_or("runs directory")?);
    let output = PathBuf::from(args.get(3).ok_or("output directory")?);
    fs::create_dir_all(&output)?;

    let dataset = load_sdc(
        &repo.join("bench/corpora/sdc/sdc-s"),
        &repo.join("bench/qrels/sdc/sdc-v2"),
        Split::Dev,
        EvaluationConfiguration::Default,
    )?;
    let selection = MetricSelection {
        metrics: vec![
            MetricSpec::new(MetricKind::Ndcg, 10)?,
            MetricSpec::new(MetricKind::Mrr, 10)?,
            MetricSpec::new(MetricKind::Recall, 10)?,
            MetricSpec::new(MetricKind::Recall, 100)?,
            MetricSpec::new(MetricKind::Success, 1)?,
        ],
    };

    let mut results: Vec<(&str, EvaluationResult)> = Vec::new();
    let chunk_root = runs
        .parent()
        .and_then(std::path::Path::parent)
        .map(|parent| parent.join("chunk-dev"))
        .ok_or("chunk root")?;
    for id in SYSTEMS {
        let run_path = match id {
            "stage-c-v1" => {
                repo.join("docs/benchmarks/results/2026-11-30-stage-c-dev/run.trec")
            }
            "structure-384-48" | "structure-256-32" | "chars-1200-200" => {
                chunk_root.join(id).join("run.trec")
            }
            _ => runs.join(id).join("run.trec"),
        };
        let run = read_trec_run(&run_path, &dataset)?;
        let result = evaluate(&dataset, &run, &selection)?;
        results.push((id, result));
    }

    let baseline_id = args.get(4).map_or("q1-mmr-off", String::as_str);
    let baseline_index = results
        .iter()
        .position(|(id, _)| *id == baseline_id)
        .ok_or("baseline system")?;
    let baseline = &results[baseline_index].1;
    let candidates: Vec<(&str, &EvaluationResult)> = results
        .iter()
        .filter(|(id, _)| *id != baseline_id)
        .map(|(id, result)| (*id, result))
        .collect();
    let options = StatsOptions::default();
    let comparisons = compare_many(baseline, &candidates, &options, baseline_id)?;

    let mut summary = String::from(
        "# Q1 MMR/fusion re-run (sdc-v2 dev)\n\n\
         ## Macro metrics\n\n\
         | system | weighted nDCG@10 | nDCG@10 | MRR@10 | Recall@10 | Recall@100 | Success@1 |\n\
         |---|---:|---:|---:|---:|---:|---:|\n",
    );
    for (id, result) in &results {
        let metric = |name: &str| result.macro_metrics.get(name).copied().unwrap_or(f64::NAN);
        summary.push_str(&format!(
            "| {id} | {} | {:.6} | {:.6} | {:.6} | {:.6} | {:.6} |\n",
            result
                .weighted_primary
                .map_or_else(|| "n/a".to_string(), |value| format!("{value:.6}")),
            metric("ndcg_10"),
            metric("mrr_10"),
            metric("recall_10"),
            metric("recall_100"),
            metric("success_1"),
        ));
    }

    summary.push_str(&format!(
        "\n## Paired bootstrap vs {baseline_id} (candidate minus baseline, 95% CI)\n\n\
         | system | metric | delta points | ci95 low | ci95 high | p | holm p | significance |\n\
         |---|---|---:|---:|---:|---:|---:|---|\n"
    ));
    for comparison in &comparisons {
        for metric in METRICS {
            if let Some(statistic) = comparison.metrics.get(metric) {
                summary.push_str(&format!(
                    "| {} | {metric} | {:+.4} | {:+.4} | {:+.4} | {:.6} | {} | {:?} |\n",
                    comparison.candidate_system_ids.join(","),
                    statistic.delta_points,
                    statistic.ci95_low * 100.0,
                    statistic.ci95_high * 100.0,
                    statistic.p_value,
                    statistic
                        .holm_p
                        .map_or_else(|| "-".to_string(), |value| format!("{value:.6}")),
                    statistic.significance,
                ));
            }
        }
    }

    // Category and language slices: paired bootstrap over the queries in the
    // same slice (10,000 resamples, fixed seed) for nDCG@10.
    summary.push_str(&format!(
        "\n## Paired nDCG@10 slices vs {baseline_id} (10,000 resamples, seed 0x5eed_0000_0000_0001)\n\n\
         | system | slice | n | delta points | ci95 low | ci95 high |\n\
         |---|---|---:|---:|---:|---:|\n"
    ));
    for (id, result) in results.iter().filter(|(id, _)| *id != baseline_id) {
        for category in [
            QueryCategory::KnownItem,
            QueryCategory::Conceptual,
            QueryCategory::ExactIdentifier,
            QueryCategory::CrossLanguage,
            QueryCategory::NeedleInHaystack,
            QueryCategory::Exploratory,
            QueryCategory::MixedSemanticMetadata,
            QueryCategory::FilenamePartial,
        ] {
            let deltas: Vec<f64> = dataset
                .queries()
                .iter()
                .filter(|query| {
                    baseline
                        .query_contexts
                        .get(&query.id)
                        .is_some_and(|context| context.category == category)
                })
                .filter_map(|query| {
                    let before = baseline.per_query.get(&query.id)?.get("ndcg_10")?;
                    let after = result.per_query.get(&query.id)?.get("ndcg_10")?;
                    Some(after - before)
                })
                .collect();
            let (delta, low, high) = paired_ci(&deltas, 0x5eed_0000_0000_0001);
            summary.push_str(&format!(
                "| {id} | {} | {} | {:+.4} | {:+.4} | {:+.4} |\n",
                category.as_str(),
                deltas.len(),
                delta * 100.0,
                low * 100.0,
                high * 100.0,
            ));
        }
        for slice in ["pt", "en", "cross_lingual", "other", "non_latin_non_regression"] {
            let deltas: Vec<f64> = dataset
                .queries()
                .iter()
                .filter(|query| {
                    baseline
                        .query_contexts
                        .get(&query.id)
                        .is_some_and(|context| context.language_slice.as_str() == slice)
                })
                .filter_map(|query| {
                    let before = baseline.per_query.get(&query.id)?.get("ndcg_10")?;
                    let after = result.per_query.get(&query.id)?.get("ndcg_10")?;
                    Some(after - before)
                })
                .collect();
            let (delta, low, high) = paired_ci(&deltas, 0x5eed_0000_0000_0001);
            summary.push_str(&format!(
                "| {id} | {slice} | {} | {:+.4} | {:+.4} | {:+.4} |\n",
                deltas.len(),
                delta * 100.0,
                low * 100.0,
                high * 100.0,
            ));
        }
    }

    fs::write(output.join("summary.md"), &summary)?;
    println!("{summary}");
    Ok(())
}

/// Deterministic percentile bootstrap of the mean paired delta.
fn paired_ci(deltas: &[f64], seed: u64) -> (f64, f64, f64) {
    if deltas.is_empty() {
        return (0.0, f64::NAN, f64::NAN);
    }
    let mean = deltas.iter().sum::<f64>() / deltas.len() as f64;
    let mut state = seed;
    let mut means = Vec::with_capacity(10_000);
    for _ in 0..10_000 {
        let mut sum = 0.0;
        for _ in 0..deltas.len() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            sum += deltas[(state as usize) % deltas.len()];
        }
        means.push(sum / deltas.len() as f64);
    }
    means.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (mean, means[250], means[9_750])
}
