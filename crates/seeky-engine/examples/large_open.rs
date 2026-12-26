//! Time `Engine::open` and the calls the first window makes, on a store built
//! by `seeky-store`'s `large_store` example (plan
//! `2026-12-22-large-index-responsiveness`).
//!
//! ```text
//! cargo run --release -p seeky-engine --example large_open -- <data-dir> [--unclean]
//! cargo run --release -p seeky-engine --example large_open -- <data-dir> --embed
//! ```
//!
//! `--embed` lets the semantic lane work through the backlog of the store for 30
//! seconds with a model that answers at once, so the rate it prints is the limit
//! that everything except the model sets.
//!
//! The engine is lexical-only, so no model or runtime is needed. `--unclean`
//! deletes the clean-shutdown stamp first, as a kill would leave it; the search
//! is then timed while the pages are checked and again once the lanes have been
//! released. A store that an older version wrote is upgraded and counted by the
//! first run; the status is read over and over until the count ends, and 100
//! times after it. The class switch is turned on and off again; the synthetic roots do
//! not exist on disk, so that measures the answer, not a sweep.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, GovernorMode, InferError, Modality,
    ModelRole, Precision, ProviderKind, TaggedVector, TextEmbedder,
};
use seeky_engine::{Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchRequest};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}
    fn index_health(&self, _health: &IndexHealth) {}
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = PathBuf::from(arguments.first().ok_or("missing <data-dir>")?);
    let unclean = arguments.iter().any(|value| value == "--unclean");
    if unclean {
        let _ = std::fs::remove_file(data_dir.join(".clean-shutdown"));
    }
    let config = EngineConfig {
        data_dir,
        resource_dir: None,
    };
    if arguments.iter().any(|value| value == "--embed") {
        return embed(config);
    }
    let opened = Instant::now();
    let engine = Engine::open_lexical(config, Arc::new(NoopEvents))?;
    report("Engine::open", opened);
    let events = engine.index_control().subscribe();
    search(&engine)?;
    let started = Instant::now();
    println!("roots={}", engine.list_roots()?.len());
    report("list_roots", started);
    let started = Instant::now();
    engine.status()?;
    report("status", started);
    for enabled in [true, false] {
        let started = Instant::now();
        engine.set_code_indexing(enabled)?;
        report("set_code_indexing", started);
    }
    let started = Instant::now();
    let _ = engine.index_control().status();
    report("index_control.status", started);
    if unclean {
        let released = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(600)).ok())
            .any(|event| matches!(event, seeky_core::IndexerEvent::LaneResumed { .. }));
        report(
            if released {
                "lanes released after"
            } else {
                "lanes still paused after"
            },
            opened,
        );
        search(&engine)?;
    }
    let mut counting = Vec::new();
    while read_status(&engine, &mut counting) {
        std::thread::sleep(Duration::from_millis(20));
    }
    if counting.len() > 1 {
        report("counted after", opened);
        percentiles("status read while counting", &mut counting);
    }
    let mut settled = Vec::new();
    while settled.len() < 100 {
        read_status(&engine, &mut settled);
    }
    percentiles("status read", &mut settled);
    let started = Instant::now();
    engine.shutdown()?;
    report("shutdown", started);
    Ok(())
}

fn embed(config: EngineConfig) -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::open_with_embedder_for_test(
        config,
        Arc::new(NoopEvents),
        Arc::new(InstantModel::new()),
    )?;
    let read = || {
        let status = engine.index_control().status();
        let embedded: u64 = status
            .coverage
            .iter()
            .filter(|coverage| coverage.active)
            .map(|coverage| coverage.passages_embedded)
            .sum();
        (Instant::now(), status.lanes[1].pending, embedded)
    };
    // `large_store build` leaves indexing paused, so that nothing else is timed.
    let mode = engine.index_control().status().governor.mode;
    engine.index_control().set_mode(GovernorMode::Default)?;
    // The first files find a cold cache.
    std::thread::sleep(Duration::from_secs(10));
    let (started, pending, embedded) = read();
    std::thread::sleep(Duration::from_secs(30));
    let (ended, pending_after, embedded_after) = read();
    let seconds = (ended - started).as_secs_f64();
    println!(
        "semantic lane: {:.1} files/s, {:.0} passages/s ({pending_after} files left)",
        pending.saturating_sub(pending_after) as f64 / seconds,
        embedded_after.saturating_sub(embedded) as f64 / seconds,
    );
    engine.index_control().set_mode(mode)?;
    engine.shutdown()?;
    Ok(())
}

/// Answers for the synthetic model of `large_store` without computing anything.
struct InstantModel(ActiveModelDescriptor);

impl InstantModel {
    fn new() -> Self {
        Self(ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "synthetic/model".into(),
            revision: "r1".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "instant".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(384),
            space_id: Some("synthetic/space".into()),
            parity_group: Some("pg-synthetic".into()),
            tokenizer_revision: Some("t1".into()),
            preprocessing: "none".into(),
            sha256: "0".repeat(64),
        })
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.01_f32; 384];
        for (index, byte) in text.bytes().enumerate() {
            values[index % 384] += f32::from(byte);
        }
        let length = values.iter().map(|value| value * value).sum::<f32>().sqrt();
        values.iter_mut().for_each(|value| *value /= length);
        TaggedVector {
            space_id: "synthetic/space".into(),
            parity_group: self.0.parity_group.clone(),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for InstantModel {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }

    fn dimension(&self) -> u32 {
        384
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(self.vector(text))
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// Three samples of one two-word search over the synthetic vocabulary.
fn search(engine: &Engine) -> Result<(), Box<dyn std::error::Error>> {
    let request = SearchRequest {
        query: "w1f w2a7".to_owned(),
        limit: Some(20),
        utc_offset_minutes: None,
        typing: false,
    };
    for _ in 0..3 {
        let started = Instant::now();
        let hits = engine.search(&request)?.hits.len();
        report(&format!("search ({hits} hits)"), started);
    }
    Ok(())
}

/// Times one status read; whether a generation is still being counted.
fn read_status(engine: &Engine, samples: &mut Vec<f64>) -> bool {
    let started = Instant::now();
    let status = engine.index_control().status();
    samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    status.coverage.iter().any(|coverage| coverage.counting)
}

fn percentiles(name: &str, samples: &mut [f64]) {
    samples.sort_by(f64::total_cmp);
    let last = samples.len() - 1;
    println!(
        "{name}: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms ({} reads)",
        samples[last / 2],
        samples[last * 95 / 100],
        samples[last],
        samples.len()
    );
}

fn report(name: &str, started: Instant) {
    println!(
        "{name}: {:.0} ms",
        started.elapsed().as_secs_f64() * 1_000.0
    );
}
