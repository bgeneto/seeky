//! The 72 h watcher-churn soak, run as a deterministic accelerated harness
//! (WP-8.2).
//!
//! The real 72 h wall-clock run belongs to the orchestrator's performance queue;
//! this harness simulates the same churn in bounded CI time. One simulated
//! minute is one cycle of five deterministic watcher changes (create, modify,
//! rename, remove, and a duplicate event the watcher must coalesce). Each cycle
//! waits for the scheduler to drain by observing idle lanes, never by sleeping,
//! and the final state must survive a restart.
//!
//! Scaling: `SEEKY_SOAK_MINUTES` selects the simulated duration (default 12,
//! maximum 4320 = 72 h). Every value is deterministic for a given seed, so a
//! failure reproduces with the same cycle number.
//!
//! Requirements covered: SPEC-0007-R42 (removal leaves every index), SPEC-0006
//! R16 (a consistent store after the run), SPEC-0007 R27-R30 (reconcile/idle
//! behavior). The soak is WP-8.2 evidence, not a budget gate.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::RelPath;
use seeky_engine::indexing::{ChangeKind, FileChangeEvent};
use seeky_engine::{Engine, SearchRequest};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The simulated duration in minutes; the maximum is 72 h.
fn soak_minutes() -> u64 {
    std::env::var("SEEKY_SOAK_MINUTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(12)
        .clamp(1, 72 * 60)
}

/// Events a single simulated minute contributes: four mutations plus one
/// duplicate the watcher must coalesce. Fixed here so the projected event count
/// is arithmetic, not a measurement.
const EVENTS_PER_MINUTE: u64 = 5;

/// Deterministic xorshift64; no dependency and no ambient randomness.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }
}

fn submit(engine: &Engine, root_id: &str, rel_path: &str, kind: ChangeKind) {
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root_id.to_string(),
        rel_path: RelPath(rel_path.to_string()),
        kind,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
}

fn wait_until(deadline_secs: u64, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(deadline_secs);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

/// True once the scheduler has no queued or in-flight job.
fn drained(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    status.queued_since_ms.is_none()
        && status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0)
}

fn indexed_files(engine: &Engine) -> u64 {
    engine
        .index_control()
        .status()
        .coverage
        .first()
        .map(|coverage| coverage.files_total)
        .unwrap_or(0)
}

fn write(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// The churn document body: the token keeps every live document searchable, the
/// version makes a stale hit detectable, and the marker is a single unique token
/// derived from the file name so a removed document can be searched for.
fn body(version: u64, marker: &str) -> String {
    format!(
        "soak churn document version {version} marker {marker}\n\
         the annual maintenance contract for the lisbon office\n"
    )
}

/// One token of letters unique to a document's path. A query is cut at signs
/// and between letters and digits (SPEC-0010-R80), so a digit is written as a
/// letter.
fn marker_token(name: &str) -> String {
    let stem: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_digit(10).map_or(c, |d| char::from(b'a' + d as u8)))
        .collect();
    format!("marker{stem}")
}

/// Hits for one document's unique marker, or `usize::MAX` while the engine is
/// not answering.
fn marker_hits(engine: &Engine, name: &str) -> usize {
    engine
        .search(&SearchRequest {
            query: marker_token(name),
            limit: Some(8),
            utc_offset_minutes: None,
            typing: false,
        })
        .map(|response| response.hits.len())
        .unwrap_or(usize::MAX)
}

