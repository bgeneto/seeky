//! WP-4.8: the engine-owned reranker construction path (ADR-0027).
//!
//! Hardware-free: a lexical engine, synthetic corpora, and a fake
//! [`CrossEncoderReranker`] injected through the cache. The tests name the
//! engine's construction/cache API, never `seeky-infer` types, and they prove
//! that a failed reranker keeps the previous order (SPEC-0010-R48).

#![allow(clippy::unwrap_used)]

mod common;

use common::{TestDir, lexical_engine};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, CrossEncoderReranker, DegradeReason, InferError, Modality,
    ModelRole, Precision, ProviderKind, RerankOptions, RerankOutcome,
};
use seeky_engine::{
    PackLoad, RerankAbsence, RerankPackConfig, RerankPackLoader, RerankStatus, RerankerCache,
    SearchMode, SearchOptions, SearchRequest,
};
use std::error::Error;
use std::path::Path;
use std::sync::Arc;

type TestResult = Result<(), Box<dyn Error>>;

const NEEDLE: &str =
    "The needle appears in this benchmark document so lexical retrieval can find it. ";

fn write(root: &Path, relative: &str, content: &str) -> Result<(), Box<dyn Error>> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content)?;
    Ok(())
}

fn request(query: &str, limit: usize) -> SearchRequest {
    SearchRequest {
        query: query.to_string(),
        limit: Some(limit),
        utc_offset_minutes: None,
        typing: false,
    }
}

fn options() -> SearchOptions {
    SearchOptions {
        mode: SearchMode::Evaluation,
        filters: None,
        telemetry: false,
    }
}

fn descriptor() -> ActiveModelDescriptor {
    ActiveModelDescriptor {
        role: ModelRole::Rerank,
        id: "rerank/fixture".into(),
        revision: "r1".into(),
        component: "cross_encoder".into(),
        modality: Modality::Text,
        variant_id: "int8-cpu".into(),
        precision: Precision::Int8WeightOnly,
        provider: ProviderKind::Cpu,
        dimension: None,
        space_id: None,
        parity_group: Some("pg-rerank".into()),
        tokenizer_revision: Some("tok-v1".into()),
        preprocessing: "tok-v1".into(),
        sha256: "c".repeat(64),
    }
}

/// A cross-encoder that loads but fails every call, the deployed failure mode
/// of a corrupt session or a paritied variant.
struct FailingReranker {
    descriptor: ActiveModelDescriptor,
}

impl CrossEncoderReranker for FailingReranker {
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
        Err(InferError::Runtime {
            provider: ProviderKind::Cpu,
            code: 7,
        })
    }
}

/// One loader that reports the pack as present and hands back a failing model.
struct FailingPackLoader;

impl RerankPackLoader for FailingPackLoader {
    fn load(&self, _dir: &Path) -> Result<PackLoad, InferError> {
        Ok(PackLoad::Loaded(Arc::new(FailingReranker {
            descriptor: descriptor(),
        })))
    }
}

/// One loader for a pack that was never installed.
struct AbsentPackLoader;

impl RerankPackLoader for AbsentPackLoader {
    fn load(&self, _dir: &Path) -> Result<PackLoad, InferError> {
        Ok(PackLoad::Absent(RerankAbsence::NoManifest))
    }
}

fn hit_order(ranked: &seeky_engine::RankedOutcome) -> Vec<(String, i64)> {
    ranked
        .ranking
        .hits
        .iter()
        .map(|hit| (hit.doc_id.clone(), hit.passage_id.0))
        .collect()
}

