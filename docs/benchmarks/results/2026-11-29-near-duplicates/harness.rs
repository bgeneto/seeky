//! WP-4.5 Q4 evidence harness: near-duplicate collapse on `sdc-smoke` dev.
//!
//! Builds document identities from the corpus metadata, replays the committed
//! document-level lexical run, and applies the real
//! `seeky_search::collapse_documents` rule before re-scoring with the real
//! `seeky_eval::evaluate` metrics. It also measures the SimHash Hamming
//! distances of the labeled near-duplicate clusters and the corpus's
//! boilerplate document frequencies.
//!
//! This is a scratch crate in `%TEMP%` so no dev-dependency enters the
//! workspace. The `test` split is never touched: `Split::Dev` only.

use seeky_core::DocumentDigest;
use seeky_eval::{
    EvaluationConfiguration, EvaluationResult, MetricKind, MetricSelection, MetricSpec, QueryId,
    Run, RunRow, Split, evaluate, load_sdc, read_trec_run,
};
use seeky_search::{ScoredDocument, collapse_documents};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

/// One named collapse configuration.
struct System {
    id: &'static str,
    label: &'static str,
    enabled: bool,
    simhash_threshold: Option<u32>,
    max_size_ratio: f64,
}

fn systems() -> Vec<System> {
    vec![
        System {
            id: "as-is",
            label: "no collapse",
            enabled: false,
            simhash_threshold: None,
            max_size_ratio: 1.5,
        },
        System {
            id: "exact",
            label: "exact content hash only",
            enabled: true,
            simhash_threshold: None,
            max_size_ratio: 1.5,
        },
        System {
            id: "near-h4",
            label: "exact + SimHash <= 4",
            enabled: true,
            simhash_threshold: Some(4),
            max_size_ratio: 1.5,
        },
        System {
            id: "near-h8",
            label: "exact + SimHash <= 8",
            enabled: true,
            simhash_threshold: Some(8),
            max_size_ratio: 1.5,
        },
        System {
            id: "near-h12",
            label: "exact + SimHash <= 12",
            enabled: true,
            simhash_threshold: Some(12),
            max_size_ratio: 1.5,
        },
        System {
            id: "near-h16",
            label: "exact + SimHash <= 16",
            enabled: true,
            simhash_threshold: Some(16),
            max_size_ratio: 1.5,
        },
        System {
            id: "near-h16-ratio1",
            label: "exact + SimHash <= 16, size ratio 1.0",
            enabled: true,
            simhash_threshold: Some(16),
            max_size_ratio: 1.0,
        },
    ]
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
    let repo_root = repo_root.ok_or("--repo-root is required")?;
    let output = output.ok_or("--output is required")?;
    let repo = PathBuf::from(repo_root);
    let output = PathBuf::from(output);
    fs::create_dir_all(output.join("raw"))?;

    let corpus = repo.join("bench/corpora/sdc/sdc-smoke");
    let judgments = repo.join("bench/qrels/sdc/sdc-smoke-v1");
    let dataset = load_sdc(
        &corpus,
        &judgments,
        Split::Dev,
        EvaluationConfiguration::Default,
    )?;
    let lexical_path =
        repo.join("docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec");
    let lexical = read_trec_run(&lexical_path, &dataset)?;

    // One identity per corpus document, from the recorded metadata plus the
    // index-time SimHash function the store records.
    let mut identities: HashMap<String, DocumentDigest> = HashMap::new();
    let corpus_text = fs::read_to_string(corpus.join("corpus.jsonl"))?;
    for line in corpus_text.lines().filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let Some(doc_id) = value.get("_id").and_then(|value| value.as_str()) else {
            continue;
        };
        let Some(metadata) = value.get("metadata") else {
            continue;
        };
        let content_hash = metadata
            .get("content_sha256")
            .and_then(|value| value.as_str())
            .and_then(parse_hex32);
        let size = metadata
            .get("byte_count")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let modified_ns = metadata
            .get("modified_at")
            .and_then(|value| value.as_str())
            .and_then(parse_rfc3339_ns)
            .unwrap_or(0);
        let version_group = metadata
            .get("version_group_id")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let duplicate_cluster = metadata
            .get("duplicate_cluster_ids")
            .and_then(|value| value.as_array())
            .and_then(|ids| ids.first())
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let text = value
            .get("text")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let relative_path = metadata
            .get("relative_path")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        identities.insert(
            doc_id.to_string(),
            DocumentDigest {
                doc_id: doc_id.to_string(),
                content_hash,
                simhash: Some(seeky_store::document_simhash(text)),
                ext: Path::new(relative_path)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                size,
                modified_ns,
                rel_path: relative_path.to_string(),
                version_group,
                duplicate_cluster,
            },
        );
    }
    assert_eq!(
        identities.len(),
        usize::try_from(200).unwrap_or(0),
        "sdc-smoke has 200 documents"
    );

    let selection = MetricSelection {
        metrics: vec![
            MetricSpec::new(MetricKind::Ndcg, 10)?,
            MetricSpec::new(MetricKind::Recall, 10)?,
            MetricSpec::new(MetricKind::DuplicateRate, 10)?,
            MetricSpec::new(MetricKind::CollapsibleDuplicateRate, 10)?,
            MetricSpec::new(MetricKind::FamilyRecall, 10)?,
            MetricSpec::new(MetricKind::Mrr, 10)?,
        ],
    };
    let duplicate_queries: BTreeSet<QueryId> = dataset
        .duplicate_heavy_query_ids()
        .iter()
        .cloned()
        .collect();

    let mut rows = String::new();
    rows.push_str("system\tlabel\tslice\tqueries\tndcg@10\trecall@10\tdup_rate@10\tcollapsible_dup@10\tmrr@10\tfamily_ndcg@10\tfamily_recall@10\texact\tnear\tmissing\n");
    let mut setup = String::new();
    setup.push_str(&format!("corpus={}\n", dataset.id));
    setup.push_str(&format!("corpus_hash={}\n", dataset.corpus_hash));
    setup.push_str(&format!("judgment_set={}\n", dataset.judgment_set_id));
    setup.push_str(&format!("judgment_hash={}\n", dataset.judgment_set_hash));
    setup.push_str(&format!("split=dev\n"));
    setup.push_str(&format!("queries={}\n", dataset.queries().len()));
    setup.push_str(&format!("documents={}\n", identities.len()));
    setup.push_str(&format!(
        "duplicate_heavy_queries={}\n",
        duplicate_queries.len()
    ));
    setup
        .push_str("lexical_run=docs/benchmarks/results/2026-11-29-lexical-bakeoff/raw/fts5.trec\n");
    setup.push_str(&format!("lexical_rows={}\n", lexical.rows.len()));
    setup.push_str("doc_level=true\n");

    let family_of = duplicate_families(&repo)?;

    let mut results: Vec<(
        &'static str,
        &'static str,
        EvaluationResult,
        Run,
        usize,
        usize,
        usize,
    )> = Vec::new();
    for system in systems() {
        let (run, exact, near, missing) = collapse_run(&dataset, &lexical, &identities, &system)?;
        let result = evaluate(&dataset, &run, &selection)?;
        results.push((system.id, system.label, result, run, exact, near, missing));
    }

    for (id, label, result, run, exact, near, missing) in &results {
        let row = |slice: &str, ids: &[QueryId]| {
            let (ndcg, recall, dup, collapsible, family_recall, mrr) =
                means(&result.per_query, ids);
            let family_ndcg = family_ndcg(&dataset, run, &family_of, ids);
            format!(
                "{id}\t{label}\t{slice}\t{}\t{ndcg:.6}\t{recall:.6}\t{dup:.6}\t{collapsible:.6}\t{mrr:.6}\t{family_ndcg:.6}\t{family_recall:.6}\t{exact}\t{near}\t{missing}\n",
                ids.len()
            )
        };
        let all: Vec<QueryId> = dataset
            .queries()
            .iter()
            .map(|query| query.id.clone())
            .collect();
        rows.push_str(&row("all", &all));
        let dup_slice: Vec<QueryId> = duplicate_queries.iter().cloned().collect();
        rows.push_str(&row("duplicate-heavy", &dup_slice));
    }
    fs::write(output.join("raw/metrics.tsv"), &rows)?;
    fs::write(output.join("raw/setup.txt"), &setup)?;

    // Per-query dump for the duplicate-heavy slice.
    let mut per_query = String::new();
    per_query.push_str("system\tquery\tndcg@10\trecall@10\tdup_rate@10\tmrr@10\n");
    for (id, _, result, _, _, _, _) in &results {
        for query in &duplicate_queries {
            let Some(metrics) = result.per_query.get(query) else {
                continue;
            };
            per_query.push_str(&format!(
                "{id}\t{query}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\n",
                metrics.get("ndcg_10").copied().unwrap_or(0.0),
                metrics.get("recall_10").copied().unwrap_or(0.0),
                metrics.get("duplicate_rate_10").copied().unwrap_or(0.0),
                metrics.get("mrr_10").copied().unwrap_or(0.0),
            ));
        }
    }
    fs::write(output.join("raw/duplicate-heavy.tsv"), &per_query)?;

    // SimHash distances of the labeled near-duplicate clusters and a seeded
    // negative control of same-extension, within-ratio pairs.
    let near = near_distance_report(&repo, &identities)?;
    fs::write(output.join("raw/simhash-distances.txt"), near)?;

    // Which labeled duplicate kinds remain in the top 10 after collapsing.
    let mut residual = String::new();
    residual.push_str("system\tkind\ttop10_duplicate_occurrences\n");
    for (id, _, _, run, _, _, _) in &results {
        if *id != "as-is" && *id != "exact" && *id != "near-h12" {
            continue;
        }
        let counts = residual_by_kind(&repo, &dataset, run, &family_of)?;
        let total: usize = counts.values().sum();
        for (kind, count) in counts {
            residual.push_str(&format!("{id}\t{kind}\t{count}\n"));
        }
        residual.push_str(&format!("{id}\ttotal\t{total}\n"));
    }
    fs::write(output.join("raw/residual.tsv"), residual)?;

    // Boilerplate document-frequency statistics over the corpus passages,
    // through the real down-weight rule.
    let boilerplate = boilerplate_report(&corpus, &identities)?;
    fs::write(output.join("raw/boilerplate.txt"), boilerplate)?;

    println!("{rows}");
    Ok(())
}

