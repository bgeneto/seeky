//! SPEC-0003 R19/R20 acceptance tests: compare and report.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::{Failure, run_with_paths};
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

fn write_json(path: &Path, value: &Value) {
    support::write(
        path,
        &format!("{}\n", serde_json::to_string_pretty(value).unwrap()),
    );
}

fn prepare(fixture: &support::Fixture) -> (BenchPaths, PathBuf, PathBuf) {
    let paths = BenchPaths::at(fixture.root.clone());
    let data = fixture.data_dir("compare");
    let index_out = fixture.output("compare-index");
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
            index_out.to_str().unwrap(),
        ],
    )
    .expect("index");
    let baseline = fixture.work.join("baseline");
    run(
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
            baseline.to_str().unwrap(),
        ],
    )
    .expect("eval");
    (paths, data, baseline)
}

fn mutate(input: &Path, output: &Path, update: impl FnOnce(&mut Value)) {
    let mut value = read_json(input);
    update(&mut value);
    write_json(output, &value);
}

/// SPEC-0003-R19
#[test]
fn compare_writes_paired_statistics() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let candidate = fixture.work.join("candidate");
    mutate(
        &baseline.join("results.json"),
        &candidate.join("results.json"),
        |value| {
            for row in value["quality"]["per_query"].as_array_mut().unwrap() {
                if let Some(metric) = row["metrics"]["ndcg_10"].as_f64() {
                    row["metrics"]["ndcg_10"] = serde_json::json!(metric - 0.1);
                }
            }
            if let Some(metric) = value["quality"]["macro"]["ndcg_10"].as_f64() {
                value["quality"]["macro"]["ndcg_10"] = serde_json::json!(metric - 0.1);
            }
            value["system"]["system_id"] = serde_json::json!("candidate");
        },
    );
    let output = fixture.work.join("compare-out");
    run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("compare");
    let report = read_json(&output.join("results.json"));
    assert_eq!(report["kind"], "comparison");
    let comparisons = report["comparisons"].as_array().unwrap();
    assert_eq!(comparisons.len(), 1);
    let paired = comparisons[0]["metrics"]["ndcg_10"].as_object().unwrap();
    let delta = paired["delta"].as_f64().unwrap();
    assert!((delta + 0.1).abs() < 1e-9, "delta={delta}");
    assert!(paired["p_value"].as_f64().is_some());
    assert_eq!(report["comparisons"][0]["paired_queries"], 4);
    assert!(output.join("summary.md").is_file());
    assert!(output.join("checksums.sha256").is_file());
}

/// SPEC-0003-R19
#[test]
fn compare_requires_compatible_runs() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let candidate = fixture.work.join("incompatible");
    mutate(
        &baseline.join("results.json"),
        &candidate.join("results.json"),
        |value| {
            value["dataset"]["id"] = serde_json::json!("other");
        },
    );
    let failure = run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--output",
            fixture.work.join("incompatible-out").to_str().unwrap(),
        ],
    )
    .expect_err("incompatible runs");
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("STATS_INPUT_MISMATCH"),
        "{}",
        failure.message
    );
}

/// SPEC-0003-R19, SPEC-0003-R43: a change of the configuration outside the
/// ranking is never paired silently, and the error names both hashes.
/// `--allow-config-change ADR-NNNN` (the smoke-gate convention) is the
/// explicit, recorded override.
#[test]
fn compare_refuses_runs_with_different_config_hashes() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let baseline_hash =
        read_json(&baseline.join("results.json"))["system"]["pipeline"]["base_config_hash"]
            .as_str()
            .expect("baseline config hash")
            .to_string();
    let candidate_hash = "b".repeat(64);
    let candidate = fixture.work.join("config-changed");
    mutate(
        &baseline.join("results.json"),
        &candidate.join("results.json"),
        |value| {
            value["system"]["system_id"] = serde_json::json!("candidate");
            value["system"]["config_hash"] = serde_json::json!("c".repeat(64));
            value["system"]["pipeline"]["base_config_hash"] = serde_json::json!(candidate_hash);
        },
    );
    let failure = run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--output",
            fixture.work.join("config-changed-out").to_str().unwrap(),
        ],
    )
    .expect_err("differing config hashes");
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("STATS_INPUT_MISMATCH"),
        "{}",
        failure.message
    );
    assert!(
        failure.message.contains(&baseline_hash),
        "{}",
        failure.message
    );
    assert!(
        failure.message.contains(&candidate_hash),
        "{}",
        failure.message
    );

    run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--allow-config-change",
            "ADR-0027",
            "--output",
            fixture.work.join("config-allowed-out").to_str().unwrap(),
        ],
    )
    .expect("explicitly allowed config change");
}