/// The distinct file names the lexical index answers for the churn token.
///
/// Convergence is stated over the observable set, not a file count: a stale old
/// path plus a missing new path keeps a count equal while the index is wrong.
fn search_names(engine: &Engine) -> Option<Vec<String>> {
    let response = engine
        .search(&SearchRequest {
            query: "churn".into(),
            limit: Some(256),
            utc_offset_minutes: None,
            typing: false,
        })
        .ok()?;
    let mut names: Vec<String> = response
        .hits
        .iter()
        .filter_map(|hit| {
            Path::new(&hit.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    Some(names)
}

// WP-8.2: the accelerated harness spans 72 simulated hours with one cycle per
// minute, and the default CI bound is a strict subset of that.
#[test]
fn soak_plan_covers_72_hours_with_a_bounded_ci_default() {
    // SPEC-0007-R42 / WP-8.2 soak plan
    let full = 72 * 60;
    assert_eq!(full * EVENTS_PER_MINUTE, 21_600, "72 h of churn events");
    let default = 12;
    assert!(default < full, "CI runs a slice, not the 72 h run");
    assert!(soak_minutes() >= 1);
    assert!(soak_minutes() <= full);
}

// SPEC-0007-R42 + SPEC-0006-R16: churn never leaves a stale or duplicate file
// behind, every removal leaves every index, search keeps serving, and the
// converged state survives a restart.
#[test]
fn watcher_churn_soak_keeps_the_store_consistent() -> common::TestResult {
    // SPEC-0007-R42, SPEC-0006-R16
    let minutes = soak_minutes();
    let test_dir = TestDir::new("soak")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    // The OS watcher would add nondeterministic duplicate events; the harness
    // stands in for it and submits the same change set explicitly.
    engine.set_root_watching(&root.id, false)?;

    let mut live: Vec<String> = Vec::new();
    let mut rng = Rng(0x5eed_0000_0000_0001);
    for index in 0..8 {
        let name = format!("churn-seed-{index:02}.txt");
        write(&corpus.join(&name), &body(index, &marker_token(&name)))?;
        submit(&engine, &root.id, &name, ChangeKind::Created);
        live.push(name);
    }
    live.sort();
    // Wait for the observable result, not only for idle lanes: a submit can be
    // observed as idle before the lane has picked it up, and a file count hides
    // a stale path that offsets a missing one.
    assert!(
        wait_until(120, || {
            drained(&engine) && search_names(&engine).as_deref() == Some(live.as_slice())
        }),
        "the seed scan never converged: {} indexed names, live {} files",
        search_names(&engine).map(|names| names.len()).unwrap_or(0),
        live.len()
    );
    assert_eq!(indexed_files(&engine), live.len() as u64);

    for minute in 0..minutes {
        // 1. A new document.
        let name = format!("churn-{minute:04}-new.txt");
        write(&corpus.join(&name), &body(minute, &marker_token(&name)))?;
        submit(&engine, &root.id, &name, ChangeKind::Created);
        live.push(name);

        // 2. Modify an existing document.
        let modified = live[(rng.next() % live.len() as u64) as usize].clone();
        write(
            &corpus.join(&modified),
            &body(minute, &marker_token(&modified)),
        )?;
        submit(&engine, &root.id, &modified, ChangeKind::Modified);

        // 3. Rename another document; the new path gets the new marker.
        let renamed = live[(rng.next() % live.len() as u64) as usize].clone();
        let target = format!("churn-{minute:04}-renamed.txt");
        std::fs::rename(corpus.join(&renamed), corpus.join(&target))?;
        write(&corpus.join(&target), &body(minute, &marker_token(&target)))?;
        submit(
            &engine,
            &root.id,
            &target,
            ChangeKind::Renamed {
                from: RelPath(renamed.clone()),
            },
        );
        live.retain(|name| name != &renamed);
        live.push(target);

        // 4. Remove a document from the live set.
        let removed = live[(rng.next() % live.len() as u64) as usize].clone();
        std::fs::remove_file(corpus.join(&removed))?;
        submit(&engine, &root.id, &removed, ChangeKind::Removed);
        live.retain(|name| name != &removed);

        // 5. A duplicate modify the watcher must coalesce; the store must not
        // gain a second row for one path.
        let duplicate = live[0].clone();
        submit(&engine, &root.id, &duplicate, ChangeKind::Modified);
        live.sort();

        // Convergence is stated over observables, not over a transient count:
        // the index must hold the live set, the scheduler must be idle, and the
        // removed document must be absent from the lexical index it was in.
        assert!(
            wait_until(120, || {
                drained(&engine)
                    && search_names(&engine).as_deref() == Some(live.as_slice())
                    && marker_hits(&engine, &removed) == 0
            }),
            "minute {minute}: never converged; index {} files, live {} files, \
             removed marker hits {}",
            indexed_files(&engine),
            live.len(),
            marker_hits(&engine, &removed)
        );
        let status = engine.index_control().status();
        assert!(
            status.lanes.iter().all(|lane| lane.failed == 0),
            "minute {minute}: a lane recorded a failure: {status:?}"
        );

        // Search keeps answering while churn continues, and no hit names a
        // deleted document. Only the live set can match the churn token.
        let response = engine.search(&SearchRequest {
            query: "churn".into(),
            limit: Some(64),
            utc_offset_minutes: None,
            typing: false,
        })?;
        assert!(
            !response.hits.is_empty(),
            "minute {minute}: search must still serve"
        );
        for hit in &response.hits {
            let name = Path::new(&hit.path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            assert!(
                live.contains(&name),
                "minute {minute}: a hit names {name}, outside the live set"
            );
        }
    }

    let expected = live.len() as u64;
    let before_restart: Vec<String> = live.clone();
    engine.shutdown()?;

    // SPEC-0006-R16: the converged store reopens with the same rows and still
    // answers, which is what a 72 h run must guarantee across app restarts.
    let reopened = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    assert!(
        wait_until(120, || drained(&reopened)),
        "the reopened engine drains its reconcile"
    );
    assert_eq!(
        indexed_files(&reopened),
        expected,
        "the restart loses no file"
    );
    let response = reopened.search(&SearchRequest {
        query: "churn".into(),
        limit: Some(64),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(!response.hits.is_empty(), "the restart still serves");
    for hit in &response.hits {
        let name = Path::new(&hit.path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        assert!(
            before_restart.contains(&name),
            "after restart a hit names {name}, outside the live set"
        );
    }
    reopened.shutdown()?;
    Ok(())
}
