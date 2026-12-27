//! SPEC-0003 R17 and R43: an index says what it has read besides plain
//! documents, a corpus with PDF files needs a PDF reader, pictures enter an
//! index only when a run asks for them, and a record takes the readers from the
//! index that it searched.
//!
//! Each run is its own process, because the reader of a run comes from the
//! environment. The reader of these tests is a file that only has the name of
//! one: the engine loads it when it reads a PDF, not before. No test has a
//! model, so a run that reads pictures takes the stand-ins of the engine, in a
//! child of the test process.

#![allow(clippy::unwrap_used)]

mod support;

use seeky_bench::corpus::BenchPaths;
use seeky_bench::engine::EngineAdapter;
use seeky_bench::environment::load_run_config;
use seeky_engine::indexing::fake_embedder::ByteEmbedder;
use seeky_engine::indexing::fake_ocr;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    bench_naming(fixture, reader, &[], values)
}

/// The same with an empty folder for each of `inputs`: the run names a model
/// that a refused run never loads.
fn bench_naming(fixture: &Fixture, reader: Reader, inputs: &[&str], values: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seeky-bench"));
    command.env("SEEKY_BENCH_ROOT", &fixture.root);
    for input in DEVELOPMENT_INPUTS {
        command.env_remove(input);
    }
    for input in inputs {
        command.env(input, &fixture.work);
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

/// A configuration with `semantic` true. No run of these tests has the files of
/// a model, and recognition needs none.
fn with_model(fixture: &Fixture) -> PathBuf {
    let path = fixture.work.join("semantic.json");
    support::write(
        &path,
        r#"{"schema_version":1,"name":"semantic","backend":"cpu","semantic":true}"#,
    );
    path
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
    index_naming(fixture, reader, &[], config, name, extra)
}

fn index_naming(
    fixture: &Fixture,
    reader: Reader,
    inputs: &[&str],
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
    (bench_naming(fixture, reader, inputs, &values), data)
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
    on_index_as(
        fixture,
        reader,
        command,
        &fixture.config("default.json"),
        data,
        name,
        extra,
    )
}

fn on_index_as(
    fixture: &Fixture,
    reader: Reader,
    command: &str,
    config: &Path,
    data: &Path,
    name: &str,
    extra: &[&str],
) -> (Output, PathBuf) {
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
    let semantic = with_model(&fixture);
    // A run with a model and one without open the engine in different ways.
    for (name, config) in [
        ("lexical", fixture.config("default.json")),
        ("semantic", semantic),
    ] {
        let (run, data) = index(&fixture, Reader::There, &config, name, &["--without-pdf"]);
        succeeded(&run);
        assert_eq!(
            readers(&data),
            json!({"pdf": false, "ocr": false, "images": false}),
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
        assert_eq!(
            sidecar["readers"],
            json!({"pdf": pdf, "ocr": false, "images": false})
        );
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
    let has_text = json!({"pdf": true, "ocr": false, "images": false});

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
        line.contains("text of PDFs yes, text of scanned pages no, pictures no, recognizer none"),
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
        json!({"pdf": false, "ocr": false, "images": false})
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
        json!({"pdf": false, "ocr": false, "images": false})
    );
    assert!(record["performance"]["indexing"].is_object(), "{record}");
}

/// The indexes that `perf` makes take the pictures that the searched index has.
#[test]
fn perf_makes_its_own_index_with_the_pictures_of_the_searched_one() {
    let fixture = support::build();
    add_pictures(&fixture);
    let data = index_pictures(&fixture, "data", "r1");
    let config = with_model(&fixture);
    let suite = ["--suite", "indexing"];
    let missing = Reader::Missing;
    let (run, output) = on_index_as(&fixture, missing, "perf", &config, &data, "refused", &suite);
    let message = refused(&run, 4);
    assert!(message.contains("IMAGE_READER_MISSING"), "{message}");
    assert!(!output.exists());

    let output = fixture.work.join("timed");
    let mut values = vec![fixture.root.to_str().unwrap()];
    values.extend(["--corpus", "tiny", "--data-dir", data.to_str().unwrap()]);
    values.extend(["--config", config.to_str().unwrap()]);
    values.extend(["--output", output.to_str().unwrap()]);
    values.extend(suite);
    in_a_child("perf_child", &values.join("\n"));
    let record = read_json(&output.join("results.json"));
    assert_eq!(record["system"]["pipeline"]["readers"]["images"], true);
    assert!(record["performance"]["indexing"].is_object(), "{record}");
}

/// The body of the run of `perf` above, in the process that it starts.
#[test]
fn perf_child() {
    let Ok(values) = std::env::var(CHILD) else {
        return;
    };
    let mut values = values.lines().map(String::from);
    let root = PathBuf::from(values.next().unwrap());
    let args: Vec<String> = values.collect();
    // One count for each engine that gets the stand-ins: the searched index
    // first, then the index that `perf` makes.
    let reads: RefCell<Vec<Arc<AtomicUsize>>> = RefCell::default();
    seeky_bench::run_perf_with(&BenchPaths::at(root), &args, &|engine| {
        let count = Arc::default();
        reads.borrow_mut().push(Arc::clone(&count));
        engine.install_embedder_for_test(ByteEmbedder::new_shared())?;
        engine
            .install_ocr_engine(fake_ocr::counted("fake-ocr", "r1", count))
            .map(drop)
    })
    .unwrap_or_else(|failure| panic!("{}", failure.message));
    let reads: Vec<usize> = reads
        .borrow()
        .iter()
        .map(|count| count.load(Ordering::SeqCst))
        .collect();
    assert_eq!(reads, [0, 2], "images read, by engine");
}

/// A white 24-bit BMP of 160 by 160 pixels.
fn picture() -> Vec<u8> {
    const SIDE: u32 = 160;
    let pixels = SIDE * SIDE * 3;
    let mut out = b"BM".to_vec();
    for word in [54 + pixels, 0, 54, 40, SIDE, SIDE] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&24_u16.to_le_bytes());
    out.resize(54, 0);
    out.resize(54 + pixels as usize, 255);
    out
}

/// Two pictures, one of them in a folder and with an extension in capitals.
fn add_pictures(fixture: &Fixture) {
    for name in ["scan.bmp", "more/PHOTO.BMP"] {
        let path = fixture.dataset_dir().join("data/files").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, picture()).unwrap();
    }
}

/// `index --with-images` in this process, with the stand-in recognizer of
/// revision `revision`.
fn index_pictures(fixture: &Fixture, name: &str, revision: &str) -> PathBuf {
    let data = fixture.work.join(name);
    read_pictures(fixture, &data, &format!("{name}-output"), revision, &[]);
    data
}

/// The same into an index that is there.
fn index_pictures_fresh(fixture: &Fixture, data: &Path, revision: &str) -> PathBuf {
    read_pictures(fixture, data, "again-output", revision, &["--fresh"]);
    data.to_path_buf()
}

/// What the child of a test gets: the root of the fixture and the arguments of
/// its command, one per line; for `index` the revision of the recognizer comes
/// after the root.
const CHILD: &str = "SEEKY_TEST_CHILD";

/// The run of a test with stand-ins, in a process of its own as the others
/// are, so that nothing of the environment of a developer reaches it.
fn in_a_child(test: &str, values: &str) {
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", test, "--nocapture"]);
    for input in DEVELOPMENT_INPUTS {
        child.env_remove(input);
    }
    child.env(CHILD, values);
    succeeded(&child.output().expect("run the child"));
}

fn read_pictures(fixture: &Fixture, data: &Path, output: &str, revision: &str, extra: &[&str]) {
    let config = with_model(fixture);
    let output = fixture.work.join(output);
    let mut values = vec![
        fixture.root.to_str().unwrap(),
        revision,
        "--corpus",
        "tiny",
        "--data-dir",
        data.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--with-images",
    ];
    values.extend(extra);
    in_a_child("picture_child", &values.join("\n"));
}

/// The body of [`read_pictures`], in the process that it starts. It does
/// nothing in the usual run.
#[test]
fn picture_child() {
    let Ok(values) = std::env::var(CHILD) else {
        return;
    };
    let mut values = values.lines().map(String::from);
    let root = PathBuf::from(values.next().unwrap());
    let revision = values.next().unwrap();
    let args: Vec<String> = values.collect();
    seeky_bench::run_index_with(&BenchPaths::at(root), &args, &|engine| {
        engine.install_embedder_for_test(ByteEmbedder::new_shared())?;
        engine
            .install_ocr_engine(fake_ocr::reading("fake-ocr", &revision))
            .map(drop)
    })
    .unwrap_or_else(|failure| panic!("{}", failure.message));
}

/// The recognizer is released and cannot be loaded again, so the pictures of
/// the run stay unread. The run says so and leaves no index to measure.
#[test]
fn with_images_fails_when_pictures_stay_unread() {
    let fixture = support::build();
    add_pictures(&fixture);
    let data = fixture.work.join("data");
    let output = fixture.work.join("data-output");
    let config = with_model(&fixture);
    let values = [
        fixture.root.to_str().unwrap(),
        "--corpus",
        "tiny",
        "--data-dir",
        data.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--with-images",
    ];
    in_a_child("unread_picture_child", &values.join("\n"));
    assert!(!data.join("index.metadata.json").exists());
    assert!(!output.exists());
}

/// The body of the run of the test above, in the process that it starts.
#[test]
fn unread_picture_child() {
    let Ok(values) = std::env::var(CHILD) else {
        return;
    };
    let mut values = values.lines().map(String::from);
    let root = PathBuf::from(values.next().unwrap());
    let args: Vec<String> = values.collect();
    let failure = seeky_bench::run_index_with(&BenchPaths::at(root), &args, &|engine| {
        engine.install_embedder_for_test(ByteEmbedder::new_shared())?;
        engine.install_ocr_engine(fake_ocr::reading("fake-ocr", "r1"))?;
        engine.lose_ocr_engine_for_test();
        Ok(())
    })
    .expect_err("the run has two pictures that nothing read");
    assert_eq!(failure.code, 4, "{}", failure.message);
    for part in ["PICTURES_NOT_READ", "2 pictures"] {
        assert!(failure.message.contains(part), "{}", failure.message);
    }
}

fn evaluated(fixture: &Fixture, data: &Path, name: &str) -> PathBuf {
    let split = ["--split", "dev"];
    let config = with_model(fixture);
    let (run, output) = on_index_as(
        fixture,
        Reader::Missing,
        "eval",
        &config,
        data,
        name,
        &split,
    );
    succeeded(&run);
    output.join("results.json")
}

#[test]
fn with_images_puts_the_pictures_into_the_index_and_says_so() {
    let fixture = support::build();
    add_pictures(&fixture);
    let data = index_pictures(&fixture, "data", "r1");

    let sidecar = read_json(&data.join("index.metadata.json"));
    assert_eq!(sidecar["counts"]["documents"], 7);
    let read = &sidecar["readers"];
    assert_eq!(read["images"], true);
    assert_eq!(read["ocr"], true);
    assert_eq!(read["recognizer"], "fake-ocr@r1/1");

    let results = evaluated(&fixture, &data, "eval");
    assert_eq!(&read_json(&results)["system"]["pipeline"]["readers"], read);
    let summary = std::fs::read_to_string(results.with_file_name("summary.md")).unwrap();
    assert!(
        summary.contains("pictures yes, recognizer `fake-ocr@r1/1`"),
        "{summary}"
    );

    // A private index records no readers: its setting and its files show them.
    let queries = fixture.work.join("queries.jsonl");
    support::write(&queries, "{\"_id\":\"q1\",\"text\":\"needle\"}\n");
    let lists = fixture.work.join("lists.json");
    let run = bench(
        &fixture,
        Reader::Missing,
        &[
            "blind",
            "--index",
            data.to_str().unwrap(),
            "--queries",
            queries.to_str().unwrap(),
            "--config",
            fixture.config("default.json").to_str().unwrap(),
            "--lists",
            lists.to_str().unwrap(),
        ],
    );
    succeeded(&run);
    assert_eq!(&read_json(&lists)["system"]["pipeline"]["readers"], read);
}

#[test]
fn a_corpus_with_pictures_says_how_many_the_index_leaves_out() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    let (run, _) = index(&fixture, Reader::Missing, &config, "plain", &[]);
    succeeded(&run);
    let message = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(!message.contains("--with-images"), "{message}");

    add_pictures(&fixture);
    let (run, data) = index(&fixture, Reader::Missing, &config, "data", &[]);
    succeeded(&run);
    let message = String::from_utf8_lossy(&run.stderr).into_owned();
    let lines: Vec<_> = message
        .lines()
        .filter(|line| line.contains("--with-images"))
        .collect();
    assert_eq!(lines.len(), 1, "{message}");
    for part in ["2 pictures", "not in the index", "by default"] {
        assert!(lines[0].contains(part), "{part} is missing in {message}");
    }
    assert_eq!(
        readers(&data),
        json!({"pdf": false, "ocr": false, "images": false})
    );
    let sidecar = read_json(&data.join("index.metadata.json"));
    assert_eq!(sidecar["counts"]["documents"], 5);
}