fn collapse_run(
    dataset: &seeky_eval::Dataset,
    run: &Run,
    identities: &HashMap<String, DocumentDigest>,
    system: &System,
) -> Result<(Run, usize, usize, usize), Box<dyn Error>> {
    let config = seeky_core::DedupeConfig {
        enabled: system.enabled,
        simhash_hamming_threshold: system.simhash_threshold,
        max_size_ratio: system.max_size_ratio,
        passage_cosine_threshold: None,
        boilerplate_df_threshold: 8,
        boilerplate_factor: 0.5,
    };
    let mut by_query: BTreeMap<QueryId, Vec<&RunRow>> = BTreeMap::new();
    for row in &run.rows {
        if dataset.contains_query(&row.query_id) {
            by_query.entry(row.query_id.clone()).or_default().push(row);
        }
    }
    let mut rows = Vec::new();
    let mut exact = 0;
    let mut near = 0;
    let mut missing = 0;
    for (query_id, mut query_rows) in by_query {
        query_rows.sort_by_key(|row| row.rank);
        let ranked: Vec<ScoredDocument<'_>> = query_rows
            .iter()
            .map(|row| ScoredDocument {
                doc_id: row.target.id(),
                score: row.score,
            })
            .collect();
        let outcome = collapse_documents(&ranked, identities, &config, &HashSet::new());
        exact += outcome.report.exact_collapsed;
        near += outcome.report.near_collapsed;
        missing += outcome.report.missing_digest;
        let kept: HashSet<&str> = outcome.kept.iter().map(String::as_str).collect();
        let mut rank = 1;
        for row in query_rows {
            if !kept.contains(row.target.id()) {
                continue;
            }
            rows.push(RunRow {
                query_id: query_id.clone(),
                target: row.target.clone(),
                rank,
                score: row.score,
            });
            rank += 1;
        }
    }
    Ok((
        Run {
            run_id: format!("wp45-{}", system.id),
            system_id: system.id.to_string(),
            rows,
        },
        exact,
        near,
        missing,
    ))
}

