//! Measurement harness for the two-speed gates: I1 (a changed file is
//! lexically searchable), I2 (it is semantically searchable), and S5 (search
//! latency while indexing, relative to idle).
//!
//! It is `#[ignore]`d on purpose: it is a report generator, not a regression
//! test, and its numbers are only meaningful against a declared hardware tier.
//! Run it with `--ignored --nocapture` and the environment variables below.
//!
//! ```text
//! SEEKY_GATE_CORPUS=<a scratch copy of a corpus files/ directory>
//! SEEKY_GATE_DATA_DIR=<a fresh scratch data directory>
//! SEEKY_GATE_MODE=lexical | model
//! SEEKY_GATE_MODEL_DIR=<manifest dir>   # model mode
//! SEEKY_GATE_ORT_LIB=<onnxruntime>      # model mode
//! SEEKY_GATE_REPETITIONS=10
//! ```

#![allow(clippy::print_stdout, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config};
use seeky_core::RelPath;
use seeky_engine::indexing::{ChangeKind, FileChangeEvent};
use seeky_engine::{Engine, SearchRequest};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if entry.file_type()?.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn p95(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    if samples.is_empty() {
        return 0.0;
    }
    let rank = (samples.len() as f64 * 0.95).ceil() as usize;
    samples[rank.min(samples.len()) - 1]
}

fn wait_until(deadline: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn open_engine(test_dir: &TestDir, mode: &str) -> Result<Engine, Box<dyn std::error::Error>> {
    if mode == "model" {
        let (model_dir, ort) = model_paths()?;
        return Ok(Engine::open_with_paths_for_test(
            config(test_dir),
            Arc::new(NoopEvents),
            Some(model_dir),
            Some(ort),
        )?);
    }
    Ok(Engine::open_lexical_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
    )?)
}

/// The deployed manifest and ORT library for model mode: the `SEEKY_GATE_*`
/// paths when set, otherwise the local `hw-tests` fixture.
fn model_paths() -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    if let (Some(model), Some(ort)) = (env("SEEKY_GATE_MODEL_DIR"), env("SEEKY_GATE_ORT_LIB")) {
        return Ok((PathBuf::from(model), PathBuf::from(ort)));
    }
    #[cfg(feature = "hw-tests")]
    {
        let model = seeky_engine::test_model::manifest_dir()
            .map_err(|error| -> Box<dyn std::error::Error> { error.into() })?;
        let ort = seeky_engine::test_model::ort_library()
            .ok_or("no local ONNX Runtime; set SEEKY_GATE_ORT_LIB")?;
        Ok((model, ort))
    }
    #[cfg(not(feature = "hw-tests"))]
    {
        Err(
            "model mode needs SEEKY_GATE_MODEL_DIR and SEEKY_GATE_ORT_LIB, or --features hw-tests"
                .into(),
        )
    }
}

/// The first text document of a copied corpus (a small file the I1/I2 trials
/// rewrite).
fn first_document(corpus: &Path) -> Result<PathBuf, Box<dyn std::error::Error>> {
    fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                collect(&entry.path(), files)?;
            } else if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "txt")
            {
                files.push(entry.path());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    collect(&corpus.join("documents"), &mut files)?;
    files.sort();
    files
        .into_iter()
        .next()
        .ok_or_else(|| "no .txt document".into())
}

