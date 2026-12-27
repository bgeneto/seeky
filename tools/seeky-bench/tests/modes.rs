//! `seeky-bench modes`: wrong inputs are refused before anything is loaded
//! (plan 2026-12-27-economical-and-full-speed-modes, S2.4). No test here loads
//! a model.

#![allow(clippy::unwrap_used)]

use seeky_bench::corpus::BenchPaths;
use seeky_bench::{Failure, run_with_paths};

fn run(values: &[&str]) -> Failure {
    let folder = tempfile::tempdir().expect("temporary directory");
    let mut args = vec!["modes".to_string()];
    args.extend(values.iter().map(|value| (*value).to_string()));
    run_with_paths(&BenchPaths::at(folder.path().to_path_buf()), args)
        .expect_err("these inputs are wrong")
}

fn refused(values: &[&str], words: &str) {
    let failure = run(values);
    assert_eq!(failure.code, 2, "{}", failure.message);
    assert!(
        failure.message.contains(words),
        "{:?} does not say {words:?}",
        failure.message
    );
}

const TEXT: [&str; 8] = [
    "--work",
    "text",
    "--backend",
    "cpu",
    "--threads",
    "4",
    "--output",
    "never-made",
];

const ENGINE: [&str; 12] = [
    "--work",
    "engine",
    "--backend",
    "cpu",
    "--mode",
    "default",
    "--folder",
    "no-such-folder",
    "--data-dir",
    "never-made-data",
    "--output",
    "never-made",
];

#[test]
fn modes_needs_threads() {
    for work in ["text", "ocr"] {
        refused(
            &["--work", work, "--backend", "cpu", "--output", "never-made"],
            "--threads",
        );
    }
}

#[test]
fn modes_refuses_options_of_another_work() {
    for extra in [
        ["--mode", "full"],
        ["--folder", "f"],
        ["--data-dir", "d"],
        ["--pages", "p"],
    ] {
        let mut values = TEXT.to_vec();
        values.extend(extra);
        refused(&values, &format!("{} does not belong", extra[0]));
    }
    for extra in [
        vec!["--threads", "4"],
        vec!["--cores", "efficient"],
        vec!["--quality", "eco"],
        vec!["--cpu-sets"],
        vec!["--seconds", "5"],
        vec!["--pages", "p"],
    ] {
        let mut values = ENGINE.to_vec();
        values.extend(extra.iter().copied());
        refused(&values, &format!("{} does not belong", extra[0]));
    }
}

#[test]
fn modes_refuses_other_wrong_inputs() {
    refused(&["--backend", "cpu", "--output", "o"], "--work");
    refused(
        &["--work", "video", "--backend", "cpu", "--output", "o"],
        "--work",
    );
    refused(
        &["--work", "text", "--threads", "4", "--output", "o"],
        "--backend",
    );
    refused(
        &["--work", "text", "--backend", "cpu", "--threads", "4"],
        "--output",
    );
    let text = |flag: &str, value: &str| {
        let mut values = TEXT.to_vec();
        match values.iter().position(|word| *word == flag) {
            Some(at) => values[at + 1] = value,
            None => values.extend([flag, value]),
        }
        refused(&values, flag);
    };
    text("--backend", "auto");
    for threads in ["0", "many", "-1", "100000"] {
        text("--threads", threads);
    }
    for seconds in ["0", "121", "1.5"] {
        text("--seconds", seconds);
    }
    text("--cores", "fast");
    text("--quality", "low");
    refused(
        &[
            "--work",
            "text",
            "--backend",
            "cpu",
            "--cpu-sets",
            "yes",
            "--threads",
            "4",
            "--output",
            "o",
        ],
        "unknown flag yes",
    );
    let mut unknown = TEXT.to_vec();
    unknown.push("--bogus");
    refused(&unknown, "unknown flag");
}

#[test]
fn modes_engine_needs_a_mode_a_folder_and_an_empty_data_dir() {
    for flag in ["--mode", "--folder", "--data-dir"] {
        let at = ENGINE.iter().position(|word| *word == flag).unwrap();
        let mut values = ENGINE.to_vec();
        values.drain(at..at + 2);
        refused(&values, flag);
    }
    let mut values = ENGINE.to_vec();
    values[5] = "paused";
    refused(&values, "--mode");

    refused(&ENGINE, "--folder must be a folder");

    let folder = tempfile::tempdir().expect("temporary directory");
    let data = tempfile::tempdir().expect("temporary directory");
    std::fs::write(data.path().join("kept"), b"x").expect("write");
    let mut values = ENGINE.to_vec();
    values[7] = folder.path().to_str().unwrap();
    values[9] = data.path().to_str().unwrap();
    refused(&values, "--data-dir must be empty");
    assert!(data.path().join("kept").is_file());
}