#[test]
fn with_images_needs_a_model_that_reads_pictures() {
    let fixture = support::build();
    add_pictures(&fixture);
    // Recognition needs a pack and runs in the lane of the text model, which a
    // run with `semantic` false does not have.
    let (pack, text) = ("SEEKY_OCR_DIR", "SEEKY_MODEL_DIR");
    let semantic = with_model(&fixture);
    for (name, config, inputs) in [
        ("no-pack", &semantic, &[text][..]),
        ("no-text-model", &semantic, &[pack]),
        ("lexical", &fixture.config("default.json"), &[pack, text]),
    ] {
        let flag = ["--with-images"];
        let (run, data) = index_naming(&fixture, Reader::Missing, inputs, config, name, &flag);
        let message = refused(&run, 4);
        for part in ["IMAGE_READER_MISSING", "--with-images", pack, text] {
            assert!(message.contains(part), "{part} is missing in {message}");
        }
        assert!(!data.exists(), "nothing was indexed");
        assert!(!fixture.work.join(format!("{name}-output")).exists());
    }
}

#[test]
fn a_pack_without_a_text_model_recognizes_nothing() {
    let fixture = support::build();
    let config = load_run_config(&fixture.config("default.json")).unwrap();
    let adapter = EngineAdapter::open(&fixture.work.join("data"), &config).expect("open");
    let engine = adapter.engine();
    engine
        .install_ocr_engine(fake_ocr::reading("fake-ocr", "r1"))
        .expect("the recognizer");
    assert!(!adapter.readers().ocr);
    engine
        .install_embedder_for_test(ByteEmbedder::new_shared())
        .expect("the text model");
    assert!(adapter.readers().ocr);
    adapter.shutdown().expect("shutdown");
}