/// Union-find of every labeled duplicate cluster, so the report can also score
/// the ranking with one relevance concept per family: the qrels grade both
/// copies of an exact pair, which makes any collapse lower the literal
/// Recall@10 even when no *content* is lost.
fn duplicate_families(repo: &Path) -> Result<HashMap<String, String>, Box<dyn Error>> {
    let text =
        fs::read_to_string(repo.join("bench/corpora/sdc/sdc-smoke/duplicate-clusters.jsonl"))?;
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    fn find(parent: &mut BTreeMap<String, String>, id: &str) -> String {
        let mut current = id.to_string();
        while let Some(next) = parent.get(&current) {
            if *next == current {
                break;
            }
            current = next.clone();
        }
        current
    }
    for line in text.lines().filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let members: Vec<&str> = value
            .get("member_document_ids")
            .and_then(|value| value.as_array())
            .map(|ids| ids.iter().filter_map(|value| value.as_str()).collect())
            .unwrap_or_default();
        if members.len() < 2 {
            continue;
        }
        let first = members[0].to_string();
        parent.entry(first.clone()).or_insert_with(|| first.clone());
        for member in &members[1..] {
            let member = (*member).to_string();
            parent
                .entry(member.clone())
                .or_insert_with(|| member.clone());
            let left = find(&mut parent, &first);
            let right = find(&mut parent, &member);
            if left != right {
                parent.insert(right, left);
            }
        }
    }
    let keys: Vec<String> = parent.keys().cloned().collect();
    let mut families = HashMap::new();
    for key in keys {
        let root = find(&mut parent, &key);
        families.insert(key, root);
    }
    Ok(families)
}

