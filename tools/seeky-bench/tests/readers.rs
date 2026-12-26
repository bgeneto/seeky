//! SPEC-0003 R17 and R43: an index says what it has read besides plain
//! documents, a corpus with PDF files needs a PDF reader, and a record takes
//! the readers from the index that it searched.
//!
//! Each run is its own process, because the reader of a run comes from the
//! environment. The reader of these tests is a file that only has the name of
//! one: the engine loads it when it reads a PDF, not before.

#![allow(clippy::unwrap_used)]

mod support;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use support::Fixture;

/// Every input of a run that the environment of a developer may name.
const DEVELOPMENT_INPUTS: [&str; 6] = [
    "SEEKY_PDFIUM_DLL",
    "SEEKY_OCR_DIR",
    "SEEKY_ORT_LIB",
    "SEEKY_WEBGPU_LIB",
    "SEEKY_MODEL_DIR",
    "SEEKY_RERANK_DIR",
];

#[derive(Clone, Copy)]
enum Reader {
    There,
    Missing,
}

fn bench(fixture: &Fixture, reader: Reader, values: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seeky-bench"));
    command.env("SEEKY_BENCH_ROOT", &fixture.root);
    for input in DEVELOPMENT_INPUTS {
        command.env_remove(input);
    }
    if let Reader::There = reader {
        let library = fixture
            .work
            .join("reader")
            .join(seeky_engine::pdfium_library_name());
        support::write(&library, "not a library\n");
        command.env("SEEKY_PDFIUM_DLL", library);
    }
    command.args(values).output().expect("run seeky-bench")
}

fn succeeded(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The message of a run that ended with `code`.
fn refused(output: &Output, code: i32) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    stderr
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Two PDF files, one of them in a folder and with an extension in capitals.
fn add_pdf_files(fixture: &Fixture) {
    for name in ["report.pdf", "more/SCAN.PDF"] {
        let path = fixture.dataset_dir().join("data/files").join(name);
        support::write(&path, "%PDF-1.4\n");
    }
}

fn index(
    fixture: &Fixture,
    reader: Reader,
    config: &Path,
    name: &str,
    extra: &[&str],
) -> (Output, PathBuf) {
    let data = fixture.work.join(name);
    let output = fixture.work.join(format!("{name}-output"));
    let mut values = vec![
        "index",
        "--corpus",
        "tiny",
        "--data-dir",
        data.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    values.extend(extra);
    (bench(fixture, reader, &values), data)
}

/// Run `eval`, `perf`, or another command on an index and give its folder.
fn on_index(
    fixture: &Fixture,
    reader: Reader,
    command: &str,
    data: &Path,
    name: &str,
    extra: &[&str],
) -> (Output, PathBuf) {
    let config = fixture.config("default.json");
    let output = fixture.work.join(name);
    let mut values = vec![
        command,
        "--corpus",
        "tiny",
        "--config",
        config.to_str().unwrap(),
        "--data-dir",
        data.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
    ];
    values.extend(extra);
    (bench(fixture, reader, &values), output)
}

fn readers(data: &Path) -> Value {
    read_json(&data.join("index.metadata.json"))["readers"].clone()
}

#[test]
fn a_corpus_with_pdf_files_needs_a_pdf_reader() {
    let fixture = support::build();
    add_pdf_files(&fixture);
    let config = fixture.config("default.json");
    let (run, data) = index(&fixture, Reader::Missing, &config, "data", &[]);
    let message = refused(&run, 4);
    for part in [
        "PDF_READER_MISSING",
        "2 PDF files",
        "SEEKY_PDFIUM_DLL",
        "--without-pdf",
    ] {
        assert!(message.contains(part), "{part} is missing in {message}");
    }
    let root = fixture.dir.path().file_name().unwrap().to_str().unwrap();
    assert!(!message.contains(root), "a path in {message}");
    assert!(!data.exists(), "nothing was indexed");
    assert!(!fixture.work.join("data-output").exists());
}

#[test]
fn without_pdf_takes_no_reader_even_when_one_is_there() {
    let fixture = support::build();
    add_pdf_files(&fixture);
    let semantic = fixture.work.join("semantic.json");
    support::write(
        &semantic,
        r#"{"schema_version":1,"name":"semantic","backend":"cpu","semantic":true}"#,
    );
    // A run with a model and one without open the engine in different ways.
    for (name, config) in [
        ("lexical", fixture.config("default.json")),
        ("semantic", semantic),
    ] {
        let (run, data) = index(&fixture, Reader::There, &config, name, &["--without-pdf"]);
        succeeded(&run);
        assert_eq!(
            readers(&data),
            json!({"pdf": false, "ocr": false}),
            "{name}"
        );
    }
}

#[test]
fn a_corpus_without_pdf_files_needs_no_reader() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    for (name, reader, pdf) in [
        ("without", Reader::Missing, false),
        ("with", Reader::There, true),
    ] {
        let (run, data) = index(&fixture, reader, &config, name, &[]);
        succeeded(&run);
        let sidecar = read_json(&data.join("index.metadata.json"));
        assert_eq!(sidecar["schema_version"], 2);
        assert_eq!(sidecar["readers"], json!({"pdf": pdf, "ocr": false}));
        let record = read_json(&fixture.work.join(format!("{name}-output/index.json")));
        assert_eq!(record["readers"], sidecar["readers"]);
    }
}

#[test]
fn an_index_is_not_filled_by_a_run_that_reads_other_files() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    let (run, _) = index(&fixture, Reader::There, &config, "data", &[]);
    succeeded(&run);
    for (reader, extra) in [
        (Reader::Missing, vec!["--fresh"]),
        (Reader::There, vec!["--fresh", "--without-pdf"]),
    ] {
        let (run, _) = index(&fixture, reader, &config, "data", &extra);
        let message = refused(&run, 4);
        assert!(
            message.contains("INDEX_INCOMPATIBLE")
                && message.contains("the text of PDFs only in the index"),
            "{message}"
        );
    }
    let (run, _) = index(&fixture, Reader::There, &config, "data", &["--fresh"]);
    succeeded(&run);
}

