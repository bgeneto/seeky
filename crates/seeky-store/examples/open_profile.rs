//! Internal startup profiler for an existing data directory (not shipped).
//!
//! `cargo run --release -p seeky-store --example open_profile -- <data-dir>`
//!
//! Opens the store, prints the `seeky::startup` phase lines, and shuts down.
//! This is the harness behind
//! `docs/benchmarks/results/2026-12-11-startup-critical-path/report.md`; it is
//! an example, not a product binary or a unit test.

use std::sync::Arc;
use std::time::Instant;

fn main() {
    tracing_subscriber::fmt()
        .with_target(true)
        .with_max_level(tracing::Level::INFO)
        .init();
    let dir = std::env::args().nth(1).expect("data directory argument");
    let started = Instant::now();
    let store = seeky_store::Store::open(
        seeky_store::StoreConfig::new(&dir),
        Arc::new(seeky_store::VolumeDiskSpace::new(&dir)),
    )
    .expect("store open");
    tracing::info!(
        target: "seeky::startup",
        step = "profile.total_open",
        elapsed_ms = started.elapsed().as_millis() as u64,
    );

    // Mimic the engine: request the missing/stale high-DF set and use a
    // following maintenance command as the deterministic completion barrier.
    let warm = Instant::now();
    store.warm_high_df();
    store
        .writer()
        .submit(seeky_store::WriteCommand::ShrinkMemory)
        .expect("queue warm barrier")
        .wait()
        .expect("warm barrier");
    tracing::info!(
        target: "seeky::startup",
        step = "profile.high_df_warm",
        elapsed_ms = warm.elapsed().as_millis() as u64,
    );

    let shutdown = Instant::now();
    store.shutdown().expect("shutdown");
    tracing::info!(
        target: "seeky::startup",
        step = "profile.total_shutdown",
        elapsed_ms = shutdown.elapsed().as_millis() as u64,
    );
}
