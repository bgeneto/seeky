//! `score-inputs`, `usual-range`, and `score-fit` over a small index (step
//! S4.8, ADR-0110 decision 13).

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::{Failure, run_with_paths};
use serde_json::{Value, json};
use std::path::Path;

fn run(fixture: &support::Fixture, values: &[&str]) -> Result<(), Failure> {
    let paths = BenchPaths::at(fixture.root.clone());
    run_with_paths(&paths, values.iter().map(|v| (*v).to_string()).collect())
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_fit_reads_its_inputs_and_refuses_what_does_not_belong_to_them() {
    let fixture = support::build();
    let data = fixture.data_dir("fit");
    let config = fixture.config("default.json");
    let [index, baseline, inputs, output] =
        ["index", "baseline", "inputs", "fit"].map(|name| fixture.output(name));
    let common = [
        "--corpus",
        "tiny",
        "--data-dir",
        text(&data),
        "--config",
        text(&config),
    ];
    let search = |command: &str, split: &str, output: &Path| {
        let mut values = vec![command, "--split", split, "--output", text(output)];
        values.extend(common);
        run(&fixture, &values)
    };
    let mut values = vec!["index", "--output", text(&index)];
    values.extend(common);
    run(&fixture, &values).expect("index");
    search("eval", "dev", &baseline).expect("the order of today");

    let failure = search("score-inputs", "test", &inputs).expect_err("the test split");
    assert_eq!(failure.code, 2);
    assert!(!inputs.exists());
    search("score-inputs", "dev", &inputs).expect("inputs");

    // No word of a question and no path of a file. The names of the knobs in
    // the metadata have Greek letters, so those are looked for in the lines.
    for (file, words) in [
        ("meta.json", &["needle", "d1.txt", "data/files"][..]),
        (
            "inputs.jsonl",
            &["needle", "alpha", "beta", "gamma", "delta", "txt", "files"],
        ),
    ] {
        let written = std::fs::read_to_string(inputs.join(file)).unwrap();
        for word in words {
            assert!(!written.contains(word), "{word} in {file}");
        }
    }

    // A lexical run has no list by meaning.
    let failure = run(
        &fixture,
        &[
            "usual-range",
            "--inputs",
            text(&inputs),
            "--output",
            text(&fixture.output("usual")),
        ],
    )
    .expect_err("no list");
    assert!(
        failure.message.contains("NO_FULL_LIST"),
        "{}",
        failure.message
    );

    let grid = fixture.work.join("grid.json");
    support::write(
        &grid,
        r#"{"saturation": [0.3, 0.8], "name_weight": [10, 40], "limits": [true, false]}"#,
    );
    let results = baseline.join("results.json");
    let fit = |inputs: &Path, results: &Path| {
        run(
            &fixture,
            &[
                "score-fit",
                "--inputs",
                text(inputs),
                "--grid",
                text(&grid),
                "--baseline",
                text(results),
                "--output",
                text(&output),
            ],
        )
    };
    fit(&inputs, &results).expect("fit");
    let record = read_json(&output.join("fit.json"));
    assert_eq!(record["settings"]["total"], 8);
    // 0.8 lets repetition beat one more word (SPEC-0010-R85).
    assert_eq!(record["settings"]["without_one_more_word"], 4);
    assert_eq!(record["start"]["setting"]["name_weight"], json!(40.0));
    assert!(record["today"]["kinds"]["conceptual"].is_number());
    assert!(record["today"]["languages"]["en"].is_number());
    assert!(
        std::fs::read_to_string(output.join("summary.md"))
            .unwrap()
            .contains("| conceptual | 4 |")
    );

    // A record of another set, or of another search, is not the order of today.
    let original = read_json(&results);
    for (pointer, value) in [
        ("/dataset/judgment_set_hash", json!("0".repeat(64))),
        ("/system/pipeline/base_config_hash", json!("0".repeat(64))),
    ] {
        let mut other = original.clone();
        *other.pointer_mut(pointer).unwrap() = value;
        let path = fixture.work.join("other.json");
        support::write(&path, &other.to_string());
        let failure = fit(&inputs, &path).expect_err(pointer);
        assert!(
            failure.message.contains("STATS_INPUT_MISMATCH"),
            "{}",
            failure.message
        );
    }

    // A file whose order is not that of the replay stops the fit.
    let lines = inputs.join("inputs.jsonl");
    let wrong: String = std::fs::read_to_string(&lines)
        .unwrap()
        .lines()
        .map(|line| {
            let mut line: Value = serde_json::from_str(line).unwrap();
            line["order"].as_array_mut().unwrap().reverse();
            line.to_string() + "\n"
        })
        .collect();
    support::write(&lines, &wrong);
    let failure = fit(&inputs, &results).expect_err("another order");
    assert!(
        failure.message.contains("SELF_CHECK"),
        "{}",
        failure.message
    );
}