/// The readers of a run change nothing in an index that it only searches.
#[test]
fn a_record_names_what_its_index_has_read() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    let (run, with_text) = index(&fixture, Reader::There, &config, "with", &[]);
    succeeded(&run);
    let (run, without_text) = index(&fixture, Reader::Missing, &config, "without", &[]);
    succeeded(&run);
    let has_text = json!({"pdf": true, "ocr": false});

    let split = ["--split", "dev"];
    let (run, evaluated) = on_index(
        &fixture,
        Reader::Missing,
        "eval",
        &with_text,
        "eval-with",
        &split,
    );
    succeeded(&run);
    let evaluated = evaluated.join("results.json");
    let first = read_json(&evaluated);
    assert_eq!(first["system"]["pipeline"]["readers"], has_text);
    let summary = std::fs::read_to_string(evaluated.with_file_name("summary.md")).unwrap();
    let line = summary
        .lines()
        .find(|line| line.contains("Pipeline: `app`"))
        .expect("the line of the pipeline");
    assert!(
        line.contains("text of PDFs yes, text in images no"),
        "{line}"
    );

    let search = ["--suite", "search", "--repetitions", "1"];
    let (run, timed) = on_index(
        &fixture,
        Reader::Missing,
        "perf",
        &with_text,
        "perf-with",
        &search,
    );
    succeeded(&run);
    let timed = read_json(&timed.join("results.json"));
    assert_eq!(timed["system"]["pipeline"]["readers"], has_text);

    let candidates = fixture.work.join("candidates.json");
    support::write(
        &candidates,
        &json!({
            "schema_version": 1, "area": "embedder", "corpus": "tiny", "split": "dev",
            "limit": 100,
            "candidates": [{
                "id": "deployed", "revision": "r1", "variant": "fp32",
                "engine": "seeky-engine", "config": config, "data_dir": with_text,
            }],
        })
        .to_string(),
    );
    let deployed = fixture.work.join("bakeoff");
    let run = bench(
        &fixture,
        Reader::Missing,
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
            deployed.to_str().unwrap(),
        ],
    );
    succeeded(&run);
    let deployed = read_json(&deployed.join("results.json"));
    assert_eq!(
        deployed["candidates"][0]["measured"]["system"]["pipeline"]["readers"],
        has_text
    );

    let (run, other) = on_index(
        &fixture,
        Reader::There,
        "eval",
        &without_text,
        "eval-without",
        &split,
    );
    succeeded(&run);
    let other = other.join("results.json");
    let second = read_json(&other);
    assert_eq!(
        second["system"]["pipeline"]["readers"],
        json!({"pdf": false, "ocr": false})
    );
    assert_ne!(
        first["system"]["config_hash"],
        second["system"]["config_hash"]
    );
    assert_ne!(
        first["system"]["pipeline"]["base_config_hash"],
        second["system"]["pipeline"]["base_config_hash"]
    );

    let compared = fixture.work.join("compared");
    let run = bench(
        &fixture,
        Reader::Missing,
        &[
            "compare",
            "--baseline",
            evaluated.to_str().unwrap(),
            "--candidate",
            other.to_str().unwrap(),
            "--output",
            compared.to_str().unwrap(),
        ],
    );
    let message = refused(&run, 5);
    assert!(
        message.contains(
            "the indexes have read different files: the text of PDFs only in the baseline"
        ),
        "{message}"
    );
}

