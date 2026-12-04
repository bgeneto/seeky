//! The ready window is the top `k` by aged priority (SPEC-0007-R48): the
//! store's query returns the same jobs, in the same order, as a full sort of
//! every ready job by `IndexJob::sort_key`, so rows that aging promotes are
//! never hidden behind a full window of a lower stored priority.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use common::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use seeky_core::{
    BAND_BULK, BAND_OCR_BACKFILL, BAND_RECONCILE, GenerationId, JobTrigger, Lane, aged_priority,
};
use seeky_store::Store;

const AGING_MS: i64 = 1_000;

/// One ready row: `(trigger, stored priority, enqueued_at)`.
type Row = (JobTrigger, i32, i64);

fn store_with_root(test_dir: &TestDir) -> (Store, String) {
    let store = open(test_dir).unwrap();
    let root = test_dir.path().join("docs");
    std::fs::create_dir_all(&root).unwrap();
    let root_id = add_root(&store, &root).unwrap();
    (store, root_id)
}

/// Replace every job with `rows`, ids 1.., in one lane and generation.
fn load(connection: &rusqlite::Connection, root_id: &str, lane: Lane, rows: &[Row]) {
    let generation = if lane == Lane::Semantic { 1 } else { 0 };
    let tx = connection.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM jobs", []).unwrap();
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO jobs (id, root_id, rel_path, lane, generation_id, state, trigger,
                     priority, attempts, enqueued_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6, ?7, 0, ?8)",
            )
            .unwrap();
        for (index, (trigger, priority, enqueued_at)) in rows.iter().enumerate() {
            let id = i64::try_from(index).unwrap() + 1;
            insert
                .execute(rusqlite::params![
                    id,
                    root_id,
                    format!("f{id}.txt"),
                    lane.as_str(),
                    generation,
                    trigger.as_str(),
                    priority,
                    enqueued_at
                ])
                .unwrap();
        }
    }
    tx.commit().unwrap();
}

/// The ids a full sort by effective priority, then age, then id, puts first.
fn expected_top(rows: &[Row], now_ms: i64, aging_ms: i64, k: usize) -> Vec<i64> {
    let mut keyed: Vec<((i32, i64, i64), i64)> = rows
        .iter()
        .enumerate()
        .map(|(index, (trigger, priority, enqueued_at))| {
            let id = i64::try_from(index).unwrap() + 1;
            let aged = aged_priority(*priority, *trigger, *enqueued_at, now_ms, aging_ms);
            ((aged, *enqueued_at, id), id)
        })
        .collect();
    keyed.sort_unstable();
    keyed.into_iter().take(k).map(|(_, id)| id).collect()
}

fn window(store: &Store, lane: Lane, now_ms: i64, aging_ms: i64, k: usize) -> Vec<i64> {
    let snapshot = store.read().unwrap();
    let jobs = if lane == Lane::Semantic {
        snapshot
            .ready_semantic_jobs_aged(Some(GenerationId(1)), now_ms, aging_ms, k)
            .unwrap()
    } else {
        snapshot
            .ready_jobs_aged(lane, None, now_ms, aging_ms, k)
            .unwrap()
    };
    jobs.into_iter().map(|job| job.id.0).collect()
}

// SPEC-0007-R48: more than a window of fresh reconcile rows (stored priority
// 3) no longer hides a bulk row that aging promoted to band 1, in either lane.
#[test]
fn ready_window_orders_by_aged_priority_past_a_full_window_of_lower_stored_priority() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = store_with_root(&test_dir);
    let now = 100 * AGING_MS;
    let k = 8;
    let mut rows: Vec<Row> = (0..20)
        .map(|_| (JobTrigger::Reconcile, BAND_RECONCILE, now))
        .collect();
    // Waited three aging steps: 4 - 3 = band 1, above every fresh reconcile row.
    rows.push((JobTrigger::BulkScan, BAND_BULK, now - 3 * AGING_MS));
    // OCR backfill that waited long never passes bulk text's floor (band 4).
    rows.push((JobTrigger::OcrBackfill, BAND_OCR_BACKFILL, 0));
    let connection = raw(&test_dir);
    for lane in [Lane::Fast, Lane::Semantic] {
        load(&connection, &root_id, lane, &rows);
        let got = window(&store, lane, now, AGING_MS, k);
        assert_eq!(got.first(), Some(&21), "the aged bulk row leads: {got:?}");
        assert_eq!(got, expected_top(&rows, now, AGING_MS, k));
        assert!(!got.contains(&22), "OCR backfill stays behind: {got:?}");
    }
    store.shutdown().unwrap();
}