/// The records of two systems over one made-up judgment set. `rows` gives each
/// question with its category, its kind, and the nDCG@10 of both systems.
fn pair_of_records(
    fixture: &support::Fixture,
    baseline: &Path,
    set: &str,
    supersedes: &[&str],
    rows: &[(String, &str, Option<&str>, f64, f64)],
) -> String {
    let write = |system: &str, pick: fn(f64, f64) -> f64| {
        let path = fixture.work.join(format!("{set}-{system}.json"));
        mutate(&baseline.join("results.json"), &path, |value| {
            let dataset = &mut value["dataset"];
            dataset["judgment_set_id"] = json!(set);
            dataset["fingerprint"] = json!(format!("fingerprint of {set}"));
            dataset["supersedes"] = json!(supersedes);
            dataset["query_count"] = json!(rows.len());
            dataset["distinct_questions"] = json!(rows.len());
            value["system"]["system_id"] = json!(system);
            value["system"]["config_hash"] = json!(format!("config of {system}"));
            value["commit"]["sha"] = json!(format!("commit-{system}-{set}"));
            value["quality"]["per_query"] = rows
                .iter()
                .map(|(id, category, kind, left, right)| {
                    json!({
                        "query_id": id,
                        "category": category,
                        "kind": kind,
                        "language_slice": "pt",
                        "metrics": {"ndcg_10": pick(*left, *right)},
                    })
                })
                .collect();
        });
        path
    };
    let (left, right) = (write("old", |left, _| left), write("new", |_, right| right));
    format!("{},{}", left.display(), right.display())
}

fn questions(
    ids: std::ops::Range<usize>,
    category: &'static str,
    kind: Option<&'static str>,
    left: f64,
    right: f64,
) -> Vec<(String, &'static str, Option<&'static str>, f64, f64)> {
    ids.map(|id| (format!("q{id:03}"), category, kind, left, right))
        .collect()
}

fn compare_pairs(
    paths: &BenchPaths,
    pairs: &[&str],
    output: &Path,
    more: &[&str],
) -> Result<(), Failure> {
    let mut values = vec!["compare", "--output", output.to_str().unwrap()];
    for pair in pairs {
        values.extend(["--pair", pair]);
    }
    values.extend(more);
    run(paths, &values)
}

/// SPEC-0003-R44, SPEC-0003-R45: the whole way through the command.
#[test]
fn compare_joins_sets_and_reads_gate_q2() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    // The second set corrects ten questions of the first: they lose nothing.
    let mut rows = questions(0..60, "known_item", Some("title"), 0.5, 0.4);
    rows.extend(questions(60..80, "conceptual", None, 0.5, 0.2));
    let first = pair_of_records(&fixture, &baseline, "desk-v1", &[], &rows);
    let rows = questions(0..10, "known_item", Some("title"), 0.5, 0.5);
    let second = pair_of_records(&fixture, &baseline, "desk-v2", &["desk-v1"], &rows);
    let output = fixture.work.join("joined");
    compare_pairs(&paths, &[&first, &second], &output, &[]).expect("joined comparison");

    let report = read_json(&output.join("results.json"));
    let dataset = &report["dataset"];
    assert_eq!(dataset["judgment_set_id"], "desk-v1+desk-v2");
    assert_eq!(dataset["query_count"], 90);
    assert_eq!(dataset["distinct_questions"], 80);
    assert_eq!(dataset["kinds"], json!({"title": 60}));
    let comparison = &report["comparisons"][0];
    assert_eq!(comparison["paired_queries"], 80);
    let sets: Vec<_> = (comparison["sets"].as_array().unwrap().iter())
        .map(|set| {
            [
                &set["judgment_set_id"],
                &set["questions"],
                &set["counted"],
                &set["commits"]["candidate"]["sha"],
            ]
        })
        .collect();
    assert_eq!(
        json!(sets),
        json!([
            ["desk-v1", 80, 70, "commit-new-desk-v1"],
            ["desk-v2", 10, 10, "commit-new-desk-v2"]
        ])
    );
    let delta = comparison["metrics"]["ndcg_10"]["delta_points"]
        .as_f64()
        .unwrap();
    assert!((delta + (50.0 * 10.0 + 20.0 * 30.0) / 80.0).abs() < 1e-9);

    // The titles are enough to decide, and lose too much. The conceptual
    // questions are too few: their loss is named, and their family, which has
    // the titles as well, decides for them.
    let gate = &report["gates"][0];
    assert_eq!(gate["id"], "Q2");
    assert_eq!(gate["status"], "fail");
    assert_eq!(
        gate["observed"]["fails"],
        json!([
            "all",
            "language pt",
            "family content",
            "category known_item",
            "kind title"
        ])
    );
    assert_eq!(
        gate["observed"]["small_with_clear_loss"],
        json!(["category conceptual"])
    );
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(
        summary.contains("80 distinct questions of 2 sets"),
        "{summary}"
    );
    assert!(summary.contains("| category conceptual | 20 | -30.000 |"));
    assert!(summary.contains("| clear loss; too few questions, read with family content |"));
}

