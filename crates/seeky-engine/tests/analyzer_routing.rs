//! WP-3.9: the engine selects the routed analyzer from the corpus language tags
//! (SPEC-0008-R15/R16, SPEC-0006-R31).
//!
//! The store owns the routing rule and the lexical rebuild; the engine half is to
//! read the document language tags through the store API, pass them to the
//! policy, and ask for the selected analyzer. These tests exercise that through
//! the `Engine` facade: an English corpus served by English stemming, a mixed
//! pt/en corpus that stays neutral under the single-analyzer constraint, and the
//! uniform default that starts no build.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::volume::{GIB, Volume};
use common::{NoopEvents, TestDir, config, lexical_engine};
use seeky_core::PauseReason;
use seeky_engine::{
    AnalyzerLanguage, AnalyzerPolicy, AnalyzerRouting, Engine, SearchRequest, StandIns,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const ENGLISH_A: &str = "The renewal contract was not signed by the company, but the deadline \
                         for the answer is thirty days and the amount does not change.";
const ENGLISH_B: &str = "The notice was sent by post and the parties agreed that the term was \
                         not renewed, although the budget for the renewal is the same.";
const PORTUGUESE: &str = "O contrato de renovação não foi assinado pela empresa, mas o prazo \
                          para a resposta é de trinta dias e o valor não muda.";

fn write_corpus(test_dir: &TestDir, files: &[(&str, &str)]) -> common::TestResult {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    for (name, content) in files {
        std::fs::write(corpus.join(name), content)?;
    }
    Ok(())
}

fn hits_for(
    engine: &seeky_engine::Engine,
    query: &str,
) -> Result<usize, Box<dyn std::error::Error>> {
    Ok(engine
        .search(&SearchRequest {
            query: query.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?
        .hits
        .len())
}

// SPEC-0008-R16: the routed analyzer is chosen from the corpus tags the engine
// reads, and the change is observable as English stemming.
#[test]
fn routed_analyzer_is_selected_from_the_corpus_tags() -> common::TestResult {
    let test_dir = TestDir::new("analyzer-english")?;
    write_corpus(
        &test_dir,
        &[("renewal.txt", ENGLISH_A), ("notice.txt", ENGLISH_B)],
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&test_dir.join("corpus"))?;

    // The neutral analyzer keeps renewal and renewing apart.
    assert_eq!(
        hits_for(&engine, "renewing")?,
        0,
        "the uniform analyzer must not stem the English corpus"
    );

    let routing = engine.apply_analyzer_policy(AnalyzerPolicy::ByDocumentLanguage)?;
    assert_eq!(
        routing,
        AnalyzerRouting::Language(AnalyzerLanguage::En),
        "an all-English corpus routes to the English analyzer"
    );
    assert_eq!(engine.analyzer_policy(), AnalyzerPolicy::ByDocumentLanguage);
    assert!(
        hits_for(&engine, "renewing")? >= 1,
        "the routed English analyzer stems renewing to the indexed renewal"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0008 §5.6/Q15: one analyzer per generation means a mixed pt/en corpus
// stays neutral, deterministically and without a wrong-language analyzer.
#[test]
fn mixed_portuguese_and_english_corpus_stays_uniform() -> common::TestResult {
    let test_dir = TestDir::new("analyzer-mixed")?;
    write_corpus(
        &test_dir,
        &[
            ("renewal.txt", ENGLISH_A),
            ("notice.txt", ENGLISH_B),
            ("contrato.txt", PORTUGUESE),
        ],
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&test_dir.join("corpus"))?;

    let routing = engine.apply_analyzer_policy(AnalyzerPolicy::ByDocumentLanguage)?;
    assert_eq!(
        routing,
        AnalyzerRouting::Uniform,
        "a mixed corpus has no single language analyzer to route to"
    );
    assert_eq!(
        hits_for(&engine, "renewing")?,
        0,
        "the uniform analyzer still serves every passage"
    );

    engine.shutdown()?;
    Ok(())
}

// D-0131: the shipped default is the neutral analyzer and applying it starts no
// build, so the recipe and every golden are byte-identical.
#[test]
fn uniform_policy_starts_no_build() -> common::TestResult {
    let test_dir = TestDir::new("analyzer-uniform")?;
    write_corpus(
        &test_dir,
        &[("renewal.txt", ENGLISH_A), ("notice.txt", ENGLISH_B)],
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&test_dir.join("corpus"))?;

    let active_before = active_text_generation(&engine)?;
    let routing = engine.apply_analyzer_policy(AnalyzerPolicy::Uniform)?;
    assert_eq!(routing, AnalyzerRouting::Uniform);
    assert_eq!(
        active_text_generation(&engine)?,
        active_before,
        "the uniform route on a neutral generation starts nothing"
    );
    assert_eq!(
        hits_for(&engine, "renewing")?,
        0,
        "the default behavior is unchanged"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R39, SPEC-0007-R33: a changed analyzer needs a new generation, and the
// disk has no room for one. The engine opens and searches all the same, and the change
// follows when there is room.
#[test]
fn a_changed_analyzer_waits_for_room() -> common::TestResult {
    type Happens = fn(&Volume);
    let low: Happens = |volume| volume.free.store(GIB - 1, Ordering::SeqCst);
    let waits = Some(PauseReason::DiskFull);
    let full: Happens = |volume| volume.refuse_after(0);
    for (what, checked, happens, paused) in [
        ("low", true, low, [None, waits, None]),
        ("low, unchecked pages", false, low, [None, waits, None]),
        ("full", true, full, [waits, waits, None]),
    ] {
        let test_dir = TestDir::new("analyzer-no-room")?;
        write_corpus(
            &test_dir,
            &[("renewal.txt", ENGLISH_A), ("notice.txt", ENGLISH_B)],
        )?;
        let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
        engine.index_path(&test_dir.join("corpus"))?;
        engine.apply_analyzer_policy(AnalyzerPolicy::ByDocumentLanguage)?;
        let english = active_text_generation(&engine)?;
        engine.shutdown()?;
        if !checked {
            // As if a kill had ended it.
            std::fs::remove_file(test_dir.join("data").join(".clean-shutdown"))?;
        }

        // The next start wants the neutral analyzer again.
        let volume = Volume::new();
        happens(&volume);
        let stand_ins = StandIns {
            volume: Some((Arc::new(volume.clone()), volume.hooks())),
            ..StandIns::default()
        };
        let engine = Engine::open_with_stand_ins_for_test(
            config(&test_dir),
            Arc::new(NoopEvents),
            stand_ins,
        )?;
        let now = || {
            engine
                .index_control()
                .status()
                .lanes
                .map(|lane| lane.paused)
        };
        assert!(wait_until(|| now() == paused), "{what}: {:?}", now());
        assert!(hits_for(&engine, "renewing")? >= 1, "{what}: as before");
        assert_eq!(active_text_generation(&engine)?, english, "{what}");

        volume.make_room();
        // The end of a search wakes the lanes, which look at the disk.
        hits_for(&engine, "renewing")?;
        let active = || active_text_generation(&engine).expect("a generation");
        assert!(wait_until(|| active() != english), "{what}");
        assert_eq!(hits_for(&engine, "renewing")?, 0, "{what}: neutral");
        assert_eq!(now(), [None; 3], "{what}");
        engine.shutdown()?;
    }
    Ok(())
}

/// The deadline is for a hang: a loaded machine can be very slow.
fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn active_text_generation(
    engine: &seeky_engine::Engine,
) -> Result<i64, Box<dyn std::error::Error>> {
    let generation = engine
        .generation_status_for_test()?
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.active)
        .ok_or("the text channel has no active generation")?;
    Ok(generation.0)
}
