//! I4 reconcile harness on `sdc-s` (SPEC-0007-R27, methodology §5.2).
//!
//! This is a measurement harness, not a CI test: it needs a local corpus and
//! writes a data directory. It is `#[ignore]`d so `cargo test --workspace` stays
//! hardware-free and fast; the committed report in
//! `docs/benchmarks/results/2026-11-29-reconcile/` carries the raw runs.
//!
//! Usage (PowerShell, from the workspace root):
//!
//! ```text
//! $env:SEEKY_I4_CORPUS="T:\Temp\opencode\sdc-s-corpus\files"
//! $env:SEEKY_I4_DATA_DIR="T:\Temp\opencode\wp36-i4"
//! $env:SEEKY_I4_PHASE="index"
//! cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture
//! $env:SEEKY_I4_PHASE="reconcile"
//! cargo test -p seeky-engine --test reconcile_i4 -- --ignored --nocapture
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(clippy::print_stdout)] // the harness emits one JSON line per phase

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::ReconcileScope;
use seeky_engine::{Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchRequest};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

/// An embedder that never produces a vector and opens no semantic generation,
/// so the harness measures discovery and the lexical path only.
struct NoSpaceEmbedder {
    descriptor: ActiveModelDescriptor,
}

impl NoSpaceEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "i4-no-space".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "none".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: None,
                space_id: None,
                parity_group: None,
                tokenizer_revision: None,
                preprocessing: "none".into(),
                sha256: "0".repeat(64),
            },
        }
    }
}

