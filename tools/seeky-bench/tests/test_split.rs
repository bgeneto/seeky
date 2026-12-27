//! SPEC-0003 R21 acceptance tests: test confirmation and exposure.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::{self, BenchPaths, CorpusKind};
use seeky_bench::engine::EngineAdapter;
use seeky_bench::environment::{self, EvaluationSettings};
use seeky_bench::gate;
use seeky_bench::{DEFAULT_LIMIT, DEFAULT_METRICS, DEFAULT_SEED, Failure, run_with_paths};
use seeky_eval::{EvaluationConfiguration, Split};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn run(paths: &BenchPaths, values: &[&str]) -> Result<(), Failure> {
    run_with_paths(paths, args(values))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

struct Prepared {
    paths: BenchPaths,
    data: PathBuf,
    config_path: PathBuf,
    config_hash: String,
    confirmation: PathBuf,
    output: PathBuf,
}

fn settings() -> EvaluationSettings {
    EvaluationSettings {
        split: Split::Test,
        configuration: EvaluationConfiguration::Default,
        limit: DEFAULT_LIMIT,
        metrics: DEFAULT_METRICS.iter().map(|id| (*id).to_string()).collect(),
        seed: DEFAULT_SEED.to_string(),
    }
}

fn prepare(fixture: &support::Fixture) -> Prepared {
    let paths = BenchPaths::at(fixture.root.clone());
    let data = fixture.data_dir("test");
    run(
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
            fixture.output("test-index").to_str().unwrap(),
        ],
    )
    .expect("index");

    let corpus = corpus::resolve(&paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let config_path = fixture.config("default.json");
    let config = environment::load_run_config(&config_path).unwrap();
    let adapter = EngineAdapter::open(&data, &config).expect("open");
    let config_hash = adapter
        .measured_system(&config, Some(&settings()), adapter.readers())
        .unwrap()
        .info
        .config_hash;
    adapter.shutdown().unwrap();

    let confirmation = fixture.work.join("confirmation.json");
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
                    "limit": DEFAULT_LIMIT,
                    "metrics": DEFAULT_METRICS,
                    "seed": DEFAULT_SEED,
                },
            }))
            .unwrap()
        ),
    );

    Prepared {
        paths,
        data,
        config_path,
        config_hash,
        confirmation,
        output: fixture.work.join("test-out"),
    }
}

fn test_eval(
    fixture: &support::Fixture,
    prepared: &Prepared,
    confirmation: &Path,
) -> Result<(), Failure> {
    run(
        &prepared.paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--purpose",
            "confirm",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            prepared.data.to_str().unwrap(),
            "--output",
            prepared.output.to_str().unwrap(),
            "--confirmation",
            confirmation.to_str().unwrap(),
        ],
    )
}

