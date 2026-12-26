//! SPEC-0003 acceptance tests for `index`, `eval`, and R16/R17/R18/R32.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::engine::EngineAdapter;
use seeky_bench::environment::{self, EvaluationSettings, RunConfig};
use seeky_bench::{DEFAULT_LIMIT, DEFAULT_METRICS, DEFAULT_SEED, Failure, run_with_paths};
use serde_json::Value;
use serde_json::json;
use std::path::{Path, PathBuf};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn run(paths: &BenchPaths, values: &[&str]) -> Result<(), Failure> {
    run_with_paths(paths, args(values))
}

fn index(fixture: &support::Fixture, data_dir: &Path, config: &Path, output: &Path) {
    let paths = BenchPaths::at(fixture.root.clone());
    run(
        &paths,
        &[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("index");
}

fn eval(
    fixture: &support::Fixture,
    data_dir: &Path,
    config: &Path,
    output: &Path,
    limit: Option<usize>,
) {
    let paths = BenchPaths::at(fixture.root.clone());
    let limit = limit.map(|value| value.to_string());
    let mut values = vec![
        "eval",
        "--corpus",
        "tiny",
        "--split",
        "dev",
        "--config",
        config.to_str().unwrap(),
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    if let Some(limit) = limit.as_deref() {
        values.push("--limit");
        values.push(limit);
    }
    run(&paths, &values).expect("eval");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// SPEC-0003-R17
#[test]
fn index_writes_metadata_and_disables_watching() {
    let fixture = support::build();
    let data = fixture.data_dir("index");
    let output = fixture.output("index");
    index(&fixture, &data, &fixture.config("default.json"), &output);

    let sidecar = read_json(&data.join("index.metadata.json"));
    assert_eq!(sidecar["schema_version"], 2);
    assert_eq!(sidecar["corpus_id"], "tiny");
    assert_eq!(sidecar["code_enabled"], false);
    assert_eq!(sidecar["roots"], serde_json::json!(["data/files"]));
    assert!(
        sidecar["corpus_hash"].as_str().unwrap().len() == 64,
        "{sidecar}"
    );
    assert!(sidecar["config_hash"].as_str().unwrap().len() == 64);
    assert!(sidecar["counts"]["documents"].as_i64().unwrap() >= 5);
    assert!(output.join("index.json").is_file());

    let config = environment::load_run_config(&fixture.config("default.json")).unwrap();
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let roots = adapter.engine().list_roots().unwrap();
    assert!(!roots.is_empty());
    assert!(roots.iter().all(|root| !root.watch_enabled));
    adapter.shutdown().unwrap();
}

/// SPEC-0003-R17
#[test]
fn index_reuses_only_compatible_data_directory() {
    let fixture = support::build();
    let data = fixture.data_dir("reuse");
    let output = fixture.output("reuse");
    index(&fixture, &data, &fixture.config("default.json"), &output);

    let paths = BenchPaths::at(fixture.root.clone());
    // Without --fresh a nonempty data directory is refused.
    let failure = run(
        &paths,
        &[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect_err("reuse without --fresh");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("--fresh"), "{}", failure.message);

    // With --fresh but incompatible metadata the reuse is refused.
    let sidecar_path = data.join("index.metadata.json");
    let mut sidecar = read_json(&sidecar_path);
    sidecar["config_hash"] = serde_json::json!("0".repeat(64));
    std::fs::write(&sidecar_path, serde_json::to_string(&sidecar).unwrap()).unwrap();
    let failure = run(
        &paths,
        &[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--fresh",
        ],
    )
    .expect_err("incompatible reuse");
    assert_eq!(failure.code, 4);
    assert!(
        failure.message.contains("INDEX_INCOMPATIBLE"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R17
#[test]
fn eval_rejects_mismatched_index_metadata() {
    let fixture = support::build();
    let data = fixture.data_dir("mismatch");
    let output = fixture.output("mismatch-index");
    index(&fixture, &data, &fixture.config("default.json"), &output);

    let paths = BenchPaths::at(fixture.root.clone());
    let failure = run(
        &paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "dev",
            "--config",
            fixture.config("npu.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.output("mismatch-eval").to_str().unwrap(),
        ],
    )
    .expect_err("mismatched config");
    assert_eq!(failure.code, 4);
    assert!(
        failure.message.contains("INDEX_INCOMPATIBLE"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R18
#[test]
fn eval_writes_complete_reproducible_artifact_set() {
    let fixture = support::build();
    let data = fixture.data_dir("repro");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("repro-index"),
    );
    let first = fixture.output("repro-a");
    let second = fixture.output("repro-b");
    eval(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &first,
        None,
    );
    eval(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &second,
        None,
    );

    for name in [
        "run.trec",
        "results.json",
        "summary.md",
        "environment.json",
        "config.snapshot.json",
        "checksums.sha256",
    ] {
        assert!(first.join(name).is_file(), "missing {name}");
        assert!(second.join(name).is_file(), "missing {name}");
    }
    assert_eq!(
        std::fs::read_to_string(first.join("run.trec")).unwrap(),
        std::fs::read_to_string(second.join("run.trec")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(first.join("config.snapshot.json")).unwrap(),
        std::fs::read_to_string(second.join("config.snapshot.json")).unwrap()
    );
    let mut left = read_json(&first.join("results.json"));
    let mut right = read_json(&second.join("results.json"));
    for value in [&mut left, &mut right] {
        let object = value.as_object_mut().unwrap();
        object.remove("run_id");
        object.remove("generated_at");
        if let Some(environment) = object.get_mut("environment") {
            environment.as_object_mut().unwrap().remove("captured_at");
        }
    }
    assert_eq!(left, right);
    let checksums = std::fs::read_to_string(first.join("checksums.sha256")).unwrap();
    assert!(checksums.contains("  run.trec\n"));
    assert!(checksums.contains("  results.json\n"));
}

/// SPEC-0003-R18
#[test]
fn eval_query_order_is_deterministic() {
    let fixture = support::build();
    let data = fixture.data_dir("order");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("order-index"),
    );
    let output = fixture.output("order");
    eval(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &output,
        None,
    );
    let trec = std::fs::read_to_string(output.join("run.trec")).unwrap();
    let queries: Vec<&str> = trec
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split(' ').next().unwrap())
        .collect();
    let mut sorted = queries.clone();
    sorted.sort_unstable();
    assert_eq!(queries, sorted, "run.trec must follow query-ID order");
    assert!(queries.iter().all(|query| !query.is_empty()));
}

/// SPEC-0003-R18, R29
#[test]
fn eval_rejects_insufficient_result_depth() {
    let fixture = support::build();
    let data = fixture.data_dir("depth");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("depth-index"),
    );
    let paths = BenchPaths::at(fixture.root.clone());
    let failure = run(
        &paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "dev",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.output("depth").to_str().unwrap(),
            "--limit",
            "10",
        ],
    )
    .expect_err("insufficient depth");
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("INSUFFICIENT_DEPTH"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R16
#[test]
fn environment_capture_contains_no_user_or_private_path() {
    let fixture = support::build();
    let data = fixture.data_dir("env");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("env-index"),
    );
    let output = fixture.output("env");
    eval(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &output,
        None,
    );
    let environment = std::fs::read_to_string(output.join("environment.json")).unwrap();
    assert!(!environment.contains(&fixture.root.to_string_lossy().to_string()));
    assert!(!environment.contains(&fixture.work.to_string_lossy().to_string()));
    for name in ["d1.txt", "needle alpha", "tiny"] {
        assert!(!environment.contains(name), "environment contains {name}");
    }
    let value: Value = serde_json::from_str(&environment).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["process"]["scope"], "engine_headless");
    assert_eq!(value["devices"]["npu"], Value::Null);
}

/// The committed B0 variant's ranking document, as a JSON value.
fn b0_ranking(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("configs")
        .join(name);
    let text = std::fs::read_to_string(path).expect("committed config");
    let mut value: Value = serde_json::from_str(&text).expect("config JSON");
    value.get_mut("ranking").expect("ranking").take()
}

/// The fixture runs a lexical engine, so its variant keeps the lexical
/// retriever and disables dense; every other knob mirrors the B0 as-built path.
fn lexical_only_ranking() -> Value {
    let mut ranking = b0_ranking("b0-dense-only.json");
    ranking["candidate"]["filename"] = json!(0);
    ranking["candidate"]["lexical"] = json!(200);
    ranking["candidate"]["dense"] = json!(0);
    ranking
}

/// Write a run config with an inline ranking document.
fn ranking_config_file(
    fixture: &support::Fixture,
    name: &str,
    semantic: bool,
    ranking: &Value,
) -> PathBuf {
    let path = fixture.config(name);
    std::fs::write(
        &path,
        format!(
            r#"{{"schema_version":1,"name":"{name}","backend":"cpu","semantic":{semantic},"ranking":{ranking}}}"#
        ),
    )
    .unwrap();
    path
}

/// The settings of `eval` without flags.
fn dev_settings() -> EvaluationSettings {
    EvaluationSettings {
        split: seeky_eval::Split::Dev,
        configuration: seeky_eval::EvaluationConfiguration::Default,
        limit: DEFAULT_LIMIT,
        metrics: DEFAULT_METRICS.iter().map(|id| (*id).to_string()).collect(),
        seed: DEFAULT_SEED.to_string(),
    }
}

/// SPEC-0010-R4, WP-1.7: the schema-2 snapshot embeds the ranking document and
/// its digest, so a variant and the ranking that ships cannot share one
/// combined `config_hash`.
#[test]
fn ranking_config_is_carried_into_the_combined_hash() {
    let fixture = support::build();
    let data = fixture.data_dir("ranking-hash");
    let ranking = lexical_only_ranking();
    let config_path = ranking_config_file(&fixture, "lexical-only.json", false, &ranking);
    index(
        &fixture,
        &data,
        &config_path,
        &fixture.output("ranking-hash-index"),
    );

    let config = environment::load_run_config(&config_path).expect("ranked run config");
    assert!(config.ranking.is_some());
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let applied = adapter.engine().ranking_config();
    assert_eq!(applied.candidate.lexical, 200);
    assert_eq!(applied.candidate.filename, 0);
    assert_eq!(applied.candidate.dense, 0);
    let settings = dev_settings();
    let ranked = adapter
        .measured_system(&config, Some(&settings), adapter.readers())
        .unwrap();
    adapter.shutdown().unwrap();

    let value: Value = serde_json::from_str(&ranked.snapshot_json).unwrap();
    assert_eq!(value["schema_version"].as_u64(), Some(2));
    assert_eq!(value["ranking"]["sha256"], applied.config_hash());
    assert_eq!(
        value["ranking"]["version"].as_u64(),
        Some(u64::from(applied.version))
    );
    assert_eq!(
        value["ranking"]["config"],
        serde_json::from_str::<Value>(&applied.canonical_json()).unwrap()
    );

    // The same run without the section, so that only the ranking differs.
    let config = RunConfig {
        ranking: None,
        ..config
    };
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let shipped = adapter
        .measured_system(&config, Some(&settings), adapter.readers())
        .unwrap();
    adapter.shutdown().unwrap();
    assert_ne!(ranked.info.config_hash, shipped.info.config_hash);
}

/// SPEC-0010-R4, R58 groundwork, WP-1.7: an eval with a ranking section runs
/// that ranking, and the recorded system hash carries its digest.
#[test]
fn eval_records_the_ranking_variant_digest() {
    let fixture = support::build();
    let data = fixture.data_dir("ranking-eval");
    let ranking = lexical_only_ranking();
    let config_path = ranking_config_file(&fixture, "lexical-eval.json", false, &ranking);
    index(
        &fixture,
        &data,
        &config_path,
        &fixture.output("ranking-eval-index"),
    );
    let output = fixture.output("ranking-eval");
    eval(&fixture, &data, &config_path, &output, None);

    let results = read_json(&output.join("results.json"));
    let snapshot = std::fs::read_to_string(output.join("config.snapshot.json")).unwrap();
    let value: Value = serde_json::from_str(&snapshot).unwrap();
    let digest = value["ranking"]["sha256"].as_str().expect("ranking digest");
    assert_eq!(digest.len(), 64);
    let config = environment::load_run_config(&config_path).unwrap();
    let derived_sets: Vec<seeky_eval::DerivedSetInfo> =
        serde_json::from_value(results["system"]["pipeline"]["derived_sets"].clone()).unwrap();
    let readers: seeky_eval::IndexReaders =
        serde_json::from_value(results["system"]["pipeline"]["readers"].clone()).unwrap();
    let expected = environment::combined_config(
        &snapshot,
        &config,
        Some(&dev_settings()),
        &derived_sets,
        &readers,
    )
    .unwrap()
    .sha256();
    assert_eq!(results["system"]["config_hash"], expected);
    let trec = std::fs::read_to_string(output.join("run.trec")).unwrap();
    assert!(!trec.trim().is_empty(), "the ranked run returned no rows");
}

/// SPEC-0010-R4: the evaluation run record names the ranking configuration it
/// executed (`ranking_config_version`, `ranking_config_hash`) as separate
/// top-level fields (D-0030), beside the harness `config_hash`.
#[test]
fn run_record_carries_ranking_config_hash() {
    let fixture = support::build();
    let data = fixture.data_dir("ranking-record");
    let ranking = lexical_only_ranking();
    let config_path = ranking_config_file(&fixture, "lexical-record.json", false, &ranking);
    index(
        &fixture,
        &data,
        &config_path,
        &fixture.output("ranking-record-index"),
    );
    let output = fixture.output("ranking-record");
    eval(&fixture, &data, &config_path, &output, None);

    let results = read_json(&output.join("results.json"));
    let snapshot: Value = serde_json::from_str(
        &std::fs::read_to_string(output.join("config.snapshot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        results["ranking_config_version"], snapshot["ranking"]["version"],
        "the run record names the executed ranking version"
    );
    assert_eq!(
        results["ranking_config_hash"], snapshot["ranking"]["sha256"],
        "the run record names the executed ranking digest"
    );
    assert_eq!(
        results["ranking_config_hash"]
            .as_str()
            .expect("ranking digest")
            .len(),
        64
    );
    // Additive only: the engine snapshot keeps its own schema-2 shape, and the
    // report still deserializes and validates with the extra fields.
    assert_eq!(snapshot["schema_version"].as_u64(), Some(2));
    assert!(snapshot.get("ranking").is_some());
    let report: seeky_eval::Report = serde_json::from_value(results).unwrap();
    report.validate().unwrap();
}

/// SPEC-0010-R3: an out-of-range ranking value stops the run before a query.
#[test]
fn out_of_range_ranking_config_fails_before_search() {
    let fixture = support::build();
    let data = fixture.data_dir("ranking-range");
    let mut ranking = lexical_only_ranking();
    ranking["fusion"]["k"] = json!(0.0);
    let config_path = ranking_config_file(&fixture, "lexical-bad.json", false, &ranking);
    let config = environment::load_run_config(&config_path).expect("shape loads");
    let Err(failure) = EngineAdapter::open(&data, &config) else {
        panic!("an out-of-range fusion.k must be rejected");
    };
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("fusion.k"), "{}", failure.message);
}

/// SPEC-0003-R16
#[test]
fn semantic_changes_change_config_hash() {
    let fixture = support::build();
    let data = fixture.data_dir("config-hash");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("config-hash-index"),
    );
    let config = environment::load_run_config(&fixture.config("default.json")).unwrap();
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let snapshot = adapter.engine().config_snapshot().unwrap().canonical_json();
    let readers = adapter.readers();
    adapter.shutdown().unwrap();
    let settings = dev_settings();
    let first = environment::combined_config(&snapshot, &config, Some(&settings), &[], &readers)
        .unwrap()
        .sha256();
    let changed = environment::combined_config(
        &snapshot,
        &RunConfig {
            name: "other".into(),
            backend: "cpu".into(),
            semantic: false,
            measured_auto: false,
            ranking: None,
        },
        Some(&settings),
        &[],
        &readers,
    )
    .unwrap()
    .sha256();
    assert_ne!(first, changed);
}

/// SPEC-0003-R32
#[test]
fn filters_are_applied_exactly_and_reported() {
    let fixture = support::build();
    let data = fixture.data_dir("filter");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("filter-index"),
    );
    let output = fixture.output("filter");
    eval(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &output,
        None,
    );
    let results = read_json(&output.join("results.json"));
    assert_eq!(results["quality"]["filter_mode"], "pushdown");
    let trec = std::fs::read_to_string(output.join("run.trec")).unwrap();
    let filtered: Vec<&str> = trec
        .lines()
        .filter(|line| line.starts_with("q4 "))
        .collect();
    assert!(!filtered.is_empty(), "q4 has no rows");
    for line in filtered {
        assert_eq!(line.split(' ').nth(2).unwrap(), "d4", "{line}");
    }
}

/// SPEC-0003-R32
#[test]
fn unsupported_filter_metadata_is_an_error() {
    let fixture = support::build();
    let data = fixture.data_dir("bad-filter");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("bad-filter-index"),
    );
    support::add_dev_query(
        &fixture,
        "q5",
        "needle alpha",
        serde_json::json!({"min_size": 10}),
    );
    let paths = BenchPaths::at(fixture.root.clone());
    let failure = run(
        &paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "dev",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.output("bad-filter").to_str().unwrap(),
        ],
    )
    .expect_err("unsupported filter");
    assert_eq!(failure.code, 3);
    assert!(failure.message.contains("SCHEMA"), "{}", failure.message);
    assert!(
        !failure.message.contains(fixture.root.to_str().unwrap()),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R32: an `ext:` filter in the text of a query is applied to the
/// candidates after retrieval. When the candidate list was full, a matching
/// document can be beyond it. The filter is part of the search of the
/// application, so the run goes on, the match counts as not found, and the
/// record says that the list was cut.
#[test]
fn post_filtering_does_not_hide_truncated_depth() {
    let fixture = support::build();
    support::add_dev_query(&fixture, "q5", "needle alpha ext:md", Value::Null);
    let paths = BenchPaths::at(fixture.root.clone());
    let finds_the_match = |output: &Path| {
        std::fs::read_to_string(output.join("run.trec"))
            .unwrap()
            .lines()
            .any(|line| line.starts_with("q5 ") && line.split(' ').nth(2) == Some("d4"))
    };
    let eval_with_lexical_depth = |name: &str, depth: u64| {
        let mut ranking = lexical_only_ranking();
        ranking["candidate"]["lexical"] = json!(depth);
        let config = ranking_config_file(&fixture, &format!("{name}.json"), false, &ranking);
        let data = fixture.data_dir(name);
        index(
            &fixture,
            &data,
            &config,
            &fixture.output(&format!("{name}-index")),
        );
        let output = fixture.output(name);
        let outcome = run(
            &paths,
            &[
                "eval",
                "--corpus",
                "tiny",
                "--split",
                "dev",
                "--config",
                config.to_str().unwrap(),
                "--data-dir",
                data.to_str().unwrap(),
                "--output",
                output.to_str().unwrap(),
            ],
        );
        (outcome, output)
    };

    // Every candidate fits: the filter keeps the one Markdown match, and the
    // report says that the filter was applied to returned hits.
    let (outcome, output) = eval_with_lexical_depth("whole-depth", 200);
    outcome.expect("eval with every candidate");
    let results = read_json(&output.join("results.json"));
    assert_eq!(results["quality"]["filter_mode"], "post");
    assert_eq!(results["quality"].get("cut_before_filter"), None);
    assert!(finds_the_match(&output));
    let line = "a typed filter acted after the candidates were cut: \
                a match beyond the cut counts as not found.";
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(!summary.contains(line), "{summary}");

    // One candidate: the list is cut before the filter, and the match is lost.
    let (outcome, output) = eval_with_lexical_depth("cut-depth", 1);
    outcome.expect("a typed filter does not stop the run");
    let results = read_json(&output.join("results.json"));
    assert_eq!(results["quality"]["cut_before_filter"], 1);
    assert!(!finds_the_match(&output));
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(
        summary.contains(&format!("- In 1 questions {line}")),
        "{summary}"
    );
}

/// SPEC-0003-R15
#[test]
fn perf_writes_a_not_budget_eligible_report() {
    let fixture = support::build();
    let data = fixture.data_dir("perf");
    index(
        &fixture,
        &data,
        &fixture.config("default.json"),
        &fixture.output("perf-index"),
    );
    let paths = BenchPaths::at(fixture.root.clone());
    let output = fixture.output("perf");
    run(
        &paths,
        &[
            "perf",
            "--corpus",
            "tiny",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--suite",
            "resources",
        ],
    )
    .expect("perf resources suite");
    let report = read_json(&output.join("results.json"));
    assert_eq!(report["kind"], "performance");
    assert_eq!(report["performance"]["qualifies_for_budget"], false);
    assert_eq!(report["performance"]["search"], serde_json::json!([]));
    assert!(output.join("config.snapshot.json").is_file());
    assert!(output.join("checksums.sha256").is_file());
}

// ---------------------------------------------------------------------------
// SPEC-0003-R40: an SDC tree must carry its declared `modified_at` mtimes.
// ---------------------------------------------------------------------------

/// `2020-01-01T00:00:00Z`, the instant the smoke gate used to pin every file to.
const PINNED_SECONDS: u64 = 1_577_836_800;

fn set_mtime(path: &Path, seconds: u64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(time)
                .set_accessed(time),
        )
        .unwrap();
}

fn pin_tree(dir: &Path, seconds: u64) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            pin_tree(&path, seconds);
        } else {
            set_mtime(&path, seconds);
        }
    }
}

fn index_corpus(fixture: &support::Fixture, corpus: &str, name: &str) -> Result<(), Failure> {
    let paths = BenchPaths::at(fixture.root.clone());
    run(
        &paths,
        &[
            "index",
            "--corpus",
            corpus,
            "--data-dir",
            fixture.data_dir(name).to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            fixture.output(name).to_str().unwrap(),
        ],
    )
}

/// Nothing may be created when `index` refuses the corpus.
fn assert_nothing_created(fixture: &support::Fixture, name: &str) {
    let data = fixture.data_dir(name);
    assert!(
        !data.exists() || std::fs::read_dir(&data).unwrap().next().is_none(),
        "data directory content was created"
    );
    assert!(!fixture.output(name).exists(), "--output was created");
}

/// Use the manifest-only path (no published judgment set), where `index` reads
/// `corpus.jsonl` without the dataset loader's hash checks.
fn drop_judgment_set(fixture: &support::Fixture) {
    std::fs::remove_file(support::sdc::qrels_dir(fixture).join("judgment-set.json")).unwrap();
}

fn edit_corpus_row(fixture: &support::Fixture, index: usize, edit: impl Fn(&mut Value)) {
    let path = support::sdc::corpus_dir(fixture).join("corpus.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut row: Value = serde_json::from_str(&lines[index]).unwrap();
    edit(&mut row);
    lines[index] = serde_json::to_string(&row).unwrap();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
}

/// SPEC-0003-R40
#[test]
fn index_rejects_sdc_tree_without_declared_mtimes() {
    let fixture = support::sdc::build();
    pin_tree(&support::sdc::corpus_dir(&fixture), PINNED_SECONDS);
    let failure = index_corpus(&fixture, "sdc-smoke", "pinned").unwrap_err();
    assert_eq!(failure.code, 3, "{}", failure.message);
    let message = &failure.message;
    assert!(message.contains("CORPUS_MTIME_MISMATCH"), "{message}");
    let counts = message
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(3)
        .find(|window| window[1] == "of")
        .map(|window| (window[0].to_string(), window[2].to_string()))
        .expect("an '<n> of <m>' count");
    assert_eq!(counts.0, counts.1, "every pinned file differs: {message}");
    assert!(counts.0.parse::<usize>().unwrap() > 0, "{message}");
    assert!(
        message.contains(
            "PYTHONPATH=tools/sdc-generator python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-smoke"
        ),
        "{message}"
    );
    assert_nothing_created(&fixture, "pinned");
}

/// SPEC-0003-R40
#[test]
fn index_accepts_sdc_tree_with_declared_mtimes() {
    let fixture = support::sdc::build();
    index_corpus(&fixture, "sdc-smoke", "declared").expect("index");
    assert!(fixture.output("declared").join("index.json").is_file());
}

/// SPEC-0003-R40
#[test]
fn index_does_not_check_mtimes_for_beir_datasets() {
    let fixture = support::build();
    pin_tree(&fixture.dataset_dir(), PINNED_SECONDS);
    index_corpus(&fixture, "tiny", "beir").expect("index");
}

type RowEdit = fn(&mut Value);

/// SPEC-0003-R40
#[test]
fn index_rejects_sdc_row_with_missing_or_unparseable_modified_at() {
    let cases: [(&str, RowEdit); 3] = [
        ("missing", |row| {
            row["metadata"]
                .as_object_mut()
                .unwrap()
                .remove("modified_at");
        }),
        ("unparseable", |row| {
            row["metadata"]["modified_at"] = json!("not-a-date");
        }),
        ("not a string", |row| {
            row["metadata"]["modified_at"] = json!(20240101);
        }),
    ];
    for (case, edit) in cases {
        let fixture = support::sdc::build();
        drop_judgment_set(&fixture);
        edit_corpus_row(&fixture, 1, edit);
        let failure = index_corpus(&fixture, "sdc-smoke", "malformed").unwrap_err();
        assert_eq!(failure.code, 3, "{case}: {}", failure.message);
        assert!(
            failure.message.contains("modified_at"),
            "{case}: {}",
            failure.message
        );
        assert!(
            failure.message.contains("line 2"),
            "{case}: {}",
            failure.message
        );
        assert_nothing_created(&fixture, "malformed");
    }
}

/// SPEC-0003-R40
#[test]
fn index_rejects_sdc_tree_with_a_missing_declared_file() {
    let fixture = support::sdc::build();
    drop_judgment_set(&fixture);
    let corpus = support::sdc::corpus_dir(&fixture);
    let text = std::fs::read_to_string(corpus.join("corpus.jsonl")).unwrap();
    let first: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let relative = first["metadata"]["relative_path"].as_str().unwrap();
    std::fs::remove_file(corpus.join(relative)).unwrap();
    let failure = index_corpus(&fixture, "sdc-smoke", "missing").unwrap_err();
    assert_eq!(failure.code, 3, "{}", failure.message);
    assert!(failure.message.contains("missing"), "{}", failure.message);
    assert!(failure.message.contains("line 1"), "{}", failure.message);
    assert_nothing_created(&fixture, "missing");
}

/// Publish the SDC fixture again with these questions without an answer in
/// `dev` (SPEC-0004-R32), and commit it.
fn publish_unanswered(fixture: &support::Fixture, questions: &[(&str, &str)]) {
    let qrels = support::sdc::qrels_dir(fixture);
    let rows: String = questions
        .iter()
        .map(|(id, text)| {
            let row = json!({
                "_id": id,
                "text": text,
                "language": "en",
                "kind": "no_answer",
                "reason": "subject_missing",
                "split": "dev",
                "provenance": {
                    "drafted_by": "human:reviewer-a",
                    "verified_by": ["human:reviewer-a"],
                    "state": "verified",
                    "adjudicated_by": null
                }
            });
            format!("{row}\n")
        })
        .collect();
    support::write(&qrels.join("negative_queries.dev.jsonl"), &rows);
    support::write(&qrels.join("negative_queries.test.jsonl"), "");
    support::sdc::write_judgment_manifest(fixture, |manifest| {
        manifest["negative_query_counts"] = json!({"dev": questions.len(), "test": 0});
        for name in ["negative_queries.dev.jsonl", "negative_queries.test.jsonl"] {
            manifest["file_sha256"][name] = json!(support::sha256_file(&qrels.join(name)));
        }
    });
    support::sdc::commit(fixture, "questions without an answer");
}

/// One data directory of the SDC fixture, indexed for lexical search.
struct Sdc {
    fixture: support::Fixture,
    data: PathBuf,
}

impl Sdc {
    fn indexed() -> Self {
        let fixture = support::sdc::build();
        index_corpus(&fixture, "sdc-smoke", "sdc").expect("index");
        let data = fixture.data_dir("sdc");
        Self { fixture, data }
    }

    fn eval(&self, name: &str, config: &Path, more: &[&str]) -> PathBuf {
        let output = self.fixture.output(name);
        let mut values = vec![
            "eval",
            "--corpus",
            "sdc-smoke",
            "--split",
            "dev",
            "--config",
            config.to_str().unwrap(),
            "--data-dir",
            self.data.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ];
        values.extend(more);
        run(&BenchPaths::at(self.fixture.root.clone()), &values).expect("eval");
        output
    }
}

/// What the lexical engine shows: nothing; the one file with the word; a file
/// that only starts with it; and the same with a typed filter, whose `txt` is
/// in every file name and does not count.
const UNANSWERED: [(&str, &str); 4] = [
    ("none-1", "zeppelin orbital"),
    ("none-2", "ANCHOR zeppelin"),
    ("none-3", "harb zeppelin"),
    ("none-4", "harb ext:txt"),
];

// SPEC-0004-R32
#[test]
fn questions_without_an_answer_never_enter_an_average() {
    let sdc = Sdc::indexed();
    let config = sdc.fixture.config("default.json");
    let without = sdc.eval("without", &config, &[]);
    publish_unanswered(&sdc.fixture, &UNANSWERED);
    let with = sdc.eval("with", &config, &[]);

    let read = |output: &Path| read_json(&output.join("results.json"));
    let (before, mut after) = (read(&without), read(&with));
    assert_eq!(before["quality"].get("without_answer"), None);
    let counted = after["quality"]
        .as_object_mut()
        .unwrap()
        .remove("without_answer")
        .expect("the record counts the questions");
    assert_eq!(
        counted,
        json!({
            "questions": 4,
            "empty_lists": 1,
            "files_shown": 0.75,
            "files_without_a_word": 0.5
        })
    );
    // Metrics, means, groups, and rows are the ones of the set without them.
    assert_eq!(after["quality"], before["quality"]);
    for field in [
        "query_count",
        "distinct_questions",
        "kinds",
        "query_set_sha256",
    ] {
        assert_eq!(after["dataset"][field], before["dataset"][field], "{field}");
    }
    for name in ["run.trec", "run.passages.trec"] {
        let text = std::fs::read_to_string(with.join(name)).unwrap();
        assert_eq!(
            text,
            std::fs::read_to_string(without.join(name)).unwrap(),
            "{name}"
        );
        assert!(!text.contains("none-"), "{name}");
    }
    let summary = std::fs::read_to_string(with.join("summary.md")).unwrap();
    assert!(
        summary.contains("| 4 | 1 | 0.750000 | 0.500000 |"),
        "{summary}"
    );
}

/// SPEC-0004-R32: `eval --baseline`, `compare`, and `compare --pair` show both
/// sides. Records of other questions without an answer are of another set.
#[test]
fn a_comparison_shows_what_both_sides_show_for_questions_without_an_answer() {
    let sdc = Sdc::indexed();
    publish_unanswered(&sdc.fixture, &[("none-1", "notes zeppelin")]);
    // One lexical candidate shows one file where 200 show all eight.
    let config = |name: &str, depth: u64| {
        let mut ranking = lexical_only_ranking();
        ranking["candidate"]["lexical"] = json!(depth);
        ranking_config_file(&sdc.fixture, &format!("{name}.json"), false, &ranking)
    };
    let (wide, narrow) = (config("wide", 200), config("narrow", 1));
    support::sdc::commit(&sdc.fixture, "configurations");
    let baseline = sdc.eval("wide", &wide, &[]).join("results.json");
    let baseline = baseline.to_str().unwrap();
    let narrow_output = sdc.eval("narrow", &narrow, &["--baseline", baseline]);
    let candidate = narrow_output.join("results.json");
    let candidate = candidate.to_str().unwrap();

    let side = |files_shown: f64| {
        json!({
            "questions": 1,
            "empty_lists": 0,
            "files_shown": files_shown,
            "files_without_a_word": 0.0
        })
    };
    let entry =
        |set: &str| json!({"judgment_set_id": set, "baseline": side(8.0), "candidate": side(1.0)});
    let line = |set: &str| {
        format!("| {set} | 1 → 1 | 0 → 0 | 8.000000 → 1.000000 | 0.000000 → 0.000000 |")
    };
    let compare = |name: &str, values: &[&str]| {
        let output = sdc.fixture.output(name);
        let mut args = vec!["compare", "--output", output.to_str().unwrap()];
        args.extend(values);
        run(&BenchPaths::at(sdc.fixture.root.clone()), &args).map(|()| output)
    };
    let shown = |output: &Path, sets: &[&str]| {
        let report = read_json(&output.join("results.json"));
        let entries: Vec<Value> = sets.iter().map(|set| entry(set)).collect();
        assert_eq!(report["comparisons"][0]["without_answer"], json!(entries));
        let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
        for set in sets {
            assert!(summary.contains(&line(set)), "{summary}");
        }
        report
    };

    shown(&narrow_output, &["sdc-smoke-v1"]);
    let output = compare("two", &["--baseline", baseline, "--candidate", candidate]).unwrap();
    let report = shown(&output, &["sdc-smoke-v1"]);
    // No gate reads them: there is Q2 and nothing else.
    assert_eq!(report["gates"].as_array().unwrap().len(), 1);
    assert_eq!(report["gates"][0]["id"], "Q2");

    // The same records under the name of another set, to have two sets.
    let other = |record: &str, name: &str| {
        let mut report = read_json(Path::new(record));
        report["dataset"]["judgment_set_id"] = json!("other-v1");
        let path = sdc.fixture.work.join(name);
        std::fs::write(&path, serde_json::to_string(&report).unwrap()).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let first = format!("{baseline},{candidate}");
    let second = format!(
        "{},{}",
        other(baseline, "other-baseline.json"),
        other(candidate, "other-candidate.json")
    );
    let output = compare("pairs", &["--pair", &first, "--pair", &second]).unwrap();
    shown(&output, &["sdc-smoke-v1", "other-v1"]);

    publish_unanswered(&sdc.fixture, &[("none-1", "notes zeppelins")]);
    let changed = sdc.eval("changed", &narrow, &[]).join("results.json");
    let changed = changed.to_str().unwrap();
    for values in [
        vec!["--baseline", baseline, "--candidate", changed],
        vec!["--pair", &format!("{baseline},{changed}")],
    ] {
        let failure = compare("refused", &values).expect_err("other questions");
        assert!(
            failure.message.contains("STATS_INPUT_MISMATCH"),
            "{}",
            failure.message
        );
    }
}
