//! SPEC-0002 v2 progressive-search acceptance tests (section 10.6.1).
//!
//! Hardware-free: lexical engines, a deterministic fake embedder, and fake
//! rerankers only. Every test uses its own temporary directory and no network.

#![allow(clippy::unwrap_used)]
#![allow(clippy::too_many_lines)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, RngSeed, TestRunner};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, CrossEncoderReranker, Emission, GovernorHint, HitUnit,
    InferError, Modality, ModelRole, NoTextReason, OutputActivation, Precision, ProviderKind,
    RankingConfig, RerankOptions, StageSwitch, TaggedVector, TextEmbedder,
};
use seeky_engine::{
    Engine, EngineConfig, EngineError, SearchHit, SearchOptions, SearchPoll, SearchRequest,
    SearchSession, SearchSessionOptions, SearchStage, SearchUpdate, SessionId, SessionMessage,
    SessionOutcome, Supersession,
};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn Error>>;

const NEEDLE: &str =
    "The needle appears in this benchmark document so lexical retrieval can find it. ";

/// A generous bound for a hardware-free session; no test sleeps to synchronize.
const DEADLINE: Duration = Duration::from_secs(20);

fn write(root: &Path, relative: &str, content: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, content)?;
    Ok(path)
}

/// An engine whose one-time work of the first start is over. Its commits would
/// drop the state that an upgrade starts from (SPEC-0002-R28), and one of them
/// queues the files without text again.
fn started_engine(test_dir: &TestDir) -> Result<Engine, Box<dyn Error>> {
    let engine = lexical_engine(test_dir, Arc::new(NoopEvents))?;
    assert!(engine.wait_for_backfills_for_test(Duration::from_secs(60)));
    Ok(engine)
}

fn corpus(test_dir: &TestDir, files: &[(&str, &str)]) -> Result<(Engine, PathBuf), Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    for (relative, content) in files {
        write(&root, relative, content)?;
    }
    let engine = started_engine(test_dir)?;
    engine.index_path(&root)?;
    Ok((engine, root))
}

fn request(query: &str, limit: Option<usize>) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit,
        utc_offset_minutes: None,
        typing: false,
    }
}

fn interactive() -> SearchSessionOptions {
    SearchSessionOptions::default()
}

fn superseding() -> SearchSessionOptions {
    SearchSessionOptions {
        supersession: Supersession::CancelActiveInteractive,
        ..SearchSessionOptions::default()
    }
}

/// No optional stage: the smallest pipeline, for the tests that are about the
/// session and not about the ranking.
fn smallest_ranking() -> RankingConfig {
    let mut config = RankingConfig::default();
    config.candidate.filename = 40;
    config.candidate.lexical = 80;
    config.candidate.dense = 80;
    config.dedupe.enabled = false;
    config.rerank.enabled = false;
    config
}

/// Drain a session to its terminal outcome with a bounded wait per step.
fn drain(session: &SearchSession) -> (Vec<SearchUpdate>, Arc<SessionOutcome>) {
    let deadline = Instant::now() + DEADLINE;
    let mut updates = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "session did not finish in time");
        match session.next_timeout(Duration::from_millis(50)) {
            SearchPoll::Update(update) => updates.push(*update),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(outcome) => return (updates, outcome),
        }
    }
}

/// Drain a session as the shell's channel forwarder does (SPEC-0002 §10.4.5,
/// D-0103): every update, then the one terminal control message of a failure.
fn drain_messages(session: &SearchSession) -> (Vec<SessionMessage>, Arc<SessionOutcome>) {
    let deadline = Instant::now() + DEADLINE;
    let mut messages = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "session did not finish in time");
        match session.next_timeout(Duration::from_millis(50)) {
            SearchPoll::Update(update) => messages.push(SessionMessage::Update(update)),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(outcome) => {
                if let Some(failure) = SessionMessage::terminal(session.id(), &outcome) {
                    messages.push(failure);
                }
                return (messages, outcome);
            }
        }
    }
}

fn stages(updates: &[SearchUpdate]) -> Vec<Emission> {
    updates.iter().map(|update| update.stage).collect()
}

fn hit_key(hit: &SearchHit) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        hit.chunk_id, hit.doc_id, hit.path, hit.start, hit.end
    )
}

fn wait_until(condition: impl Fn() -> bool) {
    assert!(common::wait_until(condition), "condition not met in time");
}

/// SPEC-0002-R26
#[test]
fn session_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SearchSession>();
    assert_send_sync::<Arc<SearchSession>>();
}