/// Family-aware nDCG@10: a duplicate family counts once, with its best grade,
/// so the metric measures whether the collapse lost content. Family Recall@10
/// is the real SPEC-0003-R33 `seeky_eval` metric, read from `per_query`.
fn family_ndcg(
    dataset: &seeky_eval::Dataset,
    run: &Run,
    families: &HashMap<String, String>,
    queries: &[QueryId],
) -> f64 {
    let mut ndcg = 0.0;
    let mut count = 0_usize;
    for query in queries {
        let judgments = dataset.document_judgments(query);
        if judgments.is_empty() {
            continue;
        }
        let mut family_grades: BTreeMap<String, u8> = BTreeMap::new();
        for judgment in judgments {
            let family = families
                .get(&judgment.document_id)
                .cloned()
                .unwrap_or_else(|| judgment.document_id.clone());
            let entry = family_grades.entry(family).or_insert(0);
            *entry = (*entry).max(judgment.grade);
        }
        let mut returned = Vec::new();
        let mut seen = BTreeSet::new();
        for row in run.rows.iter().filter(|row| row.query_id == *query) {
            let family = families
                .get(row.target.id())
                .cloned()
                .unwrap_or_else(|| row.target.id().to_string());
            if seen.insert(family.clone()) {
                returned.push(family);
            }
            if returned.len() == 10 {
                break;
            }
        }
        let dcg: f64 = returned
            .iter()
            .enumerate()
            .map(|(rank, family)| {
                let grade = family_grades.get(family).copied().unwrap_or(0);
                gain(grade) / (rank as f64 + 2.0).log2()
            })
            .sum();
        let mut ideal: Vec<u8> = family_grades.values().copied().collect();
        ideal.sort_unstable_by(|left, right| right.cmp(left));
        let idcg: f64 = ideal
            .iter()
            .take(10)
            .enumerate()
            .map(|(rank, grade)| gain(*grade) / (rank as f64 + 2.0).log2())
            .sum();
        ndcg += if idcg > 0.0 { dcg / idcg } else { 0.0 };
        count += 1;
    }
    ndcg / count.max(1) as f64
}

fn gain(grade: u8) -> f64 {
    f64::from(2_u32.pow(u32::from(grade))) - 1.0
}

/// Count the duplicate-family occurrences still inside the top 10, attributed
/// to the labeled cluster kind. R29 deliberately never collapses a version
/// group, so a residual of that kind is the spec working as written.
fn residual_by_kind(
    repo: &Path,
    dataset: &seeky_eval::Dataset,
    run: &Run,
    families: &HashMap<String, String>,
) -> Result<BTreeMap<String, usize>, Box<dyn Error>> {
    let text =
        fs::read_to_string(repo.join("bench/corpora/sdc/sdc-smoke/duplicate-clusters.jsonl"))?;
    let mut family_kind: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let kind = value
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("unlabeled")
            .to_string();
        let Some(first) = value
            .get("member_document_ids")
            .and_then(|value| value.as_array())
            .and_then(|ids| ids.first())
            .and_then(|value| value.as_str())
        else {
            continue;
        };
        let root = families
            .get(first)
            .cloned()
            .unwrap_or_else(|| first.to_string());
        family_kind.insert(root, kind);
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for query in dataset.queries() {
        let mut seen = BTreeSet::new();
        for row in run
            .rows
            .iter()
            .filter(|row| row.query_id == query.id)
            .take(10)
        {
            let family = families
                .get(row.target.id())
                .cloned()
                .unwrap_or_else(|| row.target.id().to_string());
            let kind = family_kind
                .get(&family)
                .cloned()
                .unwrap_or_else(|| "unlabeled".to_string());
            if !seen.insert(family) {
                *counts.entry(kind).or_insert(0) += 1;
            }
        }
    }
    Ok(counts)
}