/// SPEC-0003-R44: joined records are of two systems, whatever the number of sets.
#[test]
fn compare_refuses_pairs_that_are_not_two_systems() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let rows = questions(0..3, "known_item", None, 0.5, 0.4);
    let first = pair_of_records(&fixture, &baseline, "desk-v1", &[], &rows);
    let other = pair_of_records(&fixture, &baseline, "public-dev", &[], &rows);
    let changed = fixture.work.join("public-dev-new.json");
    mutate(&changed.clone(), &changed, |value| {
        value["system"]["config_hash"] = json!("another configuration");
    });
    let output = fixture.work.join("refused");
    let failure = compare_pairs(&paths, &[&first, &other], &output, &[])
        .expect_err("two candidates in one comparison");
    assert_eq!(failure.code, 5, "{}", failure.message);
    assert!(
        failure.message.contains("another configuration"),
        "{}",
        failure.message
    );

    // Two corpora of which one has pictures: one system reads more in one of
    // them, and the message says what.
    let pictures = pair_of_records(&fixture, &baseline, "with-pictures", &[], &rows);
    for system in ["old", "new"] {
        let path = fixture.work.join(format!("with-pictures-{system}.json"));
        mutate(&path.clone(), &path, |value| {
            value["system"]["config_hash"] = json!(format!("{system} with pictures"));
            value["system"]["pipeline"]["readers"]["images"] = json!(true);
        });
    }
    let failure = compare_pairs(&paths, &[&first, &pictures], &output, &[])
        .expect_err("indexes that have read different files");
    assert_eq!(failure.code, 5, "{}", failure.message);
    assert!(
        failure
            .message
            .contains("different files: the pictures only in with-pictures"),
        "{}",
        failure.message
    );

    // `--pair` takes the place of the two other flags, and no gate reads it.
    let record = baseline.join("results.json");
    let record = record.to_str().unwrap();
    for (pairs, more) in [
        (vec![first.as_str()], vec!["--baseline", record]),
        (vec![first.as_str()], vec!["--candidate", record]),
        (vec![first.as_str()], vec!["--gate", "wp1.8"]),
        (vec![record], vec![]),
        (vec!["a,b,c"], vec![]),
    ] {
        let failure = compare_pairs(&paths, &pairs, &output, &more).expect_err("usage");
        assert_eq!(failure.code, 2, "{pairs:?} {more:?} {}", failure.message);
    }
    assert!(!output.exists());

    // One pair is the comparison that the two other flags make.
    let mut answers = [
        fixture.work.join("one-pair"),
        fixture.work.join("two-flags"),
    ]
    .map(|output| output.join("results.json"));
    compare_pairs(&paths, &[&first], answers[0].parent().unwrap(), &[]).expect("one pair");
    let (left, right) = first.split_once(',').unwrap();
    let flags = ["--baseline", left, "--candidate", right];
    compare_pairs(&paths, &[], answers[1].parent().unwrap(), &flags).expect("two flags");
    let [one, two] = answers.each_mut().map(|path| read_json(path));
    assert_eq!(one["comparisons"], two["comparisons"]);
    assert_eq!(one["dataset"], two["dataset"]);
}

/// SPEC-0003 §4.4: with source code in the set, the weighted primary is still
/// the one of the other categories. `compare` used to leave it out.
#[test]
fn the_weighted_primary_of_a_code_enabled_run_is_compared() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let slices = ["pt", "en", "cross_lingual", "other"];
    let write = |name: &str, gain: f64| {
        let path = fixture.work.join(format!("{name}.json"));
        mutate(&baseline.join("results.json"), &path, |value| {
            value["dataset"]["configuration"] = json!("code_enabled");
            value["system"]["system_id"] = json!(name);
            value["quality"]["weighted_primary"] = json!(0.5 + gain);
            let row = |id: String, category: &str, slice: &str, value: f64| {
                json!({
                    "query_id": id,
                    "category": category,
                    "language_slice": slice,
                    "metrics": {"ndcg_10": value},
                })
            };
            let mut rows: Vec<_> = (slices.iter())
                .map(|slice| row(format!("q-{slice}"), "known_item", slice, 0.5 + gain))
                .collect();
            rows.push(row("z-code".to_owned(), "code_search", "en", 0.0));
            value["quality"]["per_query"] = json!(rows);
        });
        path.to_str().unwrap().to_owned()
    };
    let (left, right) = (write("old", 0.0), write("new", 0.1));
    let output = fixture.work.join("weighted");
    let flags = ["--baseline", left.as_str(), "--candidate", right.as_str()];
    compare_pairs(&paths, &[], &output, &flags).expect("compare");
    let report = read_json(&output.join("results.json"));
    let weighted = &report["comparisons"][0]["metrics"]["weighted_primary"];
    let delta = weighted["delta"].as_f64().expect("a weighted difference");
    assert!((delta - 0.1).abs() < 1e-12);
    // The interval as well is of the four other questions.
    assert!((weighted["ci95_low"].as_f64().unwrap() - 0.1).abs() < 1e-12);
}

