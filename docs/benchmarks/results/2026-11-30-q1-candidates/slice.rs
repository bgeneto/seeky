// Paired nDCG@10 slice comparison for two saved `seeky-bench eval` runs.
// Used for the ADR-0048 non-Latin follow-up on sdc-v2 dev.
use seeky_eval::{
    EvaluationConfiguration, MetricKind, MetricSelection, MetricSpec, Split, evaluate, load_sdc,
    read_trec_run,
};
use std::error::Error;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let repo = PathBuf::from(args.get(1).ok_or("repo root")?);
    let baseline_path = PathBuf::from(args.get(2).ok_or("baseline run.trec")?);
    let candidate_path = PathBuf::from(args.get(3).ok_or("candidate run.trec")?);
    let baseline_name = args.get(4).map_or("baseline", String::as_str);
    let candidate_name = args.get(5).map_or("candidate", String::as_str);

    let dataset = load_sdc(
        &repo.join("bench/corpora/sdc/sdc-s"),
        &repo.join("bench/qrels/sdc/sdc-v2"),
        Split::Dev,
        EvaluationConfiguration::Default,
    )?;
    let selection = MetricSelection {
        metrics: vec![MetricSpec::new(MetricKind::Ndcg, 10)?],
    };
    let baseline_run = read_trec_run(&baseline_path, &dataset)?;
    let candidate_run = read_trec_run(&candidate_path, &dataset)?;
    let baseline = evaluate(&dataset, &baseline_run, &selection)?;
    let candidate = evaluate(&dataset, &candidate_run, &selection)?;

    println!(
        "overall weighted nDCG@10: {baseline_name} {:.6}, {candidate_name} {:.6}",
        baseline.weighted_primary.unwrap_or(f64::NAN),
        candidate.weighted_primary.unwrap_or(f64::NAN),
    );
    println!("\n| slice | n | {baseline_name} | {candidate_name} | delta points | ci95 low | ci95 high |");
    println!("|---|---:|---:|---:|---:|---:|---:|");
    for slice in ["pt", "en", "cross_lingual", "other", "non_latin_non_regression"] {
        let ids: Vec<String> = dataset
            .queries()
            .iter()
            .filter(|query| {
                baseline
                    .query_contexts
                    .get(&query.id)
                    .is_some_and(|context| context.language_slice.as_str() == slice)
            })
            .map(|query| query.id.clone())
            .collect();
        let deltas: Vec<f64> = ids
            .iter()
            .filter_map(|id| {
                let before = baseline.per_query.get(id)?.get("ndcg_10")?;
                let after = candidate.per_query.get(id)?.get("ndcg_10")?;
                Some(after - before)
            })
            .collect();
        let before_mean = mean(&ids, &baseline, "ndcg_10");
        let after_mean = mean(&ids, &candidate, "ndcg_10");
        let (delta, low, high) = paired_ci(&deltas, 0x5eed_0000_0000_0001);
        println!(
            "| {slice} | {} | {:.6} | {:.6} | {:+.4} | {:+.4} | {:+.4} |",
            deltas.len(),
            before_mean,
            after_mean,
            delta * 100.0,
            low * 100.0,
            high * 100.0,
        );
    }
    Ok(())
}

fn mean(
    ids: &[String],
    result: &seeky_eval::EvaluationResult,
    metric: &str,
) -> f64 {
    let values: Vec<f64> = ids
        .iter()
        .filter_map(|id| result.per_query.get(id)?.get(metric).copied())
        .collect();
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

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
