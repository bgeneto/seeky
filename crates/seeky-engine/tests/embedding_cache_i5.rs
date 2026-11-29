//! Measurement harness for the I5 gate and the cache-hit-rate report:
//! re-embedding on a pure rename/move and on a copy (SPEC-0007 §6.2, R23, R24,
//! R26).
//!
//! It is `#[ignore]`d on purpose: it is a report generator, not a regression
//! test, and its numbers are only meaningful against a named corpus and
//! hardware tier. Run it with `--ignored --nocapture` and the environment
//! variables below; `run.ps1` wires them and captures the raw JSONL.
//!
//! ```text
//! SEEKY_I5_CORPUS=<a scratch copy of a corpus files/ directory>
//! SEEKY_I5_DATA_DIR=<a fresh scratch data directory>
//! SEEKY_I5_SAMPLE=500          # files per rename/move workload
//! SEEKY_I5_COPIES=300          # files in the copy workload
//! SEEKY_I5_EDITS=5             # files rewritten in the miss workload
//! ```
//!
//! The embedder is a deterministic fake that counts every passage handed to
//! inference. The gate is a count, not a duration, so a fake proves it exactly:
//! a passage the pipeline never embeds cannot be "fast"; it is absent.

#![allow(clippy::print_stdout, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, RelPath, TaggedVector, TextEmbedder,
};
use seeky_engine::Engine;
use seeky_engine::indexing::{ChangeKind, FileChangeEvent};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    passages: AtomicUsize,
    calls: AtomicUsize,
}

impl CountingEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-i5".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/i5".into()),
                parity_group: Some("pg-fake-i5".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            passages: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
        }
    }

    fn passages(&self) -> u64 {
        self.passages.load(Ordering::SeqCst) as u64
    }

    fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst) as u64
    }
}

fn vector_for(text: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIMENSION];
    for (index, byte) in text.bytes().enumerate() {
        values[index % DIMENSION] += f32::from(byte);
    }
    values[0] += text.len() as f32;
    values
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: "fake/i5".into(),
            parity_group: Some("pg-fake-i5".into()),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: "fake/i5".into(),
                parity_group: Some("pg-fake-i5".into()),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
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

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = test_dir.join("data");
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

/// A snapshot of the counters one workload delta is measured from.
#[derive(Clone, Copy)]
struct Snapshot {
    hits: u64,
    misses: u64,
    reused: u64,
    passages: u64,
    calls: u64,
    documents: i64,
    chunks: i64,
    embeddings: i64,
}

fn snapshot(
    engine: &Engine,
    embedder: &CountingEmbedder,
) -> Result<Snapshot, Box<dyn std::error::Error>> {
    let status = engine.index_control().status();
    let counts = engine.status()?.counts;
    Ok(Snapshot {
        hits: status.cache.hits,
        misses: status.cache.misses,
        reused: status.cache.passages_reused,
        passages: embedder.passages(),
        calls: embedder.calls(),
        documents: counts.documents,
        chunks: counts.chunks,
        embeddings: counts.embeddings,
    })
}

fn print_phase(phase: &str, files: usize, before: Snapshot, after: Snapshot, elapsed: Duration) {
    let hits = after.hits.saturating_sub(before.hits);
    let misses = after.misses.saturating_sub(before.misses);
    let lookups = hits + misses;
    let hit_rate = if lookups == 0 {
        0.0
    } else {
        f64::from(u32::try_from(hits).unwrap_or(u32::MAX))
            / f64::from(u32::try_from(lookups).unwrap_or(u32::MAX))
    };
    println!(
        "{{\"phase\":\"{phase}\",\"files\":{files},\
         \"passages_embedded\":{},\"inference_calls\":{},\
         \"cache_hits\":{hits},\"cache_misses\":{misses},\"hit_rate\":{hit_rate:.4},\
         \"passages_reused\":{},\
         \"documents_delta\":{},\"chunks_delta\":{},\"embeddings_delta\":{},\
         \"ms\":{}}}",
        after.passages.saturating_sub(before.passages),
        after.calls.saturating_sub(before.calls),
        after.reused.saturating_sub(before.reused),
        after.documents.saturating_sub(before.documents),
        after.chunks.saturating_sub(before.chunks),
        after.embeddings.saturating_sub(before.embeddings),
        elapsed.as_millis()
    );
}