/// SPEC-0002-R26
#[test]
fn session_ids_are_opaque_and_monotonic() -> TestResult {
    let test_dir = TestDir::new("session-ids")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let first = engine.start_search(&request("needle", None), &interactive())?;
    let second = engine.start_search(&request("needle", None), &interactive())?;
    assert!(second.id() > first.id(), "ids are monotonic");
    assert_ne!(first.id(), second.id(), "ids are distinct");
    assert!(format!("{:?}", first.id()).contains(&first.id().0.to_string()));
    let _ = first.cancel();
    let _ = second.cancel();
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R26: dropping the last owner cancels the session.
#[test]
fn dropping_a_session_cancels_it() -> TestResult {
    let test_dir = TestDir::new("session-drop")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    {
        let session = engine.start_search(&request("needle", None), &interactive())?;
        drop(session);
    }
    wait_until(|| engine.session_visible_for_test() == 0);
    wait_until(|| engine.session_live_workers_for_test() == 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R27
#[test]
fn invalid_start_creates_no_session() -> TestResult {
    let test_dir = TestDir::new("invalid-start")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let evaluation = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    let error = engine
        .start_search(&request("needle", None), &evaluation)
        .expect_err("evaluation needs an explicit limit");
    assert!(matches!(error, EngineError::InvalidInput(_)), "{error:?}");
    assert_eq!(engine.session_visible_for_test(), 0);
    assert_eq!(engine.session_live_workers_for_test(), 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R27
#[test]
fn invalid_start_does_not_cancel_active_session() -> TestResult {
    let test_dir = TestDir::new("invalid-keeps-active")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let active = engine.start_search(&request("needle", None), &superseding())?;
    let invalid = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            ..Default::default()
        },
        supersession: Supersession::CancelActiveInteractive,
        ..SearchSessionOptions::default()
    };
    assert!(
        engine
            .start_search(&request("needle", None), &invalid)
            .is_err()
    );
    let (updates, outcome) = drain(&active);
    assert!(!updates.is_empty(), "the active session kept running");
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R27, R33
#[test]
fn supersession_happens_only_after_validation() -> TestResult {
    let test_dir = TestDir::new("supersede-after-validation")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let active = engine.start_search(&request("needle", None), &superseding())?;
    // An invalid filter names no root: validation fails before supersession.
    let invalid = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            filters: Some(seeky_engine::MetadataFilter {
                folder: Some(seeky_engine::FolderFilter {
                    root_id: "missing-root".into(),
                    relative_prefix: String::new(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        supersession: Supersession::CancelActiveInteractive,
        ..SearchSessionOptions::default()
    };
    assert!(
        engine
            .start_search(&request("needle", None), &invalid)
            .is_err()
    );
    let (updates, outcome) = drain(&active);
    assert!(!updates.is_empty());
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R27
#[test]
fn evaluation_session_rejects_supersession() -> TestResult {
    let test_dir = TestDir::new("eval-supersede")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let options = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            ..Default::default()
        },
        supersession: Supersession::CancelActiveInteractive,
        ..SearchSessionOptions::default()
    };
    let error = engine
        .start_search(&request("needle", Some(10)), &options)
        .expect_err("evaluation sessions cannot supersede");
    assert!(matches!(error, EngineError::InvalidInput(_)));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28
#[test]
fn instant_is_always_the_first_emission() -> TestResult {
    let test_dir = TestDir::new("instant-first")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[("a.txt", NEEDLE), ("b.txt", &format!("{NEEDLE} b"))],
    )?;
    engine.set_ranking_config(smallest_ranking())?;
    for query in ["needle", "zzyzx quaternion"] {
        let (updates, _outcome) =
            drain(&engine.start_search(&request(query, None), &interactive())?);
        assert_eq!(
            updates.first().map(|update| update.stage),
            Some(Emission::Instant)
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28: one case per budget.
#[test]
fn emissions_follow_the_stage_budget() -> TestResult {
    let test_dir = TestDir::new("stage-budget")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[("a.txt", NEEDLE), ("b.txt", &format!("{NEEDLE} b"))],
    )?;
    engine.set_ranking_config(smallest_ranking())?;
    let cases = [
        (Some(Emission::Instant), vec![Emission::Instant]),
        (
            Some(Emission::Hybrid),
            vec![Emission::Instant, Emission::Hybrid],
        ),
        (
            Some(Emission::Refined),
            vec![Emission::Instant, Emission::Hybrid, Emission::Refined],
        ),
        (
            None,
            vec![Emission::Instant, Emission::Hybrid, Emission::Refined],
        ),
    ];
    for (stop_after, expected) in cases {
        let options = SearchSessionOptions {
            stop_after,
            ..SearchSessionOptions::default()
        };
        let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &options)?);
        assert_eq!(stages(&updates), expected, "stop_after={stop_after:?}");
        assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28: `stop_after` never raises the class budget.
#[test]
fn stop_after_only_lowers_the_budget() -> TestResult {
    let test_dir = TestDir::new("stop-after-lowers")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("550e8400-e29b-41d4-a716-446655440000.txt", NEEDLE),
            ("b.txt", NEEDLE),
        ],
    )?;
    engine.set_ranking_config(smallest_ranking())?;
    // An identifier-shaped query's class budget stops at Hybrid; asking for
    // Reranked cannot raise it.
    let options = SearchSessionOptions {
        stop_after: Some(Emission::Reranked),
        ..SearchSessionOptions::default()
    };
    let (updates, _outcome) = drain(&engine.start_search(
        &request("550e8400-e29b-41d4-a716-446655440000", None),
        &options,
    )?);
    assert_eq!(stages(&updates), vec![Emission::Instant, Emission::Hybrid]);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28, R40
#[test]
fn no_reranked_emission_without_a_reranker() -> TestResult {
    let test_dir = TestDir::new("no-reranker")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!stages(&updates).contains(&Emission::Reranked));
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28
#[test]
fn final_flag_marks_the_last_update() -> TestResult {
    let test_dir = TestDir::new("final-flag")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let finals: Vec<usize> = updates
        .iter()
        .enumerate()
        .filter(|(_, update)| update.is_final)
        .map(|(index, _)| index)
        .collect();
    assert_eq!(finals, vec![updates.len() - 1]);
    let sequences: Vec<u32> = updates.iter().map(|update| update.sequence).collect();
    let mut sorted = sequences.clone();
    sorted.sort_unstable();
    assert_eq!(sequences, sorted, "sequence is strictly increasing");
    assert_eq!(sequences.first(), Some(&0));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28
#[test]
fn terminal_outcome_is_created_once_and_repeats() -> TestResult {
    let test_dir = TestDir::new("terminal-repeat")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let (_, first) = drain(&session);
    let SearchPoll::Finished(second) = session.next() else {
        panic!("Finished repeats");
    };
    let SearchPoll::Finished(third) = session.next() else {
        panic!("Finished repeats");
    };
    assert!(Arc::ptr_eq(&first, &second));
    assert!(Arc::ptr_eq(&first, &third));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R29
#[test]
fn each_update_carries_the_full_list() -> TestResult {
    let test_dir = TestDir::new("full-list")?;
    let files: Vec<(String, String)> = (0..8)
        .map(|index| {
            (
                format!("doc-{index}.txt"),
                format!("{NEEDLE} number {index}"),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let (engine, _root) = corpus(&test_dir, &refs)?;
    engine.set_ranking_config(smallest_ranking())?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", Some(5)), &interactive())?);
    for update in &updates {
        assert!(update.response.hits.len() <= 5);
    }
    let final_list = &updates.last().expect("an emission").response.hits;
    let blocking = engine.search(&request("needle", Some(5)))?;
    assert_eq!(hits_json(final_list), hits_json(&blocking.hits));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R29
#[test]
fn hit_identity_is_stable_across_emissions() -> TestResult {
    let test_dir = TestDir::new("stable-identity")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} alpha")),
            ("b.txt", &format!("{NEEDLE} beta")),
            ("c.txt", &format!("{NEEDLE} gamma")),
        ],
    )?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let mut seen: BTreeMap<i64, String> = BTreeMap::new();
    for update in &updates {
        for hit in &update.response.hits {
            match seen.get(&hit.chunk_id) {
                Some(key) => assert_eq!(key, &hit_key(hit), "identity changed between emissions"),
                None => {
                    seen.insert(hit.chunk_id, hit_key(hit));
                }
            }
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R29, R41
#[test]
fn update_response_is_the_v1_shape() -> TestResult {
    let test_dir = TestDir::new("v1-shape")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let value = serde_json::to_value(&updates[0].response)?;
    let keys: BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["backend", "hits", "semantic_used", "took_ms"])
    );
    engine.shutdown()?;
    Ok(())
}

/// The canonical stage list of one emission's events.
fn event_stages(update: &SearchUpdate) -> Vec<(&'static str, &'static str)> {
    update
        .events
        .iter()
        .filter_map(|event| match event {
            seeky_core::RankingEvent::Stage(stage) => {
                assert_eq!(
                    stage.emission, update.stage,
                    "event emission matches update"
                );
                Some((stage.stage.label(), "stage"))
            }
            seeky_core::RankingEvent::Degraded { .. } => None,
        })
        .collect()
}

/// SPEC-0002-R30
#[test]
fn stages_are_canonical_and_unique_per_emission() -> TestResult {
    let test_dir = TestDir::new("stages-canonical")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let canonical: BTreeMap<Emission, Vec<&'static str>> = Emission::ALL
        .into_iter()
        .map(|emission| {
            (
                emission,
                emission
                    .stages()
                    .iter()
                    .map(|stage| stage.label())
                    .collect(),
            )
        })
        .collect();
    for update in &updates {
        let reported: Vec<&str> = event_stages(update)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let mut unique = reported.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), reported.len(), "no stage reported twice");
        let expected = &canonical[&update.stage];
        let mut cursor = 0;
        for label in &reported {
            // Each reported stage appears in canonical order.
            let position = expected[cursor..]
                .iter()
                .position(|candidate| candidate == label);
            let position = position
                .unwrap_or_else(|| panic!("{label} is not canonical for {:?}", update.stage));
            cursor += position + 1;
        }
    }
    engine.shutdown()?;
    Ok(())
}

fn all_stage_occurrences(updates: &[SearchUpdate]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for update in updates {
        for (label, _) in event_stages(update) {
            *counts.entry(label).or_insert(0) += 1;
        }
    }
    counts
}

/// SPEC-0002-R30: only Retrieve, Document, and Snippets repeat.
#[test]
fn stage_repeats_only_where_spec_0010_names_them() -> TestResult {
    let test_dir = TestDir::new("stage-repeats")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    for (label, count) in all_stage_occurrences(&updates) {
        let allowed = match label {
            "retrieve" | "document" => 2,
            "snippets" => 3,
            _ => 1,
        };
        assert!(count <= allowed, "{label} ran {count} times");
    }
    // SPEC-0002-R80: each list of this pass makes its line of text.
    let with_snippets: Vec<Emission> = updates
        .iter()
        .filter(|update| {
            event_stages(update)
                .iter()
                .any(|(label, _)| *label == "snippets")
        })
        .map(|update| update.stage)
        .collect();
    assert_eq!(
        with_snippets,
        vec![Emission::Instant, Emission::Hybrid, Emission::Refined]
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R30
#[test]
fn retrieve_repeats_in_instant_and_hybrid_only() -> TestResult {
    let test_dir = TestDir::new("retrieve-twice")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let mut emissions = Vec::new();
    for update in &updates {
        if event_stages(update)
            .iter()
            .any(|(label, _)| *label == "retrieve")
        {
            emissions.push(update.stage);
        }
    }
    assert_eq!(emissions, vec![Emission::Instant, Emission::Hybrid]);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R30
#[test]
fn document_repeats_in_instant_and_hybrid_only() -> TestResult {
    let test_dir = TestDir::new("document-twice")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let mut emissions = Vec::new();
    for update in &updates {
        if event_stages(update)
            .iter()
            .any(|(label, _)| *label == "document")
        {
            emissions.push(update.stage);
        }
    }
    assert_eq!(emissions, vec![Emission::Instant, Emission::Hybrid]);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R30
#[test]
fn event_emission_matches_the_update_stage() -> TestResult {
    let test_dir = TestDir::new("event-emission")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    for update in &updates {
        for event in &update.events {
            if let seeky_core::RankingEvent::Stage(stage) = event {
                assert_eq!(stage.emission, update.stage);
            }
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R30: the reloaded stage set of a session is the spec's order.
#[test]
fn stage_events_match_spec_0010_order() -> TestResult {
    let test_dir = TestDir::new("stage-order")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let expected = BTreeMap::from([
        (
            Emission::Instant,
            vec!["analyze", "retrieve", "document", "snippets"],
        ),
        (
            Emission::Hybrid,
            vec!["retrieve", "fuse", "document", "dedupe", "snippets"],
        ),
        (Emission::Refined, vec!["snippets"]),
    ]);
    for update in &updates {
        if let Some(expected) = expected.get(&update.stage) {
            let reported: Vec<&str> = event_stages(update)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
            assert_eq!(&reported, expected, "{:?}", update.stage);
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R31: a stalled consumer does not block the writer, and its search
/// holds no read of the store.
#[test]
fn stalled_consumer_does_not_block_the_writer() -> TestResult {
    let test_dir = TestDir::new("stalled-writer")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let stalled = engine.start_search(&request("needle", None), &interactive())?;
    // No list is taken, so the hand-off fills up and the worker waits.
    wait_until(|| stalled.waiting_updates_for_test() == 2 && engine.open_snapshots_for_test() == 0);
    // A second root's index write must complete while the first session is
    // stalled on its full hand-off queue.
    let extra = test_dir.join("extra");
    std::fs::create_dir_all(&extra)?;
    std::fs::write(extra.join("b.txt"), NEEDLE)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let writer = engine.clone();
    std::thread::spawn(move || {
        let _ = tx.send(writer.index_path(&extra));
    });
    let result = rx.recv_timeout(DEADLINE).expect("writer finished");
    assert!(result.is_ok(), "{result:?}");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R31: no read of the store is open while the model embeds the
/// query, before and after the first list is taken.
#[test]
fn a_running_embedding_holds_no_read() -> TestResult {
    let test_dir = TestDir::new("embedding-read")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    let (model, blocked, release) = BlockingEmbedder::new();
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(model),
    )?;
    engine.index_path(&root)?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    assert!(blocked.recv_timeout(DEADLINE).is_ok(), "the model is asked");
    // The model is asked beside the first searches (R82). After the quick list
    // the worker only waits for the vector.
    wait_until(|| session.waiting_updates_for_test() == 1);
    wait_until(|| engine.open_snapshots_for_test() == 0);
    let SearchPoll::Update(first) = session.next_timeout(DEADLINE) else {
        panic!("the first list");
    };
    assert_eq!(first.stage, Emission::Instant);
    wait_until(|| engine.open_snapshots_for_test() == 0);
    release.send(())?;
    let (_, outcome) = drain(&session);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R31: a stalled consumer does not stall another session.
#[test]
fn stalled_consumer_does_not_stall_another_session() -> TestResult {
    let test_dir = TestDir::new("stalled-other")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let _stalled = engine.start_search(&request("needle", None), &interactive())?;
    let other = engine.start_search(&request("needle", None), &interactive())?;
    let (updates, outcome) = drain(&other);
    assert!(!updates.is_empty());
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R31: no engine lock is held across delivery (writer and status
/// both stay live while a session is stalled mid-stream).
#[test]
fn no_lock_is_held_across_delivery_or_inference() -> TestResult {
    let test_dir = TestDir::new("no-lock-delivery")?;
    let (engine, root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    // Wait for the first update, then stop polling: the worker fills the
    // bounded queue and blocks at delivery.
    let SearchPoll::Update(_) = session.next_timeout(DEADLINE) else {
        panic!("an update");
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let writer = engine.clone();
    std::thread::spawn(move || {
        let _ = tx.send(writer.index_path(&root));
    });
    assert!(rx.recv_timeout(DEADLINE).expect("writer finished").is_ok());
    assert!(engine.status().is_ok());
    let _ = session.cancel();
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32
#[test]
fn cancel_is_non_blocking_and_idempotent() -> TestResult {
    let test_dir = TestDir::new("cancel-idempotent")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let started = Instant::now();
    assert!(session.cancel());
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(!session.cancel(), "the second cancel is a no-op");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32
#[test]
fn no_update_after_cancel_returns() -> TestResult {
    let test_dir = TestDir::new("cancel-no-update")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let _ = session.cancel();
    for _ in 0..3 {
        match session.next() {
            SearchPoll::Finished(outcome) => {
                assert!(matches!(*outcome, SessionOutcome::Cancelled { .. }));
            }
            SearchPoll::Update(_) => panic!("an update after cancel"),
            SearchPoll::Timeout => panic!("blocking poll timed out"),
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32
#[test]
fn cancel_discards_queued_updates() -> TestResult {
    let test_dir = TestDir::new("cancel-drain")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    // At least one update arrives; the queue may hold another at cancel time.
    let SearchPoll::Update(_) = session.next_timeout(DEADLINE) else {
        panic!("an update");
    };
    let _ = session.cancel();
    assert!(matches!(
        session.next(),
        SearchPoll::Finished(outcome) if matches!(*outcome, SessionOutcome::Cancelled { .. })
    ));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32: the worker observes the token at stage boundaries.
#[test]
fn cancel_is_polled_at_every_stage_boundary() -> TestResult {
    let test_dir = TestDir::new("cancel-boundary")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let SearchPoll::Update(first) = session.next_timeout(DEADLINE) else {
        panic!("an update");
    };
    assert_eq!(first.stage, Emission::Instant);
    let _ = session.cancel();
    let (rest, outcome) = drain(&session);
    assert!(rest.is_empty(), "no emission after cancel");
    assert!(matches!(*outcome, SessionOutcome::Cancelled { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32: cancellation leaves the index and the query cache alone.
#[test]
fn cancel_does_not_change_index_or_cache() -> TestResult {
    let test_dir = TestDir::new("cancel-state")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let before = engine.status()?;
    let cache_before = engine.query_cache_len_for_test();
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let _ = session.cancel();
    let _ = drain(&session);
    let after = engine.status()?;
    assert_eq!(
        serde_json::to_value(&before.counts)?,
        serde_json::to_value(&after.counts)?
    );
    assert_eq!(cache_before, engine.query_cache_len_for_test());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R33
#[test]
fn new_interactive_query_supersedes_the_old_one() -> TestResult {
    let test_dir = TestDir::new("supersede-old")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let old = engine.start_search(&request("needle", None), &superseding())?;
    let old_id = old.id();
    let new = engine.start_search(&request("needle", None), &superseding())?;
    let new_id: SessionId = new.id();
    let (updates, outcome) = drain(&old);
    assert!(
        updates.is_empty(),
        "superseded session delivered {updates:?}"
    );
    match &*outcome {
        SessionOutcome::Superseded { by, .. } => assert_eq!(*by, new_id),
        other => panic!("expected Superseded, got {other:?}"),
    }
    assert_ne!(old_id, new_id);
    let (new_updates, _new_outcome) = drain(&new);
    assert!(!new_updates.is_empty());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R33
#[test]
fn superseded_session_emits_nothing_after_the_new_start() -> TestResult {
    let test_dir = TestDir::new("supersede-silent")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let old = engine.start_search(&request("needle", None), &superseding())?;
    let _new = engine.start_search(&request("needle", None), &superseding())?;
    // Every poll after the new start is the terminal outcome.
    match old.next_timeout(Duration::from_millis(50)) {
        SearchPoll::Finished(outcome) => {
            assert!(matches!(*outcome, SessionOutcome::Superseded { .. }));
        }
        SearchPoll::Update(update) => panic!("an update after supersession: {update:?}"),
        SearchPoll::Timeout => panic!("superseded session is terminal"),
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R33
#[test]
fn supersession_does_not_affect_evaluation_sessions() -> TestResult {
    let test_dir = TestDir::new("supersede-eval")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let evaluation = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            ..Default::default()
        },
        supersession: Supersession::None,
        ..SearchSessionOptions::default()
    };
    let evaluation_session = engine.start_search(&request("needle", Some(10)), &evaluation)?;
    let _interactive = engine.start_search(&request("needle", None), &superseding())?;
    let (_updates, outcome) = drain(&evaluation_session);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R33
#[test]
fn at_most_one_interactive_session_is_active() -> TestResult {
    let test_dir = TestDir::new("one-active")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let _first = engine.start_search(&request("needle", None), &superseding())?;
    let second = engine.start_search(&request("needle", None), &superseding())?;
    assert_eq!(
        engine.session_active_interactive_for_test(),
        Some(second.id())
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R34
#[test]
fn fifth_concurrent_session_is_search_busy() -> TestResult {
    let test_dir = TestDir::new("busy-five")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let mut sessions = Vec::new();
    for _ in 0..4 {
        sessions.push(engine.start_search(&request("needle", None), &interactive())?);
    }
    let error = engine
        .start_search(&request("needle", None), &interactive())
        .expect_err("the fifth session is refused");
    assert!(matches!(error, EngineError::SearchBusy), "{error:?}");
    for session in &sessions {
        let _ = session.cancel();
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R34
#[test]
fn live_worker_count_is_capped_at_eight() -> TestResult {
    let test_dir = TestDir::new("workers-eight")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    // Four visible workers that never finish fill the visible bound; cancelling
    // them keeps them retiring, so four fresh ones reach the worker bound.
    let mut retiring = Vec::new();
    for _ in 0..4 {
        retiring.push(engine.start_search(&request("needle", None), &interactive())?);
    }
    for session in &retiring {
        let _ = session.cancel();
    }
    let mut visible = Vec::new();
    for _ in 0..4 {
        visible.push(engine.start_search(&request("needle", None), &interactive())?);
    }
    assert!(engine.session_live_workers_for_test() <= 8);
    let error = engine
        .start_search(&request("needle", None), &interactive())
        .expect_err("the ninth worker is refused");
    assert!(matches!(error, EngineError::SearchBusy), "{error:?}");
    for session in &visible {
        let _ = session.cancel();
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R34
#[test]
fn slot_is_released_after_finish() -> TestResult {
    let test_dir = TestDir::new("slot-release")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let _ = drain(&session);
    wait_until(|| engine.session_visible_for_test() == 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R34
#[test]
fn cancelled_sessions_retire_their_workers() -> TestResult {
    let test_dir = TestDir::new("workers-retire")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let mut sessions = Vec::new();
    for _ in 0..3 {
        sessions.push(engine.start_search(&request("needle", None), &interactive())?);
    }
    for session in &sessions {
        let _ = session.cancel();
    }
    wait_until(|| engine.session_live_workers_for_test() == 0);
    assert_eq!(engine.session_visible_for_test(), 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R35: a missing optional stage degrades and the session completes.
#[test]
fn optional_stage_failures_degrade_and_complete() -> TestResult {
    let test_dir = TestDir::new("optional-degrade")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    let hybrid = updates
        .iter()
        .find(|update| update.stage == Emission::Hybrid)
        .expect("a Hybrid emission");
    let disabled = hybrid.events.iter().any(|event| {
        matches!(
            event,
            seeky_core::RankingEvent::Stage(stage)
                if stage.stage == seeky_core::RankingStage::Retrieve
                    && stage.switch == seeky_core::StageSwitch::DisabledByConfig
        )
    });
    assert!(
        disabled,
        "the absent dense retrieve is reported: {:?}",
        hybrid.events
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R35
#[test]
fn empty_results_are_a_successful_emission() -> TestResult {
    let test_dir = TestDir::new("empty-results")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, outcome) = drain(&engine.start_search(&request("zzyzx", None), &interactive())?);
    assert!(!updates.is_empty());
    assert!(updates.iter().all(|update| update.response.hits.is_empty()));
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    engine.shutdown()?;
    Ok(())
}

/// A transparent picture of one pixel.
const ONE_PIXEL_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\
\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\x0dIDATx\x9cc\0\x01\0\0\x05\0\x01\x0d\x0a\x2d\xb4\
\0\0\0\0IEND\xaeB`\x82";

// SPEC-0010-R71, SPEC-0006-R72, SPEC-0002-R71: a picture without text and an
// empty file are found by their names, among documents, in the first list and
// in the final one, with and without a reranker.
#[test]
fn a_file_without_text_is_found_by_its_name() -> TestResult {
    let test_dir = TestDir::new("file-without-text")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("recibo ferias.png"), ONE_PIXEL_PNG)?;
    write(&root, "recibo vazio.txt", "")?;
    for index in 0..4 {
        let text = format!("O recibo do contrato numero {index} foi entregue hoje.");
        write(&root, &format!("doc-{index}.txt"), &text)?;
    }
    let engine = started_engine(&test_dir)?;
    engine.set_image_ocr(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&root)?;

    for reranked in [false, true] {
        let mut config = RankingConfig::default();
        config.rerank.enabled = reranked;
        // The limit of time of the reranker is not what this test is about.
        config.rerank.latency_budget_ms = Some(60_000);
        engine.set_ranking_config(config)?;
        engine.set_reranker_for_test(
            reranked.then(|| Arc::new(RecordingReranker::new()) as Arc<dyn CrossEncoderReranker>),
        );
        let (updates, _) = drain(&engine.start_search(&request("recibo", None), &interactive())?);
        let first = updates.first().ok_or("the first list")?;
        let last = updates.last().ok_or("the final list")?;
        assert_eq!(first.stage, Emission::Instant);
        assert!(last.is_final);
        assert_eq!(last.stage == Emission::Reranked, reranked);
        for update in [first, last] {
            let hits = &update.response.hits;
            assert_eq!(hits.len(), 6, "{:?}", update.stage);
            for (name, reason) in [
                ("recibo ferias.png", NoTextReason::PictureTooSmall),
                ("recibo vazio.txt", NoTextReason::Empty),
            ] {
                let hit = hits
                    .iter()
                    .find(|hit| Path::new(&hit.path).ends_with(name))
                    .ok_or(name)?;
                assert_eq!(hit.unit, Some(HitUnit::File), "{name}");
                assert_eq!(hit.no_text, Some(reason), "{name}: {:?}", update.stage);
                assert_eq!((hit.chunk_id, hit.start, hit.end), (0, 0, 0));
                assert!(hit.snippet.is_empty());
            }
            assert_eq!(hits.iter().filter(|hit| hit.unit.is_none()).count(), 4);
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R35: a stage panic terminates the session and keeps the engine.
#[test]
fn stage_panic_terminates_without_poisoning_the_engine() -> TestResult {
    let test_dir = TestDir::new("stage-panic")?;
    let files: Vec<(String, String)> = (0..12)
        .map(|index| (format!("doc-{index}.txt"), format!("{NEEDLE} {index}")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let (engine, _root) = corpus(&test_dir, &refs)?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(PanickingReranker::new())));
    let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!updates.is_empty(), "earlier updates stay valid");
    match &*outcome {
        SessionOutcome::Failed { error, .. } => {
            assert!(matches!(
                error,
                seeky_engine::SessionError::Internal("stage panic")
            ));
        }
        other => panic!("expected a typed failure, got {other:?}"),
    }
    // A blocking search has no earlier list to keep, so it gives the typed
    // error. The panic never reaches the caller.
    let blocking = engine.search(&request("needle", Some(5)));
    assert!(
        matches!(&blocking, Err(EngineError::Internal(message)) if message == "stage panic"),
        "{blocking:?}"
    );
    // The engine stays usable: without the broken model both work.
    engine.set_reranker_for_test(None);
    let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    assert!(!updates.is_empty());
    assert!(!engine.search(&request("needle", Some(5)))?.hits.is_empty());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R35, D-0103: a failure after admission ends the channel with
/// exactly one typed control message, after the updates it kept, so the
/// desktop can keep its last list and offer a retry (SPEC-0014-R27).
#[test]
fn failed_session_ends_the_channel_with_one_terminal_message() -> TestResult {
    let test_dir = TestDir::new("terminal-message")?;
    let files: Vec<(String, String)> = (0..12)
        .map(|index| (format!("doc-{index}.txt"), format!("{NEEDLE} {index}")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let (engine, _root) = corpus(&test_dir, &refs)?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(PanickingReranker::new())));
    let session = engine.start_search(&request("needle", None), &interactive())?;
    let id = session.id();
    let (messages, outcome) = drain_messages(&session);

    assert!(
        matches!(*outcome, SessionOutcome::Failed { .. }),
        "{outcome:?}"
    );
    let failures: Vec<&SessionMessage> = messages
        .iter()
        .filter(|message| matches!(message, SessionMessage::Failed(_)))
        .collect();
    assert_eq!(failures.len(), 1, "exactly one control message");
    assert!(
        matches!(messages.last(), Some(SessionMessage::Failed(_))),
        "the control message follows every accepted update"
    );
    let Some(SessionMessage::Failed(failure)) = messages.last() else {
        unreachable!("asserted above");
    };
    assert_eq!(failure.session_id, id, "identity is preserved");
    assert_eq!(
        failure.cause,
        seeky_engine::SessionFailureCause::Internal,
        "the stage panic is typed, not a message"
    );
    assert!(
        messages
            .iter()
            .filter(|message| matches!(message, SessionMessage::Update(_)))
            .count()
            > 0,
        "the earlier emissions stay valid (R35)"
    );
    // A success or cancel never carries one; only the failure path does.
    assert!(
        SessionMessage::terminal(
            id,
            &SessionOutcome::Completed {
                last_stage: Emission::Refined,
                emissions: 1,
                total_ns: 0,
            }
        )
        .is_none()
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R36: session metadata carries no query text or path.
#[test]
fn session_metadata_contains_no_query_or_path() -> TestResult {
    let test_dir = TestDir::new("privacy-metadata")?;
    let (engine, root) = corpus(
        &test_dir,
        &[("secret-name.txt", &format!("{NEEDLE} secret-passage-token"))],
    )?;
    let session = engine.start_search(
        &SearchRequest {
            query: "query-sentinel-needle".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        },
        &SearchSessionOptions {
            search: seeky_engine::SearchOptions {
                telemetry: true,
                ..Default::default()
            },
            ..SearchSessionOptions::default()
        },
    )?;
    let (updates, outcome) = drain(&session);
    let mut metadata = format!("{outcome:?}");
    for update in &updates {
        metadata.push_str(&format!(
            "{:?}{:?}{:?}{:?}{:?}",
            update.session_id, update.stage, update.sequence, update.events, update.telemetry
        ));
    }
    for sentinel in [
        "query-sentinel-needle",
        "secret-passage-token",
        "secret-name",
        root.to_string_lossy().as_ref(),
    ] {
        assert!(!metadata.contains(sentinel), "metadata leaked {sentinel}");
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R36: spans and errors carry no sentinel, and the span names are
/// one per session and per executed stage (SPEC-0002-R47).
#[test]
fn session_spans_and_errors_contain_no_sentinels() -> TestResult {
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id};
    use tracing::{Event, Subscriber};
    use tracing_subscriber::layer::{Context, Layer};
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::registry::LookupSpan;

    #[derive(Clone, Default)]
    struct Capture {
        spans: Arc<Mutex<Vec<(String, String)>>>,
        events: Arc<Mutex<Vec<String>>>,
    }

    #[derive(Default)]
    struct Fields(String);

    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.push_str(&format!("{}={value:?};", field.name()));
        }
    }

    impl<S> Layer<S> for Capture
    where
        S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    {
        fn on_new_span(&self, attributes: &Attributes<'_>, _id: &Id, _context: Context<'_, S>) {
            let mut fields = Fields::default();
            attributes.record(&mut fields);
            self.spans
                .lock()
                .unwrap()
                .push((attributes.metadata().name().to_string(), fields.0));
        }

        fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            self.events.lock().unwrap().push(fields.0);
        }
    }

    let test_dir = TestDir::new("privacy-spans")?;
    let (engine, root) = corpus(&test_dir, &[("spanned.txt", NEEDLE)])?;
    let capture = Capture::default();
    // The pipeline's spans are created on the worker thread, so the subscriber
    // is process-wide (this test binary sets it once).
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let _ = tracing::subscriber::set_global_default(subscriber);
    let (updates, outcome) =
        drain(&engine.start_search(&request("span-sentinel", None), &interactive())?);
    let spans = capture.spans.lock().unwrap().clone();
    let names: Vec<&str> = spans.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"search.session"), "session span: {names:?}");
    for expected in ["search.instant", "search.hybrid", "search.refined"] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    let forbidden = [
        "span-sentinel".to_string(),
        "spanned".to_string(),
        root.to_string_lossy().to_string(),
    ];
    for (name, fields) in &spans {
        for value in &forbidden {
            assert!(!fields.contains(value), "{name} leaked {value}: {fields}");
        }
    }
    for fields in capture.events.lock().unwrap().iter() {
        for value in &forbidden {
            assert!(!fields.contains(value), "event leaked {value}: {fields}");
        }
    }
    assert!(!format!("{outcome:?}").contains("span-sentinel"));
    assert!(!updates.is_empty());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R47
#[test]
fn session_spans_are_one_per_stage_and_privacy_safe() -> TestResult {
    let test_dir = TestDir::new("session-spans")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    // Each emission reports each stage at most once; the span test above proves
    // one session span and the per-stage spans, with no content.
    for update in &updates {
        let mut labels: Vec<&str> = event_stages(update)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        labels.sort_unstable();
        let total = labels.len();
        labels.dedup();
        assert_eq!(labels.len(), total);
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R36, R41
#[test]
fn hit_fields_are_exactly_the_v1_set() -> TestResult {
    let test_dir = TestDir::new("hit-fields")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let hit = updates
        .iter()
        .flat_map(|update| update.response.hits.iter())
        .next()
        .expect("a hit");
    let value = serde_json::to_value(hit)?;
    let keys: BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "chunk_id", "doc_id", "title", "path", "ext", "snippet", "score", "page", "start",
            "end", "matched"
        ])
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R37
#[test]
fn final_emission_equals_blocking_ranking_pass() -> TestResult {
    let test_dir = TestDir::new("final-equals-blocking")?;
    let files: Vec<(String, String)> = (0..20)
        .map(|index| (format!("doc-{index:02}.txt"), format!("{NEEDLE} {index}")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let (engine, _root) = corpus(&test_dir, &refs)?;
    engine.set_ranking_config(smallest_ranking())?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", Some(10)), &interactive())?);
    let progressive = &updates.last().expect("a final emission").response.hits;
    let blocking = engine.search(&request("needle", Some(10)))?;
    assert_eq!(hits_json(progressive), hits_json(&blocking.hits));
    engine.shutdown()?;
    Ok(())
}

/// An engine with a fake model over files that reach every rule of the ranking:
/// a file with several passages, an exact copy, matches by name only, and a
/// type that a typed filter can select.
fn mixed_corpus(test_dir: &TestDir, model: CountingEmbedder) -> Result<Engine, Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    let long = format!(
        "{}\n\n{}",
        NEEDLE.repeat(40),
        "invoice AB-1234 needle ".repeat(80)
    );
    for (relative, content) in [
        ("long.txt", long.as_str()),
        (
            "first/report.txt",
            "The needle report of the invoice AB-1234 for March.",
        ),
        (
            "second/report.txt",
            "The needle report of the invoice AB-1234 for March.",
        ),
        (
            "needle-notes.md",
            "Nothing here repeats the word of the name.",
        ),
        ("plain.md", NEEDLE),
        (
            "other.txt",
            "A text about something else, with one needle at the end.",
        ),
    ] {
        write(&root, relative, content)?;
    }
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(model),
    )?;
    engine.index_path(&root)?;
    Ok(engine)
}

fn evaluation() -> seeky_engine::SearchOptions {
    seeky_engine::SearchOptions {
        mode: seeky_engine::SearchMode::Evaluation,
        ..Default::default()
    }
}

/// Text files that hold the word of the question often, and two Markdown files
/// that hold it once in a long text. No list of four candidates has a Markdown
/// file, in text, in names, or in meaning.
fn crowded_corpus(test_dir: &TestDir) -> Result<Engine, Box<dyn Error>> {
    let root = test_dir.join("corpus");
    for number in 0..12 {
        write(
            &root,
            &format!("note-{number}.txt"),
            &format!("needle needle needle, note {number}"),
        )?;
    }
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(CountingEmbedder::new()),
    )?;
    engine.index_path(&root)?;
    // Indexed later, so that their passages lose every tie of the fake model.
    let filler = "Other matters of the year are told here at length. ".repeat(6);
    for name in ["first", "second"] {
        write(
            &root,
            &format!("{name}.md"),
            &format!("{filler}The {name} needle."),
        )?;
    }
    engine.index_path(&root)?;
    let mut ranking = RankingConfig::default();
    ranking.candidate.filename = 4;
    ranking.candidate.lexical = 4;
    ranking.candidate.dense = 4;
    engine.set_ranking_config(ranking)?;
    Ok(engine)
}

fn file_names(hits: &[seeky_core::SearchHit]) -> Vec<String> {
    let mut names: Vec<String> = hits
        .iter()
        .filter_map(|hit| Path::new(&hit.path).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn markdown_only() -> seeky_engine::MetadataFilter {
    seeky_engine::MetadataFilter {
        extensions: vec!["md".into()],
        ..Default::default()
    }
}

/// SPEC-0010-R17: a filter that is typed acts before each index cuts its list,
/// so a file that no list held is found, from the first emission on.
#[test]
fn a_typed_filter_finds_what_no_candidate_list_held() -> TestResult {
    let test_dir = TestDir::new("typed-filter-deep")?;
    let engine = crowded_corpus(&test_dir)?;
    let without = engine.search(&request("needle", Some(20)))?;
    assert!(
        file_names(&without.hits)
            .iter()
            .all(|name| name.ends_with(".txt")),
        "the fixture must keep the Markdown files out of every list"
    );

    let typed = request("needle ext:md", Some(20));
    let (updates, outcome) = drain(&engine.start_search(&typed, &interactive())?);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    assert!(
        updates.len() > 1,
        "an instant list comes before the last one"
    );
    for update in &updates {
        assert_eq!(file_names(&update.response.hits), ["first.md", "second.md"]);
    }
    let ranked = engine.search_with(&typed, &evaluation())?;
    assert_eq!(file_names(&ranked.response.hits), ["first.md", "second.md"]);
    let report = ranked.filter.expect("filter report");
    assert_eq!(report.mode, seeky_engine::FilterMode::Pushdown);
    assert_eq!(
        (report.examined, report.matched, report.returned),
        (2, 2, 2)
    );
    assert!(!report.possibly_incomplete);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R17: a filter is one thing, however the person gives it.
#[test]
fn a_typed_filter_and_a_filter_of_the_screen_give_the_same_list() -> TestResult {
    let test_dir = TestDir::new("typed-filter-screen")?;
    let engine = crowded_corpus(&test_dir)?;
    let typed = request("needle ext:md", Some(20));
    let plain = request("needle", Some(20));

    let typed_outcome = engine.search_with(&typed, &evaluation())?;
    let screen_outcome = engine.search_with(
        &plain,
        &seeky_engine::SearchOptions {
            filters: Some(markdown_only()),
            ..evaluation()
        },
    )?;
    assert_eq!(screen_outcome.response.hits.len(), 2);
    assert_eq!(
        hits_json(&typed_outcome.response.hits),
        hits_json(&screen_outcome.response.hits)
    );
    assert_eq!(typed_outcome.filter, screen_outcome.filter);

    let (typed_updates, _) = drain(&engine.start_search(&typed, &interactive())?);
    let screen_session = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            filters: Some(markdown_only()),
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    let (screen_updates, _) = drain(&engine.start_search(&plain, &screen_session)?);
    assert_eq!(typed_updates.len(), screen_updates.len());
    for (typed, screen) in typed_updates.iter().zip(&screen_updates) {
        assert_eq!(
            hits_json(&typed.response.hits),
            hits_json(&screen.response.hits)
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R69: the engine holds one ranking, and every entry point runs it.
#[test]
fn every_entry_point_returns_the_list_of_the_session() -> TestResult {
    let test_dir = TestDir::new("one-search")?;
    let engine = mixed_corpus(&test_dir, CountingEmbedder::new())?;
    for query in [
        "needle",
        "needle report",
        "invoice AB-1234 march",
        "what does the needle report say about march",
        "ext:md needle",
        "report.txt",
        "zzyzx quaternion",
    ] {
        let wanted = request(query, Some(20));
        let (updates, outcome) = drain(&engine.start_search(&wanted, &interactive())?);
        assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
        let session = hits_json(&updates.last().expect("a final emission").response.hits);
        assert_eq!(
            session,
            hits_json(&engine.search(&wanted)?.hits),
            "search differs for {query:?}"
        );
        for options in [seeky_engine::SearchOptions::default(), evaluation()] {
            assert_eq!(
                session,
                hits_json(&engine.search_with(&wanted, &options)?.response.hits),
                "search_with differs for {query:?} in {:?}",
                options.mode
            );
            assert_eq!(
                session,
                hits_json(
                    &engine
                        .search_ranked(&wanted, &options)?
                        .outcome
                        .response
                        .hits
                ),
                "search_ranked differs for {query:?} in {:?}",
                options.mode
            );
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R69, SPEC-0010-R17: the model reads the question, never the filter
/// that was typed with it.
#[test]
fn a_typed_filter_is_not_embedded_on_any_entry_point() -> TestResult {
    let test_dir = TestDir::new("typed-filter-text")?;
    let model = CountingEmbedder::new();
    let queries = model.queries.clone();
    let engine = mixed_corpus(&test_dir, model)?;
    engine.set_query_cache(seeky_engine::QueryCacheConfig {
        enabled: false,
        capacity: 8,
    })?;
    // A folder and a relative date need the roots and the clock of the engine.
    // Each filter lets a file pass: a search with no file asks no model.
    for query in ["ext:md needle", "needle in:first", "needle this year"] {
        queries.lock().unwrap().clear();
        let wanted = request(query, Some(10));
        let _ = drain(&engine.start_search(&wanted, &interactive())?);
        let _ = engine.search(&wanted)?;
        let _ = engine.search_with(&wanted, &evaluation())?;
        let _ = engine.search_ranked(&wanted, &evaluation())?;
        assert_eq!(*queries.lock().unwrap(), vec!["needle"; 4], "{query:?}");
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R37
#[test]
fn final_emission_tie_order_is_total_and_stable() -> TestResult {
    let test_dir = TestDir::new("tie-order")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    // One time of change for all, so that the path orders equal scores (R89).
    let changed = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for index in 0..10 {
        let name = format!("tie-{index}.txt");
        write(&root, &name, &format!("{NEEDLE} {index}"))?;
        std::fs::File::options()
            .write(true)
            .open(root.join(&name))?
            .set_times(std::fs::FileTimes::new().set_modified(changed))?;
    }
    let engine = started_engine(&test_dir)?;
    engine.index_path(&root)?;
    engine.set_ranking_config(smallest_ranking())?;
    let first = engine.search(&request("needle", Some(10)))?;
    let second = engine.search(&request("needle", Some(10)))?;
    assert_eq!(hits_json(&first.hits), hits_json(&second.hits));
    for window in first.hits.windows(2) {
        let (left, right) = (&window[0], &window[1]);
        assert!(left.score > right.score || (left.score == right.score && left.path < right.path));
    }
    engine.shutdown()?;
    Ok(())
}

/// The deterministic projection of an event list: everything except the
/// measured durations, which are not part of the ranking decision (R38).
fn event_projection(update: &SearchUpdate) -> String {
    update
        .events
        .iter()
        .map(|event| match event {
            seeky_core::RankingEvent::Stage(stage) => format!(
                "stage:{}:{:?}:{:?}:{:?}",
                stage.stage.label(),
                stage.switch,
                stage.items_in,
                stage.items_out
            ),
            seeky_core::RankingEvent::Degraded { stage, reason, .. } => {
                format!("degraded:{}:{reason:?}", stage.label())
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// SPEC-0002-R38
#[test]
fn two_sessions_are_identical() -> TestResult {
    let test_dir = TestDir::new("two-sessions")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} a")),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
        ],
    )?;
    let first = drain(&engine.start_search(&request("needle", None), &interactive())?);
    let second = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert_eq!(first.0.len(), second.0.len());
    for (left, right) in first.0.iter().zip(second.0.iter()) {
        assert_eq!(left.stage, right.stage);
        assert_eq!(
            hits_json(&left.response.hits),
            hits_json(&right.response.hits)
        );
        assert_eq!(event_projection(left), event_projection(right));
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R38
#[test]
fn timing_decisions_are_reported_not_implicit() -> TestResult {
    let test_dir = TestDir::new("timing-reported")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("550e8400-e29b-41d4-a716-446655440000.txt", NEEDLE),
            ("b.txt", NEEDLE),
        ],
    )?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(RecordingReranker::new())));
    // An identifier class forbids the reranked emission; the last emission
    // reports that decision instead of leaving it implicit.
    let (updates, _outcome) = drain(&engine.start_search(
        &request("550e8400-e29b-41d4-a716-446655440000", None),
        &interactive(),
    )?);
    let last = updates.last().expect("an emission");
    let reported = last.events.iter().any(|event| {
        matches!(
            event,
            seeky_core::RankingEvent::Stage(stage)
                if stage.stage == seeky_core::RankingStage::Rerank
                    && stage.switch == seeky_core::StageSwitch::SkippedByQueryClass
        )
    });
    assert!(
        reported,
        "the skipped rerank is reported: {:?}",
        last.events
    );
    engine.shutdown()?;
    Ok(())
}

/// The snippet stage of one update, as its events report it.
fn snippet_switch(update: &SearchUpdate) -> Option<StageSwitch> {
    update.events.iter().find_map(|event| match event {
        seeky_core::RankingEvent::Stage(stage)
            if stage.stage == seeky_core::RankingStage::Snippets =>
        {
            Some(stage.switch)
        }
        _ => None,
    })
}

/// SPEC-0002-R80, SPEC-0011-R30: every update has the line of text of its hits,
/// up to `snippets.max_results`, and none with snippets switched off.
#[test]
fn every_emission_carries_its_snippets() -> TestResult {
    let test_dir = TestDir::new("snippets-every-emission")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} alpha")),
            ("b.txt", &format!("{NEEDLE} beta")),
            ("c.txt", &format!("{NEEDLE} gamma")),
            ("needle empty.txt", ""),
        ],
    )?;
    let options = SearchSessionOptions {
        search: SearchOptions {
            telemetry: true,
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    for (reranked, enabled, max_results) in [
        (false, true, 50),
        (true, true, 50),
        (false, true, 2),
        (true, false, 50),
    ] {
        let mut config = RankingConfig::default();
        config.rerank.enabled = reranked;
        config.snippets.enabled = enabled;
        config.snippets.max_results = max_results;
        engine.set_ranking_config(config)?;
        engine.set_reranker_for_test(
            reranked.then(|| Arc::new(RecordingReranker::new()) as Arc<dyn CrossEncoderReranker>),
        );
        let (updates, _) = drain(&engine.start_search(&request("needle", None), &options)?);
        let mut expected_lists = vec![Emission::Instant, Emission::Hybrid, Emission::Refined];
        if reranked {
            expected_lists.push(Emission::Reranked);
        }
        assert_eq!(stages(&updates), expected_lists);
        for update in &updates {
            let case = (update.stage, reranked, enabled, max_results);
            let hits = &update.response.hits;
            let with_text = hits.iter().filter(|hit| hit.unit.is_none()).count();
            assert_eq!(with_text, 3, "{case:?}");
            let expected = if enabled {
                with_text.min(max_results)
            } else {
                0
            };
            assert_eq!(update.snippets.len(), expected, "{case:?}");
            let shown = hits.iter().filter(|hit| !hit.snippet.is_empty()).count();
            assert_eq!(shown, expected, "{case:?}");
            for snippet in &update.snippets {
                let hit = &hits[snippet.hit_index];
                assert!(!hit.snippet.is_empty(), "{case:?}");
                assert!(!snippet.highlights.is_empty(), "{case:?}");
            }
            // The reranked list reports no snippet stage of its own.
            if update.stage == Emission::Reranked {
                continue;
            }
            assert_eq!(
                snippet_switch(update),
                Some(if enabled {
                    StageSwitch::Enabled
                } else {
                    StageSwitch::DisabledByConfig
                }),
                "{case:?}"
            );
            let timed = update
                .telemetry
                .as_ref()
                .ok_or("telemetry")?
                .stages
                .iter()
                .any(|stage| stage.stage == SearchStage::Snippets);
            if update.stage != Emission::Refined {
                assert_eq!(timed, enabled, "{case:?}");
            }
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R80, SPEC-0010 §5.1: a code ends at `Hybrid` and still has its
/// line of text, the same in the session and in the blocking search.
#[test]
fn an_identifier_query_has_snippets_in_its_last_list() -> TestResult {
    let test_dir = TestDir::new("snippets-identifier")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("invoice.txt", "The invoice INV20240017 was paid in March."),
            ("other.txt", &format!("{NEEDLE} alpha")),
        ],
    )?;
    let query = request("INV20240017", None);
    let (updates, _) = drain(&engine.start_search(&query, &interactive())?);
    assert_eq!(stages(&updates), vec![Emission::Instant, Emission::Hybrid]);
    let last = updates.last().ok_or("the final list")?;
    assert!(last.is_final);
    assert_eq!(last.response.hits.len(), 1);
    assert!(last.response.hits[0].snippet.contains("INV20240017"));
    assert_eq!(last.snippets.len(), 1);
    assert!(!last.snippets[0].highlights.is_empty());

    let blocking = engine.search(&query)?;
    assert_eq!(blocking.hits[0].snippet, last.response.hits[0].snippet);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R39
#[test]
fn snippet_details_align_one_to_one_with_hits() -> TestResult {
    let test_dir = TestDir::new("snippet-align")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} alpha")),
            ("b.txt", &format!("{NEEDLE} beta")),
        ],
    )?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let refined = updates
        .iter()
        .find(|update| update.stage == Emission::Refined)
        .expect("a Refined emission");
    let mut indices: Vec<usize> = refined.snippets.iter().map(|s| s.hit_index).collect();
    indices.sort_unstable();
    indices.dedup();
    assert_eq!(indices.len(), refined.snippets.len(), "one per hit");
    for snippet in &refined.snippets {
        let hit = &refined.response.hits[snippet.hit_index];
        assert!(
            !hit.snippet.is_empty(),
            "the projection has no text of its own"
        );
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R39
#[test]
fn highlight_ranges_are_valid_into_the_hit_snippet() -> TestResult {
    let test_dir = TestDir::new("snippet-highlights")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", &format!("{NEEDLE} needle again"))])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let refined = updates
        .iter()
        .find(|update| update.stage == Emission::Refined)
        .expect("a Refined emission");
    for snippet in &refined.snippets {
        let text = &refined.response.hits[snippet.hit_index].snippet;
        for highlight in &snippet.highlights {
            assert!(highlight.start_utf8 <= highlight.end_utf8);
            assert!(usize::try_from(highlight.end_utf8).unwrap() <= text.len());
            assert!(text.is_char_boundary(usize::try_from(highlight.start_utf8).unwrap()));
            assert!(text.is_char_boundary(usize::try_from(highlight.end_utf8).unwrap()));
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R39
#[test]
fn snippet_payload_adds_no_markup_or_duplicate_text() -> TestResult {
    let test_dir = TestDir::new("snippet-no-markup")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", &format!("{NEEDLE} plain"))])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let refined = updates
        .iter()
        .find(|update| update.stage == Emission::Refined)
        .expect("a Refined emission");
    for snippet in &refined.snippets {
        let value = serde_json::to_string(snippet)?;
        assert!(!value.contains("snippet_text"), "no duplicated text field");
        assert!(!value.contains("<mark>") && !value.contains("</mark>"));
        assert!(!value.contains("<em>"));
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R40
#[test]
fn capability_flags_are_reported_on_every_stage() -> TestResult {
    let test_dir = TestDir::new("capabilities-every-stage")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!updates.is_empty());
    for update in &updates {
        assert_eq!(update.capabilities, engine.capabilities());
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R40
#[test]
fn capabilities_equal_the_provisioner_value() -> TestResult {
    let test_dir = TestDir::new("capabilities-value")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    let engine_value = engine.capabilities();
    for update in &updates {
        assert_eq!(update.capabilities, engine_value);
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R40
#[test]
fn no_fabricated_reranked_emission() -> TestResult {
    let test_dir = TestDir::new("no-fabricated-rerank")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let mut config = RankingConfig::default();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    // No reranker model is active, so no Reranked emission may appear.
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!stages(&updates).contains(&Emission::Reranked));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R41
#[test]
fn v1_1_search_with_signature_is_unchanged() {
    // Compile-time: the v1.1 signature and its return type are frozen.
    let _: fn(
        &Engine,
        &SearchRequest,
        &seeky_engine::SearchOptions,
    ) -> Result<seeky_engine::SearchOutcome, EngineError> = Engine::search_with;
}

/// SPEC-0002-R41
#[test]
fn search_with_telemetry_keeps_single_and_the_extended_stage_set() -> TestResult {
    let test_dir = TestDir::new("search-with-extended")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let outcome = engine.search_with(
        &request("needle", Some(5)),
        &seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            telemetry: true,
            ..Default::default()
        },
    )?;
    let telemetry = outcome.telemetry.expect("telemetry");
    assert_eq!(telemetry.schema_version, 2);
    assert_eq!(
        telemetry.delivery_stage,
        seeky_engine::DeliveryStage::Single
    );
    // The v1.1 stage rows are unchanged: only the executed stages, in order.
    assert_eq!(
        telemetry
            .stages
            .iter()
            .map(|stage| stage.stage)
            .collect::<Vec<_>>(),
        vec![
            seeky_engine::SearchStage::Filename,
            seeky_engine::SearchStage::Lexical,
            seeky_engine::SearchStage::Fuse,
            seeky_engine::SearchStage::Snippets,
        ]
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R41
#[test]
fn config_snapshot_reports_schema_2() -> TestResult {
    let test_dir = TestDir::new("snapshot-schema-2")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let snapshot = engine.config_snapshot()?;
    let value: serde_json::Value = serde_json::from_str(&snapshot.canonical_json())?;
    assert_eq!(value["schema_version"], 2);
    assert!(value["ranking"]["config"].is_object());
    assert_eq!(
        value["ranking"]["sha256"],
        engine.ranking_config().config_hash()
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R41
#[test]
fn config_snapshot_hash_is_stable_within_schema_2() -> TestResult {
    let test_dir = TestDir::new("snapshot-stable")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let first = engine.config_snapshot()?.sha256();
    let second = engine.config_snapshot()?.sha256();
    assert_eq!(first, second);
    assert_eq!(first.len(), 64);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R41
#[test]
fn search_busy_is_additive_and_only_from_start_search() -> TestResult {
    let test_dir = TestDir::new("search-busy-only")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    // `search` never returns `SearchBusy`.
    assert!(engine.search(&request("needle", None)).is_ok());
    let mut sessions = Vec::new();
    for _ in 0..4 {
        sessions.push(engine.start_search(&request("needle", None), &interactive())?);
    }
    let error = engine
        .start_search(&request("needle", None), &interactive())
        .unwrap_err();
    assert!(matches!(error, EngineError::SearchBusy));
    assert_eq!(error.to_string(), "search busy");
    for session in &sessions {
        let _ = session.cancel();
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R42
#[test]
fn config_snapshot_v2_shape_is_normative() -> TestResult {
    let test_dir = TestDir::new("snapshot-shape")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let value: serde_json::Value =
        serde_json::from_str(&engine.config_snapshot()?.canonical_json())?;
    assert_eq!(
        value["search"]["delivery"]["emissions"],
        serde_json::json!(["instant", "hybrid", "refined", "reranked"])
    );
    assert_eq!(value["search"]["default_limit"], 20);
    assert_eq!(value["search"]["interactive_max_hits"], 50);
    assert_eq!(value["search"]["evaluation_max_hits"], 1000);
    assert_eq!(value["search"]["query_cache"]["enabled"], true);
    assert_eq!(value["search"]["query_cache"]["capacity"], 256);
    assert!(value["search"]["candidate_depths"].is_null());
    assert!(value["search"]["fusion"].is_null());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R42
#[test]
fn config_snapshot_v2_is_path_independent_and_stable() -> TestResult {
    let first = TestDir::new("snapshot-path-a")?;
    let second = TestDir::new("snapshot-path-b")?;
    let (engine_a, _root_a) = corpus(&first, &[("a.txt", NEEDLE)])?;
    let (engine_b, _root_b) = corpus(&second, &[("a.txt", NEEDLE)])?;
    let a = engine_a.config_snapshot()?.canonical_json();
    let b = engine_b.config_snapshot()?.canonical_json();
    assert_eq!(a, b);
    assert!(!a.contains(&first.0.to_string_lossy().to_string()));
    engine_a.shutdown()?;
    engine_b.shutdown()?;
    Ok(())
}

/// SPEC-0002-R42
#[test]
fn config_snapshot_v2_changes_with_ranking_or_snippet() -> TestResult {
    let test_dir = TestDir::new("snapshot-ranking-change")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let before = engine.config_snapshot()?.sha256();
    let mut config = engine.ranking_config();
    config.snippets.window_max_chars = 260;
    engine.set_ranking_config(config)?;
    let after = engine.config_snapshot()?.sha256();
    assert_ne!(before, after);
    engine.clear_query_cache();
    let cache_before = engine.config_snapshot()?.sha256();
    engine.set_query_cache(seeky_engine::QueryCacheConfig {
        enabled: true,
        capacity: 64,
    })?;
    assert_ne!(cache_before, engine.config_snapshot()?.sha256());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R42
#[test]
fn config_snapshot_v2_has_no_duplicate_ranking_keys() -> TestResult {
    let test_dir = TestDir::new("snapshot-no-duplicates")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let value: serde_json::Value =
        serde_json::from_str(&engine.config_snapshot()?.canonical_json())?;
    let search = value["search"].as_object().expect("search object");
    for key in [
        "candidate_depths",
        "fusion",
        "document",
        "rerank",
        "diversity",
        "snippets",
    ] {
        assert!(
            !search.contains_key(key),
            "{key} must live under ranking.config"
        );
    }
    assert!(value["ranking"]["config"]["score"].is_object());
    assert!(value["ranking"]["config"]["snippets"].is_object());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R43
#[test]
fn set_ranking_config_applies_to_new_sessions_only() -> TestResult {
    let test_dir = TestDir::new("ranking-new-sessions")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let running = engine.start_search(&request("needle", None), &interactive())?;
    let version_before = engine.ranking_config().version;
    let mut config = engine.ranking_config();
    config.snippets.window_max_chars = 240;
    engine.set_ranking_config(config)?;
    let (updates, _outcome) = drain(&running);
    assert!(
        updates
            .iter()
            .all(|update| update.config_version == version_before)
    );
    let fresh = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(
        fresh
            .0
            .iter()
            .all(|update| update.config_version == version_before)
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R43
#[test]
fn invalid_ranking_config_names_the_field_and_changes_nothing() -> TestResult {
    let test_dir = TestDir::new("ranking-invalid")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let before = engine.config_snapshot()?.sha256();
    let mut config = engine.ranking_config();
    config.rerank.weight = 1.5;
    let error = engine.set_ranking_config(config).unwrap_err();
    match error {
        EngineError::InvalidInput(message) => {
            assert_eq!(message, "rerank.weight");
        }
        other => panic!("expected InvalidInput, got {other:?}"),
    }
    assert_eq!(before, engine.config_snapshot()?.sha256());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R43
#[test]
fn updates_carry_the_session_config_hash() -> TestResult {
    let test_dir = TestDir::new("session-config-hash")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let ranking = engine.ranking_config();
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    for update in &updates {
        assert_eq!(update.config_hash, ranking.config_hash());
        assert_eq!(update.config_version, ranking.version);
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R44
#[test]
fn query_cache_is_bounded_and_clearable() -> TestResult {
    let test_dir = TestDir::new("cache-bounds")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    assert_eq!(
        engine.query_cache_config(),
        seeky_engine::QueryCacheConfig::default()
    );
    engine.set_query_cache(seeky_engine::QueryCacheConfig {
        enabled: true,
        capacity: 1,
    })?;
    assert!(
        engine
            .set_query_cache(seeky_engine::QueryCacheConfig {
                enabled: true,
                capacity: 0,
            })
            .is_err()
    );
    assert!(
        engine
            .set_query_cache(seeky_engine::QueryCacheConfig {
                enabled: true,
                capacity: 4097,
            })
            .is_err()
    );
    assert_eq!(engine.query_cache_len_for_test(), 0);
    engine.clear_query_cache();
    assert_eq!(engine.query_cache_len_for_test(), 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R45: `search_with` keeps its v1.1 interactive rejection.
#[test]
fn search_with_still_rejects_interactive_filters() -> TestResult {
    let test_dir = TestDir::new("search-with-filter")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let error = engine
        .search_with(
            &request("needle", None),
            &seeky_engine::SearchOptions {
                filters: Some(seeky_engine::MetadataFilter {
                    extensions: vec!["txt".into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(error, EngineError::InvalidInput(_)));
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R45: an interactive session applies metadata filters.
#[test]
fn interactive_session_applies_filters() -> TestResult {
    let test_dir = TestDir::new("session-filter")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[("a.txt", NEEDLE), ("b.md", &format!("{NEEDLE} markdown"))],
    )?;
    let options = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            filters: Some(seeky_engine::MetadataFilter {
                extensions: vec!["txt".into()],
                ..Default::default()
            }),
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    let (updates, outcome) = drain(&engine.start_search(&request("needle", None), &options)?);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    for update in &updates {
        assert!(
            update
                .response
                .hits
                .iter()
                .all(|hit| hit.ext.eq_ignore_ascii_case("txt"))
        );
        assert!(update.filter.is_some(), "a FilterReport on every emission");
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R45
#[test]
fn interactive_session_filter_metadata_failure_is_typed() -> TestResult {
    let test_dir = TestDir::new("session-filter-metadata")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let options = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            filters: Some(seeky_engine::MetadataFilter {
                folder: Some(seeky_engine::FolderFilter {
                    root_id: "missing".into(),
                    relative_prefix: String::new(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    let error = engine
        .start_search(&request("needle", None), &options)
        .unwrap_err();
    assert!(
        matches!(
            error,
            EngineError::NotFound(_) | EngineError::InvalidInput(_)
        ),
        "{error:?}"
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R47
#[test]
fn session_span_names_are_the_pipeline_stages() -> TestResult {
    let test_dir = TestDir::new("session-span-names")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    // The span names are the pipeline's; the privacy assertion and the exact
    // span set live in `session_spans_and_errors_contain_no_sentinels`.
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!updates.is_empty());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R48
#[test]
fn shutdown_cancels_active_sessions() -> TestResult {
    let test_dir = TestDir::new("shutdown-sessions")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    engine.shutdown()?;
    let (updates, outcome) = drain(&session);
    assert!(updates.is_empty() || updates.iter().all(|update| update.is_final));
    assert!(matches!(*outcome, SessionOutcome::Cancelled { .. }));
    Ok(())
}

/// SPEC-0002-R48
#[test]
fn shutdown_joins_session_workers_within_the_budget() -> TestResult {
    let test_dir = TestDir::new("shutdown-joins")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let _session = engine.start_search(&request("needle", None), &interactive())?;
    let started = Instant::now();
    engine.shutdown()?;
    assert!(started.elapsed() < Duration::from_secs(5));
    Ok(())
}

/// SPEC-0002-R48
///
/// The reranker works until the shutdown cancels the session. A session that
/// is over before the shutdown still delivers what it queued (R35), so this
/// one must not be able to end by itself.
#[test]
fn no_update_after_shutdown_begins() -> TestResult {
    let test_dir = TestDir::new("shutdown-no-update")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    let reranker = Arc::new(UntilCancelledReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "until-cancelled-reranker"),
        entered: AtomicBool::new(false),
    });
    engine.set_reranker_for_test(Some(Arc::clone(&reranker) as Arc<dyn CrossEncoderReranker>));

    let session = engine.start_search(&request("needle", None), &interactive())?;
    let SearchPoll::Update(_) = session.next_timeout(DEADLINE) else {
        panic!("an update");
    };
    // The later updates are queued now, and one more is still to come.
    wait_until(|| reranker.entered.load(Ordering::SeqCst));
    engine.shutdown()?;
    match session.next() {
        SearchPoll::Update(_) => panic!("an update after shutdown"),
        SearchPoll::Finished(outcome) => {
            assert!(
                matches!(*outcome, SessionOutcome::Cancelled { .. }),
                "{outcome:?}"
            );
        }
        SearchPoll::Timeout => panic!("shutdown publishes an outcome"),
    }
    Ok(())
}

/// A reranker that answers only when its session is cancelled.
struct UntilCancelledReranker {
    descriptor: ActiveModelDescriptor,
    entered: AtomicBool,
}

impl CrossEncoderReranker for UntilCancelledReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        self.entered.store(true, Ordering::SeqCst);
        wait_until(|| cancel.is_cancelled());
        Ok(passages.iter().map(|_| 0.5).collect())
    }
}

/// SPEC-0002-R48: a worker stuck inside a model call yields a typed failure.
#[test]
fn shutdown_timeout_is_a_typed_failure() -> TestResult {
    let test_dir = TestDir::new("shutdown-timeout")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    let (model, blocked, release) = BlockingEmbedder::new();
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(model),
    )?;
    engine.index_path(&root)?;
    engine.set_ranking_config(RankingConfig::default())?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    // Wait until the worker is inside the embedder's call.
    assert!(blocked.recv_timeout(DEADLINE).is_ok());
    let started = Instant::now();
    engine.shutdown()?;
    // The shutdown budget is 2,000 ms; the worker is still blocked.
    assert!(started.elapsed() >= Duration::from_millis(1_500));
    let _ = release.send(());
    match session.next() {
        SearchPoll::Finished(outcome) => match &*outcome {
            SessionOutcome::Failed { error, .. } => {
                assert!(matches!(error, seeky_engine::SessionError::ShutdownTimeout));
            }
            other => panic!("expected ShutdownTimeout, got {other:?}"),
        },
        SearchPoll::Update(_) => panic!("an update after shutdown"),
        SearchPoll::Timeout => panic!("the outcome is published"),
    }
    Ok(())
}

/// An engine with `model` over one file that has the needle.
fn needle_engine(test_dir: &TestDir, model: BlockingEmbedder) -> Result<Engine, Box<dyn Error>> {
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(model),
    )?;
    engine.index_path(&root)?;
    Ok(engine)
}

fn final_of(session: &SearchSession) -> SearchUpdate {
    let (mut updates, outcome) = drain(session);
    assert!(
        matches!(*outcome, SessionOutcome::Completed { .. }),
        "{outcome:?}"
    );
    updates.pop().expect("a final list")
}

/// SPEC-0002-R82: the quick list does not wait for the model.
#[test]
fn the_quick_list_does_not_wait_for_the_model() -> TestResult {
    let test_dir = TestDir::new("quick-without-model")?;
    let (model, blocked, release) = BlockingEmbedder::new();
    let engine = needle_engine(&test_dir, model)?;
    let session = engine.start_search(&request("needle", None), &interactive())?;
    assert!(blocked.recv_timeout(DEADLINE).is_ok(), "the model is asked");

    // The model is inside its call until it is released below.
    let SearchPoll::Update(quick) = session.next_timeout(DEADLINE) else {
        panic!("the quick list");
    };
    assert_eq!(quick.stage, Emission::Instant);
    assert!(!quick.response.hits.is_empty());
    assert!(!quick.response.semantic_used);

    release.send(())?;
    assert!(final_of(&session).response.semantic_used);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R83: replaced searches do not count for the limit of eight, also
/// while they wait for the model.
#[test]
fn replaced_searches_do_not_make_the_engine_busy() -> TestResult {
    let test_dir = TestDir::new("replaced-not-busy")?;
    let (model, blocked, release) = BlockingEmbedder::new();
    let calls = Arc::clone(&model.calls);
    let engine = needle_engine(&test_dir, model)?;
    let mut newest = engine.start_search(&request("needle 0", None), &superseding())?;
    assert!(blocked.recv_timeout(DEADLINE).is_ok(), "the model is asked");

    for replaced in 1..=12 {
        newest = engine.start_search(
            &request(&format!("needle {replaced}"), None),
            &superseding(),
        )?;
        wait_until(|| engine.session_workers_waiting_for_model_for_test() == replaced);
    }
    assert_eq!(engine.session_live_workers_for_test(), 13);

    drop(release);
    assert!(final_of(&newest).response.semantic_used);
    wait_until(|| engine.session_live_workers_for_test() == 0);
    // The first and the last. The others were replaced before their turn.
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R83: a search that waits for the model and is replaced makes no
/// call when its turn comes.
#[test]
fn a_superseded_search_starts_no_model_call() -> TestResult {
    let test_dir = TestDir::new("superseded-no-call")?;
    let (model, blocked, release) = BlockingEmbedder::new();
    let calls = Arc::clone(&model.calls);
    let engine = needle_engine(&test_dir, model)?;
    let _first = engine.start_search(&request("needle one", None), &superseding())?;
    assert!(blocked.recv_timeout(DEADLINE).is_ok(), "the model is asked");
    let _second = engine.start_search(&request("needle two", None), &superseding())?;
    wait_until(|| engine.session_workers_waiting_for_model_for_test() == 1);
    let third = engine.start_search(&request("needle three", None), &superseding())?;
    wait_until(|| engine.session_workers_waiting_for_model_for_test() == 2);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    drop(release);
    assert!(final_of(&third).response.semantic_used);
    wait_until(|| engine.session_live_workers_for_test() == 0);
    assert_eq!(calls.load(Ordering::SeqCst), 2, "not the second search");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R49
#[test]
fn index_control_surface_is_published_verbatim() -> TestResult {
    let test_dir = TestDir::new("index-control")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    // Compile-time: the published surface is `IndexControl` itself.
    let control: seeky_engine::indexing::IndexControl = engine.index_control();
    let _status = control.status();
    let _mode = control.mode();
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R11, R41: the v1 payload and behavior are unchanged.
#[test]
fn v1_search_results_and_payload_are_unchanged() -> TestResult {
    let test_dir = TestDir::new("v1-unchanged")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let response = engine.search(&request("needle", Some(5)))?;
    let value = serde_json::to_value(&response)?;
    let keys: BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["backend", "hits", "semantic_used", "took_ms"])
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R44: the LRU is keyed by the vector-space identity and retains no
/// plaintext. `probe_query_embedding` still bypasses it.
#[test]
fn probe_still_bypasses_the_query_cache() -> TestResult {
    let test_dir = TestDir::new("probe-bypass")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    let model = CountingEmbedder::new();
    let queries = model.queries.clone();
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(model),
    )?;
    engine.index_path(&root)?;
    engine.probe_query_embedding("first probe")?;
    engine.probe_query_embedding("second probe")?;
    assert_eq!(
        engine.query_cache_len_for_test(),
        0,
        "the probe populates nothing"
    );
    assert_eq!(
        *queries.lock().unwrap(),
        vec!["first probe", "second probe"]
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R44: a hit does not change results, and reports `cache_hit`.
#[test]
fn query_cache_hit_does_not_change_results() -> TestResult {
    let test_dir = TestDir::new("cache-hit")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    write(&root, "b.txt", &format!("{NEEDLE} b"))?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(CountingEmbedder::new()),
    )?;
    engine.index_path(&root)?;
    let options = SearchSessionOptions {
        search: seeky_engine::SearchOptions {
            telemetry: true,
            ..Default::default()
        },
        ..SearchSessionOptions::default()
    };
    let first = drain(&engine.start_search(&request("needle", None), &options)?);
    let second = drain(&engine.start_search(&request("needle", None), &options)?);
    for (left, right) in first.0.iter().zip(second.0.iter()) {
        assert_eq!(
            hits_json(&left.response.hits),
            hits_json(&right.response.hits)
        );
    }
    let hit = second
        .0
        .iter()
        .filter_map(|update| update.telemetry.as_ref())
        .filter_map(|telemetry| telemetry.query_embedding.as_ref())
        .any(|timing| timing.cache_hit);
    assert!(hit, "the second session's embedding came from the cache");
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R44
#[test]
fn disabled_cache_has_no_lookups() -> TestResult {
    let test_dir = TestDir::new("cache-disabled")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    engine.set_query_cache(seeky_engine::QueryCacheConfig {
        enabled: false,
        capacity: 8,
    })?;
    let _ = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert_eq!(engine.query_cache_len_for_test(), 0);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R37: the session and the blocking pass agree with a fake model.
#[test]
fn progressive_and_blocking_agree_with_a_fake_model() -> TestResult {
    let test_dir = TestDir::new("fake-model-agree")?;
    let root = test_dir.join("corpus");
    std::fs::create_dir_all(&root)?;
    write(&root, "a.txt", NEEDLE)?;
    write(&root, "b.txt", &format!("{NEEDLE} b"))?;
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(CountingEmbedder::new()),
    )?;
    engine.index_path(&root)?;
    engine.set_ranking_config(smallest_ranking())?;
    let (updates, outcome) =
        drain(&engine.start_search(&request("needle", Some(10)), &interactive())?);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    assert!(
        updates.iter().any(|update| update.response.semantic_used),
        "the dense channel ran"
    );
    let blocking = engine.search_with(
        &request("needle", Some(10)),
        &seeky_engine::SearchOptions {
            mode: seeky_engine::SearchMode::Evaluation,
            ..Default::default()
        },
    )?;
    assert_eq!(
        hits_json(&updates.last().expect("an emission").response.hits),
        hits_json(&blocking.response.hits)
    );
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R43: two configurations run without restarting the engine.
#[test]
fn bench_can_run_two_configs_without_restart() -> TestResult {
    let test_dir = TestDir::new("two-configs")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE), ("b.txt", NEEDLE)])?;
    let first = engine.config_snapshot()?.sha256();
    let (first_updates, _) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    let mut config = engine.ranking_config();
    config.snippets.window_max_chars = 260;
    engine.set_ranking_config(config)?;
    let (second_updates, _) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert_ne!(
        first_updates[0].config_hash, second_updates[0].config_hash,
        "each session carries its own configuration"
    );
    assert_ne!(first, engine.config_snapshot()?.sha256());
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R41: `SearchOptions` gained no field.
#[test]
fn search_options_has_no_new_fields() {
    let options = seeky_engine::SearchOptions {
        mode: seeky_engine::SearchMode::Interactive,
        filters: None,
        telemetry: false,
    };
    // Exhaustive destructuring: a new field would fail to compile.
    let seeky_engine::SearchOptions {
        mode: _,
        filters: _,
        telemetry: _,
    } = options;
}

/// SPEC-0002-R29, R37: an emitted hit is always a passage of the index.
#[test]
fn emitted_hits_never_invent_a_document() -> TestResult {
    let test_dir = TestDir::new("no-invented-docs")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} a")),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
        ],
    )?;
    for query in ["needle", "zzyzx", "needle a"] {
        let (updates, _) = drain(&engine.start_search(&request(query, None), &interactive())?);
        for update in &updates {
            for hit in &update.response.hits {
                let document = engine.document(&hit.doc_id)?;
                let document =
                    document.unwrap_or_else(|| panic!("invented document {}", hit.doc_id));
                assert_eq!(document.path, hit.path);
            }
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R28, R30: emissions never regress and stages never repeat inside
/// one emission, across several query shapes.
#[test]
fn emissions_never_regress_or_repeat() -> TestResult {
    let test_dir = TestDir::new("no-regress")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", &format!("{NEEDLE} a")),
            ("550e8400-e29b-41d4-a716-446655440000.txt", NEEDLE),
        ],
    )?;
    for query in [
        "needle",
        "zzyzx quaternion",
        "550e8400-e29b-41d4-a716-446655440000",
        "ext:txt needle",
    ] {
        let (updates, _) = drain(&engine.start_search(&request(query, None), &interactive())?);
        let order = stages(&updates);
        for window in order.windows(2) {
            assert!(window[0] < window[1], "emission order regressed: {order:?}");
        }
        for update in &updates {
            let labels: Vec<&str> = event_stages(update)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
            let mut unique = labels.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), labels.len(), "{query}: {labels:?}");
        }
    }
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0002-R32, R35, D-0103: whatever boundary a cancel hits, the session
/// ends with one observable terminal and never an update after it; a cancel
/// never invents a failure control message.
///
/// This replaces the deterministic loop over `0..3`: the engine is opened once
/// and a `TestRunner` with a fixed seed draws the boundary and the query.
#[test]
fn cancel_at_any_boundary_terminates_with_no_later_update() -> TestResult {
    let test_dir = TestDir::new("cancel-boundaries")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[("a.txt", NEEDLE), ("b.txt", NEEDLE), ("c.txt", NEEDLE)],
    )?;
    let config = ProptestConfig {
        cases: 16,
        rng_seed: RngSeed::Fixed(0x4b_2e_91_07_c5_3a_88_14),
        ..ProptestConfig::default()
    };
    TestRunner::new(config)
        .run(&(0usize..4, 0usize..3), |(boundary, query)| {
            let query = ["needle", "zzyzx", "needle b"][query];
            let session = engine
                .start_search(&request(query, None), &interactive())
                .expect("the engine admits the session");
            for _ in 0..boundary {
                match session.next_timeout(DEADLINE) {
                    SearchPoll::Update(_) => {}
                    SearchPoll::Finished(_) | SearchPoll::Timeout => break,
                }
            }
            let cancelled = session.cancel();
            if cancelled {
                // R32: cancel publishes the terminal itself, without waiting
                // for the worker; this replaces the old 200 ms observation.
                prop_assert!(
                    matches!(
                        session.next_timeout(Duration::ZERO),
                        SearchPoll::Finished(_)
                    ),
                    "cancel is observable at once"
                );
            }
            let (messages, outcome) = drain_messages(&session);

            // Cancellation drains the hand-off and completes; a failure is
            // never synthesized for it (SPEC-0002-R35, D-0103).
            prop_assert!(
                messages
                    .iter()
                    .all(|message| matches!(message, SessionMessage::Update(_))),
                "a cancel never sends a failure control message: {outcome:?}"
            );
            prop_assert!(
                matches!(
                    *outcome,
                    SessionOutcome::Cancelled { .. } | SessionOutcome::Completed { .. }
                ),
                "unexpected terminal: {outcome:?}"
            );
            if cancelled {
                prop_assert!(
                    matches!(*outcome, SessionOutcome::Cancelled { .. }),
                    "a fresh cancel transitions: {outcome:?}"
                );
            }
            // The terminal repeats on every later poll; no update follows it.
            prop_assert!(
                matches!(
                    session.next_timeout(Duration::ZERO),
                    SearchPoll::Finished(_)
                ),
                "no update follows the terminal outcome"
            );
            Ok(())
        })
        .unwrap();
    engine.shutdown()?;
    Ok(())
}

/// The path-independent projection of one session, for the committed fixture.
fn fixture_projection(updates: &[SearchUpdate]) -> serde_json::Value {
    let emissions: Vec<serde_json::Value> = updates
        .iter()
        .map(|update| {
            let hits: Vec<serde_json::Value> = update
                .response
                .hits
                .iter()
                .map(|hit| {
                    serde_json::json!({
                        "file": Path::new(&hit.path).file_name().map(|name| name.to_string_lossy().to_string()),
                        "ext": hit.ext,
                        "score": hit.score,
                        "start": hit.start,
                        "end": hit.end,
                        "page": hit.page,
                        "matched": hit.matched,
                        "snippet": hit.snippet,
                    })
                })
                .collect();
            let snippets: Vec<serde_json::Value> = update
                .snippets
                .iter()
                .map(|snippet| {
                    serde_json::json!({
                        "hit_index": snippet.hit_index,
                        "start_utf8": snippet.start_utf8,
                        "end_utf8": snippet.end_utf8,
                        "highlights": snippet.highlights,
                        "leading_truncated": snippet.leading_truncated,
                        "trailing_truncated": snippet.trailing_truncated,
                        "locator": snippet.locator,
                        "strategy": snippet.strategy,
                    })
                })
                .collect();
            serde_json::json!({
                "stage": update.stage,
                "sequence": update.sequence,
                "is_final": update.is_final,
                "hits": hits,
                "snippets": snippets,
                "events": event_projection(update),
            })
        })
        .collect();
    serde_json::json!({ "schema_version": 1, "emissions": emissions })
}

/// SPEC-0002-R38: the emissions of the fixed fixture corpus are committed.
#[test]
fn session_emissions_match_the_committed_fixture() -> TestResult {
    let test_dir = TestDir::new("session-fixture")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("alpha.txt", &format!("{NEEDLE} alpha body")),
            ("beta.txt", &format!("{NEEDLE} beta body")),
            (
                "gamma.txt",
                &format!("{NEEDLE} gamma body with extra words"),
            ),
        ],
    )?;
    engine.set_ranking_config(smallest_ranking())?;
    let (updates, _) = drain(&engine.start_search(&request("needle alpha", None), &interactive())?);
    let projection = fixture_projection(&updates);
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("progressive_emissions.json");
    if std::env::var_os("SEEKY_WRITE_PROGRESSIVE_FIXTURE").is_some() {
        std::fs::create_dir_all(path.parent().expect("fixture dir"))?;
        std::fs::write(
            &path,
            format!(
                "{pretty}\n",
                pretty = serde_json::to_string_pretty(&projection)?
            ),
        )?;
        return Ok(());
    }
    let committed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    assert_eq!(committed, projection, "session emissions drifted");
    engine.shutdown()?;
    Ok(())
}

fn hits_json(hits: &[SearchHit]) -> String {
    serde_json::to_string(hits).expect("hits serialize")
}

// ---------------------------------------------------------------------------
// Fake components
// ---------------------------------------------------------------------------

fn fake_descriptor(role: ModelRole, id: &str) -> ActiveModelDescriptor {
    ActiveModelDescriptor {
        role,
        id: id.into(),
        revision: "test".into(),
        component: "text".into(),
        modality: Modality::Text,
        variant_id: "fake".into(),
        precision: Precision::Fp32,
        provider: ProviderKind::Cpu,
        dimension: Some(8),
        space_id: Some("fake/test".into()),
        parity_group: Some("pg-fake".into()),
        tokenizer_revision: Some("fake-tokenizer".into()),
        preprocessing: "fake".into(),
        sha256: "0".repeat(64),
    }
}

fn fake_vector() -> TaggedVector {
    TaggedVector {
        space_id: "fake/test".into(),
        parity_group: Some("pg-fake".into()),
        modality: Modality::Text,
        values: vec![0.125_f32; 8],
    }
}

/// A deterministic embedder that counts the query texts it saw.
struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    queries: Arc<Mutex<Vec<String>>>,
}

impl CountingEmbedder {
    fn new() -> Self {
        Self {
            descriptor: fake_descriptor(ModelRole::Embedding, "counting-embedder"),
            queries: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn dimension(&self) -> u32 {
        8
    }
    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.queries.lock().unwrap().push(text.to_string());
        Ok(fake_vector())
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|_| fake_vector()).collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// An embedder that blocks inside `embed_query` until released.
struct BlockingEmbedder {
    descriptor: ActiveModelDescriptor,
    blocked: Arc<Mutex<Option<std::sync::mpsc::Sender<()>>>>,
    release: Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
    /// How often the model was asked for a query.
    calls: Arc<AtomicUsize>,
}

impl BlockingEmbedder {
    fn new() -> (
        Self,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (blocked_tx, blocked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        (
            Self {
                descriptor: fake_descriptor(ModelRole::Embedding, "blocking-embedder"),
                blocked: Arc::new(Mutex::new(Some(blocked_tx))),
                release: Arc::new(Mutex::new(release_rx)),
                calls: Arc::default(),
            },
            blocked_rx,
            release_tx,
        )
    }
}

impl TextEmbedder for BlockingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn dimension(&self) -> u32 {
        8
    }
    fn embed_query(&self, _text: &str) -> Result<TaggedVector, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(notify) = self.blocked.lock().unwrap().take() {
            let _ = notify.send(());
        }
        let _ = self.release.lock().unwrap().recv();
        Ok(fake_vector())
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|_| fake_vector()).collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// A reranker that panics, for the stage-panic boundary.
struct PanickingReranker {
    descriptor: ActiveModelDescriptor,
}

impl PanickingReranker {
    fn new() -> Self {
        Self {
            descriptor: fake_descriptor(ModelRole::Rerank, "panicking-reranker"),
        }
    }
}

impl CrossEncoderReranker for PanickingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn score_pairs(
        &self,
        _query: &str,
        _passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        panic!("fake reranker panic");
    }
}

/// A reranker that records its calls and returns stable scores.
struct RecordingReranker {
    descriptor: ActiveModelDescriptor,
    calls: Arc<AtomicUsize>,
}

impl RecordingReranker {
    fn new() -> Self {
        Self {
            descriptor: fake_descriptor(ModelRole::Rerank, "recording-reranker"),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl CrossEncoderReranker for RecordingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(passages.iter().map(|_| 0.5).collect())
    }
}

/// A reranker that holds its first call until the test releases it.
struct HoldingReranker {
    descriptor: ActiveModelDescriptor,
    calls: AtomicUsize,
    holding: AtomicBool,
    entered: Sender<()>,
    release: Mutex<Receiver<()>>,
}

impl CrossEncoderReranker for HoldingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.holding.store(true, Ordering::SeqCst);
            let _ = self.entered.send(());
            // The test sends, or drops its sender when it fails. The limit
            // only guards against a hang.
            let _ = self.release.lock().unwrap().recv_timeout(DEADLINE * 3);
            self.holding.store(false, Ordering::SeqCst);
        }
        Ok(passages.iter().map(|_| 0.5).collect())
    }
}

/// SPEC-0010-R45: the reranker call of a session holds no lock or read
/// snapshot that another search or a store write needs.
#[test]
fn search_completes_while_reranker_holds_a_barrier() -> TestResult {
    let test_dir = TestDir::new("rerank-barrier")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", NEEDLE),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
        ],
    )?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    let (entered, has_entered) = channel();
    let (release, released) = channel();
    let reranker = Arc::new(HoldingReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "holding-reranker"),
        calls: AtomicUsize::new(0),
        holding: AtomicBool::new(false),
        entered,
        release: Mutex::new(released),
    });
    engine.set_reranker_for_test(Some(Arc::clone(&reranker) as Arc<dyn CrossEncoderReranker>));

    let held = engine.start_search(&request("needle", None), &interactive())?;
    // Take every update before the reranked one, so that the session does not
    // wait at delivery instead of in the reranker.
    loop {
        let SearchPoll::Update(update) = held.next_timeout(DEADLINE) else {
            panic!("an update before the reranked one");
        };
        if update.stage == Emission::Refined {
            break;
        }
    }
    has_entered.recv_timeout(DEADLINE)?;

    let (done, searched) = channel();
    let other = engine.clone();
    std::thread::spawn(move || {
        let _ = done.send(other.search(&request("needle", None)));
    });
    let response = searched.recv_timeout(DEADLINE)??;
    let mut names: Vec<&str> = response
        .hits
        .iter()
        .filter_map(|hit| Path::new(&hit.path).file_name()?.to_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt"]);

    // The write is the history of a search. Its deletion truncates the log,
    // which also waits for every read snapshot. Indexing a file would show no
    // lock: the indexing lanes park while a query runs (SPEC-0007-R6).
    let (done, written) = channel();
    let writer = engine.clone();
    std::thread::spawn(move || {
        let _ = done.send(
            writer
                .record_search("needle", None)
                .and_then(|_| writer.clear_search_history()),
        );
    });
    written.recv_timeout(DEADLINE)??;
    assert!(
        reranker.holding.load(Ordering::SeqCst),
        "the first call was still held while the search and the write ran"
    );

    release.send(())?;
    let (updates, outcome) = drain(&held);
    assert!(matches!(*outcome, SessionOutcome::Completed { .. }));
    assert_eq!(updates.last().expect("final").stage, Emission::Reranked);
    engine.shutdown()?;
    Ok(())
}

/// SPEC-0010-R45: the reranker call of a blocking search holds no lock or read
/// snapshot that another search or a store write needs.
#[test]
fn search_completes_while_reranker_holds_a_barrier_blocking() -> TestResult {
    let test_dir = TestDir::new("rerank-barrier")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", NEEDLE),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
        ],
    )?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    let (entered, has_entered) = channel();
    let (release, released) = channel();
    let reranker = Arc::new(HoldingReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "holding-reranker"),
        calls: AtomicUsize::new(0),
        holding: AtomicBool::new(false),
        entered,
        release: Mutex::new(released),
    });
    engine.set_reranker_for_test(Some(Arc::clone(&reranker) as Arc<dyn CrossEncoderReranker>));

    // The blocking call is the one that is held.
    let holder = engine.clone();
    let held = std::thread::spawn(move || holder.search(&request("needle", None)));
    has_entered.recv_timeout(DEADLINE)?;

    let (done, searched) = channel();
    let other = engine.clone();
    std::thread::spawn(move || {
        let _ = done.send(other.search(&request("needle", None)));
    });
    let response = searched.recv_timeout(DEADLINE)??;
    let mut names: Vec<&str> = response
        .hits
        .iter()
        .filter_map(|hit| Path::new(&hit.path).file_name()?.to_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt"]);

    // The write is the history of a search. Its deletion truncates the log,
    // which also waits for every read snapshot. Indexing a file would show no
    // lock: the indexing lanes park while a query runs (SPEC-0007-R6).
    let (done, written) = channel();
    let writer = engine.clone();
    std::thread::spawn(move || {
        let _ = done.send(
            writer
                .record_search("needle", None)
                .and_then(|_| writer.clear_search_history()),
        );
    });
    written.recv_timeout(DEADLINE)??;
    assert!(
        reranker.holding.load(Ordering::SeqCst),
        "the first call was still held while the search and the write ran"
    );

    release.send(())?;
    held.join().expect("the held search")?;
    engine.shutdown()?;
    Ok(())
}

/// Regression: `LeasedLexical` must forward `matching_files` so progressive
/// `start_search` applies cross-chunk Boolean exclusion (`A -B`) just like
/// `search_ranked`.
#[test]
fn start_search_enforces_cross_chunk_boolean_exclusion() -> TestResult {
    let test_dir = TestDir::new("leased-lexical-bool-excl")?;
    // Two long chunks in the same file: chunk 1 has "alpha", chunk 2 has "beta".
    // Without `LeasedLexical::matching_files`, chunk-level post-filtering only
    // inspects each chunk in isolation and falsely returns `excluded.txt`!
    let pad_a = "northwind ".repeat(400);
    let pad_b = "southport ".repeat(400);
    let excluded = format!("alpha topic {pad_a} beta forbidden");
    let kept = format!("alpha topic {pad_b} clean summary");
    let (engine, _root) = corpus(
        &test_dir,
        &[("excluded.txt", &excluded), ("kept.txt", &kept)],
    )?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("alpha -beta", Some(10)), &interactive())?);
    let final_update = updates.last().expect("final update");
    let paths: Vec<&str> = final_update
        .response
        .hits
        .iter()
        .map(|hit| hit.path.as_str())
        .collect();
    assert!(
        paths.iter().any(|path| path.ends_with("kept.txt")),
        "kept.txt must match: {paths:?}"
    );
    assert!(
        !paths.iter().any(|path| path.ends_with("excluded.txt")),
        "excluded.txt must be excluded across chunks: {paths:?}"
    );
    engine.shutdown()?;
    Ok(())
}

/// Puts the passages with the word `promoted` first.
struct PromotingReranker {
    descriptor: ActiveModelDescriptor,
}

impl CrossEncoderReranker for PromotingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn output_activation(&self) -> OutputActivation {
        OutputActivation::Sigmoid
    }
    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        Ok(passages
            .iter()
            .map(|passage| {
                if passage.contains("promoted") {
                    1.0
                } else {
                    0.0
                }
            })
            .collect())
    }
}

#[test]
fn an_upgrade_of_a_session_names_the_copies_of_a_result_that_it_brings_up() -> TestResult {
    // SPEC-0010-R76, SPEC-0002-R73: the upgrade opens no store, so the first
    // pass hands on what it says about the copies, also of a result that it
    // did not show itself.
    let test_dir = TestDir::new("two-tier-copies")?;
    let promoted = "The promoted contract names one needle among many ordinary words.";
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("top.txt", "needle needle needle needle"),
            ("contract.txt", promoted),
            ("copy/contract.txt", promoted),
        ],
    )?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    // More than any two scores differ, so the reranker has its say (R91).
    config.rerank.weight = 1.0;
    config.dedupe.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(PromotingReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "promoting-reranker"),
    })));
    let tier1 = SearchSessionOptions {
        stop_after: Some(Emission::Refined),
        ..SearchSessionOptions::default()
    };
    let shown = |updates: &[SearchUpdate]| -> SearchHit {
        updates.last().expect("final update").response.hits[0].clone()
    };

    let (first, _) = drain(&engine.start_search(&request("needle", Some(1)), &tier1)?);
    let (upgrade, _) = drain(&engine.start_search(&request("needle", Some(1)), &interactive())?);
    let (full, _) = drain(&engine.start_search(&request("needle", Some(1)), &interactive())?);

    assert_eq!(shown(&first).title, "top", "the fixture orders it first");
    assert!(is_single_reranked(&upgrade), "{:?}", stages(&upgrade));
    for hit in [shown(&upgrade), shown(&full)] {
        assert_eq!(hit.title, "contract");
        let copies = hit.copies.expect("it has a copy");
        assert_eq!((copies.count, copies.files.len()), (1, 1));
    }
    Ok(())
}

#[test]
fn a_blocking_search_names_the_copies_of_a_result_that_the_reranker_brings_up() -> TestResult {
    // SPEC-0010-R45, R76: the blocking search gives its reads back before the
    // model, so it reads what it says about the copies before that, also of a
    // result that it would not show without the model.
    let test_dir = TestDir::new("blocking-copies")?;
    let promoted = "The promoted contract names one needle among many ordinary words.";
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("top.txt", "needle needle needle needle"),
            ("contract.txt", promoted),
            ("copy/contract.txt", promoted),
        ],
    )?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    config.rerank.weight = 1.0;
    config.dedupe.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(PromotingReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "promoting-reranker"),
    })));

    let response = engine.search(&request("needle", Some(1)))?;

    let hit = &response.hits[0];
    assert_eq!(hit.title, "contract", "the model brought it up");
    let copies = hit.copies.as_ref().expect("it has a copy");
    assert_eq!((copies.count, copies.files.len()), (1, 1));
    engine.shutdown()?;
    Ok(())
}

/// Keeps every text that it is asked to read.
struct KeepingReranker {
    descriptor: ActiveModelDescriptor,
    read: Mutex<Vec<String>>,
}

impl CrossEncoderReranker for KeepingReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }
    fn score_pairs(
        &self,
        _query: &str,
        passages: &[&str],
        _options: RerankOptions,
        _cancel: &CancelToken,
    ) -> Result<Vec<f32>, InferError> {
        let mut read = self.read.lock().unwrap();
        read.extend(passages.iter().map(|passage| (*passage).to_string()));
        Ok(passages.iter().map(|_| 0.5).collect())
    }
}

#[test]
fn every_path_lets_the_reranker_read_the_name_below_the_registered_folder() -> TestResult {
    // The blocking search, a session, and the upgrade of a session give the
    // model the same line. No folder above the registered one is in it.
    let test_dir = TestDir::new("rerank-names")?;
    let (engine, _root) = corpus(&test_dir, &[("reports/2026/budget plan.txt", NEEDLE)])?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    config.rerank.with_name = true;
    engine.set_ranking_config(config.clone())?;
    let reranker = Arc::new(KeepingReranker {
        descriptor: fake_descriptor(ModelRole::Rerank, "keeping-reranker"),
        read: Mutex::new(Vec::new()),
    });
    engine.set_reranker_for_test(Some(Arc::clone(&reranker) as Arc<dyn CrossEncoderReranker>));
    let taken = || std::mem::take(&mut *reranker.read.lock().unwrap());
    let expected = [format!("reports/2026/budget plan\n{}", NEEDLE.trim_end())];

    engine.search(&request("needle", None))?;
    assert_eq!(taken(), expected, "blocking");

    // Another query, so that no score of the cache answers.
    drain(&engine.start_search(&request("benchmark", None), &interactive())?);
    assert_eq!(taken(), expected, "session");

    let tier1 = SearchSessionOptions {
        stop_after: Some(Emission::Refined),
        ..SearchSessionOptions::default()
    };
    drain(&engine.start_search(&request("lexical retrieval", None), &tier1)?);
    let (upgrade, _) =
        drain(&engine.start_search(&request("lexical retrieval", None), &interactive())?);
    assert!(is_single_reranked(&upgrade), "{:?}", stages(&upgrade));
    assert_eq!(taken(), expected, "upgrade");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0002-R77: the upgrade reads no query of its own, and names the filters
// that the pass it upgrades read.
#[test]
fn a_reranked_upgrade_names_the_typed_filters() -> TestResult {
    let test_dir = TestDir::new("two-tier-typed")?;
    let (engine, _root) = corpus(&test_dir, &[("a.txt", NEEDLE)])?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    engine.set_reranker_for_test(Some(Arc::new(RecordingReranker::new())));
    let tier1 = SearchSessionOptions {
        stop_after: Some(Emission::Refined),
        ..SearchSessionOptions::default()
    };
    let query = request("needle ext:txt", None);
    let (first, _) = drain(&engine.start_search(&query, &tier1)?);
    let (upgrade, _) = drain(&engine.start_search(&query, &interactive())?);
    assert!(is_single_reranked(&upgrade), "{:?}", stages(&upgrade));
    let named = &first.last().expect("final update").typed_filters;
    assert_eq!(named.len(), 1);
    assert_eq!((named[0].start_utf8, named[0].end_utf8), (7, 14));
    assert_eq!(&upgrade[0].typed_filters, named);
    Ok(())
}

/// Whether one session's update sequence is the single reranked emission of a
/// handoff hit (SPEC-0002-R28).
fn is_single_reranked(updates: &[SearchUpdate]) -> bool {
    stages(updates) == vec![Emission::Reranked] && updates[0].is_final && updates[0].sequence == 0
}

/// SPEC-0002-R28, R31, R37, R44: the Tier-2 upgrade of the same normalized
/// request on the same generation re-runs only the reranked stage.
///
/// Tier 1 is the live-search pass capped at `Refined`; the upgrade arrives as
/// `start_search(..., stop_after: None)`. The engine answers it from its
/// single-slot handoff, so the store is not queried a second time: the counter
/// is the number of read snapshots the sessions opened, and it must not move.
#[test]
fn tier2_rerank_upgrade_reuses_refined_handoff_without_running_retrieval() -> TestResult {
    let test_dir = TestDir::new("two-tier-handoff")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", NEEDLE),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
        ],
    )?;
    let mut config = smallest_ranking();
    config.rerank.enabled = true;
    engine.set_ranking_config(config)?;
    let reranker = Arc::new(RecordingReranker::new());
    engine.set_reranker_for_test(Some(Arc::clone(&reranker) as Arc<dyn CrossEncoderReranker>));

    // Tier 1: the live pass, capped at `Refined`, publishes the handoff.
    let tier1 = SearchSessionOptions {
        stop_after: Some(Emission::Refined),
        ..SearchSessionOptions::default()
    };
    let (tier1_updates, tier1_outcome) =
        drain(&engine.start_search(&request("needle", None), &tier1)?);
    assert_eq!(
        stages(&tier1_updates),
        vec![Emission::Instant, Emission::Hybrid, Emission::Refined]
    );
    assert!(tier1_updates.last().expect("tier 1 final").is_final);
    assert!(matches!(*tier1_outcome, SessionOutcome::Completed { .. }));
    let reads_after_tier1 = engine.session_store_reads_for_test();
    assert!(
        reads_after_tier1 > 0,
        "tier 1 retrieves and hydrates from the store"
    );
    // One short-lived snapshot per phase (S3.3), not one per read: the initial
    // filter and descriptor snapshot, the two index retrievers' own readers,
    // and the phase snapshot the hydration shares.
    assert!(
        reads_after_tier1 <= 6,
        "tier 1 opened {reads_after_tier1} read snapshots"
    );
    let rerank_calls_after_tier1 = reranker.calls.load(Ordering::SeqCst);

    // Tier 2: the same request with the full budget. Only the reranked stage
    // runs, and it opens no read snapshot at all.
    let (tier2_updates, tier2_outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(
        is_single_reranked(&tier2_updates),
        "the upgrade emits exactly one final Reranked update: {:?}",
        stages(&tier2_updates)
    );
    assert!(matches!(*tier2_outcome, SessionOutcome::Completed { .. }));
    assert_eq!(
        engine.session_store_reads_for_test(),
        reads_after_tier1,
        "the upgrade re-ran no retrieval, hydration, dedupe, or aggregation"
    );
    assert_eq!(
        reranker.calls.load(Ordering::SeqCst),
        rerank_calls_after_tier1 + 1,
        "the upgrade is the reranker pass, not a second retrieval pass"
    );

    // The handoff was consumed, so the next request is a full pass from
    // scratch: its final list must equal the upgrade's (R37).
    let (full_updates, _) = drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(
        engine.session_store_reads_for_test() > reads_after_tier1,
        "a handoff miss falls back to a full pass"
    );
    let final_keys = |updates: &[SearchUpdate]| -> Vec<String> {
        updates
            .last()
            .expect("final update")
            .response
            .hits
            .iter()
            .map(hit_key)
            .collect()
    };
    assert_eq!(
        final_keys(&tier2_updates),
        final_keys(&full_updates),
        "the handoff rerank equals the blocking full pass (R37)"
    );
    assert_eq!(
        tier2_updates
            .last()
            .expect("tier 2 final")
            .response
            .hits
            .len(),
        full_updates.last().expect("full final").response.hits.len()
    );

    engine.shutdown()?;
    Ok(())
}

/// S3.3: one short-lived read snapshot per emission phase.
///
/// With the shipped ranking configuration (document layer and dedupe
/// enabled) a query reads the store for retrieval, hydration, digest
/// lookups, vectors, and frequencies; they share the phase snapshot instead of
/// opening a WAL transaction each.
#[test]
fn progressive_pass_bounds_store_snapshots_per_emission_phase() -> TestResult {
    let test_dir = TestDir::new("phase-snapshots")?;
    let (engine, _root) = corpus(
        &test_dir,
        &[
            ("a.txt", NEEDLE),
            ("b.txt", &format!("{NEEDLE} b")),
            ("c.txt", &format!("{NEEDLE} c")),
            ("d.txt", &format!("{NEEDLE} d")),
        ],
    )?;
    let (updates, _outcome) =
        drain(&engine.start_search(&request("needle", None), &interactive())?);
    assert!(!updates.is_empty());
    let reads = engine.session_store_reads_for_test();
    // The initial filter and descriptor read, the two index retrievers, the
    // dense capability probe, and one phase snapshot for every hydration,
    // digest, vector, and frequency read of the pass.
    assert!(
        (1..=6).contains(&reads),
        "the pass opened {reads} read snapshots"
    );
    engine.shutdown()?;
    Ok(())
}
