//! Measurement harness for plan `2026-12-05-deleted-file-cache-and-rename-reuse`
//! (SPEC-0007-R23, R51, R52; gate I5): watched renames, moves, and a folder
//! rename through the real watcher batch path, then a store-size churn across
//! the embedding-cache orphan sweep.
//!
//! It is `#[ignore]`d on purpose: a report generator, not a regression test.
//! Run it with `--ignored --nocapture` and the environment below; `run.ps1`
//! in the report folder wires them and captures the raw JSONL.
//!
//! ```text
//! SEEKY_R52_CORPUS=<a corpus files/ directory; it is copied, never modified>
//! SEEKY_R52_DATA_DIR=<a scratch directory; emptied first>
//! SEEKY_R52_SAMPLE=800          # files per rename/move workload
//! ```
//!
//! The embedder is a deterministic fake that counts every passage handed to
//! inference: the I5 gate is a count, so a fake proves it exactly.

#![allow(clippy::print_stdout, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, IndexerEvent, IndexerEventReceiver,
    InferError, Lane, Modality, ModelRole, Precision, ProviderKind, TaggedVector, TextEmbedder,
};
use seeky_engine::{Engine, TestWatchEvent};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;
/// Watcher events per simulated debounce batch.
const BATCH: usize = 64;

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
                id: "fake-r52".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/r52".into()),
                parity_group: Some("pg-fake-r52".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            passages: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
        }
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
            space_id: "fake/r52".into(),
            parity_group: Some("pg-fake-r52".into()),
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
                space_id: "fake/r52".into(),
                parity_group: Some("pg-fake-r52".into()),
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

fn lanes_idle(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    status
        .lanes
        .iter()
        .all(|lane| lane.pending == 0 && lane.in_flight == 0)
}

fn documents(engine: &Engine) -> i64 {
    engine
        .status()
        .map(|status| status.counts.documents)
        .unwrap_or(-1)
}

/// Every text document under `documents/`, sorted, so the workload is the
/// same on every run.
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

fn rel(corpus: &Path, path: &Path) -> String {
    path.strip_prefix(corpus)
        .expect("inside the corpus")
        .to_string_lossy()
        .replace('\\', "/")
}

/// Jobs finished on the fast lane (an extraction each) since the last drain.
fn fast_jobs(events: &IndexerEventReceiver) -> u64 {
    events
        .try_iter()
        .filter(|event| {
            matches!(
                event,
                IndexerEvent::JobFinished {
                    lane: Lane::Fast,
                    ..
                }
            )
        })
        .count() as u64
}

struct Counters {
    passages: u64,
    calls: u64,
    hits: u64,
    misses: u64,
}

fn counters(engine: &Engine, embedder: &CountingEmbedder) -> Counters {
    let status = engine.index_control().status();
    Counters {
        passages: embedder.passages.load(Ordering::SeqCst) as u64,
        calls: embedder.calls.load(Ordering::SeqCst) as u64,
        hits: status.cache.hits,
        misses: status.cache.misses,
    }
}

#[allow(clippy::too_many_arguments)]
fn print_phase(
    phase: &str,
    files: usize,
    ids_kept: usize,
    before: &Counters,
    after: &Counters,
    extractions: u64,
    documents_delta: i64,
    elapsed: Duration,
) {
    println!(
        "{{\"phase\":\"{phase}\",\"files\":{files},\"file_ids_kept\":{ids_kept},\
         \"passages_embedded\":{},\"inference_calls\":{},\"cache_lookups\":{},\
         \"extractions\":{extractions},\"documents_delta\":{documents_delta},\"ms\":{}}}",
        after.passages - before.passages,
        after.calls - before.calls,
        (after.hits + after.misses) - (before.hits + before.misses),
        elapsed.as_millis()
    );
}

/// Submit watcher events in debounce-sized batches.
fn submit(engine: &Engine, root: &str, events: Vec<TestWatchEvent>) {
    let mut events = events.into_iter().peekable();
    while events.peek().is_some() {
        let batch: Vec<_> = events.by_ref().take(BATCH).collect();
        engine
            .submit_watch_events_for_test(root, batch)
            .expect("watch batch");
    }
}

fn open_store(data: &Path) -> Store {
    Store::open(
        StoreConfig::new(data.to_path_buf()),
        Arc::new(VolumeDiskSpace::new(data.to_path_buf())),
    )
    .expect("open store")
}

/// Database, WAL, and cache bytes plus page and cache-row counts, read with
/// the engine closed.
fn print_store(data: &Path, label: &str) {
    let store = open_store(data);
    let report = store.storage_report().expect("storage report");
    let snapshot = store.read().expect("snapshot");
    let pages = snapshot.page_count().expect("page count");
    let pending = snapshot.cache_sweep_pending(i64::MAX).expect("pending");
    drop(snapshot);
    store.shutdown().expect("store shutdown");
    println!(
        "{{\"phase\":\"store\",\"label\":\"{label}\",\"database_bytes\":{},\"wal_bytes\":{},\
         \"cache_bytes\":{},\"page_count\":{pages},\"orphans_pending\":{pending}}}",
        report.database_bytes, report.wal_bytes, report.cache_bytes
    );
}

