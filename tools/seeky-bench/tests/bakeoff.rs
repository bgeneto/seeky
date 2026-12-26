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

/// SPEC-0004 5.6: a bake-off can name the judged set, so a Stage C run on
/// `sdc-v2` does not silently score the inherited set.
#[test]
fn bakeoff_screen_accepts_an_explicit_judgment_set() {
    let fixture = support::build();
    let (_directory, candidates) = prepare(&fixture);
    let output = fixture.work.join("bakeoff/judgment-set");

    bakeoff(
        &fixture,
        &[
            "--stage",
            "screen",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--judgment-set",
            "tiny",
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("screen with an explicit judgment set");

    assert!(output.join("results.json").is_file());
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
    .expect_err("confirm without an engine config");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("--config"), "{}", failure.message);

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
    .expect_err("deploy without a tier");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("--tier"), "{}", failure.message);

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "deploy",
            "--candidates",
            candidates,
            "--corpus",
            "tiny",
            "--tier",
            "T2",
            "--output",
            output,
        ],
    )
    .expect_err("deploy candidate without an engine config");
    assert_eq!(failure.code, 3);
    assert!(failure.message.contains("config"), "{}", failure.message);

    assert!(!Path::new(output).exists());
}

fn deploy_document(config: &Path, data: &Path) -> Value {
    json!({
        "schema_version": 1,
        "area": "embedder",
        "corpus": "tiny",
        "split": "dev",
        "limit": 100,
        "candidates": [{
            "id": "deployed",
            "revision": "r1",
            "variant": "fp32",
            "engine": "seeky-engine",
            "model_bytes": 104857600_u64,
            "runtime_bytes": 0_u64,
            "config": config.to_str().unwrap(),
            "data_dir": data.to_str().unwrap(),
            "peak_rss_bytes": 536870912_u64,
        }]
    })
}

/// The entry of one candidate in a list of a report.
fn of_candidate<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("no candidate {id} in {list}"))
}