#[test]
#[ignore = "measurement harness; run with --ignored and the SEEKY_GATE_* environment"]
fn measure_two_speed_gates() -> common::TestResult {
    let source = PathBuf::from(env("SEEKY_GATE_CORPUS").ok_or("SEEKY_GATE_CORPUS")?);
    let test_dir = match env("SEEKY_GATE_DATA_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            TestDir(dir)
        }
        None => TestDir::new("two-speed-gates")?,
    };
    let mode = env("SEEKY_GATE_MODE").unwrap_or_else(|| "lexical".to_string());
    let repetitions: usize = env("SEEKY_GATE_REPETITIONS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    let queries = [
        "renewal",
        "budget",
        "contract",
        "notice",
        "contrato",
        "orçamento",
    ];

    let corpus = test_dir.join("corpus");
    copy_tree(&source, &corpus)?;
    let engine = open_engine(&test_dir, &mode)?;
    let control = engine.index_control();

    // Full first index (I3 diagnostic, not a gate here).
    let started = Instant::now();
    let summary = engine.index_path(&corpus)?;
    println!(
        "{{\"phase\":\"index\",\"mode\":\"{mode}\",\"files\":{},\"chunks\":{},\"ms\":{}}}",
        summary.files,
        summary.chunks,
        started.elapsed().as_millis()
    );
    let root = engine
        .status()?
        .roots
        .first()
        .expect("an indexed root")
        .id
        .clone();

    // Warm the model and its semantic generation before the visibility trials:
    // the first model load is the lexical-only to first-model transition, and
    // only after it exists does an accepted change enqueue a semantic job
    // (SPEC-0007 §5.3, WP-3.7 owns the corpus build).
    let _ = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    });

    // I1 and I2: rewrite one small document and wait for each visibility.
    let document = first_document(&corpus)?;
    let relative = document
        .strip_prefix(&corpus)?
        .to_string_lossy()
        .replace('\\', "/");
    for trial in 0..repetitions {
        let token = format!("two-speed-sentinel-{trial}");
        let text = format!("{token} renewal contract notice budget synthetic trial {trial}");
        std::fs::write(&document, &text)?;
        engine.submit_index_change_for_test(FileChangeEvent {
            root_id: root.clone(),
            rel_path: RelPath(relative.clone()),
            kind: ChangeKind::Modified,
            observed_at_ms: seeky_engine::indexing::now_ms(),
            file_key: None,
        });
        let submit = Instant::now();
        let lexical = wait_until(Duration::from_secs(120), || {
            engine
                .search(&SearchRequest {
                    query: token.clone(),
                    limit: Some(5),
                    utc_offset_minutes: None,
                    typing: false,
                })
                .map(|response| !response.hits.is_empty())
                .unwrap_or(false)
        });
        println!(
            "{{\"phase\":\"I1\",\"trial\":{trial},\"visible\":{lexical},\"ms\":{}}}",
            submit.elapsed().as_millis()
        );
        if mode == "model" {
            // The changed file is semantically searchable when its own passages
            // are committed; the corpus-wide build is WP-3.7's.
            let semantic = wait_until(Duration::from_secs(180), || {
                control
                    .status()
                    .coverage
                    .iter()
                    .any(|coverage| coverage.active && coverage.files_complete >= 1)
            });
            println!(
                "{{\"phase\":\"I2\",\"trial\":{trial},\"complete\":{semantic},\"ms\":{}}}",
                submit.elapsed().as_millis()
            );
        }
    }

    // S5: idle search latency, then the same searches while a second copy is
    // indexed (the interference the gate bounds).
    let measure = |engine: &Engine, rounds: usize| -> Vec<f64> {
        let mut samples = Vec::new();
        for _ in 0..rounds {
            for query in queries {
                let started = Instant::now();
                let _ = engine.search(&SearchRequest {
                    query: query.to_string(),
                    limit: Some(20),
                    utc_offset_minutes: None,
                    typing: false,
                });
                samples.push(started.elapsed().as_secs_f64() * 1_000.0);
            }
        }
        samples
    };
    let idle_p95 = p95(measure(&engine, 20));
    let bulk = test_dir.join("bulk");
    copy_tree(&source, &bulk)?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let worker = engine.clone();
        scope.spawn(move || {
            let result = worker.index_path(&bulk);
            let _ = sender.send(result.is_ok());
        });
        let indexed_p95 = p95(measure(&engine, 20));
        let finished = receiver
            .recv_timeout(Duration::from_secs(1800))
            .unwrap_or(false);
        println!(
            "{{\"phase\":\"S5\",\"mode\":\"{mode}\",\"idle_p95_ms\":{idle_p95:.3},\
             \"indexing_p95_ms\":{indexed_p95:.3},\"ratio\":{:.3},\"index_completed\":{finished}}}",
            if idle_p95 > 0.0 {
                indexed_p95 / idle_p95
            } else {
                0.0
            }
        );
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    engine.shutdown()?;
    Ok(())
}