fn open_engine(test_dir: &TestDir) -> (Engine, Arc<CountingEmbedder>) {
    let embedder = Arc::new(CountingEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )
    .expect("open engine");
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)),
        "the reopened engine settles"
    );
    (engine, embedder)
}

/// Copy `files` (paths in `source`) into `target` with their names and
/// report the folder as created, as a paste does.
fn restore_folder(
    engine: &Engine,
    root: &str,
    target: &Path,
    files: &[PathBuf],
) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for (index, path) in files.iter().enumerate() {
        let name = path.file_name().expect("file name").to_string_lossy();
        std::fs::copy(path, target.join(format!("{index}-{name}")))?;
    }
    submit(
        engine,
        root,
        vec![TestWatchEvent::Create(target.to_path_buf())],
    );
    Ok(())
}

#[test]
#[ignore = "measurement harness; run with --ignored and the SEEKY_R52_* environment"]
#[allow(clippy::too_many_lines)]
fn measure_rename_reuse_r52() -> common::TestResult {
    let source = PathBuf::from(env("SEEKY_R52_CORPUS").ok_or("SEEKY_R52_CORPUS")?);
    let test_dir = match env("SEEKY_R52_DATA_DIR") {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.exists() {
                std::fs::remove_dir_all(&dir)?;
            }
            std::fs::create_dir_all(&dir)?;
            TestDir(dir)
        }
        None => TestDir::new("rename-reuse-r52")?,
    };
    let sample: usize = env("SEEKY_R52_SAMPLE")
        .and_then(|value| value.parse().ok())
        .unwrap_or(800);
    let data = test_dir.join("data");
    let corpus = test_dir.join("corpus");
    copy_tree(&source, &corpus)?;
    let corpus = std::fs::canonicalize(&corpus)?;

    // Watching off: the harness submits every event itself, so no OS event
    // races a phase.
    {
        let store = open_store(&data);
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: corpus.to_string_lossy().to_string(),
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

    let (engine, embedder) = open_engine(&test_dir);
    let started = Instant::now();
    engine.index_path(&corpus)?;
    assert!(
        wait_until(Duration::from_secs(3600), || {
            let status = engine.index_control().status();
            lanes_idle(&engine)
                && status.coverage.iter().any(|coverage| {
                    coverage.active && coverage.files_total == coverage.files_complete
                })
        }),
        "the initial index did not settle"
    );
    let indexed = counters(&engine, &embedder);
    println!(
        "{{\"phase\":\"index\",\"documents\":{},\"passages_embedded\":{},\"ms\":{}}}",
        documents(&engine),
        indexed.passages,
        started.elapsed().as_millis()
    );
    let root = engine.status()?.roots[0].id.clone();
    let files = text_documents(&corpus);
    assert!(
        files.len() >= 2 * sample,
        "the corpus has too few text documents"
    );
    let id_of = |engine: &Engine, rel_path: &str| {
        engine
            .file_id_for_test(&root, rel_path)
            .expect("file id lookup")
    };

    // Phase 1: rename in place through the watcher (Windows event shape).
    let renames: Vec<(PathBuf, PathBuf)> = files
        .iter()
        .take(sample)
        .enumerate()
        .map(|(index, path)| {
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("txt");
            (
                path.clone(),
                path.with_file_name(format!("renamed-{index}.{extension}")),
            )
        })
        .collect();
    let moves_dir = corpus.join("documents").join("archive-r52");
    std::fs::create_dir_all(&moves_dir)?;
    let moves: Vec<(PathBuf, PathBuf)> = files
        .iter()
        .skip(sample)
        .take(sample)
        .enumerate()
        .map(|(index, path)| {
            let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("txt");
            (
                path.clone(),
                moves_dir.join(format!("moved-{index}.{extension}")),
            )
        })
        .collect();

    for (phase, pairs) in [("watched_rename", &renames), ("watched_move", &moves)] {
        let ids: Vec<Option<i64>> = pairs
            .iter()
            .map(|(from, _)| id_of(&engine, &rel(&corpus, from)))
            .collect();
        let documents_before = documents(&engine);
        let events = engine.index_control().subscribe();
        let before = counters(&engine, &embedder);
        let started = Instant::now();
        let mut watch = Vec::with_capacity(pairs.len() * 2);
        for (from, to) in pairs {
            std::fs::rename(from, to)?;
            watch.push(TestWatchEvent::RenameFrom(from.clone()));
            watch.push(TestWatchEvent::RenameTo(to.clone()));
        }
        submit(&engine, &root, watch);
        let last = rel(&corpus, &pairs.last().expect("pairs").1);
        assert!(
            wait_until(Duration::from_secs(900), || lanes_idle(&engine)
                && id_of(&engine, &last).is_some()),
            "{phase} did not settle"
        );
        let elapsed = started.elapsed();
        let kept = pairs
            .iter()
            .zip(&ids)
            .filter(|((_, to), id)| id.is_some() && id_of(&engine, &rel(&corpus, to)) == **id)
            .count();
        let after = counters(&engine, &embedder);
        print_phase(
            phase,
            pairs.len(),
            kept,
            &before,
            &after,
            fast_jobs(&events),
            documents(&engine) - documents_before,
            elapsed,
        );
    }

    // Phase 3: rename the folder that holds the moved files.
    let renamed_dir = corpus.join("documents").join("archive-r52-renamed");
    let ids: Vec<Option<i64>> = moves
        .iter()
        .map(|(_, to)| id_of(&engine, &rel(&corpus, to)))
        .collect();
    let documents_before = documents(&engine);
    let events = engine.index_control().subscribe();
    let before = counters(&engine, &embedder);
    let started = Instant::now();
    std::fs::rename(&moves_dir, &renamed_dir)?;
    submit(
        &engine,
        &root,
        vec![
            TestWatchEvent::RenameFrom(moves_dir.clone()),
            TestWatchEvent::RenameTo(renamed_dir.clone()),
        ],
    );
    let moved_under = |to: &Path| renamed_dir.join(to.file_name().expect("name"));
    let last = rel(&corpus, &moved_under(&moves.last().expect("moves").1));
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)
            && id_of(&engine, &last).is_some()),
        "folder rename did not settle"
    );
    let elapsed = started.elapsed();
    let kept = moves
        .iter()
        .zip(&ids)
        .filter(|((_, to), id)| {
            id.is_some() && id_of(&engine, &rel(&corpus, &moved_under(to))) == **id
        })
        .count();
    let after = counters(&engine, &embedder);
    print_phase(
        "folder_rename",
        moves.len(),
        kept,
        &before,
        &after,
        fast_jobs(&events),
        documents(&engine) - documents_before,
        elapsed,
    );

    // Phase 4: delete the folder, then paste the same files back inside the
    // grace period: delete-then-create, unpaired, served from the cache.
    let originals: Vec<PathBuf> = moves
        .iter()
        .map(|(from, _)| source.join(from.strip_prefix(&corpus).expect("inside")))
        .collect();
    let documents_before = documents(&engine);
    std::fs::remove_dir_all(&renamed_dir)?;
    submit(
        &engine,
        &root,
        vec![TestWatchEvent::Remove(renamed_dir.clone())],
    );
    let target = documents_before - i64::try_from(moves.len())?;
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)
            && documents(&engine) == target),
        "the folder delete did not settle"
    );
    let restored = corpus.join("documents").join("restored-r52");
    let events = engine.index_control().subscribe();
    let before = counters(&engine, &embedder);
    let started = Instant::now();
    restore_folder(&engine, &root, &restored, &originals)?;
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)
            && documents(&engine) == documents_before),
        "the paste did not settle"
    );
    let after = counters(&engine, &embedder);
    print_phase(
        "delete_then_paste_within_grace",
        originals.len(),
        0,
        &before,
        &after,
        fast_jobs(&events),
        documents(&engine) - target,
        started.elapsed(),
    );
    engine.shutdown()?;
    print_store(&data, "baseline");

    // Phase 5: churn across the sweep. Delete the share, let the grace pass
    // (the sweep runs with a cutoff past every orphan), then paste it back.
    let (engine, _embedder) = open_engine(&test_dir);
    let documents_before = documents(&engine);
    std::fs::remove_dir_all(&restored)?;
    submit(
        &engine,
        &root,
        vec![TestWatchEvent::Remove(restored.clone())],
    );
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)
            && documents(&engine) == target),
        "the churn delete did not settle"
    );
    engine.shutdown()?;
    print_store(&data, "after_delete");
    {
        let store = open_store(&data);
        let started = Instant::now();
        let mut batches = 0_u32;
        while store.read()?.cache_sweep_pending(i64::MAX)? {
            store
                .writer()
                .submit(WriteCommand::SweepCacheOrphans {
                    older_than_secs: i64::MAX,
                    limit: 1_000,
                })?
                .wait()?;
            batches += 1;
            assert!(batches < 100_000, "the sweep converges");
        }
        println!(
            "{{\"phase\":\"sweep\",\"batches\":{batches},\"ms\":{}}}",
            started.elapsed().as_millis()
        );
        store.shutdown()?;
    }
    print_store(&data, "after_sweep");
    let (engine, embedder) = open_engine(&test_dir);
    let events = engine.index_control().subscribe();
    let before = counters(&engine, &embedder);
    let started = Instant::now();
    restore_folder(&engine, &root, &restored, &originals)?;
    assert!(
        wait_until(Duration::from_secs(900), || lanes_idle(&engine)
            && documents(&engine) == documents_before),
        "the churn paste did not settle"
    );
    let after = counters(&engine, &embedder);
    print_phase(
        "paste_after_sweep",
        originals.len(),
        0,
        &before,
        &after,
        fast_jobs(&events),
        documents(&engine) - target,
        started.elapsed(),
    );
    engine.shutdown()?;
    print_store(&data, "after_paste");
    Ok(())
}