// SPEC-0010-R48: a loaded cross-encoder that fails keeps the previous order and
// the search still succeeds.
#[test]
fn rerank_failure_keeps_the_previous_order() -> TestResult {
    let test_dir = TestDir::new("rerank-fail-open")?;
    let corpus = test_dir.join("corpus");
    for index in 0..6 {
        write(
            &corpus,
            &format!("doc-{index}.txt"),
            &format!("{NEEDLE} body {index} and more words to rank."),
        )?;
    }
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;

    let baseline = engine.search_ranked(&request("needle appears", 5), &options())?;
    assert!(
        matches!(baseline.ranking.rerank, RerankOutcome::Skipped { .. }),
        "an engine with no reranker skips the reranked emission"
    );
    let expected = hit_order(&baseline);
    assert!(!expected.is_empty(), "the lexical fixture must match");

    // The engine-owned cache constructs the pack once and reports it ready;
    // the model itself fails at inference time.
    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("rerank-pack")));
    let status = cache.ensure(true, &FailingPackLoader);
    assert!(status.is_ready(), "the pack loads: {status:?}");
    engine.set_reranker_for_test(cache.instance());

    let ranked = engine.search_ranked(&request("needle appears", 5), &options())?;
    assert_eq!(
        hit_order(&ranked),
        expected,
        "a failed rerank keeps the refined ordering"
    );
    assert!(
        matches!(
            ranked.ranking.rerank,
            RerankOutcome::Applied {
                degraded: Some(DegradeReason::RerankerError),
                ..
            }
        ),
        "the failure is reported as a typed degrade: {:?}",
        ranked.ranking.rerank
    );

    // No retry storm: the same cache keeps one instance for every pass.
    let again = cache.ensure(true, &FailingPackLoader);
    assert!(again.is_ready());
    assert_eq!(cache.loads(), 1);

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R48: naming a pack the process cannot load (here: the test build
// has no ONNX Runtime library) is a typed no-op, not an engine failure.
#[test]
fn unloadable_pack_keeps_the_refined_ordering() -> TestResult {
    let test_dir = TestDir::new("rerank-unloadable")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} only body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;

    engine.set_reranker_pack_for_test(Some(test_dir.join("no-such-pack")));

    let ranked = engine.search_ranked(&request("needle", 3), &options())?;
    assert!(matches!(
        ranked.ranking.rerank,
        RerankOutcome::Skipped { .. }
    ));
    assert!(!ranked.ranking.hits.is_empty());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R48: a pack that was never installed is a typed no-op, and the
// engine keeps serving the refined ordering without a model.
#[test]
fn absent_pack_keeps_the_refined_ordering() -> TestResult {
    let test_dir = TestDir::new("rerank-absent")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} only body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;

    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("rerank-pack")));
    assert!(matches!(
        cache.ensure(true, &AbsentPackLoader),
        RerankStatus::Absent {
            reason: RerankAbsence::NoManifest
        }
    ));
    engine.set_reranker_for_test(cache.instance());

    let ranked = engine.search_ranked(&request("needle", 3), &options())?;
    assert!(matches!(
        ranked.ranking.rerank,
        RerankOutcome::Skipped { .. }
    ));
    assert!(!ranked.ranking.hits.is_empty());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R48, ADR-0071
#[test]
fn reranker_stays_unloaded_at_startup_and_reloads_after_pressure_release() -> TestResult {
    let test_dir = TestDir::new("rerank-lazy-release")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.set_reranking_enabled(true)?;
    engine.activate_installed_reranker();
    // Startup activation never eagerly loads a reranker into RAM.
    assert!(
        !engine.release_idle_reranker(),
        "no reranker session should be resident after startup activation"
    );

    // Once a reranker is loaded, Stage 2 pressure release frees it idempotently.
    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("pack")));
    let status = cache.ensure(true, &FailingPackLoader);
    engine.set_reranker_for_test(status.instance());
    assert!(
        engine.release_idle_reranker(),
        "first pressure release must drop the loaded reranker"
    );
    assert!(
        !engine.release_idle_reranker(),
        "second pressure release must be an idempotent no-op"
    );
    // Cache reload after invalidation works cleanly.
    cache.invalidate();
    let reloaded = cache.ensure(true, &FailingPackLoader);
    assert!(reloaded.is_ready());
    assert_eq!(cache.loads(), 2);

    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R59, ADR-0071: the idle tick evicts a reranker nothing has needed