/// SPEC-0005-R30 Stage B: deployed variants run through the engine and the
/// deployment-cost table records the measured latency with the budget checks.
///
/// How long a search takes here depends on the machine and on the build, so the
/// S2 verdicts are read from arms that declare their latency.
#[test]
fn bakeoff_deploy_writes_cost_table() {
    let fixture = support::build();
    let data = fixture.data_dir("deploy");
    let index_output = fixture.output("deploy-index");
    let paths = BenchPaths::at(fixture.root.clone());
    run_with_paths(
        &paths,
        args(&[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            index_output.to_str().unwrap(),
        ]),
    )
    .expect("index");

    let directory = fixture.work.join("deploy");
    std::fs::create_dir_all(&directory).unwrap();
    let candidates = directory.join("candidates.json");
    let mut document = deploy_document(&fixture.config("default.json"), &data);
    for (id, query_p95_ms) in [("at-the-limit", 120.0), ("over-the-limit", 120.5)] {
        let mut arm = document["candidates"][0].clone();
        arm["id"] = json!(id);
        arm["query_p95_ms"] = json!(query_p95_ms);
        document["candidates"].as_array_mut().unwrap().push(arm);
    }
    std::fs::write(
        &candidates,
        serde_json::to_string_pretty(&document).unwrap(),
    )
    .unwrap();
    let output = fixture.work.join("deploy/out");

    bakeoff(
        &fixture,
        &[
            "--stage",
            "deploy",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--tier",
            "T2",
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("bakeoff deploy");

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
    assert_eq!(report["stage"], "deploy");
    assert_eq!(report["tier"], "T2");
    assert_eq!(report["split"], "dev");
    let candidate = of_candidate(&report["candidates"], "deployed");
    assert_eq!(candidate["measured"]["queries"], 4);
    assert_eq!(candidate["quality"].get("cut_before_filter"), None);
    let measured_ms = candidate["measured"]["query_p95_ms"].as_f64().unwrap();
    assert!(measured_ms >= 0.0, "{candidate}");
    assert_eq!(candidate["cost"]["query_p95_ms"], measured_ms);
    assert_eq!(candidate["budget_checks"]["S2"]["value"], measured_ms);
    assert_eq!(candidate["budget_checks"]["S2"]["limit"], 120.0);
    assert!(
        !candidate["measured"]["qualifies_for_budget"]
            .as_bool()
            .unwrap()
    );
    assert!(candidate["cost"]["load_ms"].as_f64().unwrap() >= 0.0);
    assert_eq!(candidate["budget_checks"]["D2"]["status"], "pass");
    assert_eq!(candidate["budget_checks"]["I3"]["status"], "not_measured");
    assert_eq!(candidate["budget_checks"]["R3"]["status"], "pass");
    for (id, declared_ms, status) in [
        ("at-the-limit", 120.0, "pass"),
        ("over-the-limit", 120.5, "fail"),
    ] {
        let arm = of_candidate(&report["candidates"], id);
        assert_eq!(arm["cost"]["query_p95_ms"], declared_ms);
        assert_eq!(arm["budget_checks"]["S2"]["value"], declared_ms);
        assert_eq!(arm["budget_checks"]["S2"]["status"], status);
    }

    let costs = read_json(&output.join("deployment-costs.json"));
    assert_eq!(costs["stage"], "deploy");
    assert_eq!(costs["tier"], "T2");
    let row = of_candidate(&costs["rows"], "deployed");
    assert_eq!(row["qualifies_for_budget"], false);
    assert_eq!(row["query_p95_ms"], measured_ms);
    let over = of_candidate(&costs["rows"], "over-the-limit");
    assert_eq!(over["checks"]["S2"]["status"], "fail");
    assert!(!row["load_ms"].is_null());

    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(summary.contains("### Deployment costs"));
    assert!(summary.contains("Budget-eligible"));
    assert!(summary.contains("| Tier | T2 |"));
    assert!(!summary.contains(fixture.root.to_str().unwrap()));
}

/// Two arms of `deploy`, each on an index of its own with `readers` in place of
/// what its index has read.
fn two_arms(fixture: &support::Fixture, readers: [Value; 2]) -> (Value, PathBuf) {
    let paths = BenchPaths::at(fixture.root.clone());
    let config = fixture.config("default.json");
    let [mut document, mut second] = ["first", "second"].map(|name| {
        let data = fixture.data_dir(name);
        let output = fixture.output(&format!("index-{name}"));
        run_with_paths(
            &paths,
            args(&[
                "index",
                "--corpus",
                "tiny",
                "--data-dir",
                data.to_str().unwrap(),
                "--config",
                config.to_str().unwrap(),
                "--output",
                output.to_str().unwrap(),
            ]),
        )
        .expect("index");
        let mut document = deploy_document(&config, &data);
        document["candidates"][0]["id"] = json!(name);
        document
    });
    for (document, readers) in [&document, &second].into_iter().zip(readers) {
        let data = PathBuf::from(document["candidates"][0]["data_dir"].as_str().unwrap());
        let path = data.join("index.metadata.json");
        let mut sidecar = read_json(&path);
        sidecar["readers"] = readers;
        std::fs::write(&path, sidecar.to_string()).unwrap();
    }
    let arm = second["candidates"][0].take();
    document["candidates"].as_array_mut().unwrap().push(arm);
    let directory = fixture.work.join("arms");
    std::fs::create_dir_all(&directory).unwrap();
    (document, directory)
}

fn deploy(fixture: &support::Fixture, document: &Value, directory: &Path) -> Result<(), Failure> {
    let candidates = directory.join("candidates.json");
    std::fs::write(&candidates, document.to_string()).unwrap();
    let output = directory.join("out");
    bakeoff(
        fixture,
        &[
            "--stage",
            "deploy",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--tier",
            "T2",
            "--output",
            output.to_str().unwrap(),
        ],
    )
}

/// SPEC-0003-R43
#[test]
fn bakeoff_deploy_refuses_arms_that_read_different_files() {
    let fixture = support::build();
    let plain = json!({"pdf": true, "ocr": false, "images": false});
    let pictures = json!({"pdf": true, "ocr": false, "images": true});
    let (mut document, directory) = two_arms(&fixture, [plain, pictures]);
    // The first arm cannot be measured: the refusal comes before any.
    document["candidates"][0]["config"] = json!("absent.json");
    let failure = deploy(&fixture, &document, &directory).expect_err("other files");
    assert!(
        failure
            .message
            .contains("the indexes have read different files: the pictures only in second"),
        "{}",
        failure.message
    );
    assert!(!directory.join("out/results.json").exists());
}

/// SPEC-0003-R43: the recognizer can be what a bake-off compares.
#[test]
fn bakeoff_deploy_names_the_recognizer_of_each_arm() {
    let fixture = support::build();
    let read = |recognizer: &str| json!({"pdf": true, "ocr": true, "images": false, "recognizer": recognizer});
    let readers = [read("fake-ocr@r1/1"), read("fake-ocr@r2/1")];
    let (document, directory) = two_arms(&fixture, readers);
    deploy(&fixture, &document, &directory).expect("two recognizers");
    let summary = std::fs::read_to_string(directory.join("out/summary.md")).unwrap();
    for line in [
        "- Recognizer of the index of first: `fake-ocr@r1/1`.",
        "- Recognizer of the index of second: `fake-ocr@r2/1`.",
    ] {
        assert!(summary.contains(line), "{summary}");
    }
}

/// SPEC-0003-R32, SPEC-0010-R17: a typed filter acts before the candidates are
/// cut, so a measured stage counts no cut list, as `eval` does.
#[test]
fn bakeoff_deploy_counts_no_cut_list_for_a_typed_filter() {
    let fixture = support::build();
    support::add_dev_query(&fixture, "q5", "needle alpha ext:md", Value::Null);
    // One candidate from the words: a filter after that cut would lose the
    // match, and the record would count the question.
    let config = fixture.config("cut-depth.json");
    support::write(
        &config,
        r#"{"schema_version":1,"name":"cut-depth","backend":"cpu","semantic":false,
            "ranking":{"candidate":{"lexical":1,"filename":0,"dense":0}}}"#,
    );
    let data = fixture.data_dir("cut");
    let paths = BenchPaths::at(fixture.root.clone());
    run_with_paths(
        &paths,
        args(&[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--output",
            fixture.output("cut-index").to_str().unwrap(),
        ]),
    )
    .expect("index");
    let directory = fixture.work.join("cut");
    let candidates = directory.join("candidates.json");
    std::fs::write(&candidates, deploy_document(&config, &data).to_string()).unwrap();
    let output = directory.join("bakeoff");

    bakeoff(
        &fixture,
        &[
            "--stage",
            "deploy",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--tier",
            "T2",
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("bakeoff deploy");

    let report = read_json(&output.join("results.json"));
    assert_eq!(
        report["candidates"][0]["quality"].get("cut_before_filter"),
        None
    );
}

/// SPEC-0003-R21 / SPEC-0005-R30 Stage C: the guarded test-split confirmation
/// writes results and the exposure ledger, and a completed confirmation reruns
/// never.
#[test]
fn bakeoff_confirm_writes_guarded_test_results() {
    use seeky_bench::corpus;
    use seeky_bench::engine::EngineAdapter;
    use seeky_bench::environment::{self, EvaluationSettings};
    use seeky_eval::{EvaluationConfiguration, Split};

    let fixture = support::build();
    let data = fixture.data_dir("confirm");
    let paths = BenchPaths::at(fixture.root.clone());
    run_with_paths(
        &paths,
        args(&[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            fixture.output("confirm-index").to_str().unwrap(),
        ]),
    )
    .expect("index");

    let settings = EvaluationSettings {
        split: Split::Test,
        configuration: EvaluationConfiguration::Default,
        limit: 100,
        metrics: seeky_bench::DEFAULT_METRICS
            .iter()
            .map(|id| (*id).to_string())
            .collect(),
        seed: seeky_bench::DEFAULT_SEED.to_string(),
    };
    let corpus = corpus::resolve(&paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let config = environment::load_run_config(&fixture.config("default.json")).unwrap();
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let config_hash = adapter
        .measured_system(&config, Some(&settings), adapter.readers())
        .unwrap()
        .info
        .config_hash;
    adapter.shutdown().unwrap();

    let directory = fixture.work.join("confirm");
    std::fs::create_dir_all(&directory).unwrap();
    let confirmation = directory.join("confirmation.json");
    support::write(
        &confirmation,
        &format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "schema_version": 1,
                "confirmation_id": "confirmation-1",
                "created_at": "2026-11-27T12:00:00Z",
                "selected_on": "dev",
                "dev_comparison_sha256": "a".repeat(64),
                "dataset": {
                    "id": dataset.id,
                    "corpus_hash": dataset.corpus_hash,
                    "judgment_set_id": dataset.judgment_set_id,
                    "judgment_set_hash": dataset.judgment_set_hash,
                },
                "split": "test",
                "systems": [{
                    "system_id": "baseline",
                    "config_path": "bench/configs/default.json",
                    "config_hash": config_hash,
                    "role": "baseline",
                }],
                "gates": ["Q1", "Q2"],
                "evaluation": {
                    "limit": 100,
                    "metrics": seeky_bench::DEFAULT_METRICS,
                    "seed": seeky_bench::DEFAULT_SEED,
                },
            }))
            .unwrap()
        ),
    );
    let candidates = directory.join("candidates.json");
    std::fs::write(
        &candidates,
        serde_json::to_string_pretty(&deploy_document(&fixture.config("default.json"), &data))
            .unwrap(),
    )
    .unwrap();
    let output = fixture.work.join("confirm/out");

    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--confirmation",
            confirmation.to_str().unwrap(),
            "--config",
            fixture.config("other.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect_err("a config absent from the confirmation");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("not declared"),
        "{}",
        failure.message
    );

    bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--confirmation",
            confirmation.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("bakeoff confirm");

    let report = read_json(&output.join("results.json"));
    assert_eq!(report["stage"], "confirm");
    assert_eq!(report["split"], "test");
    assert_eq!(report["confirmation"]["confirmation_id"], "confirmation-1");
    assert_eq!(report["candidates"][0]["id"], "deployed");
    let exposure = read_json(&output.join("exposure.json"));
    assert_eq!(exposure["state"], "completed");
    let ledger = std::fs::read_to_string(fixture.root.join("bench/exposures/tiny.jsonl")).unwrap();
    assert_eq!(ledger.lines().count(), 2, "{ledger}");
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(summary.contains("| Stage | confirm |"));
    assert!(summary.contains("Confirmation"));

    // The operator commits the exposure ledger; a completed confirmation is final.
    support::commit_all(&fixture, "exposure");
    let failure = bakeoff(
        &fixture,
        &[
            "--stage",
            "confirm",
            "--candidates",
            candidates.to_str().unwrap(),
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--confirmation",
            confirmation.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.work.join("confirm/rerun").to_str().unwrap(),
        ],
    )
    .expect_err("completed confirmation rerun");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("completed confirmation"),
        "{}",
        failure.message
    );
}
