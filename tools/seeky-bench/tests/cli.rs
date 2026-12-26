//! SPEC-0003 R15 acceptance tests: CLI surface and corpus resolution.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::{self, BenchPaths};
use seeky_bench::run_with_paths;
use std::process::Command;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_seeky-bench"))
}

/// SPEC-0003-R15
#[test]
fn cli_exposes_all_five_subcommands_and_flags() {
    let output = binary().arg("--help").output().expect("run help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for command in ["index", "eval", "perf", "compare", "report"] {
        assert!(stdout.contains(command), "help lacks {command}");
    }
    for flag in [
        "--corpus",
        "--split",
        "--limit",
        "--confirmation",
        "--gate",
        "--overwrite",
        "--data-dir",
        "--config",
        "--output",
    ] {
        assert!(stdout.contains(flag), "help lacks {flag}");
    }
}

/// SPEC-0003-R15
#[test]
fn unknown_or_conflicting_flags_fail_before_engine_open() {
    let fixture = support::build();
    let data = fixture.work.join("never-created");
    let output = binary()
        .env("SEEKY_BENCH_ROOT", &fixture.root)
        .args(args(&[
            "index",
            "--corpus",
            "tiny",
            "--data-dir",
            data.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--output",
            fixture.work.join("never-out").to_str().unwrap(),
            "--bogus",
        ]))
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown flag"));
    assert!(!data.exists(), "engine work started before validation");

    // Conflicting combination: perf never accepts the test split.
    let output = binary()
        .env("SEEKY_BENCH_ROOT", &fixture.root)
        .args(args(&[
            "perf",
            "--corpus",
            "tiny",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.work.join("never-out").to_str().unwrap(),
            "--split",
            "test",
        ]))
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown flag"));
    assert!(!data.exists());
}

/// SPEC-0003-R27: `perf` measures the progressive path, so it accepts a
/// ranking document and the reranked stage; both flags reach the engine instead
/// of being refused as usage errors.
#[test]
fn perf_accepts_a_ranking_config_and_reranked_stage() {
    let fixture = support::build();
    let config = fixture.config("ranked.json");
    support::write(
        &config,
        r#"{"schema_version":1,"name":"ranked","backend":"cpu","semantic":true,"ranking":{"version":3}}"#,
    );
    let output = binary()
        .env("SEEKY_BENCH_ROOT", &fixture.root)
        .args(args(&[
            "perf",
            "--corpus",
            "tiny",
            "--config",
            config.to_str().unwrap(),
            "--data-dir",
            fixture.data_dir("ranked-perf").to_str().unwrap(),
            "--output",
            fixture.output("ranked-perf").to_str().unwrap(),
            "--suite",
            "search",
            "--stage",
            "reranked",
            "--query-cache",
            "cold",
        ]))
        .output()
        .expect("run");
    // The run reaches the index check, which is the first engine-side gate: the
    // flags were accepted, and nothing was built for them.
    assert_eq!(output.status.code(), Some(4));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no index metadata"), "{stderr}");
}

/// SPEC-0003-R41: a ranking that reranks is not measured without a reranker,
/// because the record would name a search that nobody ran.
#[test]
fn a_ranking_that_reranks_needs_the_reranker() {
    let fixture = support::build();
    let data = fixture.data_dir("no-reranker");
    let index = args(&[
        "index",
        "--corpus",
        "tiny",
        "--data-dir",
        data.to_str().unwrap(),
        "--config",
        fixture.config("default.json").to_str().unwrap(),
        "--output",
        fixture.output("no-reranker-index").to_str().unwrap(),
    ]);
    run_with_paths(&BenchPaths::at(fixture.root.clone()), index).expect("index");
    let config = fixture.config("reranked.json");
    support::write(
        &config,
        r#"{"schema_version":1,"name":"reranked","backend":"cpu","semantic":false,"ranking":{"rerank":{"enabled":true,"latency_budget_ms":null}}}"#,
    );
    let record = fixture.output("no-reranker");
    let output = binary()
        .env("SEEKY_BENCH_ROOT", &fixture.root)
        .env_remove("SEEKY_RERANK_DIR")
        .args(args(&[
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
            record.to_str().unwrap(),
        ]))
        .output()
        .expect("run");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("`rerank.enabled`"), "{stderr}");
    assert!(!record.exists());
}