#[test]
fn an_index_from_before_the_readers_is_refused() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    let (run, data) = index(&fixture, Reader::Missing, &config, "data", &[]);
    succeeded(&run);
    let path = data.join("index.metadata.json");
    let mut sidecar = read_json(&path);
    sidecar["schema_version"] = json!(1);
    sidecar.as_object_mut().unwrap().remove("readers");
    support::write(&path, &sidecar.to_string());
    let split = ["--split", "dev"];
    let (run, _) = on_index(&fixture, Reader::Missing, "eval", &data, "eval", &split);
    let message = refused(&run, 4);
    assert!(
        message.contains("INDEX_INCOMPATIBLE") && message.contains("make the index again"),
        "{message}"
    );
}

/// `perf` makes an index of its own for the times of indexing.
#[test]
fn perf_makes_its_own_index_by_the_same_rule() {
    let fixture = support::build();
    add_pdf_files(&fixture);
    let config = fixture.config("default.json");
    let (run, data) = index(
        &fixture,
        Reader::Missing,
        &config,
        "data",
        &["--without-pdf"],
    );
    succeeded(&run);
    let suite = ["--suite", "indexing"];
    let (run, output) = on_index(&fixture, Reader::Missing, "perf", &data, "refused", &suite);
    let message = refused(&run, 4);
    assert!(message.contains("PDF_READER_MISSING"), "{message}");
    assert!(!output.exists());

    // It would time the reading of files that the searched index has not read.
    let (run, _) = on_index(&fixture, Reader::There, "perf", &data, "other", &suite);
    let message = refused(&run, 4);
    assert!(
        message.contains("INDEX_INCOMPATIBLE")
            && message.contains("the text of PDFs only in this run"),
        "{message}"
    );

    let flagged = ["--suite", "indexing", "--without-pdf"];
    let (run, output) = on_index(&fixture, Reader::There, "perf", &data, "timed", &flagged);
    succeeded(&run);
    let record = read_json(&output.join("results.json"));
    assert_eq!(
        record["system"]["pipeline"]["readers"],
        json!({"pdf": false, "ocr": false})
    );
    assert!(record["performance"]["indexing"].is_object(), "{record}");
}
