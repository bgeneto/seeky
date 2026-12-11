//! Release-only startup open report (plan `2026-12-11-startup-critical-path`).
//!
//! Run with:
//! `cargo test -p seeky-store --release --test startup_open_report -- --ignored --nocapture`
//!
//! The test is ignored because wall-clock timing is evidence for the plan's
//! report, not a CI gate. The deterministic counters (high-DF scans and
//! quick-checks) are asserted in `tests/startup.rs`.

mod common;

use common::{TestDir, TestResult};
use seeky_store::TestHooks;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

fn build_store(files: usize) -> Result<TestDir, Box<dyn std::error::Error>> {
    let dir = TestDir::new()?;
    let corpus = dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let store = common::open_with(
        &dir,
        TestHooks {
            high_df_ratio: Some(0.5),
            high_df_min_passages: Some(1),
            ..TestHooks::default()
        },
    )?;
    let root = common::add_root(&store, &corpus)?;
    for index in 0..files {
        let name = format!("doc-{index:05}.txt");
        let content =
            format!("documento {index} de alpha{index} beta{index} gamma{index} delta{index}");
        common::write_file(&store, &root, &corpus.join(&name), &name, &content)?;
    }
    store.shutdown()?;
    Ok(dir)
}

fn measure(dir: &TestDir, ratio: f64) -> Result<(u128, u64, u64), Box<dyn std::error::Error>> {
    let scans = Arc::new(AtomicU64::new(0));
    let quick = Arc::new(AtomicU64::new(0));
    let started = Instant::now();
    let store = common::open_with(
        dir,
        TestHooks {
            high_df_ratio: Some(ratio),
            high_df_min_passages: Some(1),
            high_df_scans: Some(scans.clone()),
            quick_checks: Some(quick.clone()),
            ..TestHooks::default()
        },
    )?;
    let elapsed = started.elapsed().as_millis();
    let scan_count = scans.load(Ordering::Relaxed);
    let quick_count = quick.load(Ordering::Relaxed);
    store.shutdown()?;
    Ok((elapsed, scan_count, quick_count))
}

#[test]
#[ignore = "release-only startup report; run with --release --ignored --nocapture"]
#[allow(clippy::print_stdout)] // the report's stdout table is the point of the run
fn startup_open_phase_report() -> TestResult {
    println!(
        "| files | vocab ratio | open ms | high-DF scans | quick-checks |\n|---|---:|---:|---:|---:|"
    );
    for files in [200_usize, 2_000] {
        let dir = build_store(files)?;
        // The first reopen consumes the shutdown stamp, so the control run
        // also sees a clean file state.
        let (pruned_ms, pruned_scans, pruned_quick) = measure(&dir, 0.5)?;
        println!("| {files} | 0.50 | {pruned_ms} | {pruned_scans} | {pruned_quick} |");
        let (off_ms, off_scans, off_quick) = measure(&dir, 1.0)?;
        println!("| {files} | off | {off_ms} | {off_scans} | {off_quick} |");
    }
    Ok(())
}