/// SPEC-0003-R27: an unknown `--query-cache` value fails before engine work.
#[test]
fn perf_rejects_an_unknown_query_cache_mode() {
    let fixture = support::build();
    let data = fixture.data_dir("never-created-query-cache");
    let output = binary()
        .env("SEEKY_BENCH_ROOT", &fixture.root)
        .args(args(&[
            "perf",
            "--corpus",
            "tiny",
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--data-dir",
            data.to_str().unwrap(),
            "--output",
            fixture.work.join("never-out").to_str().unwrap(),
            "--query-cache",
            "lukewarm",
        ]))
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--query-cache must be cold or warm"));
    assert!(!data.exists(), "engine work started before validation");
}

/// SPEC-0003-R15
#[test]
fn corpus_unknown_id_is_rejected() {
    let fixture = support::build();
    let paths = BenchPaths::at(fixture.root.clone());
    let failure = corpus::resolve(&paths, "does-not-exist", false).expect_err("unknown corpus");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("unknown corpus"));
}

/// SPEC-0003-R15
#[test]
fn corpus_resolves_only_the_builtin_or_manifest_layout() {
    let fixture = support::build();
    let paths = BenchPaths::at(fixture.root.clone());
    let resolved = corpus::resolve(&paths, "tiny", false).expect("resolve");
    assert_eq!(resolved.root_labels, vec!["data/files".to_string()]);
    assert_eq!(resolved.visibility, "public");
    assert_eq!(resolved.roots.len(), 1);

    let failure = corpus::resolve(&paths, "tiny", true).expect_err("code config");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("--code-enabled"));
}

/// SPEC-0003-R15
#[test]
fn index_requires_fresh_for_a_nonempty_data_directory() {
    let fixture = support::build();
    let paths = BenchPaths::at(fixture.root.clone());
    let data = fixture.data_dir("fresh");
    support::write(&data.join("stray.txt"), "occupied\n");
    let failure = run_with_paths(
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
            fixture.output("fresh").to_str().unwrap(),
        ]),
    )
    .expect_err("nonempty without --fresh");
    assert_eq!(failure.code, 2);
}

/// SPEC-0003-R42: each file of `configs/` is one search, under its own name.
#[test]
fn each_configuration_is_one_search_under_the_name_of_its_file() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("configs");
    let mut configurations = Vec::new();
    let mut rankings = Vec::new();
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_str().unwrap().to_string();
        match file.strip_suffix(".ranking.json") {
            Some(name) => rankings.push(name.to_string()),
            // A grid of a fit is not a configuration; `score-fit` reads it.
            None if file.ends_with("-grid.json") => {}
            None => configurations.push(path),
        }
    }
    configurations.sort();
    for name in rankings {
        let owner = folder.join(format!("{name}.json"));
        let text = std::fs::read_to_string(&owner)
            .unwrap_or_else(|_| panic!("{name}.ranking.json has no configuration"));
        assert!(
            text.contains(&format!("\"{name}.ranking.json\"")),
            "{name}.json does not use its ranking"
        );
    }

    let mut shipped: Vec<(String, serde_json::Value)> = Vec::new();
    for path in configurations {
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        let config = seeky_bench::environment::load_run_config(&path)
            .unwrap_or_else(|failure| panic!("{name}: {failure}"));
        assert_eq!(config.name, name);
        // The workflow of the smoke gate reads this one by its path from two
        // checkouts, the older of which has only the names of its own time.
        if config.ranking.is_some() || name == "ci-smoke-lexical" {
            continue;
        }
        let mut search: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        search.as_object_mut().unwrap().remove("name");
        if let Some((other, _)) = shipped.iter().find(|(_, known)| *known == search) {
            panic!("{name} and {other} measure the same");
        }
        shipped.push((name, search));
    }
}