/// Every committed-by-construction text document, sorted, so the workload is
/// the same on every run.
fn text_documents(corpus: &Path) -> Vec<PathBuf> {
    fn collect(directory: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                collect(&entry.path(), files)?;
            } else {
                let path = entry.path();
                let extension = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or_default();
                if matches!(extension, "txt" | "md") {
                    files.push(path);
                }
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    collect(&corpus.join("documents"), &mut files).expect("walk documents");
    files.sort();
    files
}

fn rel(corpus: &Path, path: &Path) -> RelPath {
    RelPath(
        path.strip_prefix(corpus)
            .expect("inside the corpus")
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

fn submit(engine: &Engine, root: &str, rel_path: &RelPath, kind: ChangeKind) {
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root.to_string(),
        rel_path: rel_path.clone(),
        kind,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
}

/// A deterministic barrier: `reindex(Path)` enqueues the path's fast and
/// semantic jobs immediately and its handle resolves when both are done, so no
/// phase depends on the asynchronous intake channel having caught up.
fn path_handle(
    control: &seeky_engine::indexing::IndexControl,
    root: &str,
    rel_path: &RelPath,
) -> Result<seeky_engine::indexing::JobHandle, Box<dyn std::error::Error>> {
    Ok(control.reindex(seeky_core::ReindexScope::Path {
        root: root.to_string(),
        rel_path: rel_path.clone(),
    })?)
}

fn wait_for_documents(
    engine: &Engine,
    expected: i64,
    deadline: Duration,
) -> Result<bool, Box<dyn std::error::Error>> {
    Ok(wait_until(deadline, || {
        engine
            .status()
            .map(|status| status.counts.documents == expected)
            .unwrap_or(false)
    }))
}

#[test]
#[ignore = "measurement harness; run with --ignored and the SEEKY_I5_* environment"]
fn measure_embedding_cache_i5() -> common::TestResult {
    let source = PathBuf::from(env("SEEKY_I5_CORPUS").ok_or("SEEKY_I5_CORPUS")?);
    let test_dir = match env("SEEKY_I5_DATA_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            TestDir(dir)
        }
        None => TestDir::new("embedding-cache-i5")?,
    };
    let sample: usize = env("SEEKY_I5_SAMPLE")
        .and_then(|value| value.parse().ok())
        .unwrap_or(500);
    let copies: usize = env("SEEKY_I5_COPIES")
        .and_then(|value| value.parse().ok())
        .unwrap_or(300);
    let edits: usize = env("SEEKY_I5_EDITS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(5);

    let corpus = test_dir.join("corpus");
    copy_tree(&source, &corpus)?;

    // The root is created with watching off, so the harness observes exactly
    // the changes it submits; no debounced watcher event can race a phase. The
    // path is canonicalized exactly as `index_path` does, or the engine would
    // add a second root over the same tree and index every file twice.
    {
        let canonical = std::fs::canonicalize(&corpus)?;
        let store = open_store(&test_dir)?;
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: canonical.to_string_lossy().to_string(),
            })?
            .wait()?;
        let root = store
            .read()?
            .list_roots()?
            .first()
            .expect("root")
            .id
            .clone();
        store
            .writer()
            .submit(WriteCommand::SetRootWatching {
                id: root,
                enabled: false,
            })?
            .wait()?;
        store.shutdown()?;
    }

    let embedder = Arc::new(CountingEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )?;
    let started = Instant::now();
    let _summary = engine.index_path(&corpus)?;
    let indexed = wait_until(Duration::from_secs(3600), || {
        let status = engine.index_control().status();
        let idle = status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
            && status.lanes[1].pending == 0
            && status.lanes[1].in_flight == 0;
        let complete = status
            .coverage
            .iter()
            .any(|coverage| coverage.active && coverage.files_total == coverage.files_complete);
        idle && complete
    });
    assert!(
        indexed,
        "the initial index did not settle: {:?}",
        engine.index_control().status()
    );
    let after_index = snapshot(&engine, &embedder)?;
    println!(
        "{{\"phase\":\"index\",\"documents\":{},\"chunks\":{},\"embeddings\":{},\
         \"passages_embedded\":{},\"inference_calls\":{},\"cache_hits\":{},\
         \"cache_misses\":{},\"ms\":{}}}",
        after_index.documents,
        after_index.chunks,
        after_index.embeddings,
        after_index.passages,
        after_index.calls,
        after_index.hits,
        after_index.misses,
        started.elapsed().as_millis()
    );

    let files = text_documents(&corpus);
    assert!(
        files.len() >= 2 * sample + copies + edits,
        "the corpus has {} text documents, fewer than the {} the workload needs",
        files.len(),
        2 * sample + copies + edits
    );
    let root = engine.status()?.roots[0].id.clone();
    let control = engine.index_control();
    let idle = |engine: &Engine| {
        wait_until(Duration::from_secs(900), || {
            let status = engine.index_control().status();
            status.lanes[0].pending == 0
                && status.lanes[0].in_flight == 0
                && status.lanes[1].pending == 0
                && status.lanes[1].in_flight == 0
        })
    };

    // Rename: pure path updates of committed text documents. The old row is
    // deleted through the scheduler and the new path's jobs are awaited
    // explicitly, so the phase ends only when the index holds one row per file.
    let before = snapshot(&engine, &embedder)?;
    let started = Instant::now();
    let mut handles = Vec::with_capacity(sample);
    for (index, path) in files.iter().take(sample).enumerate() {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("txt");
        let new_path = path.with_file_name(format!("renamed-{index}.{extension}"));
        let new_rel = rel(&corpus, &new_path);
        std::fs::rename(path, &new_path)?;
        submit(&engine, &root, &rel(&corpus, path), ChangeKind::Removed);
        handles.push(path_handle(&control, &root, &new_rel)?);
    }
    for handle in handles {
        let _ = handle.wait();
    }
    assert!(idle(&engine), "the rename workload did not settle");
    assert!(
        wait_for_documents(&engine, before.documents, Duration::from_secs(300))?,
        "one row per renamed file: {:?}",
        engine.status()?.counts
    );
    let after = snapshot(&engine, &embedder)?;
    print_phase("rename", sample, before, after, started.elapsed());

    // Move: the same document set, one directory deeper.
    let before = snapshot(&engine, &embedder)?;
    let started = Instant::now();
    std::fs::create_dir_all(corpus.join("documents/archive"))?;
    let offset = sample;
    let mut handles = Vec::with_capacity(sample);
    for (index, path) in files.iter().skip(offset).take(sample).enumerate() {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("txt");
        let new_path = corpus
            .join("documents/archive")
            .join(format!("moved-{index}.{extension}"));
        let new_rel = rel(&corpus, &new_path);
        std::fs::rename(path, &new_path)?;
        submit(&engine, &root, &rel(&corpus, path), ChangeKind::Removed);
        handles.push(path_handle(&control, &root, &new_rel)?);
    }
    for handle in handles {
        let _ = handle.wait();
    }
    assert!(idle(&engine), "the move workload did not settle");
    assert!(
        wait_for_documents(&engine, before.documents, Duration::from_secs(300))?,
        "one row per moved file: {:?}",
        engine.status()?.counts
    );
    let after = snapshot(&engine, &embedder)?;
    print_phase("move", sample, before, after, started.elapsed());

    // Copy: new paths with preimages another committed file already holds.
    let before = snapshot(&engine, &embedder)?;
    let started = Instant::now();
    std::fs::create_dir_all(corpus.join("documents/copies"))?;
    let offset = 2 * sample;
    let mut handles = Vec::with_capacity(copies);
    for (index, path) in files.iter().skip(offset).take(copies).enumerate() {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("txt");
        let new_path = corpus
            .join("documents/copies")
            .join(format!("copy-{index}.{extension}"));
        let new_rel = rel(&corpus, &new_path);
        std::fs::copy(path, &new_path)?;
        handles.push(path_handle(&control, &root, &new_rel)?);
    }
    for handle in handles {
        let _ = handle.wait();
    }
    assert!(idle(&engine), "the copy workload did not settle");
    assert!(
        wait_for_documents(
            &engine,
            before.documents + i64::try_from(copies)?,
            Duration::from_secs(300)
        )?,
        "one row per copy: {:?}",
        engine.status()?.counts
    );
    let after = snapshot(&engine, &embedder)?;
    print_phase("copy", copies, before, after, started.elapsed());

    // Edit: changed text must miss, so the report has a non-trivial denominator.
    let before = snapshot(&engine, &embedder)?;
    let started = Instant::now();
    let offset = 2 * sample + copies;
    let mut handles = Vec::with_capacity(edits);
    for (index, path) in files.iter().skip(offset).take(edits).enumerate() {
        let text = format!(
            "Sentinel {index} for the cache-hit-rate report: the contract renewal, the annual \
             budget, the delivery schedule, and the responsibilities of every party. "
        );
        std::fs::write(path, text.repeat(12))?;
        handles.push(path_handle(&control, &root, &rel(&corpus, path))?);
    }
    for handle in handles {
        let _ = handle.wait();
    }
    assert!(idle(&engine), "the edit workload did not settle");
    let after = snapshot(&engine, &embedder)?;
    print_phase("edit", edits, before, after, started.elapsed());

    engine.shutdown()?;
    Ok(())
}