impl TextEmbedder for NoSpaceEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        0
    }

    fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
        Err(InferError::ManifestInvalid {
            reason: seeky_core::ManifestViolation::Identifier,
            field: "i4",
        })
    }

    fn embed_passages(
        &self,
        _passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Err(InferError::ManifestInvalid {
            reason: seeky_core::ManifestViolation::Identifier,
            field: "i4",
        })
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn config(data_dir: PathBuf) -> EngineConfig {
    EngineConfig {
        data_dir,
        resource_dir: None,
    }
}

fn percentile(sorted: &[u64], fraction: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn json(value: &serde_json::Value) {
    println!("{value}");
}

#[test]
#[ignore = "I4 reconcile harness; run with --ignored and SEEKY_I4_CORPUS"]
fn i4_reconcile_on_sdc_s() {
    let corpus = PathBuf::from(env("SEEKY_I4_CORPUS").expect("SEEKY_I4_CORPUS"));
    let data_dir = PathBuf::from(env("SEEKY_I4_DATA_DIR").expect("SEEKY_I4_DATA_DIR"));
    let phase = env("SEEKY_I4_PHASE").unwrap_or_else(|| "reconcile".to_string());
    let repetitions: usize = env("SEEKY_I4_REPETITIONS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(5);
    let searchers: usize = env("SEEKY_I4_SEARCHERS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(2);
    let engine = Engine::open_with_embedder_for_test(
        config(data_dir.clone()),
        Arc::new(NoopEvents),
        Arc::new(NoSpaceEmbedder::new()),
    )
    .expect("engine");

    if phase == "index" {
        let started = Instant::now();
        let summary = engine.index_path(&corpus).expect("index");
        let elapsed = started.elapsed();
        json(&serde_json::json!({
            "phase": "index",
            "corpus": corpus.to_string_lossy(),
            "elapsed_ms": elapsed.as_millis() as u64,
            "scanned": summary.scanned,
            "files": summary.files,
            "chunks": summary.chunks,
            "skipped": summary.skipped,
            "errors": summary.errors,
            "unchanged": summary.unchanged,
        }));
        engine.shutdown().expect("shutdown");
        return;
    }

    // The open already started a startup reconcile; wait for it and report its
    // own duration (the I4 gate).
    let startup = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(300))
        .expect("startup reconcile");
    let startup_files = startup.unchanged + startup.created + startup.modified;
    let startup_files_per_s = if startup.duration_ms == 0 {
        f64::from(u32::try_from(startup_files).unwrap_or(u32::MAX))
    } else {
        startup_files as f64 / (startup.duration_ms as f64 / 1000.0)
    };
    let startup_entries_per_s = if startup.duration_ms == 0 {
        f64::from(u32::try_from(startup.scanned).unwrap_or(u32::MAX))
    } else {
        startup.scanned as f64 / (startup.duration_ms as f64 / 1000.0)
    };
    json(&serde_json::json!({
        "phase": "startup-reconcile",
        "corpus": corpus.to_string_lossy(),
        "duration_ms": startup.duration_ms,
        "scanned": startup.scanned,
        "files": startup_files,
        "unchanged": startup.unchanged,
        "created": startup.created,
        "modified": startup.modified,
        "removed": startup.removed,
        "renamed": startup.renamed,
        "enqueued": startup.enqueued,
        "degraded": startup.degraded,
        "failed": startup.failed.map(seeky_core::JobErrorKind::as_str),
        "files_per_s": startup_files_per_s,
        "entries_per_s": startup_entries_per_s,
    }));

    // Idle baseline for the same query: the overlap numbers are only meaningful
    // against this run.
    let idle = measure_queries(&engine, 200);
    json(&serde_json::json!({
        "phase": "idle-search",
        "searches": idle.len(),
        "p50_us": percentile(&sorted(&idle), 0.50),
        "p95_us": percentile(&sorted(&idle), 0.95),
        "min_us": idle.iter().copied().min().unwrap_or(0),
        "max_us": idle.iter().copied().max().unwrap_or(0),
    }));

    for repetition in 0..repetitions {
        let control = engine.index_control();
        control.set_reconcile_pause_after_scanned(Some(1));
        let walker = {
            let control = control.clone();
            std::thread::spawn(move || control.reconcile(ReconcileScope::All))
        };
        assert!(
            control.wait_for_reconcile_pause(Duration::from_secs(60)),
            "the walk reaches its pause point"
        );

        let running = Arc::new(AtomicBool::new(true));
        let latencies: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
        let barrier = Arc::new(Barrier::new(searchers + 1));
        let mut handles = Vec::new();
        for _ in 0..searchers {
            let engine = engine.clone();
            let running = running.clone();
            let latencies = latencies.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                // Warm the connection and the query path before recording.
                let _ = engine.search(&SearchRequest {
                    query: "renewal budget".into(),
                    limit: Some(20),
                    utc_offset_minutes: None,
                    typing: false,
                });
                barrier.wait();
                while running.load(Ordering::Relaxed) {
                    let started = Instant::now();
                    let response = engine.search(&SearchRequest {
                        query: "renewal budget".into(),
                        limit: Some(20),
                        utc_offset_minutes: None,
                        typing: false,
                    });
                    let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
                    if response.is_ok()
                        && let Ok(mut latencies) = latencies.lock()
                    {
                        latencies.push(micros);
                    }
                    std::thread::yield_now();
                }
            }));
        }
        barrier.wait();
        control.release_reconcile_pause();
        let report = walker.join().expect("walker");
        running.store(false, Ordering::Relaxed);
        for handle in handles {
            handle.join().expect("searcher");
        }
        let mut values = latencies
            .lock()
            .map(|values| values.clone())
            .unwrap_or_default();
        values.sort_unstable();
        let files = report.unchanged + report.created + report.modified;
        let files_per_s = if report.duration_ms == 0 {
            f64::from(u32::try_from(files).unwrap_or(u32::MAX))
        } else {
            files as f64 / (report.duration_ms as f64 / 1000.0)
        };
        let entries_per_s = if report.duration_ms == 0 {
            f64::from(u32::try_from(report.scanned).unwrap_or(u32::MAX))
        } else {
            report.scanned as f64 / (report.duration_ms as f64 / 1000.0)
        };
        json(&serde_json::json!({
            "phase": "reconcile-overlap",
            "repetition": repetition,
            "duration_ms": report.duration_ms,
            "scanned": report.scanned,
            "files": files,
            "enqueued": report.enqueued,
            "cancelled": report.cancelled,
            "files_per_s": files_per_s,
            "entries_per_s": entries_per_s,
            "searchers": searchers,
            "searches": values.len(),
            "p50_us": percentile(&values, 0.50),
            "p95_us": percentile(&values, 0.95),
            "min_us": values.first().copied().unwrap_or(0),
            "max_us": values.last().copied().unwrap_or(0),
        }));
        control.set_reconcile_pause_after_scanned(None);
    }
    engine.shutdown().expect("shutdown");
}

fn measure_queries(engine: &Engine, count: usize) -> Vec<u64> {
    let mut values = Vec::with_capacity(count);
    // One warm-up is not recorded.
    let _ = engine.search(&SearchRequest {
        query: "renewal budget".into(),
        limit: Some(20),
        utc_offset_minutes: None,
        typing: false,
    });
    for _ in 0..count {
        let started = Instant::now();
        if engine
            .search(&SearchRequest {
                query: "renewal budget".into(),
                limit: Some(20),
                utc_offset_minutes: None,
                typing: false,
            })
            .is_ok()
        {
            values.push(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
        }
    }
    values
}

fn sorted(values: &[u64]) -> Vec<u64> {
    let mut values = values.to_vec();
    values.sort_unstable();
    values
}