// for 120 s and leaves one that served a pass inside the window alone. The
// clock is the engine's own seam, so the test moves time instead of sleeping.
#[test]
fn idle_reranker_unloads_after_120s_inactivity() -> TestResult {
    let test_dir = TestDir::new("rerank-idle-eviction")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let clock = Arc::new(seeky_engine::indexing::FakeClock::new(1_000));
    engine.set_clock_for_test(Arc::clone(&clock) as Arc<dyn seeky_engine::indexing::Clock>);
    // Enabling reranking stamps the last-used instant, as an explicit opt-in
    // does: the resident model then has a use to measure idleness from.
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;
    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("pack")));
    let status = cache.ensure(true, &FailingPackLoader);
    engine.set_reranker_for_test(status.instance());

    // One second before the window nothing is evicted.
    clock.set(1_000 + 119_000);
    assert!(
        !engine.idle_tick_for_test(),
        "119 s of idleness keeps the model resident"
    );

    // At the window the tick drops it, and the drop is one-way for that
    // instance: a second tick finds nothing to release.
    clock.set(1_000 + 120_000);
    assert!(
        engine.idle_tick_for_test(),
        "120 s of idleness evicts the resident reranker"
    );
    assert!(!engine.idle_tick_for_test(), "the eviction is idempotent");

    // A fresh use restarts the window: the model stays for another 119 s and
    // goes at the window that follows it. The stamp is written when the
    // instance is installed, so the reloaded model owns a fresh window.
    engine.set_reranking_enabled(true)?;
    engine.set_reranker_for_test(status.instance());
    clock.advance(119_000);
    assert!(
        !engine.idle_tick_for_test(),
        "a use inside the window keeps the reloaded model"
    );
    clock.advance(1_000);
    assert!(
        engine.idle_tick_for_test(),
        "the reloaded model is evicted once its own window closes"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0002-R42: a search with another reranker gives another order, so the
// configuration names the model, also while the pack waits for its first
// search.
#[test]
fn config_snapshot_names_the_reranker_that_a_search_runs_with() -> TestResult {
    let test_dir = TestDir::new("rerank-snapshot")?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let rerank = |enabled: bool| {
        let mut ranking = engine.ranking_config();
        ranking.rerank.enabled = enabled;
        engine.set_ranking_config(ranking)
    };
    let models = || -> Result<serde_json::Value, Box<dyn Error>> {
        let snapshot = engine.config_snapshot()?.canonical_json();
        Ok(serde_json::from_str::<serde_json::Value>(&snapshot)?["models"].clone())
    };
    rerank(false)?;
    engine.set_reranker_pack_for_test(Some(common::write_reranker_fixture(&test_dir)?));
    assert_eq!(models()?, serde_json::json!([]), "no search runs it");

    rerank(true)?;
    let waiting = engine.config_snapshot()?;
    let entry = models()?[0].clone();
    let text = |key: &str| entry[key].as_str().unwrap_or_default().to_string();
    let (digest, recipe) = (text("sha256"), text("preprocessing"));
    assert!(digest.len() == 64 && recipe.contains("fixture-tokenizer"));
    assert_eq!(
        models()?,
        serde_json::json!([{
            "task": "reranker", "id": "rerank/fixture", "revision": "r1", "variant": "fp32-cpu",
            "dimension": null, "sha256": digest, "provider": "cpu", "preprocessing": recipe,
        }])
    );

    let resident = |sha256: String| -> Arc<dyn CrossEncoderReranker> {
        Arc::new(FailingReranker {
            descriptor: ActiveModelDescriptor {
                variant_id: "fp32-cpu".into(),
                preprocessing: recipe.clone(),
                sha256,
                ..descriptor()
            },
        })
    };
    engine.set_reranker_for_test(Some(resident(digest)));
    assert_eq!(
        engine.config_snapshot()?.canonical_json(),
        waiting.canonical_json(),
        "a model in memory is the model that waited for a search"
    );
    engine.set_reranker_for_test(Some(resident("d".repeat(64))));
    assert_ne!(engine.config_snapshot()?.sha256(), waiting.sha256());

    engine.shutdown()?;
    Ok(())
}

// SPEC-0002-R69, SPEC-0007-R59: a blocking search runs the reranker as a
// session does, so it is a use, and the idle tick leaves the model alone.
#[test]
fn a_blocking_search_is_a_use_of_the_reranker() -> TestResult {
    let test_dir = TestDir::new("rerank-blocking-use")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let clock = Arc::new(seeky_engine::indexing::FakeClock::new(1_000));
    engine.set_clock_for_test(Arc::clone(&clock) as Arc<dyn seeky_engine::indexing::Clock>);
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;
    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("pack")));
    let status = cache.ensure(true, &FailingPackLoader);
    engine.set_reranker_for_test(status.instance());

    clock.advance(119_000);
    assert_eq!(engine.search(&request("needle", 3))?.hits.len(), 1);
    clock.advance(119_000);
    assert!(
        !engine.idle_tick_for_test(),
        "the search restarted the window"
    );
    clock.advance(1_000);
    assert!(engine.idle_tick_for_test(), "120 s after the search");

    engine.shutdown()?;
    Ok(())
}

// S6.4, SPEC-0007-R50, ADR-0071: installing a model is a use, not idleness.
//
// The measured-Auto harness registers the reranker pack and then measures and
// indexes before its first search. The idle evictor used to read "never used"
// (a zero stamp) as "idle forever" and release the just-installed model on the
// first memory sweep, so every timed search skipped the reranked emission while
// a background warm-up reloaded it.
#[test]
fn a_just_installed_reranker_is_not_evicted_as_idle() -> TestResult {
    let test_dir = TestDir::new("rerank-install-is-not-idle")?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let clock = Arc::new(seeky_engine::indexing::FakeClock::new(1_000));
    engine.set_clock_for_test(Arc::clone(&clock) as Arc<dyn seeky_engine::indexing::Clock>);
    let mut cache = RerankerCache::new(RerankPackConfig::new(test_dir.join("pack")));
    let status = cache.ensure(true, &FailingPackLoader);

    engine.set_reranker_for_test(status.instance());
    assert!(
        !engine.idle_tick_for_test(),
        "a model that was just installed is not idle"
    );

    // The window still starts at the install: the same model goes at 120 s.
    clock.set(1_000 + 120_000);
    assert!(
        engine.idle_tick_for_test(),
        "the installed model is evicted once the window closes"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0010-R45, SPEC-0010-R48, ADR-0071
#[test]
fn reranker_lazy_load_never_blocks_instant_or_refined_search() -> TestResult {
    let test_dir = TestDir::new("rerank-lazy-nonblocking")?;
    let corpus = test_dir.join("corpus");
    write(&corpus, "doc-0.txt", &format!("{NEEDLE} body"))?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.set_reranking_enabled(true)?;
    engine.index_path(&corpus)?;
    engine.activate_installed_reranker();

    // Progressive search completes Instant + Refined immediately even while
    // no reranker is loaded in RAM.
    let ranked = engine.search_ranked(&request("needle", 3), &options())?;
    assert!(!ranked.ranking.hits.is_empty());
    assert!(matches!(
        ranked.ranking.rerank,
        RerankOutcome::Skipped { .. }
    ));

    engine.shutdown()?;
    Ok(())
}
