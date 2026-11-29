//! SPEC-0005 R30 acceptance tests for `seeky-bench bakeoff` stage A.
//!
//! Stage B and C need the WP-2.1 engine; these tests prove the Stage A report,
//! the Pareto and cost artifacts, and the SPEC-0003-R21 test guard.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::{Failure, run_with_paths};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn write_run(path: &Path, run_id: &str, rows: &[(&str, &str, f64)]) {
    let mut lines = String::new();
    let mut last_query = "";
    let mut rank = 0;
    for (query, target, score) in rows {
        if *query != last_query {
            last_query = query;
            rank = 1;
        } else {
            rank += 1;
        }
        lines.push_str(&format!("{query} Q0 {target} {rank} {score} {run_id}\n"));
    }
    std::fs::write(path, lines).unwrap();
}

fn candidates_document() -> Value {
    json!({
        "schema_version": 1,
        "area": "embedder",
        "corpus": "tiny",
        "split": "dev",
        "limit": 100,
        "candidates": [
            {
                "id": "perfect",
                "revision": "r1",
                "variant": "fp32",
                "engine": "pytorch",
                "model_bytes": 104857600_u64,
                "runtime_bytes": 0_u64,
                "run_trec": "runs/perfect.trec",
                "query_p95_ms": 10.0,
                "passages_per_second": 60.0,
                "peak_rss_bytes": 1073741824_u64,
            },
            {
                "id": "cheap-worse",
                "revision": "r1",
                "variant": "int8",
                "engine": "pytorch",
                "model_bytes": 52428800_u64,
                "runtime_bytes": 0_u64,
                "run_trec": "runs/partial.trec",
                "query_p95_ms": 10.0,
                "passages_per_second": 120.0,
                "peak_rss_bytes": 1073741824_u64,
            },
            {
                "id": "dominated",
                "revision": "r1",
                "variant": "fp32",
                "engine": "pytorch",
                "model_bytes": 209715200_u64,
                "runtime_bytes": 0_u64,
                "run_trec": "runs/worse.trec",
                "query_p95_ms": 40.0,
                "passages_per_second": 40.0,
                "peak_rss_bytes": 2147483648_u64,
            },
            {
                "id": "other-engine",
                "revision": "r1",
                "variant": "gguf-q4",
                "engine": "llama.cpp",
                "new_engine": true,
                "model_bytes": 10485760_u64,
                "runtime_bytes": 0_u64,
                "run_trec": "runs/worse.trec",
                "query_p95_ms": 5.0,
                "passages_per_second": 200.0,
                "peak_rss_bytes": 536870912_u64,
            }
        ]
    })
}

fn prepare(fixture: &support::Fixture) -> (PathBuf, PathBuf) {
    let directory = fixture.work.join("bakeoff");
    std::fs::create_dir_all(directory.join("runs")).unwrap();
    write_run(
        &directory.join("runs/perfect.trec"),
        "perfect",
        &[
            ("q1", "d1", 4.0),
            ("q2", "d2", 4.0),
            ("q3", "d3", 4.0),
            ("q4", "d4", 4.0),
        ],
    );
    write_run(
        &directory.join("runs/worse.trec"),
        "worse",
        &[
            ("q1", "d5", 1.0),
            ("q2", "d5", 1.0),
            ("q3", "d5", 1.0),
            ("q4", "d5", 1.0),
        ],
    );
    write_run(
        &directory.join("runs/partial.trec"),
        "partial",
        &[
            ("q1", "d1", 4.0),
            ("q2", "d5", 1.0),
            ("q3", "d5", 1.0),
            ("q4", "d5", 1.0),
        ],
    );
    let candidates = directory.join("candidates.json");
    std::fs::write(
        &candidates,
        serde_json::to_string_pretty(&candidates_document()).unwrap(),
    )
    .unwrap();
    (directory, candidates)
}