#[test]
fn compare_refuses_two_recognizers() {
    let fixture = support::build();
    add_pictures(&fixture);
    let first = index_pictures(&fixture, "first", "r1");
    let second = index_pictures(&fixture, "second", "r2");
    let first = evaluated(&fixture, &first, "eval-first");
    let second = evaluated(&fixture, &second, "eval-second");
    assert_ne!(
        read_json(&first)["system"]["config_hash"],
        read_json(&second)["system"]["config_hash"]
    );

    let compared = fixture.work.join("compared");
    let run = bench(
        &fixture,
        Reader::Missing,
        &[
            "compare",
            "--baseline",
            first.to_str().unwrap(),
            "--candidate",
            second.to_str().unwrap(),
            "--output",
            compared.to_str().unwrap(),
        ],
    );
    let message = refused(&run, 5);
    assert!(
        message.contains(
            "other recognizers (`fake-ocr@r1/1` in the baseline, `fake-ocr@r2/1` in the candidate)"
        ),
        "{message}"
    );
}

#[test]
fn an_index_with_pictures_is_not_filled_by_a_run_without_them() {
    let fixture = support::build();
    add_pictures(&fixture);
    let data = index_pictures(&fixture, "data", "r1");
    let config = with_model(&fixture);
    let (run, _) = index(&fixture, Reader::Missing, &config, "data", &["--fresh"]);
    let message = refused(&run, 4);
    assert!(
        message.contains("INDEX_INCOMPATIBLE")
            && message.contains("the pictures only in the index"),
        "{message}"
    );
    // The same run with its pictures and another recognizer is not refused for
    // the recognizer, which no run can name before it has read with it.
    let other = index_pictures_fresh(&fixture, &data, "r2");
    assert_eq!(readers(&other)["images"], true);
}

/// An index made before the pictures and the recognizer were recorded.
#[test]
fn an_index_from_before_the_pictures_still_loads() {
    let fixture = support::build();
    let config = fixture.config("default.json");
    let (run, data) = index(&fixture, Reader::Missing, &config, "data", &[]);
    succeeded(&run);
    let path = data.join("index.metadata.json");
    let mut sidecar = read_json(&path);
    sidecar["readers"] = json!({"pdf": false, "ocr": false});
    support::write(&path, &sidecar.to_string());
    let results = evaluated(&fixture, &data, "eval");
    assert_eq!(
        read_json(&results)["system"]["pipeline"]["readers"],
        json!({"pdf": false, "ocr": false, "images": false})
    );
}
