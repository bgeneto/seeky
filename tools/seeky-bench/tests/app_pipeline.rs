//! SPEC-0003 R17, R18, R41, and R43 (ADR-0105): a run measures the search of
//! the application, and its record says which one it was.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::{Failure, run_with_paths};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use support::{Fixture, sdc};

fn run(fixture: &Fixture, values: &[&str]) -> Result<(), Failure> {
    let paths = BenchPaths::at(fixture.root.clone());
    let args = values.iter().map(|value| (*value).to_string()).collect();
    run_with_paths(&paths, args)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A lexical run configuration, with or without a `ranking` section.
fn config(fixture: &Fixture, name: &str, ranking: Option<Value>) -> PathBuf {
    let mut value = json!({
        "schema_version": 1, "name": name, "backend": "cpu", "semantic": false,
    });
    if let Some(ranking) = ranking {
        value["ranking"] = ranking;
    }
    let path = fixture.work.join(format!("{name}.json"));
    support::write(&path, &value.to_string());
    path
}

fn index(fixture: &Fixture, corpus: &str, config: &Path, extra: &[&str]) -> PathBuf {
    let data = fixture.data_dir("index");
    let output = fixture.output("index");
    let mut values = vec![
        "index",
        "--corpus",
        corpus,
        "--data-dir",
        data.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    values.extend(extra);
    run(fixture, &values).expect("index");
    data
}

/// Run `eval` and give the folder of its record.
fn eval(
    fixture: &Fixture,
    corpus: &str,
    config: &Path,
    data: &Path,
    name: &str,
    extra: &[&str],
) -> Result<PathBuf, Failure> {
    let output = fixture.work.join(name);
    let mut values = vec![
        "eval",
        "--corpus",
        corpus,
        "--split",
        "dev",
        "--config",
        config.to_str().unwrap(),
        "--data-dir",
        data.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    values.extend(extra);
    run(fixture, &values).map(|()| output)
}

fn compare(
    fixture: &Fixture,
    baseline: &Path,
    candidate: &Path,
    name: &str,
    extra: &[&str],
) -> Result<PathBuf, Failure> {
    let output = fixture.work.join(name);
    let mut values = vec![
        "compare",
        "--baseline",
        baseline.to_str().unwrap(),
        "--candidate",
        candidate.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    values.extend(extra);
    run(fixture, &values).map(|()| output)
}

/// A copy of a record with a change that an honest run could have written.
fn changed_record(
    fixture: &Fixture,
    record: &Path,
    name: &str,
    change: impl FnOnce(&mut Value),
) -> PathBuf {
    let mut value = read_json(record);
    value["system"]["system_id"] = json!(name);
    change(&mut value);
    let path = fixture.work.join(name).join("results.json");
    support::write(&path, &value.to_string());
    path
}

/// The harness has one place that starts a search, and it starts the session
/// of the application (SPEC-0003-R41).
#[test]
fn every_command_that_searches_runs_the_app_pipeline() {
    let mut started = Vec::new();
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            for other in [".search(", ".search_with(", ".search_ranked("] {
                assert!(!text.contains(other), "{name} starts a search by `{other}`");
            }
            for _ in text.matches(".start_search(") {
                started.push(name.clone());
            }
        }
    }
    assert_eq!(started, ["engine.rs"], "one place starts every search");

    // One run of each command. `ocr` needs an OCR pack, so its search side has
    // a test beside its code.
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let record = eval(&fixture, "tiny", &shipped, &data, "eval", &[]).expect("eval");
    let evaluated = read_json(&record.join("results.json"));
    assert_eq!(evaluated["system"]["pipeline"]["name"], "app");

    let output = fixture.work.join("perf");
    run(
        &fixture,
        &[
            "perf",
            "--corpus",
            "tiny",
            "--config",
            shipped.to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--suite",
            "search",
            "--repetitions",
            "1",
        ],
    )
    .expect("perf");
    let timed = read_json(&output.join("results.json"));
    assert_eq!(
        timed["system"]["pipeline"],
        evaluated["system"]["pipeline"].clone(),
        "a time and a quality of one configuration belong to one pipeline"
    );

    let candidates = fixture.work.join("candidates.json");
    support::write(
        &candidates,
        &json!({
            "schema_version": 1, "area": "embedder", "corpus": "tiny", "split": "dev",
            "limit": 100,
            "candidates": [{
                "id": "deployed", "revision": "r1", "variant": "fp32",
                "engine": "seeky-engine", "config": shipped, "data_dir": data,
            }],
        })
        .to_string(),
    );
    let output = fixture.work.join("bakeoff");
    run(
        &fixture,
        &[
            "bakeoff",
            "embedder",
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
    .expect("bakeoff");
    let deployed = read_json(&output.join("results.json"));
    assert_eq!(
        deployed["candidates"][0]["measured"]["system"]["pipeline"],
        evaluated["system"]["pipeline"]
    );

    let output = fixture.work.join("idle");
    run(
        &fixture,
        &[
            "idle",
            "--config",
            shipped.to_str().unwrap(),
            "--data-dir",
            fixture.work.join("idle-data").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--seconds",
            "0",
            "--samples",
            "0",
        ],
    )
    .expect("idle");
    // Its configuration has no split and no metrics, so its base hash differs.
    let mut waited = read_json(&output.join("idle.json"));
    waited["system"]["pipeline"]["base_config_hash"] =
        evaluated["system"]["pipeline"]["base_config_hash"].clone();
    assert_eq!(
        waited["system"]["pipeline"],
        evaluated["system"]["pipeline"]
    );
}

/// SPEC-0003-R18: the evaluator averages over every question of a run with
/// code, so the run has to ask them all. The harness asked only those that need
/// the code root, and the others counted as zero.
#[test]
fn a_code_enabled_run_asks_every_question() {
    let fixture = sdc::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "sdc-smoke", &shipped, &["--code-enabled"]);
    let record = eval(
        &fixture,
        "sdc-smoke",
        &shipped,
        &data,
        "eval",
        &["--code-enabled"],
    )
    .expect("eval");
    let results = read_json(&record.join("results.json"));
    let judged: BTreeSet<&str> = results["quality"]["per_query"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["query_id"].as_str().unwrap())
        .collect();
    let list = std::fs::read_to_string(record.join("run.trec")).unwrap();
    let asked: BTreeSet<&str> = list
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(judged.len(), 9 * sdc::PER_CATEGORY);
    assert_eq!(asked, judged, "every question that counts was asked");
}

/// SPEC-0003-R17: `perf` makes an index of its own for the times of indexing,
/// with the source code that the searched index has.
#[test]
fn perf_indexes_the_source_code_of_a_code_enabled_run() {
    let fixture = sdc::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "sdc-smoke", &shipped, &["--code-enabled"]);
    let output = fixture.work.join("perf");
    let mut values = vec!["perf", "--corpus", "sdc-smoke", "--code-enabled"];
    values.extend(["--suite", "indexing", "--config", shipped.to_str().unwrap()]);
    values.extend(["--data-dir", data.to_str().unwrap()]);
    values.extend(["--output", output.to_str().unwrap()]);
    run(&fixture, &values).expect("perf");
    let counts = read_json(&data.join("index.metadata.json"))["counts"].clone();
    let timed = read_json(&output.join("results.json"))["performance"]["indexing"].clone();
    let passages_of_a_file = |values: &Value, passages: &str, files: &str| {
        values[passages].as_f64().unwrap() / values[files].as_f64().unwrap()
    };
    let searched = passages_of_a_file(&counts, "chunks", "documents");
    let own = passages_of_a_file(&timed, "passages_per_s", "files_per_s");
    assert!((searched - own).abs() < 1e-6, "{counts} {timed}");
}

/// SPEC-0003-R32: the index lists its roots by path, so with source code the
/// code root comes first. A folder of a question is still looked up in the root
/// that holds it.
#[test]
fn a_code_enabled_run_looks_up_a_folder_in_the_root_that_holds_it() {
    let fixture = sdc::build_with_folder();
    let question = sdc::query_id(sdc::FOLDER_CATEGORY, 0);
    sdc::edit_jsonl(
        &fixture,
        "queries.dev.jsonl",
        sdc::FOLDER_CATEGORY * sdc::PER_CATEGORY,
        |row| {
            assert_eq!(row["_id"], json!(question));
            row["filters"] = json!({ "folder_prefix": sdc::FOLDER });
        },
    );
    sdc::commit(&fixture, "a question with a folder");
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "sdc-smoke", &shipped, &["--code-enabled"]);
    let record = eval(
        &fixture,
        "sdc-smoke",
        &shipped,
        &data,
        "eval",
        &["--code-enabled"],
    )
    .expect("eval");
    let list = std::fs::read_to_string(record.join("run.trec")).unwrap();
    let found: Vec<&str> = list
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|fields| fields[0] == question)
        .map(|fields| fields[2])
        .collect();
    // Every document has the word `notes`: only the filter leaves one.
    assert_eq!(found, [sdc::document_id(sdc::FOLDER_CATEGORY)]);
}