fn has_trigger_index(test_dir: &TestDir) -> bool {
    raw(test_dir)
        .query_row(
            "SELECT count(*) FROM sqlite_master
             WHERE type = 'index' AND name = 'idx_jobs_ready_trigger'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

// SPEC-0007-R48 / SPEC-0006-R3: the trigger-ordered ready index the aged
// window seeks exists on a new store and after the upgrade from v8.
#[test]
fn ready_window_index_exists_on_new_and_upgraded_stores() {
    let test_dir = TestDir::new().unwrap();
    let (store, _) = store_with_root(&test_dir);
    store.shutdown().unwrap();
    assert!(has_trigger_index(&test_dir));

    raw(&test_dir)
        .execute_batch(
            "DROP INDEX idx_jobs_ready_trigger;
             PRAGMA user_version = 8;",
        )
        .unwrap();
    let store = open(&test_dir).unwrap();
    store.shutdown().unwrap();
    assert!(has_trigger_index(&test_dir));
    let version: i64 = raw(&test_dir)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, i64::from(seeky_store::LATEST_SCHEMA_VERSION));
}

fn trigger() -> impl Strategy<Value = JobTrigger> {
    prop_oneof![
        Just(JobTrigger::UserOpened),
        Just(JobTrigger::UserReindex),
        Just(JobTrigger::Watcher),
        Just(JobTrigger::Reconcile),
        Just(JobTrigger::BulkScan),
        Just(JobTrigger::GenerationBuild),
        Just(JobTrigger::CapabilityReady),
        Just(JobTrigger::OcrBackfill),
    ]
}

fn rows() -> impl Strategy<Value = Vec<Row>> {
    // Stored priorities include values outside the bands, and instants after
    // `now`, so the query's catch-all partition and the clamp are exercised.
    prop::collection::vec((trigger(), -1_i32..=7, 0_i64..=12_000), 0..80)
}

// SPEC-0007-R48 (property): for any ready set, window size, aging step, and
// lane, the store's window equals the first `k` of the full aged sort.
#[test]
fn ready_window_top_k_equals_full_aged_sort() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = store_with_root(&test_dir);
    let connection = raw(&test_dir);
    let mut runner = TestRunner::new(Config {
        cases: 96,
        ..Config::default()
    });
    let strategy = (
        rows(),
        1_usize..=24,
        prop_oneof![Just(0_i64), Just(1_i64), 1_i64..=3_000],
        prop_oneof![Just(Lane::Fast), Just(Lane::Semantic)],
    );
    runner
        .run(&strategy, |(rows, k, aging_ms, lane)| {
            let now = 10_000;
            load(&connection, &root_id, lane, &rows);
            prop_assert_eq!(
                window(&store, lane, now, aging_ms, k),
                expected_top(&rows, now, aging_ms, k)
            );
            Ok(())
        })
        .unwrap();
    store.shutdown().unwrap();
}

/// The window query before SPEC-0007-R48, frozen here so the microbenchmark
/// keeps measuring it: the top `k` by stored priority.
const STORED_ORDER_WINDOW: &str = "SELECT j.id, j.trigger, j.priority, j.enqueued_at
     FROM jobs j
     WHERE j.lane = 'semantic' AND j.state = 'pending' AND j.generation_id = ?1
       AND (j.not_before IS NULL OR j.not_before <= ?2)
       AND NOT EXISTS (
           SELECT 1 FROM jobs f
           WHERE f.root_id = j.root_id AND f.rel_path = j.rel_path
             AND f.lane = 'fast' AND f.generation_id = 0 AND f.state = 'pending')
     ORDER BY j.priority, j.enqueued_at, j.id
     LIMIT ?3";

