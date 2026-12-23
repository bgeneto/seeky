//! Time `Engine::open` and the calls the first window makes, on a store built
//! by `seeky-store`'s `large_store` example (plan
//! `2026-12-22-large-index-responsiveness`).
//!
//! ```text
//! cargo run --release -p seeky-engine --example large_open -- <data-dir> [--unclean]
//! ```
//!
//! The engine is lexical-only, so no model or runtime is needed. `--unclean`
//! deletes the clean-shutdown stamp first, as a kill would leave it. The class
//! switch is turned on and off again; the synthetic roots do not exist on
//! disk, so that measures the answer, not a sweep.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use seeky_engine::{Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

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
    if arguments.iter().any(|value| value == "--unclean") {
        let _ = std::fs::remove_file(data_dir.join(".clean-shutdown"));
    }
    let started = Instant::now();
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir,
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )?;
    report("Engine::open", started);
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
    engine.shutdown()?;
    Ok(())
}

fn report(name: &str, started: Instant) {
    println!(
        "{name}: {:.0} ms",
        started.elapsed().as_secs_f64() * 1_000.0
    );
}