fn means(
    per_query: &BTreeMap<QueryId, BTreeMap<String, f64>>,
    queries: &[QueryId],
) -> (f64, f64, f64, f64, f64, f64) {
    let mut sum = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mut count = 0_usize;
    for query in queries {
        let Some(metrics) = per_query.get(query) else {
            continue;
        };
        sum.0 += metrics.get("ndcg_10").copied().unwrap_or(0.0);
        sum.1 += metrics.get("recall_10").copied().unwrap_or(0.0);
        sum.2 += metrics.get("duplicate_rate_10").copied().unwrap_or(0.0);
        sum.3 += metrics
            .get("collapsible_duplicate_rate_10")
            .copied()
            .unwrap_or(0.0);
        sum.4 += metrics.get("family_recall_10").copied().unwrap_or(0.0);
        sum.5 += metrics.get("mrr_10").copied().unwrap_or(0.0);
        count += 1;
    }
    let divisor = count.max(1) as f64;
    (
        sum.0 / divisor,
        sum.1 / divisor,
        sum.2 / divisor,
        sum.3 / divisor,
        sum.4 / divisor,
        sum.5 / divisor,
    )
}

fn near_distance_report(
    repo: &Path,
    identities: &HashMap<String, DocumentDigest>,
) -> Result<String, Box<dyn Error>> {
    let path = repo.join("bench/corpora/sdc/sdc-smoke/duplicate-clusters.jsonl");
    let text = fs::read_to_string(path)?;
    let mut out = String::new();
    out.push_str("labeled_near_duplicate_clusters\n");
    out.push_str("cluster\tmembers\thamming_min\thamming_max\tsize_ratio_max\n");
    let mut positives: Vec<u32> = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let kind = value
            .get("kind")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if kind != "near_duplicate" {
            continue;
        }
        let cluster = value
            .get("cluster_id")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let members: Vec<&str> = value
            .get("member_document_ids")
            .and_then(|value| value.as_array())
            .map(|ids| ids.iter().filter_map(|value| value.as_str()).collect())
            .unwrap_or_default();
        let mut min = u32::MAX;
        let mut max = 0_u32;
        let mut ratio_max = 0.0_f64;
        for (index, left) in members.iter().enumerate() {
            for right in &members[index + 1..] {
                let (Some(left), Some(right)) = (identities.get(*left), identities.get(*right))
                else {
                    continue;
                };
                let (Some(left_hash), Some(right_hash)) = (left.simhash, right.simhash) else {
                    continue;
                };
                let distance = (left_hash ^ right_hash).count_ones();
                min = min.min(distance);
                max = max.max(distance);
                positives.push(distance);
                let small = left.size.min(right.size).max(1) as f64;
                let large = left.size.max(right.size) as f64;
                ratio_max = ratio_max.max(large / small);
            }
        }
        out.push_str(&format!(
            "{cluster}\t{}\t{min}\t{max}\t{ratio_max:.3}\n",
            members.len()
        ));
    }

    // Negative control: 500 seeded pairs from different duplicate families,
    // same extension, inside the size-ratio guard. The candidate list is sorted
    // by document ID first so the sample is identical on every run; iterating a
    // `HashMap` made the previous sample process-dependent.
    out.push_str("\nnegative_control\n");
    let mut docs: Vec<&DocumentDigest> = identities.values().collect();
    docs.sort_by(|left, right| left.doc_id.cmp(&right.doc_id));
    let mut distances: Vec<u32> = Vec::new();
    let mut seed = 0x5eed_5eed_u64;
    let mut attempts = 0_usize;
    while distances.len() < 500 && attempts < 100_000 {
        attempts += 1;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let left = docs[(seed as usize) % docs.len()];
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let right = docs[(seed as usize) % docs.len()];
        if std::ptr::eq(left, right)
            || left.duplicate_cluster == right.duplicate_cluster
            || !left.ext.eq_ignore_ascii_case(&right.ext)
        {
            continue;
        }
        let small = left.size.min(right.size).max(1) as f64;
        let large = left.size.max(right.size) as f64;
        if large / small > 1.5 {
            continue;
        }
        let (Some(left_hash), Some(right_hash)) = (left.simhash, right.simhash) else {
            continue;
        };
        distances.push((left_hash ^ right_hash).count_ones());
    }
    distances.sort_unstable();
    positives.sort_unstable();
    out.push_str(&format!(
        "positive_family_pairs={} hamming_min={} hamming_p50={} hamming_max={}\n",
        positives.len(),
        positives.first().copied().unwrap_or(0),
        median(&positives),
        positives.last().copied().unwrap_or(0)
    ));
    out.push_str(&format!(
        "negative_control_pairs={} hamming_min={} hamming_p05={} hamming_p50={} hamming_max={}\n",
        distances.len(),
        distances.first().copied().unwrap_or(0),
        percentile(&distances, 5),
        median(&distances),
        distances.last().copied().unwrap_or(0)
    ));
    let at_or_below = |threshold: u32| {
        distances
            .iter()
            .filter(|distance| **distance <= threshold)
            .count()
    };
    out.push_str(&format!(
        "negative_control_at_or_below=4:{} 8:{} 12:{} 16:{}\n",
        at_or_below(4),
        at_or_below(8),
        at_or_below(12),
        at_or_below(16)
    ));
    Ok(out)
}