/// SPEC-0003-R17: the ranking changes no index, so one index serves every
/// variant of it.
#[test]
fn a_ranking_variant_uses_the_same_index() {
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let variant = config(
        &fixture,
        "depth-30",
        Some(json!({"candidate": {"lexical": 30}})),
    );
    eval(&fixture, "tiny", &variant, &data, "variant", &[]).expect("the same index");
    eval(&fixture, "tiny", &shipped, &data, "shipped", &[]).expect("and the shipped one");
}

/// SPEC-0003-R43
#[test]
fn the_record_names_the_pipeline_and_each_derived_set() {
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let record = eval(&fixture, "tiny", &shipped, &data, "shipped-run", &[]).expect("eval");
    let results = read_json(&record.join("results.json"));
    let pipeline = &results["system"]["pipeline"];
    let ranking = seeky_engine::RankingConfig::default();
    assert_eq!(pipeline["name"], "app");
    assert_eq!(pipeline["version"], seeky_engine::PIPELINE_VERSION);
    assert_eq!(pipeline["ranking"], "shipped");
    assert_eq!(pipeline["changed"], json!({}));
    assert_eq!(pipeline["ranking_version"], ranking.version);
    assert_eq!(pipeline["ranking_sha256"], ranking.sha256());
    // Every knob.
    assert_eq!(pipeline["ranking_config"], json!(ranking));
    let sets = pipeline["derived_sets"].as_array().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0]["name"], "common_terms");
    assert_eq!(sets[0]["version"].as_str().unwrap().len(), 64);
    let summary = std::fs::read_to_string(record.join("summary.md")).unwrap();
    assert!(summary.contains("Pipeline: `app` version"), "{summary}");

    let variant = config(
        &fixture,
        "depth-30",
        Some(json!({"candidate": {"lexical": 30}})),
    );
    let record = eval(&fixture, "tiny", &variant, &data, "variant-run", &[]).expect("eval");
    let other = read_json(&record.join("results.json"));
    let changed = &other["system"]["pipeline"];
    assert_eq!(changed["ranking"], "variant");
    assert_eq!(changed["changed"], json!({"candidate.lexical": 30}));
    assert_eq!(changed["base_config_hash"], pipeline["base_config_hash"]);
    assert_ne!(
        other["system"]["config_hash"],
        results["system"]["config_hash"]
    );
}