fn bakeoff(fixture: &support::Fixture, extra: &[&str]) -> Result<(), Failure> {
    let paths = BenchPaths::at(fixture.root.clone());
    let mut values = vec!["bakeoff", "embedder"];
    values.extend_from_slice(extra);
    run_with_paths(&paths, args(&values))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// SPEC-0005-R30: stage A writes results, summary, Pareto, and cost artifacts.
#[test]
fn bakeoff_screen_writes_pareto_and_summary() {
    let fixture = support::build();
    let (directory, candidates) = prepare(&fixture);
    let output = fixture.work.join("bakeoff/out");

    bakeoff(
        &fixture,
        &[
            "--stage",
            "screen",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("bakeoff screen");

    for name in [
        "results.json",
        "summary.md",
        "pareto.json",
        "deployment-costs.json",
        "checksums.sha256",
    ] {
        assert!(output.join(name).is_file(), "missing {name}");
    }
    let report = read_json(&output.join("results.json"));
    assert_eq!(report["kind"], "bakeoff");
    assert_eq!(report["stage"], "screen");
    assert_eq!(report["area"], "embedder");
    assert_eq!(report["split"], "dev");
    let candidates_report = report["candidates"].as_array().unwrap();
    assert_eq!(candidates_report.len(), 4);
    let perfect = candidates_report
        .iter()
        .find(|candidate| candidate["id"] == "perfect")
        .unwrap();
    assert_eq!(perfect["quality"]["ndcg_10"], 1.0);
    assert_eq!(perfect["budget_checks"]["D2"]["status"], "pass");
    assert_eq!(perfect["budget_checks"]["I3"]["status"], "pass");
    assert_eq!(perfect["budget_checks"]["S2"]["status"], "pass");
    let worse = candidates_report
        .iter()
        .find(|candidate| candidate["id"] == "cheap-worse")
        .unwrap();
    assert!(worse["quality"]["ndcg_10"].as_f64().unwrap() > 0.0);
    assert!(worse["quality"]["ndcg_10"].as_f64().unwrap() < 1.0);
    let dominated = candidates_report
        .iter()
        .find(|candidate| candidate["id"] == "dominated")
        .unwrap();
    assert_eq!(dominated["pareto"], false);
    assert_eq!(dominated["budget_checks"]["R3"]["status"], "fail");

    let pareto = read_json(&output.join("pareto.json"));
    let frontier: Vec<&str> = pareto["frontier"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(frontier.contains(&"perfect"), "{frontier:?}");
    assert!(frontier.contains(&"cheap-worse"), "{frontier:?}");
    assert!(!frontier.contains(&"dominated"), "{frontier:?}");

    let costs = read_json(&output.join("deployment-costs.json"));
    let rows = costs["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    let perfect_cost = rows.iter().find(|row| row["id"] == "perfect").unwrap();
    assert_eq!(perfect_cost["model_bytes"], 104857600_u64);
    assert_eq!(perfect_cost["checks"]["D2"]["limit"], 262144000.0);

    let margins = report["new_engine_margins"].as_array().unwrap();
    assert_eq!(margins.len(), 1);
    assert_eq!(margins[0]["met"], false);
    assert!(margins[0]["quality_gap_points"].as_f64().unwrap() <= 0.0);

    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(summary.contains("### Quality"));
    assert!(summary.contains("### Deployment costs"));
    assert!(summary.contains("### Pareto view"));
    assert!(summary.contains("WP-2.2 / SPEC-0005-R30"));
    assert!(!summary.contains(directory.to_str().unwrap()));
    let checksums = std::fs::read_to_string(output.join("checksums.sha256")).unwrap();
    assert!(checksums.contains("  results.json\n"));
}

/// SPEC-0005-R30: Stage A is a cache consumer; a missing run is a data error.
#[test]
fn bakeoff_screen_requires_a_cached_run() {
    let fixture = support::build();
    let (directory, _) = prepare(&fixture);
    let mut document = candidates_document();
    document["candidates"][0]
        .as_object_mut()
        .unwrap()
        .remove("run_trec");
    let candidates = directory.join("missing-run.json");
    std::fs::write(
        &candidates,
        serde_json::to_string_pretty(&document).unwrap(),
    )
    .unwrap();

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "screen",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--output",
            fixture.work.join("bakeoff/missing-out").to_str().unwrap(),
        ],
    )
    .expect_err("missing run");
    assert_eq!(failure.code, 3);
    assert!(failure.message.contains("run_trec"), "{}", failure.message);
}

/// SPEC-0003-R21 / SPEC-0005-R30: the test split is confirmation-guarded.
#[test]
fn bakeoff_confirm_enforces_test_guard() {
    let fixture = support::build();
    let (directory, candidates) = prepare(&fixture);
    let output = fixture.work.join("bakeoff/guard-out");
    let candidates = candidates.to_str().unwrap();
    let output = output.to_str().unwrap();

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "screen",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--output",
            output,
        ],
    )
    .expect_err("screen on test");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("confirm"), "{}", failure.message);

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--output",
            output,
        ],
    )
    .expect_err("confirm without a confirmation");
    assert_eq!(failure.code, 2);
    assert!(
        failure.message.contains("--confirmation"),
        "{}",
        failure.message
    );

    let wrong = directory.join("wrong-confirmation.json");
    std::fs::write(
        &wrong,
        serde_json::to_string(&json!({
            "schema_version": 1,
            "confirmation_id": "c1",
            "split": "test",
            "dataset": {"id": "other"},
        }))
        .unwrap(),
    )
    .unwrap();
    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--confirmation",
            wrong.to_str().unwrap(),
            "--output",
            output,
        ],
    )
    .expect_err("confirmation for another dataset");
    assert_eq!(failure.code, 3);
    assert!(failure.message.contains("dataset"), "{}", failure.message);

    let valid = directory.join("confirmation.json");
    std::fs::write(
        &valid,
        serde_json::to_string(&json!({
            "schema_version": 1,
            "confirmation_id": "c2",
            "split": "test",
            "dataset": {"id": "tiny"},
        }))
        .unwrap(),
    )
    .unwrap();
    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--confirmation",
            valid.to_str().unwrap(),
            "--output",
            output,
        ],
    )
    .expect_err("stage B/C await WP-2.1");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("WP-2.1"), "{}", failure.message);

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "deploy",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--output",
            output,
        ],
    )
    .expect_err("stage B awaits WP-2.1");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("WP-2.1"), "{}", failure.message);

    assert!(!Path::new(output).exists());
}