fn percentiles(samples: &mut [std::time::Duration]) -> (f64, f64) {
    samples.sort_unstable();
    (
        samples[samples.len() / 2].as_secs_f64() * 1000.0,
        samples[(samples.len() - 1) * 95 / 100].as_secs_f64() * 1000.0,
    )
}

// SPEC-0007-R48: the claim's window read at 100,000 pending semantic rows,
// before (stored-priority window) and after (aged window).
#[test]
#[ignore = "SPEC-0007-R48 claim() microbenchmark; run with --release --ignored --nocapture"]
fn claim_window_microbenchmark_at_100k_pending_rows() {
    let test_dir = TestDir::new().unwrap();
    let (store, root_id) = store_with_root(&test_dir);
    let now = 1_000 * AGING_MS;
    // A bulk backlog of every age, OCR backfill behind it, and a burst of
    // fresh reconcile rows that fills a stored-priority window.
    let rows: Vec<Row> = (0..100_000_i64)
        .map(|index| match index % 10 {
            0 => (JobTrigger::OcrBackfill, BAND_OCR_BACKFILL, now - index),
            1 if index < 2_000 => (JobTrigger::Reconcile, BAND_RECONCILE, now),
            _ => (JobTrigger::BulkScan, BAND_BULK, now - index * 10),
        })
        .collect();
    let connection = raw(&test_dir);
    load(&connection, &root_id, Lane::Semantic, &rows);
    // A fast-lane backlog on other paths, so the semantic gate's lookup is
    // measured against pending fast rows. No ANALYZE: the store never runs
    // it, so the planner works without statistics, as on a user's machine.
    connection
        .execute(
            "INSERT INTO jobs (root_id, rel_path, lane, generation_id, state, trigger,
                 priority, attempts, enqueued_at)
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
             SELECT ?1, 'fast/' || i || '.txt', 'fast', 0, 'pending', 'BulkScan', 4, 0, i
             FROM n",
            [&root_id],
        )
        .unwrap();
    let k = 64;
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut after_sql = Vec::new();
    for index in 0..53 {
        let start = std::time::Instant::now();
        let mut statement = connection.prepare_cached(STORED_ORDER_WINDOW).unwrap();
        let stored: Vec<i64> = statement
            .query_map(rusqlite::params![1, now, 64], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let before_time = start.elapsed();
        assert_eq!(stored.len(), k);

        let start = std::time::Instant::now();
        let aged = window(&store, Lane::Semantic, now, AGING_MS, k);
        let after_time = start.elapsed();

        // The same aged window on the raw connection, comparable with `before`.
        let start = std::time::Instant::now();
        let raw_aged: Vec<i64> = seeky_store::ready_semantic_window_for_test(
            &connection,
            GenerationId(1),
            now,
            AGING_MS,
            k,
        )
        .unwrap()
        .into_iter()
        .map(|job| job.id.0)
        .collect();
        let after_sql_time = start.elapsed();
        assert_eq!(raw_aged, aged);
        assert_eq!(aged, expected_top(&rows, now, AGING_MS, k));
        if index >= 3 {
            before.push(before_time);
            after.push(after_time);
            after_sql.push(after_sql_time);
        }
    }
    for (operation, times) in [
        ("claim_window_100000_pending_before", &mut before),
        ("claim_window_100000_pending_after_sql", &mut after_sql),
        ("claim_window_100000_pending_after_via_store", &mut after),
    ] {
        let (p50, p95) = percentiles(times);
        println!("{operation} p50_ms={p50:.3} p95_ms={p95:.3}");
    }
    let mut plan = connection
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            seeky_store::ready_semantic_window_sql_for_test()
        ))
        .unwrap();
    let details: Vec<String> = plan
        .query_map(
            rusqlite::named_params! {
                ":lane": "semantic",
                ":generation": 1,
                ":priority": BAND_BULK,
                ":trigger": "BulkScan",
                ":ready_at": now,
                ":limit": 64,
            },
            |row| row.get::<_, String>(3),
        )
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for detail in &details {
        println!("plan: {detail}");
    }
    let mut plan = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {STORED_ORDER_WINDOW}"))
        .unwrap();
    let details: Vec<String> = plan
        .query_map(rusqlite::params![1, now, 64], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for detail in &details {
        println!("plan before: {detail}");
    }
    store.shutdown().unwrap();
}