/// SPEC-0003-R21
#[test]
fn test_eval_requires_confirmation_and_clean_tree() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let failure = run(
        &prepared.paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "test",
            "--purpose",
            "confirm",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            prepared.data.to_str().unwrap(),
            "--output",
            prepared.output.to_str().unwrap(),
        ],
    )
    .expect_err("missing confirmation");
    assert_eq!(failure.code, 2);

    // A dirty tree fails before any engine work.
    support::write(&fixture.root.join("untracked.txt"), "dirty\n");
    let failure = test_eval(&fixture, &prepared, &prepared.confirmation).expect_err("dirty tree");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("working tree is dirty"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R21
#[test]
fn test_exposure_is_written_before_first_query() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let paths = prepared.paths.clone();
    let corpus = corpus::resolve(&paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let started = gate::begin_test_run(
        &paths,
        &corpus,
        &dataset,
        &prepared.confirmation,
        &prepared.config_path,
        &prepared.config_hash,
        &settings(),
        &prepared.output,
    )
    .expect("begin exposure");
    let exposure = read_json(&prepared.output.join("exposure.json"));
    assert_eq!(exposure["state"], "started");
    assert_eq!(exposure["confirmation_id"], "confirmation-1");
    let ledger = std::fs::read_to_string(fixture.root.join("bench/exposures/tiny.jsonl")).unwrap();
    assert_eq!(ledger.lines().count(), 1);
    assert!(ledger.contains("\"state\":\"started\""));

    let completed = gate::complete_test_run(&paths, &started, &prepared.config_hash)
        .expect("complete exposure");
    assert_eq!(completed["state"], "completed");
    let exposure = read_json(&prepared.output.join("exposure.json"));
    assert_eq!(exposure["state"], "completed");
    let ledger = std::fs::read_to_string(fixture.root.join("bench/exposures/tiny.jsonl")).unwrap();
    assert_eq!(ledger.lines().count(), 2);
}

/// SPEC-0003-R21
#[test]
fn test_rejects_new_or_modified_configs() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let mut confirmation = read_json(&prepared.confirmation);
    confirmation["systems"][0]["config_hash"] = json!("b".repeat(64));
    let modified = fixture.work.join("modified-confirmation.json");
    support::write(
        &modified,
        &format!("{}\n", serde_json::to_string_pretty(&confirmation).unwrap()),
    );
    let failure = test_eval(&fixture, &prepared, &modified).expect_err("modified config");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("not declared"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R21
#[test]
fn completed_confirmation_cannot_rerun() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    test_eval(&fixture, &prepared, &prepared.confirmation).expect("first test eval");
    let exposure = read_json(&prepared.output.join("exposure.json"));
    assert_eq!(exposure["state"], "completed");
    // The exposure ledger is committed by the operator before the next run.
    support::commit_all(&fixture, "exposure");
    let failure = test_eval(&fixture, &prepared, &prepared.confirmation).expect_err("rerun");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("completed confirmation"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R21
#[test]
fn test_resume_requires_same_confirmation_and_configs() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let corpus = corpus::resolve(&prepared.paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let _started = gate::begin_test_run(
        &prepared.paths,
        &corpus,
        &dataset,
        &prepared.confirmation,
        &prepared.config_path,
        &prepared.config_hash,
        &settings(),
        &prepared.output,
    )
    .expect("begin");
    let failure = gate::begin_test_run(
        &prepared.paths,
        &corpus,
        &dataset,
        &prepared.confirmation,
        &prepared.config_path,
        &prepared.config_hash,
        &settings(),
        &prepared.output,
    )
    .expect_err("already started");
    assert_eq!(failure.code, 3);
    assert!(
        failure.message.contains("already started"),
        "{}",
        failure.message
    );
}

/// Give the SDC fixture a test split that nobody has read: the dev questions
/// and judgments again, and two configurations that rank differently.
fn add_unexposed_test_split(fixture: &support::Fixture) {
    let qrels = support::sdc::qrels_dir(fixture);
    let mut files = Vec::new();
    for (dev, test) in [
        ("queries.dev.jsonl", "queries.test.jsonl"),
        ("qrels.dev.documents.jsonl", "qrels.test.documents.jsonl"),
        ("qrels.dev.passages.jsonl", "qrels.test.passages.jsonl"),
    ] {
        let text = std::fs::read_to_string(qrels.join(dev))
            .unwrap()
            .replace("\"split\":\"dev\"", "\"split\":\"test\"");
        support::write(&qrels.join(test), &text);
        files.push((test, support::sha256_text(&text)));
    }
    support::sdc::write_judgment_manifest(fixture, |manifest| {
        let queries = manifest["query_counts"]["dev"].clone();
        manifest["query_counts"]["test"] = queries;
        for (name, hash) in &files {
            manifest["file_sha256"][name] = json!(hash);
        }
        manifest["query_file_sha256"]["test"] = json!(files[0].1);
        manifest["test_exposure"] = json!("unexposed");
    });
    support::write(
        &fixture.config("candidate.json"),
        "{\"schema_version\":1,\"name\":\"default\",\"backend\":\"cpu\",\"semantic\":false,\
         \"ranking\":{\"candidate\":{\"lexical\":1,\"filename\":0,\"dense\":0}}}\n",
    );
    support::sdc::commit(fixture, "test split");
}

/// SPEC-0003-R21: one `eval` runs one system, and the confirmation is complete
/// only after each declared system has run.
#[test]
fn the_second_declared_system_runs_after_the_first_completed() {
    let fixture = support::sdc::build();
    add_unexposed_test_split(&fixture);
    let paths = BenchPaths::at(fixture.root.clone());
    let data = fixture.data_dir("sdc");
    let data = data.to_str().unwrap();
    let configs = [
        ("baseline", "default.json"),
        ("candidate", "candidate.json"),
    ];
    run(
        &paths,
        &[
            "index",
            "--corpus",
            "sdc-smoke",
            "--data-dir",
            data,
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            fixture.output("sdc-index").to_str().unwrap(),
        ],
    )
    .expect("index");

    let corpus = corpus::resolve(&paths, "sdc-smoke", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let systems: Vec<Value> = configs
        .iter()
        .map(|(role, file)| {
            let config = environment::load_run_config(&fixture.config(file)).unwrap();
            let adapter = EngineAdapter::open(Path::new(data), &config).expect("open");
            let config_hash = adapter
                .measured_system(&config, Some(&settings()), adapter.readers())
                .unwrap()
                .info
                .config_hash;
            adapter.shutdown().unwrap();
            json!({
                "system_id": role,
                "config_path": format!("bench/configs/{file}"),
                "config_hash": config_hash,
                "role": role,
            })
        })
        .collect();
    assert_ne!(systems[0]["config_hash"], systems[1]["config_hash"]);
    let confirmation = fixture.work.join("confirmation.json");
    support::write(
        &confirmation,
        &json!({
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
            "systems": systems,
            "gates": ["Q1", "Q2"],
            "evaluation": {
                "limit": DEFAULT_LIMIT,
                "metrics": DEFAULT_METRICS,
                "seed": DEFAULT_SEED,
            },
        })
        .to_string(),
    );
    let eval = |file: &str, output: &str| {
        run(
            &paths,
            &[
                "eval",
                "--corpus",
                "sdc-smoke",
                "--split",
                "test",
                "--purpose",
                "confirm",
                "--config",
                fixture.config(file).to_str().unwrap(),
                "--data-dir",
                data,
                "--output",
                fixture.output(output).to_str().unwrap(),
                "--confirmation",
                confirmation.to_str().unwrap(),
            ],
        )
    };
    let exposure =
        |output: &str| read_json(&fixture.output(output).join("exposure.json"))["state"].clone();
    let ledger = fixture.root.join("bench/exposures/sdc-smoke.jsonl");
    let marker = support::sdc::qrels_dir(&fixture).join("judgment-set.json");

    eval("default.json", "baseline").expect("first system");
    assert_eq!(exposure("baseline"), "started");
    assert_eq!(read_json(&marker)["test_exposure"], "exposed");
    // The operator commits the ledger and the marker between two runs.
    support::sdc::commit(&fixture, "baseline exposure");

    eval("candidate.json", "candidate").expect("second system");
    assert_eq!(exposure("candidate"), "completed");
    let rows = std::fs::read_to_string(&ledger).unwrap();
    for system in ["baseline", "candidate"] {
        let of_system = format!("\"system_id\":\"{system}\"");
        assert!(
            rows.lines()
                .any(|row| row.contains(&of_system) && row.contains("\"state\":\"completed\"")),
            "{rows}"
        );
    }
    let report = |output: &str| fixture.output(output).join("results.json");
    assert_eq!(
        read_json(&report("baseline"))["dataset"]["judgment_set_hash"],
        read_json(&report("candidate"))["dataset"]["judgment_set_hash"]
    );
    run(
        &paths,
        &[
            "compare",
            "--baseline",
            report("baseline").to_str().unwrap(),
            "--candidate",
            report("candidate").to_str().unwrap(),
            "--output",
            fixture.output("comparison").to_str().unwrap(),
        ],
    )
    .expect("the two systems of a confirmation are a pair");

    support::sdc::commit(&fixture, "candidate exposure");
    for (_, file) in configs {
        let failure = eval(file, "rerun").expect_err("rerun");
        assert_eq!(failure.code, 3);
        assert!(
            failure.message.contains("completed confirmation"),
            "{}",
            failure.message
        );
    }
    assert_eq!(std::fs::read_to_string(&ledger).unwrap(), rows);
}

/// SPEC-0003-R21: what may still see the test split is what was declared
/// before the first run.
#[test]
fn a_changed_declaration_cannot_finish_a_confirmation() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let corpus = corpus::resolve(&prepared.paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let candidate_hash = "b".repeat(64);
    let mut declared = read_json(&prepared.confirmation);
    declared["systems"].as_array_mut().unwrap().push(json!({
        "system_id": "candidate",
        "config_path": "bench/configs/other.json",
        "config_hash": candidate_hash,
        "role": "candidate",
    }));
    let declare = |value: &Value| support::write(&prepared.confirmation, &value.to_string());
    let begin = |file: &str, hash: &str| {
        gate::begin_test_run(
            &prepared.paths,
            &corpus,
            &dataset,
            &prepared.confirmation,
            &fixture.config(file),
            hash,
            &settings(),
            &prepared.output,
        )
    };
    declare(&declared);
    let started = begin("default.json", &prepared.config_hash).expect("baseline");
    gate::complete_test_run(&prepared.paths, &started, &prepared.config_hash).expect("complete");
    let path = fixture.root.join("bench/exposures/tiny.jsonl");
    let rows = std::fs::read_to_string(&path).unwrap();
    let refused = |hash: &str| {
        let ledger = std::fs::read_to_string(&path).unwrap();
        let failure = begin("other.json", hash).expect_err("changed declaration");
        assert_eq!(failure.code, 3);
        assert!(
            failure.message.contains("changed after its first run"),
            "{}",
            failure.message
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ledger);
    };

    // Another candidate than the one that was declared.
    let other_hash = "c".repeat(64);
    let mut changed = declared.clone();
    changed["systems"][1]["config_hash"] = json!(other_hash);
    declare(&changed);
    refused(&other_hash);

    // A ledger that names a configuration which the declaration does not.
    declare(&declared);
    support::write(&path, &rows.replace(&prepared.config_hash, &"d".repeat(64)));
    refused(&candidate_hash);

    support::write(&path, &rows);
    begin("other.json", &candidate_hash).expect("the declared candidate");
}

/// A declaration of two systems over the `tiny` fixture.
struct TwoSystems {
    fixture: support::Fixture,
    prepared: Prepared,
    corpus: corpus::Corpus,
    dataset: seeky_eval::Dataset,
    declared: Value,
    candidate_hash: String,
    ledger: PathBuf,
}

fn two_systems() -> TwoSystems {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let corpus = corpus::resolve(&prepared.paths, "tiny", false).unwrap();
    let dataset =
        corpus::load_dataset(&corpus, Split::Test, EvaluationConfiguration::Default, None).unwrap();
    let candidate_hash = "b".repeat(64);
    let mut declared = read_json(&prepared.confirmation);
    declared["systems"].as_array_mut().unwrap().push(json!({
        "system_id": "candidate",
        "config_path": "bench/configs/other.json",
        "config_hash": candidate_hash,
        "role": "candidate",
    }));
    support::write(&prepared.confirmation, &declared.to_string());
    let ledger = fixture.root.join("bench/exposures/tiny.jsonl");
    TwoSystems {
        fixture,
        prepared,
        corpus,
        dataset,
        declared,
        candidate_hash,
        ledger,
    }
}

impl TwoSystems {
    /// Start one of the two declared systems under `confirmation`.
    fn begin(&self, confirmation: &Path, system: &str) -> Result<gate::StartedExposure, Failure> {
        let (file, hash) = match system {
            "baseline" => ("default.json", &self.prepared.config_hash),
            _ => ("other.json", &self.candidate_hash),
        };
        gate::begin_test_run(
            &self.prepared.paths,
            &self.corpus,
            &self.dataset,
            confirmation,
            &self.fixture.config(file),
            hash,
            &settings(),
            &self.prepared.output,
        )
    }

    fn complete(&self, started: &gate::StartedExposure, system: &str) {
        let hash = match system {
            "baseline" => &self.prepared.config_hash,
            _ => &self.candidate_hash,
        };
        gate::complete_test_run(&self.prepared.paths, started, hash).expect("complete");
    }

    fn rows(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.ledger)
            .unwrap()
            .lines()
            .map(|row| serde_json::from_str(row).unwrap())
            .collect()
    }

    /// The same declaration under another confirmation ID.
    fn copy_as(&self, id: &str) -> PathBuf {
        let mut copy = self.declared.clone();
        copy["confirmation_id"] = json!(id);
        let path = self.fixture.work.join(format!("{id}.json"));
        support::write(&path, &copy.to_string());
        path
    }
}

/// SPEC-0003-R21: a copy of a declaration under another ID does not read the
/// test split again while the first confirmation lacks a system.
#[test]
fn a_new_confirmation_waits_for_the_unfinished_one() {
    let two = two_systems();
    let first = &two.prepared.confirmation;
    let second = two.copy_as("confirmation-2");
    let refused = || {
        let ledger = std::fs::read_to_string(&two.ledger).unwrap();
        let failure = two.begin(&second, "baseline").expect_err("unfinished");
        assert_eq!(failure.code, 3);
        assert!(
            failure.message.starts_with("TEST_NOT_ALLOWED:")
                && failure.message.contains("confirmation-1 is not complete"),
            "{}",
            failure.message
        );
        assert_eq!(std::fs::read_to_string(&two.ledger).unwrap(), ledger);
    };

    let started = two.begin(first, "baseline").expect("baseline");
    refused();
    two.complete(&started, "baseline");
    drop(started);
    // The candidate has no row. The rows say that it was declared.
    refused();
    assert!(
        two.rows()
            .iter()
            .all(|row| row["systems"] == json!(["baseline", "candidate"])),
        "{:?}",
        two.rows()
    );

    let started = two.begin(first, "candidate").expect("candidate");
    refused();
    two.complete(&started, "candidate");
    drop(started);
    two.begin(&second, "baseline").expect("after the first one");

    // Rows of before the field: a confirmation declared what has a row.
    let without_field = |rows: &[Value]| {
        let text: String = rows
            .iter()
            .map(|row| {
                let mut row = row.clone();
                row.as_object_mut().unwrap().remove("systems");
                format!("{row}\n")
            })
            .collect();
        support::write(&two.ledger, &text);
    };
    let rows = two.rows();
    let third = two.copy_as("confirmation-3");
    without_field(&rows[..rows.len() - 1]);
    two.begin(&third, "baseline").expect("old rows, complete");
    without_field(&rows[..1]);
    let failure = two.begin(&third, "baseline").expect_err("old row, started");
    assert!(
        failure.message.contains("confirmation-1 is not complete"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R21: a run that failed after its exposure is resumed, and the
/// ledger shows that it started twice.
#[test]
fn a_failed_system_can_run_again_under_its_confirmation() {
    let two = two_systems();
    let confirmation = &two.prepared.confirmation;
    let refused = |reason: &str| {
        let ledger = std::fs::read_to_string(&two.ledger).unwrap();
        let failure = two.begin(confirmation, "baseline").expect_err(reason);
        assert_eq!(failure.code, 3);
        assert!(failure.message.contains(reason), "{}", failure.message);
        assert_eq!(std::fs::read_to_string(&two.ledger).unwrap(), ledger);
    };

    let started = two.begin(confirmation, "baseline").expect("first try");
    refused("another process still runs it");
    // The run fails: its process ends without a completion.
    drop(started);

    let mut changed = two.declared.clone();
    changed["gates"] = json!(["Q1"]);
    support::write(confirmation, &changed.to_string());
    refused("changed after its first run");
    support::write(confirmation, &two.declared.to_string());

    let started = two.begin(confirmation, "baseline").expect("second try");
    two.complete(&started, "baseline");
    drop(started);
    let states: Vec<Value> = two.rows().iter().map(|row| row["state"].clone()).collect();
    assert_eq!(states, ["started", "started", "completed"]);
    refused("completed confirmation");
}

/// SPEC-0003-R21: the hash that a declaration needs can be read from the
/// refusal.
#[test]
fn a_wrong_judgment_hash_names_both_values() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let mut confirmation = read_json(&prepared.confirmation);
    let needed = confirmation["dataset"]["judgment_set_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let wrong = "e".repeat(64);
    confirmation["dataset"]["judgment_set_hash"] = json!(wrong);
    let path = fixture.work.join("wrong-hash.json");
    support::write(&path, &confirmation.to_string());
    let failure = test_eval(&fixture, &prepared, &path).expect_err("wrong hash");
    assert_eq!(failure.code, 3);
    let expected = format!("judgment_set_hash: expected {needed}, the confirmation has {wrong}");
    assert!(failure.message.contains(&expected), "{}", failure.message);
    // Only what does not fit is named.
    assert!(
        !failure.message.contains("corpus_hash"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R21
#[test]
fn later_confirmation_does_not_rewrite_test_exposure() {
    let fixture = support::build();
    let judgment_dir = fixture.work.join("judgment");
    support::write(
        &judgment_dir.join("judgment-set.json"),
        "{\"judgment_set_id\":\"tiny-test\",\"test_exposure\":\"not-applicable\"}\n",
    );
    let corpus = seeky_bench::corpus::Corpus {
        id: "tiny".to_string(),
        kind: CorpusKind::Beir,
        root: fixture.root.clone(),
        manifest_path: fixture.root.join("bench/datasets/tiny/manifest.json"),
        roots: Vec::new(),
        root_labels: Vec::new(),
        code_enabled: false,
        visibility: "public".to_string(),
        judgment_dir: Some(judgment_dir.clone()),
    };
    gate::mark_test_exposure(&corpus).expect("first exposure");
    let first = std::fs::read_to_string(judgment_dir.join("judgment-set.json")).unwrap();
    assert!(first.contains("\"exposed\""));
    assert!(first.contains("\"judgment_set_id\""));
    gate::mark_test_exposure(&corpus).expect("later exposure");
    let second = std::fs::read_to_string(judgment_dir.join("judgment-set.json")).unwrap();
    assert_eq!(first, second);
}

/// SPEC-0003-R21
#[test]
fn malformed_confirmation_is_rejected() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    let malformed = fixture.work.join("malformed-confirmation.json");
    support::write(&malformed, "{\"schema_version\": 1}\n");
    let failure = test_eval(&fixture, &prepared, &malformed).expect_err("malformed");
    assert_eq!(failure.code, 2);
    assert!(
        failure.message.contains("invalid confirmation"),
        "{}",
        failure.message
    );
}

/// Run `index` and the search suite of `perf` on a corpus of the fixture.
fn index_and_perf(fixture: &support::Fixture, corpus: &str) {
    let paths = BenchPaths::at(fixture.root.clone());
    let data = fixture.data_dir(corpus);
    let config = fixture.config("default.json");
    run(
        &paths,
        &[
            "index",
            "--corpus",
            corpus,
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--output",
            fixture.output(&format!("{corpus}-index")).to_str().unwrap(),
        ],
    )
    .expect("index");
    run(
        &paths,
        &[
            "perf",
            "--corpus",
            corpus,
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--output",
            fixture.output(&format!("{corpus}-perf")).to_str().unwrap(),
            "--suite",
            "search",
            "--repetitions",
            "1",
        ],
    )
    .expect("perf");
}

/// SPEC-0003-R21, R28: `index` and `perf` work on the dev split only. The test
/// queries here cannot be loaded, so a command that tried to would fail.
#[test]
fn test_never_loads_queries_in_index_or_perf() {
    // BEIR: the loader checks the hash of every local file, so the test files
    // keep matching hashes and hold text that is not a query or a judgment.
    let beir = support::build();
    let dataset = beir.dataset_dir();
    let manifest_path = dataset.join("manifest.json");
    let mut manifest = read_json(&manifest_path);
    for relative in ["data/queries.test.jsonl", "data/qrels.test.tsv"] {
        let text = "not a test file\n";
        support::write(&dataset.join(relative), text);
        manifest["local_file_sha256"][relative] = json!(support::sha256_text(text));
    }
    support::write(&manifest_path, &manifest.to_string());
    let tiny = corpus::resolve(&BenchPaths::at(beir.root.clone()), "tiny", false).unwrap();
    corpus::load_dataset(&tiny, Split::Test, EvaluationConfiguration::Default, None)
        .expect_err("the test split cannot be loaded");
    index_and_perf(&beir, "tiny");

    // SDC: a directory in the place of each test file cannot be read at all.
    let sdc = support::sdc::build();
    for name in [
        "queries.test.jsonl",
        "qrels.test.documents.jsonl",
        "qrels.test.passages.jsonl",
    ] {
        std::fs::create_dir(support::sdc::qrels_dir(&sdc).join(name)).unwrap();
    }
    index_and_perf(&sdc, "sdc-smoke");
}

/// SPEC-0003-R21 (dry validation never touches test)
#[test]
fn dev_confirmation_purpose_is_a_dry_validation() {
    let fixture = support::build();
    let prepared = prepare(&fixture);
    run(
        &prepared.paths,
        &[
            "eval",
            "--corpus",
            "tiny",
            "--split",
            "dev",
            "--purpose",
            "confirm",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            prepared.data.to_str().unwrap(),
            "--output",
            prepared.output.to_str().unwrap(),
            "--confirmation",
            prepared.confirmation.to_str().unwrap(),
        ],
    )
    .expect("dry validation");
    assert!(!prepared.output.exists());
    assert!(!fixture.root.join("bench/exposures/tiny.jsonl").exists());
}