fn median(values: &[u32]) -> u32 {
    if values.is_empty() {
        0
    } else {
        values[values.len() / 2]
    }
}

fn percentile(values: &[u32], percent: usize) -> u32 {
    if values.is_empty() {
        0
    } else {
        values[(values.len() * percent / 100).min(values.len() - 1)]
    }
}

fn boilerplate_report(
    corpus: &Path,
    identities: &HashMap<String, DocumentDigest>,
) -> Result<String, Box<dyn Error>> {
    let text = fs::read_to_string(corpus.join("passages.jsonl"))?;
    let mut documents_by_hash: HashMap<[u8; 32], BTreeSet<String>> = HashMap::new();
    let mut hashes: Vec<[u8; 32]> = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)?;
        let Some(hash) = value
            .get("text_sha256")
            .and_then(|value| value.as_str())
            .and_then(parse_hex32)
        else {
            continue;
        };
        let document = value
            .get("document_id")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        documents_by_hash.entry(hash).or_default().insert(document);
        hashes.push(hash);
    }
    let frequencies: HashMap<[u8; 32], u32> = documents_by_hash
        .iter()
        .map(|(hash, docs)| (*hash, u32::try_from(docs.len()).unwrap_or(u32::MAX)))
        .collect();
    let config = seeky_core::DedupeConfig {
        enabled: true,
        simhash_hamming_threshold: None,
        max_size_ratio: 1.5,
        passage_cosine_threshold: None,
        boilerplate_df_threshold: 8,
        boilerplate_factor: 0.5,
    };
    let mut candidates: Vec<seeky_search::PassageCandidate> = hashes
        .iter()
        .enumerate()
        .map(|(index, hash)| seeky_search::PassageCandidate {
            passage: seeky_core::PassageId(index as i64),
            doc_id: String::new(),
            score: 1.0,
            ranks: Vec::new(),
            content_hash: Some(*hash),
        })
        .collect();
    let down_weighted =
        seeky_search::down_weight_boilerplate(&mut candidates, &config, &frequencies);
    let max = frequencies.values().copied().max().unwrap_or(0);
    let mut histogram = BTreeMap::new();
    for frequency in frequencies.values() {
        *histogram.entry(*frequency).or_insert(0_usize) += 1;
    }
    let mut out = String::new();
    out.push_str(&format!("passages={}\n", hashes.len()));
    out.push_str(&format!("distinct_hashes={}\n", frequencies.len()));
    out.push_str(&format!("documents={}\n", identities.len()));
    out.push_str(&format!("max_document_frequency={max}\n"));
    out.push_str(&format!(
        "boilerplate_df_threshold=8 down_weighted_passages={down_weighted} factor=0.5\n"
    ));
    let mut cumulative = 0_usize;
    for (frequency, count) in histogram.iter().rev() {
        cumulative += count;
        if *frequency >= 4 {
            out.push_str(&format!(
                "df={frequency} hashes={count} cumulative_at_or_above={cumulative}\n"
            ));
        }
    }
    Ok(out)
}

fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut digest = [0_u8; 32];
    for (index, slot) in digest.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(digest)
}

/// Parse the corpus's fixed `YYYY-MM-DDTHH:MM:SSZ` timestamps to UTC ns.
fn parse_rfc3339_ns(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let time = rest.strip_suffix('Z')?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let mut clock = time.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next()?.parse().ok()?;
    let second: i64 = clock.next()?.parse().ok()?;
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000_000_000)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