/// SPEC-0003-R19
#[test]
fn compare_never_opens_engine() {
    let fixture = support::build();
    let (paths, data, baseline) = prepare(&fixture);
    std::fs::remove_dir_all(&data).expect("remove index");
    let candidate = fixture.work.join("candidate");
    mutate(
        &baseline.join("results.json"),
        &candidate.join("results.json"),
        |value| {
            value["system"]["system_id"] = serde_json::json!("candidate");
        },
    );
    let output = fixture.work.join("compare-no-engine");
    run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect("compare without an engine");
    assert!(output.join("results.json").is_file());
}

/// SPEC-0003-R20
#[test]
fn report_recomputes_nothing() {
    let fixture = support::build();
    let (_paths, _data, baseline) = prepare(&fixture);
    let tampered = fixture.work.join("tampered.json");
    mutate(&baseline.join("results.json"), &tampered, |value| {
        value["quality"]["macro"]["ndcg_10"] = serde_json::json!(0.424242);
    });
    let before = std::fs::read_to_string(&tampered).unwrap();
    let report: seeky_eval::Report = serde_json::from_str(&before).unwrap();
    let expected = seeky_eval::render_markdown(&report);

    let paths = BenchPaths::at(fixture.root.clone());
    let summary = fixture.work.join("recomputed.md");
    run(
        &paths,
        &[
            "report",
            "--results",
            tampered.to_str().unwrap(),
            "--output",
            summary.to_str().unwrap(),
        ],
    )
    .expect("report");
    assert_eq!(std::fs::read_to_string(&summary).unwrap(), expected);
    assert_eq!(std::fs::read_to_string(&tampered).unwrap(), before);
}

/// SPEC-0003-R19
#[test]
fn compare_gate_fails_closed_and_still_writes_the_report() {
    let fixture = support::build();
    let (paths, _data, baseline) = prepare(&fixture);
    let candidate = fixture.work.join("gate-candidate");
    mutate(
        &baseline.join("results.json"),
        &candidate.join("results.json"),
        |value| {
            value["system"]["system_id"] = serde_json::json!("candidate");
        },
    );
    let output = fixture.work.join("gate-out");
    let baseline_commit = "0".repeat(40);
    let failure = run(
        &paths,
        &[
            "compare",
            "--baseline",
            baseline.join("results.json").to_str().unwrap(),
            "--candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--repeat-candidate",
            candidate.join("results.json").to_str().unwrap(),
            "--gate",
            "wp1.8",
            "--baseline-commit",
            baseline_commit.as_str(),
            "--output",
            output.to_str().unwrap(),
        ],
    )
    .expect_err("gate fails closed");
    assert_eq!(failure.code, 6);
    let report = read_json(&output.join("results.json"));
    assert_eq!(report["gates"][0]["id"], "WP-1.8");
    assert_eq!(report["gates"][0]["status"], "fail");
}

/// SPEC-0003-R20
#[test]
fn report_requires_existing_results() {
    let fixture = support::build();
    let paths = BenchPaths::at(fixture.root.clone());
    let failure = run(
        &paths,
        &[
            "report",
            "--results",
            fixture.work.join("missing.json").to_str().unwrap(),
            "--output",
            fixture.work.join("missing.md").to_str().unwrap(),
        ],
    )
    .expect_err("missing results");
    assert_eq!(failure.code, 5);
}

/// SPEC-0003-R20
#[test]
fn report_overwrite_requires_flag() {
    let fixture = support::build();
    let (_paths, _data, baseline) = prepare(&fixture);
    let paths = BenchPaths::at(fixture.root.clone());
    let summary = fixture.work.join("existing.md");
    support::write(&summary, "different content\n");
    let failure = run(
        &paths,
        &[
            "report",
            "--results",
            baseline.join("results.json").to_str().unwrap(),
            "--output",
            summary.to_str().unwrap(),
        ],
    )
    .expect_err("existing differing report");
    assert_eq!(failure.code, 5);
    assert!(
        failure.message.contains("--overwrite"),
        "{}",
        failure.message
    );
    run(
        &paths,
        &[
            "report",
            "--results",
            baseline.join("results.json").to_str().unwrap(),
            "--output",
            summary.to_str().unwrap(),
            "--overwrite",
        ],
    )
    .expect("overwrite");
    assert_ne!(
        std::fs::read_to_string(&summary).unwrap(),
        "different content\n"
    );
}