/// SPEC-0003-R43
#[test]
fn compare_names_the_ranking_knobs_that_differ() {
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let variant = config(
        &fixture,
        "variant",
        Some(json!({"candidate": {"lexical": 30}, "score": {"saturation": 0.5}})),
    );
    let baseline = eval(&fixture, "tiny", &shipped, &data, "baseline", &[]).expect("eval");
    // The same rule holds where a run compares itself with an older one.
    let baseline = baseline.join("results.json");
    let candidate = eval(
        &fixture,
        "tiny",
        &variant,
        &data,
        "candidate",
        &["--baseline", baseline.to_str().unwrap()],
    )
    .expect("eval")
    .join("results.json");
    let output = compare(&fixture, &baseline, &candidate, "compared", &[]).expect("compare");

    let sha = read_json(&baseline)["commit"]["sha"].clone();
    let shipped = seeky_engine::RankingConfig::default();
    let shipped_depth = json!(shipped.candidate.lexical);
    let shipped_saturation = json!(shipped.score.saturation);
    for report in [
        read_json(&candidate),
        read_json(&output.join("results.json")),
    ] {
        let comparison = &report["comparisons"][0];
        assert_eq!(
            comparison["ranking_knobs"],
            json!({
                "candidate.lexical": {"baseline": shipped_depth, "candidate": 30},
                "score.saturation": {"baseline": shipped_saturation, "candidate": 0.5},
            })
        );
        assert_eq!(comparison["commits"]["baseline"]["sha"], sha);
        assert_eq!(comparison["commits"]["candidate"]["sha"], sha);
    }
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    for text in [
        "candidate.lexical",
        &shipped_depth.to_string(),
        "score.saturation",
        sha.as_str().unwrap(),
        "ndcg_10",
    ] {
        assert!(summary.contains(text), "{text} is missing in {summary}");
    }
}

/// SPEC-0003-R43
#[test]
fn compare_refuses_two_pipelines_without_an_adr() {
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let baseline = eval(&fixture, "tiny", &shipped, &data, "baseline", &[])
        .expect("eval")
        .join("results.json");
    let other = "b".repeat(64);
    let reranker = |id: &str| {
        json!([{"id": id, "task": "reranker", "variant": "int8", "sha256": "c".repeat(64),
                "provider": "cpu"}])
    };
    let with_reranker = changed_record(&fixture, &baseline, "with-reranker", |value| {
        value["system"]["models"] = reranker("one");
        value["system"]["config_hash"] = json!("d".repeat(64));
    });
    let cases = [
        (
            "version",
            &baseline,
            changed_record(&fixture, &baseline, "later", |value| {
                let version = value["system"]["pipeline"]["version"].as_u64().unwrap();
                value["system"]["pipeline"]["version"] = json!(version + 1);
                value["system"]["pipeline"]["base_config_hash"] = json!(other);
                value["system"]["config_hash"] = json!(other);
            }),
        ),
        (
            "the indexes have read different files: the text of PDFs only in the candidate",
            &baseline,
            changed_record(&fixture, &baseline, "other-readers", |value| {
                let pdf = &mut value["system"]["pipeline"]["readers"]["pdf"];
                assert_eq!(pdf, false, "no PDF reader in this run");
                *pdf = json!(true);
                value["system"]["pipeline"]["base_config_hash"] = json!(other);
                value["system"]["config_hash"] = json!(other);
            }),
        ),
        (
            "common_terms",
            &baseline,
            changed_record(&fixture, &baseline, "other-words", |value| {
                value["system"]["pipeline"]["derived_sets"][0]["version"] = json!(other);
                value["system"]["pipeline"]["base_config_hash"] = json!(other);
                value["system"]["config_hash"] = json!(other);
            }),
        ),
        (
            "outside the ranking",
            &baseline,
            changed_record(&fixture, &baseline, "other-model", |value| {
                value["system"]["pipeline"]["base_config_hash"] = json!(other);
                value["system"]["config_hash"] = json!(other);
            }),
        ),
        (
            "reranker",
            &with_reranker,
            changed_record(&fixture, &baseline, "other-reranker", |value| {
                value["system"]["models"] = reranker("two");
                value["system"]["config_hash"] = json!(other);
            }),
        ),
    ];
    for (reason, baseline, candidate) in cases {
        let failure = compare(&fixture, baseline, &candidate, "refused", &[])
            .expect_err("two different searches");
        assert_eq!(failure.code, 5);
        assert!(
            failure.message.contains("STATS_INPUT_MISMATCH") && failure.message.contains(reason),
            "{reason}: {}",
            failure.message
        );
        compare(
            &fixture,
            baseline,
            &candidate,
            "allowed",
            &["--allow-config-change", "ADR-0105"],
        )
        .expect("a decision names the change");
    }
}

/// SPEC-0003-R43: a record from before the field is of an unknown pipeline,
/// also beside another one like it.
#[test]
fn compare_refuses_a_record_without_a_pipeline() {
    let fixture = support::build();
    let shipped = config(&fixture, "shipped", None);
    let data = index(&fixture, "tiny", &shipped, &[]);
    let new = eval(&fixture, "tiny", &shipped, &data, "new", &[])
        .expect("eval")
        .join("results.json");
    let old = changed_record(&fixture, &new, "old", |value| {
        let system = value["system"].as_object_mut().unwrap();
        system.remove("pipeline").expect("the pipeline");
    });
    for (baseline, candidate) in [(&old, &new), (&new, &old), (&old, &old)] {
        let failure = compare(&fixture, baseline, candidate, "refused", &[])
            .expect_err("an unknown pipeline");
        assert_eq!(failure.code, 5);
        assert!(
            failure.message.contains("names no pipeline"),
            "{}",
            failure.message
        );
        compare(
            &fixture,
            baseline,
            candidate,
            "allowed",
            &["--allow-config-change", "ADR-0105"],
        )
        .expect("a decision names the change");
    }

    // A run does not measure first and refuse its baseline afterwards.
    let failure = eval(
        &fixture,
        "tiny",
        &shipped,
        &data,
        "beside-old",
        &["--baseline", old.to_str().unwrap()],
    )
    .expect_err("an unknown pipeline");
    assert!(
        failure.message.contains("names no pipeline"),
        "{}",
        failure.message
    );
    assert!(!fixture.work.join("beside-old").exists());
}
