//! The two-speed pipeline end to end: the fast lane commits a file without a
//! model, the semantic lane fills one file's passages in token-bounded windows,
//! search never waits for either, a query preempts a queued batch, and a kill
//! at either commit replays without duplication (SPEC-0007 R15-R21, R37).
//!
//! Hardware-free: a scripted `TextEmbedder` stands in for inference, the corpus
//! is synthetic, and every wait is a condition on observable state (a gate, a
//! channel, a status snapshot), never a sleep.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine, write_documents};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, GovernorMode, InferError, JobState, Lane,
    Modality, ModelRole, Precision, ProviderKind, ReindexScope, RelPath, TaggedVector,
    TextEmbedder, UnitRef,
};
use seeky_engine::indexing::{ChangeKind, FileChangeEvent, ReconcileScope};
use seeky_engine::{Engine, EngineConfig, SearchRequest};
use seeky_store::{
    BackendDefaults, EmbedRequest, GenerationRecipe, Store, StoreConfig, TEXT_CHUNKING_KEY,
    TEXT_INPUT_RECIPE_VERSION, VectorChoice, VolumeDiskSpace, WriteCommand,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

// ---------------------------------------------------------------------------
// Deterministic fake embedder
// ---------------------------------------------------------------------------

/// A reusable park point: the lane or query stops here until the test releases
/// it, which is how every concurrency test synchronizes without sleeping.
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Signal that the caller arrived, then wait for a release. A gate that was
    /// already released returns immediately, so a replay after a cancellation
    /// does not park twice.
    fn park(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.cv.notify_all();
        while !state.1 {
            state = self.cv.wait(state).unwrap();
        }
    }

    fn wait_entered(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock().unwrap();
        while !state.0 {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            state = self.cv.wait_timeout(state, deadline - now).unwrap().0;
        }
        true
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = true;
        self.cv.notify_all();
    }
}

/// What one scripted embedder observed.
#[derive(Default)]
struct Recorder {
    /// One entry per `embed_passages` call, holding that call's exact inputs.
    calls: Mutex<Vec<Vec<String>>>,
    /// Passages handed to the model in total.
    passages: AtomicUsize,
}

struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    recorder: Arc<Recorder>,
    /// Park at the start of the n-th (zero-based) `embed_passages` call.
    park_at_call: Option<usize>,
    passage_gate: Option<Arc<Gate>>,
    query_gate: Option<Arc<Gate>>,
}

impl FakeEmbedder {
    fn new(recorder: Arc<Recorder>) -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-two-speed".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/two-speed".into()),
                parity_group: Some("pg-fake".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            recorder,
            park_at_call: None,
            passage_gate: None,
            query_gate: None,
        }
    }

    fn parked(recorder: Arc<Recorder>, gate: Arc<Gate>) -> Self {
        Self {
            passage_gate: Some(gate),
            ..Self::new(recorder)
        }
    }

    fn with_query_gate(mut self, gate: Arc<Gate>) -> Self {
        self.query_gate = Some(gate);
        self
    }

    fn park_at(mut self, call: usize, gate: Arc<Gate>) -> Self {
        self.park_at_call = Some(call);
        self.passage_gate = Some(gate);
        self
    }
}

/// A deterministic vector that depends only on the exact input bytes, so a test
/// can prove the pipeline wrote the vectors the embedder returned.
fn vector_for(text: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIMENSION];
    for (index, byte) in text.bytes().enumerate() {
        values[index % DIMENSION] += f32::from(byte);
    }
    values[0] += text.len() as f32;
    values
}

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        if let Some(gate) = &self.query_gate {
            gate.park();
        }
        Ok(TaggedVector {
            space_id: "fake/two-speed".into(),
            parity_group: Some("pg-fake".into()),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let index = {
            let mut calls = self.recorder.calls.lock().unwrap();
            calls.push(passages.iter().map(|text| (*text).to_string()).collect());
            calls.len() - 1
        };
        if let Some(gate) = &self.passage_gate
            && self.park_at_call.is_none_or(|park_at| park_at == index)
        {
            gate.park();
        }
        self.recorder
            .passages
            .fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: "fake/two-speed".into(),
                parity_group: Some("pg-fake".into()),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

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

fn write(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

/// The signature a direct `CommitFile` must record so a later reconcile sees
/// the file as unchanged (size and mtime, SPEC-0007 §5.6): a seeded row with a
/// synthetic mtime would make the reopened engine re-commit the file and race
/// the job a crash test is measuring.
fn on_disk_signature(path: &Path) -> Result<(i64, i64, i64), Box<dyn std::error::Error>> {
    let metadata = std::fs::metadata(path)?;
    let duration = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?;
    Ok((
        metadata.len() as i64,
        duration.as_secs() as i64,
        duration.as_nanos().min(i64::MAX as u128) as i64,
    ))
}

fn fake_engine(
    test_dir: &TestDir,
    embedder: Arc<FakeEmbedder>,
) -> Result<Engine, Box<dyn std::error::Error>> {
    Ok(Engine::open_with_embedder_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        embedder,
    )?)
}

fn store_engine(
    test_dir: &TestDir,
    embedder: Arc<FakeEmbedder>,
) -> Result<Engine, Box<dyn std::error::Error>> {
    fake_engine(test_dir, embedder)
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

fn coverage_complete(engine: &Engine, files: u64) -> bool {
    engine
        .index_control()
        .status()
        .coverage
        .iter()
        .any(|coverage| coverage.active && coverage.files_complete == files)
}

/// A paragraph long enough to make several chunks, with unique words.
fn paragraph(index: usize) -> String {
    format!(
        "Parágrafo {index} descreve a renovação contratual com cláusulas de aviso prévio, \
         orçamento anual aprovado, prazos de entrega e responsabilidades das partes. \
         O texto é sintético e serve apenas para produzir passagens distintas no índice. "
    )
}

fn long_document(paragraphs: usize) -> String {
    (0..paragraphs)
        .map(paragraph)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn data_dir(test_dir: &TestDir) -> PathBuf {
    test_dir.join("data")
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = data_dir(test_dir);
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

/// Add a root with watching **off**, so no debounced watcher event can inject a
/// job while a crash or ordering test measures the seeded durable rows.
fn add_root_unwatched(store: &Store, corpus: &Path) -> Result<String, Box<dyn std::error::Error>> {
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: corpus.to_string_lossy().to_string(),
        })?
        .wait()?;
    let root = store
        .read()?
        .list_roots()?
        .first()
        .expect("root")
        .id
        .clone();
    store
        .writer()
        .submit(WriteCommand::SetRootWatching {
            id: root.clone(),
            enabled: false,
        })?
        .wait()?;
    Ok(root)
}

fn all_inputs(store: &Store, root_id: &str, corpus: &Path) -> HashMap<String, (String, i64)> {
    let mut inputs = HashMap::new();
    let snapshot = store.read().unwrap();
    for path in snapshot.file_paths_under_root(root_id).unwrap() {
        let file = *snapshot
            .file_ids_under_path(root_id, Path::new(path.as_str()))
            .unwrap()
            .first()
            .expect("a file row");
        let name = Path::new(path.as_str())
            .strip_prefix(corpus)
            .unwrap_or(Path::new(path.as_str()))
            .to_string_lossy()
            .to_string();
        for passage in snapshot.passages_for_file(file).unwrap() {
            let input = seeky_engine::indexing::embedding_input(
                passage.heading_path.as_deref(),
                &passage.text,
            );
            inputs.insert(input, (name.clone(), passage.id));
        }
    }
    inputs
}

// ---------------------------------------------------------------------------
// R15: the fast lane is model-free and alone makes a file findable
// ---------------------------------------------------------------------------

// SPEC-0007-R15: a lexical-only engine (no model) makes every supported
// document findable by file name and by words.
#[test]
fn lexical_only_engine_makes_files_findable() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-lexical")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("contrato-alfa.txt"),
        "A renovação do contrato anual exige aviso prévio de trinta dias e um orçamento aprovado.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;

    // By file name.
    let by_name = engine.search(&SearchRequest {
        query: "contrato alfa".into(),
        limit: Some(5),
    })?;
    assert!(
        by_name
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("contrato-alfa.txt")),
        "findable by name: {by_name:?}"
    );
    // By words.
    let by_words = engine.search(&SearchRequest {
        query: "orçamento aprovado".into(),
        limit: Some(5),
    })?;
    assert!(
        by_words
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("contrato-alfa.txt")),
        "findable by words: {by_words:?}"
    );
    // No model ran: nothing was embedded and the cache was never touched.
    let status = engine.index_control().status();
    assert_eq!(status.coverage[0].passages_embedded, 0);
    assert_eq!(status.cache.hits + status.cache.misses, 0);
    assert_eq!(status.lanes[1].pending, 0);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R16: the fast commit carries the file metadata and is searchable at once
// ---------------------------------------------------------------------------

// SPEC-0007-R16: the fast commit makes a file searchable by name and words
// while the semantic lane is parked inside inference.
#[test]
fn fast_commit_makes_file_findable_by_name_and_words() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-fast-visible")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("renewal-beta.txt"),
        "The renewal of the annual contract requires thirty days of written notice.",
    )?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let engine = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::parked(recorder, gate.clone())),
    )?;
    let control = engine.index_control();
    std::thread::scope(|scope| {
        let worker = engine.clone();
        let corpus = corpus.clone();
        let index = scope.spawn(move || worker.index_path(&corpus));
        assert!(
            gate.wait_entered(Duration::from_secs(20)),
            "the semantic lane reached inference"
        );
        // The fast commit already happened: search finds the file by name and
        // by words without waiting for the parked embedding.
        let by_name = engine.search(&SearchRequest {
            query: "renewal beta".into(),
            limit: Some(5),
        })?;
        assert!(
            by_name
                .hits
                .iter()
                .any(|hit| hit.path.ends_with("renewal-beta.txt")),
            "findable by name before semantic: {by_name:?}"
        );
        let by_words = engine.search(&SearchRequest {
            query: "written notice".into(),
            limit: Some(5),
        })?;
        assert!(
            by_words
                .hits
                .iter()
                .any(|hit| hit.path.ends_with("renewal-beta.txt")),
            "findable by words before semantic: {by_words:?}"
        );
        // Partial coverage is reported truthfully while the batch is parked.
        let status = control.status();
        let coverage = status
            .coverage
            .iter()
            .find(|coverage| coverage.active)
            .expect("one live generation");
        assert_eq!(coverage.files_partial, 1);
        assert_eq!(coverage.files_complete, 0);
        assert_eq!(coverage.passages_embedded, 0);
        gate.release();
        let summary = index.join().expect("index thread")?;
        assert!(summary.files >= 1, "{summary:?}");
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R16: the committed file row carries the signature, the content
// hash, the SimHash, the language, and the passages' token estimates.
#[test]
fn fast_commit_writes_signature_hash_simhash_and_language() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-integrity")?;
    let corpus = test_dir.join("corpus");
    let path = corpus.join("contrato.txt");
    write(
        &path,
        "O contrato de renovação não foi assinado pela empresa, mas o prazo para a resposta é de \
         trinta dias e o valor não muda.",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let stored_path = snapshot
        .file_paths_under_root(&snapshot.list_roots()?.first().expect("root").id)?
        .into_iter()
        .find(|stored| stored.ends_with("contrato.txt"))
        .expect("the committed path");
    let integrity = snapshot
        .file_integrity(&stored_path)?
        .expect("the committed file row");
    assert_eq!(integrity.content_hash.len(), 32, "a blake3 content hash");
    assert!(
        integrity.content_hash.iter().any(|byte| *byte != 0),
        "the content hash is not empty"
    );
    assert_ne!(integrity.simhash, 0, "a non-empty document has a SimHash");
    assert_eq!(
        integrity.language.as_deref(),
        Some("pt"),
        "the extractor or identifier recorded the language"
    );
    let root = snapshot.list_roots()?.first().expect("root").id.clone();
    let file = *snapshot
        .file_ids_under_path(&root, Path::new(&stored_path))?
        .first()
        .expect("the file row");
    let passages = snapshot.passages_for_file(file)?;
    assert!(!passages.is_empty());
    assert!(
        passages
            .iter()
            .all(|passage| passage.token_len.unwrap_or(0) > 0),
        "every passage carries its token estimate"
    );
    let signature = snapshot
        .document_signature(Path::new(&stored_path))?
        .expect("signature");
    assert_eq!(signature.size, std::fs::metadata(&path)?.len() as i64);
    store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R17: coverage requires every passage; partial batches are reported
// ---------------------------------------------------------------------------

fn long_document_corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    // ~200 KB of text: several windows under the governed token budget.
    write(&corpus.join("long.txt"), &long_document(800))?;
    Ok(corpus)
}

// SPEC-0007-R17: a file is semantically complete only when every passage of its
// chunking has a committed vector.
#[test]
fn semantic_coverage_requires_every_passage_committed() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-coverage")?;
    let corpus = long_document_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder).park_at(1, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let control = engine.index_control();
    std::thread::scope(|scope| {
        let worker = engine.clone();
        let corpus = corpus.clone();
        let index = scope.spawn(move || worker.index_path(&corpus));
        assert!(
            gate.wait_entered(Duration::from_secs(20)),
            "the second window reached inference"
        );
        let status = control.status();
        let coverage = status
            .coverage
            .iter()
            .find(|coverage| coverage.active)
            .expect("one live generation");
        assert!(
            coverage.passages_embedded < coverage.passages_total,
            "not every passage is embedded yet: {coverage:?}"
        );
        assert_eq!(
            coverage.files_complete, 0,
            "a partial file is never complete: {coverage:?}"
        );
        gate.release();
        index.join().expect("index thread")?;
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    let status = control.status();
    let coverage = status
        .coverage
        .iter()
        .find(|coverage| coverage.active)
        .expect("one live generation");
    assert_eq!(coverage.passages_embedded, coverage.passages_total);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R17: a partially committed batch counts as partial coverage, never
// as complete.
#[test]
fn partial_batch_reports_partial_coverage() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-partial")?;
    let corpus = long_document_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder).park_at(1, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let control = engine.index_control();
    std::thread::scope(|scope| {
        let worker = engine.clone();
        let corpus = corpus.clone();
        let index = scope.spawn(move || worker.index_path(&corpus));
        assert!(gate.wait_entered(Duration::from_secs(20)));
        let status = control.status();
        let coverage = status
            .coverage
            .iter()
            .find(|coverage| coverage.active)
            .expect("one live generation");
        assert_eq!(coverage.files_partial, 1, "{coverage:?}");
        assert_eq!(coverage.files_complete, 0, "{coverage:?}");
        assert!(coverage.passages_embedded > 0, "{coverage:?}");
        assert!(
            coverage.passages_embedded < coverage.passages_total,
            "{coverage:?}"
        );
        gate.release();
        index.join().expect("index thread")?;
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R18: search never waits for a semantic batch
// ---------------------------------------------------------------------------

// SPEC-0007-R18: a search issued while a semantic batch is being embedded
// returns without joining the batch.
#[test]
fn search_completes_while_semantic_batch_is_embedding() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-search-isolation")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("isolation.txt"),
        "The isolation document mentions renewal and thirty days of written notice.",
    )?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let engine = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::parked(recorder, gate.clone())),
    )?;
    std::thread::scope(|scope| {
        let worker = engine.clone();
        let corpus = corpus.clone();
        let index = scope.spawn(move || worker.index_path(&corpus));
        assert!(gate.wait_entered(Duration::from_secs(20)));

        let (sender, receiver) = mpsc::channel();
        let search_engine = engine.clone();
        scope.spawn(move || {
            let result = search_engine.search(&SearchRequest {
                query: "written notice".into(),
                limit: Some(5),
            });
            let _ = sender.send(result);
        });
        let outcome = receiver.recv_timeout(Duration::from_secs(10));
        gate.release();
        let outcome = outcome.expect("the search must finish while the batch is parked");
        let response = outcome?;
        assert!(!response.hits.is_empty(), "{response:?}");
        index.join().expect("index thread")?;
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R19: contiguous files per window, passage order, each passage once and unmodified
// ---------------------------------------------------------------------------

fn two_file_corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    write(&corpus.join("alpha.txt"), &long_document(5))?;
    // A distinct document, so the two files share no cache entry.
    let beta = long_document(5)
        .replace("Parágrafo", "Secção")
        .replace("renovação", "rescisão");
    write(&corpus.join("beta.txt"), &beta)?;
    Ok(corpus)
}

// SPEC-0007-R19 (v0.6): a window holds whole runs of files: the head file's
// cache-missing passages first, then companions', each file's passages
// contiguous and in passage order.
#[test]
fn window_keeps_each_file_contiguous_in_passage_order() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-window-one-file")?;
    let corpus = two_file_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&engine, 2)));
    engine.shutdown()?;

    let calls = recorder.calls.lock().unwrap().clone();
    assert!(
        (1..=2).contains(&calls.len()),
        "two small files need at most one window each: {calls:?}"
    );
    for call in &calls {
        assert_file_runs_in_passage_order(&test_dir, call);
    }
    Ok(())
}

// SPEC-0007-R19 (v0.6): a head file that does not fill the window is topped up
// with the next ready files' cache-missing passages, whose jobs then commit
// from the cache without a second embedder call.
#[test]
fn small_files_share_one_window() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-window-cross-file")?;
    let corpus = test_dir.join("corpus");
    for (name, from) in [("alpha.txt", 0), ("beta.txt", 10), ("gamma.txt", 20)] {
        let text = (from..from + 2).map(paragraph).collect::<String>();
        write(&corpus.join(name), &text)?;
    }
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder.clone()).park_at(0, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let root = engine.add_root(&corpus)?;
    let control = engine.index_control();
    // The first file's window parks in inference while the fast lane commits
    // the other two, so they are ready companions for the next window.
    submit(&engine, &root.id, "alpha.txt", ChangeKind::Created);
    assert!(gate.wait_entered(Duration::from_secs(20)));
    submit(&engine, &root.id, "beta.txt", ChangeKind::Created);
    submit(&engine, &root.id, "gamma.txt", ChangeKind::Created);
    assert!(wait_until(|| {
        let status = control.status();
        status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
            && status
                .coverage
                .iter()
                .any(|coverage| coverage.files_total >= 3)
    }));
    gate.release();
    assert!(wait_until(|| coverage_complete(&engine, 3)));
    engine.shutdown()?;

    let calls = recorder.calls.lock().unwrap().clone();
    assert_eq!(
        calls.len(),
        2,
        "the second window carries both files: {calls:?}"
    );
    let files: std::collections::BTreeSet<String> = calls[1]
        .iter()
        .map(|text| passage_location(&test_dir, text).0)
        .collect();
    assert_eq!(files.len(), 2, "a window may mix files: {calls:?}");
    for call in &calls {
        assert_file_runs_in_passage_order(&test_dir, call);
    }
    Ok(())
}

// SPEC-0007-R19: whole companion files bundled into one semantic window commit
// in the same store transaction as the head job and each emits JobFinished.
#[test]
fn companions_commit_in_single_transaction_and_emit_job_finished() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-companion-batch-commit")?;
    let corpus = test_dir.join("corpus");
    for (name, from) in [
        ("alpha.txt", 0),
        ("beta.txt", 10),
        ("gamma.txt", 20),
        ("delta.txt", 30),
    ] {
        let text = (from..from + 2).map(paragraph).collect::<String>();
        write(&corpus.join(name), &text)?;
    }
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder.clone()).park_at(0, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let root = engine.add_root(&corpus)?;
    let control = engine.index_control();
    let events = control.subscribe();

    submit(&engine, &root.id, "alpha.txt", ChangeKind::Created);
    assert!(gate.wait_entered(Duration::from_secs(20)));
    for name in ["beta.txt", "gamma.txt", "delta.txt"] {
        submit(&engine, &root.id, name, ChangeKind::Created);
    }
    assert!(wait_until(|| {
        let status = control.status();
        status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
            && status
                .coverage
                .iter()
                .any(|coverage| coverage.files_total >= 4)
    }));
    let before = engine.store_commit_seq_for_test();
    gate.release();
    assert!(wait_until(|| coverage_complete(&engine, 4)));
    assert!(wait_until(|| {
        let status = control.status();
        status.lanes[1].pending == 0 && status.lanes[1].in_flight == 0
    }));
    assert_eq!(
        engine.store_commit_seq_for_test().0,
        before.0 + 2,
        "one original job commit and one shared commit for three whole files"
    );
    engine.shutdown()?;

    let calls = recorder.calls.lock().unwrap().clone();
    assert_eq!(
        calls.len(),
        2,
        "beta, gamma, and delta share one semantic window: {calls:?}"
    );
    let mut semantic_done = 0usize;
    while let Ok(event) = events.try_recv() {
        if matches!(
            event,
            seeky_core::IndexerEvent::JobFinished {
                lane: seeky_core::Lane::Semantic,
                ..
            }
        ) {
            semantic_done += 1;
        }
    }
    assert_eq!(
        semantic_done, 4,
        "head and every bundled companion must emit JobFinished after commit"
    );
    Ok(())
}

/// Each file appears as one contiguous run, its passages in passage order.
fn assert_file_runs_in_passage_order(test_dir: &TestDir, call: &[String]) {
    assert!(!call.is_empty());
    let located: Vec<(String, i64)> = call
        .iter()
        .map(|text| passage_location(test_dir, text))
        .collect();
    let mut finished = std::collections::HashSet::new();
    for (index, (file, ordinal)) in located.iter().enumerate() {
        if index > 0 && located[index - 1].0 != *file {
            assert!(
                finished.insert(located[index - 1].0.clone()),
                "a file's passages stay contiguous: {located:?}"
            );
            assert!(
                !finished.contains(file),
                "a file's passages stay contiguous"
            );
        }
        if index > 0 && located[index - 1].0 == *file {
            assert!(
                located[index - 1].1 < *ordinal,
                "passages stay in passage order"
            );
        }
    }
}

/// The file name and ordinal that own one exact embedding input.
fn passage_location(test_dir: &TestDir, input: &str) -> (String, i64) {
    let store = open_store(test_dir).expect("store");
    let snapshot = store.read().unwrap();
    let root = snapshot.list_roots().unwrap().first().unwrap().id.clone();
    let mut location = None;
    for path in snapshot.file_paths_under_root(&root).unwrap() {
        let file = *snapshot
            .file_ids_under_path(&root, Path::new(path.as_str()))
            .unwrap()
            .first()
            .unwrap();
        for (ordinal, passage) in snapshot.passages_for_file(file).unwrap().iter().enumerate() {
            let candidate = seeky_engine::indexing::embedding_input(
                passage.heading_path.as_deref(),
                &passage.text,
            );
            if candidate == input {
                location = Some((path.clone(), ordinal as i64));
            }
        }
    }
    drop(snapshot);
    store.shutdown().unwrap();
    location.expect("the input belongs to a stored passage")
}
// SPEC-0007-R19: every cache-missing passage is handed to the embedder exactly
// once and unmodified.
#[test]
fn window_passes_each_passage_once_and_unmodified() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-window-once")?;
    let corpus = two_file_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&engine, 2)));
    engine.shutdown()?;

    let expected = {
        let store = open_store(&test_dir)?;
        let root = store
            .read()?
            .list_roots()?
            .first()
            .expect("root")
            .id
            .clone();
        let inputs = all_inputs(&store, &root, &corpus);
        store.shutdown()?;
        inputs
    };
    let calls = recorder.calls.lock().unwrap().clone();
    let passed: Vec<String> = calls.iter().flatten().cloned().collect();
    let unique: HashSet<String> = passed.iter().cloned().collect();
    assert_eq!(passed.len(), unique.len(), "no passage is embedded twice");
    assert_eq!(
        unique,
        expected.keys().cloned().collect::<HashSet<_>>(),
        "the model saw exactly the stored embedding inputs, unmodified"
    );
    Ok(())
}

// SPEC-0007-R19: the pipeline writes exactly the vectors the embedder returned.
#[test]
fn window_writes_exactly_the_returned_vectors() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-window-vectors")?;
    let corpus = two_file_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&engine, 2)));
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.first().expect("root").id.clone();
    let inputs = all_inputs(&store, &root, &corpus);
    let space = snapshot
        .text()
        .and_then(|text| text.space_key.clone())
        .expect("the semantic generation");
    let requests: Vec<EmbedRequest> = inputs
        .keys()
        .map(|input| EmbedRequest {
            unit: UnitRef::Passage(seeky_core::PassageId(0)),
            input: input.clone(),
        })
        .collect();
    let lookups = snapshot.lookup_embeddings(&space, &requests)?;
    assert_eq!(lookups.len(), inputs.len());
    for (lookup, input) in lookups.iter().zip(inputs.keys()) {
        match lookup {
            seeky_store::CacheLookup::Hit(values) => {
                let expected = vector_for(input);
                assert_eq!(values.len(), expected.len());
                // The cache stores f16le (ADR-0066), so a value keeps at most
                // one half-precision step of error.
                for (actual, expected) in values.iter().zip(&expected) {
                    assert!(
                        (actual - expected).abs() <= expected.abs().max(1.0) * 0.001,
                        "cached {actual} vs returned {expected}"
                    );
                }
            }
            seeky_store::CacheLookup::Miss => {
                panic!("every passage is cached after a complete run")
            }
        }
    }
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R20: bounded in-flight work
// ---------------------------------------------------------------------------

// SPEC-0007-R20: a flood of changes never puts more than one job per lane in
// flight; the rest wait in the bounded queues.
#[test]
fn flood_of_changes_bounds_in_flight_units() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-flood")?;
    let corpus = test_dir.join("corpus");
    write_documents(&corpus, 200)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let engine = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::parked(recorder, gate.clone())),
    )?;
    let root = engine.add_root(&corpus)?;
    for index in 0..200 {
        submit(
            &engine,
            &root.id,
            &format!("document-{index:02}.txt"),
            ChangeKind::Created,
        );
    }
    // While the semantic lane is parked, the fast lane keeps committing; at
    // most one job per lane is in flight at any observation.
    let bounded = wait_until(|| {
        let status = engine.index_control().status();
        assert!(
            status.lanes[0].in_flight <= 1 && status.lanes[1].in_flight <= 1,
            "bounded in-flight work: {status:?}"
        );
        status.lanes[0].pending == 0
    });
    assert!(bounded, "the fast lane drains while semantic is parked");
    gate.release();
    assert!(wait_until(|| {
        let status = engine.index_control().status();
        status.lanes.iter().all(|lane| lane.pending == 0)
    }));
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R6/R18: a queued batch yields to an interactive query
// ---------------------------------------------------------------------------

// SPEC-0007-R6: a queued semantic batch does not start while an interactive
// query is in flight; it starts when the query finishes.
#[test]
fn queued_batch_yields_to_interactive_query() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-preempt")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("first.txt"),
        "The first document mentions renewal, notice, and the annual contract terms.",
    )?;
    write(
        &corpus.join("second.txt"),
        "The second document mentions renewal, notice, and the annual contract terms.",
    )?;
    let recorder = Arc::new(Recorder::default());
    let first_gate = Gate::new();
    let query_gate = Gate::new();
    // The first semantic call parks; the second file's batch is queued behind it.
    let embedder = FakeEmbedder::new(recorder.clone())
        .with_query_gate(query_gate.clone())
        .park_at(0, first_gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let root = engine.add_root(&corpus)?;
    let control = engine.index_control();

    std::thread::scope(|scope| {
        // 1. First file: its semantic batch parks inside inference.
        submit(&engine, &root.id, "first.txt", ChangeKind::Created);
        assert!(first_gate.wait_entered(Duration::from_secs(20)));
        // 2. Second file: its fast commit lands while the first batch parks.
        submit(&engine, &root.id, "second.txt", ChangeKind::Created);
        assert!(wait_until(|| {
            control
                .status()
                .coverage
                .iter()
                .any(|coverage| coverage.files_total >= 2)
        }));
        // 3. An interactive query is now served (and parks in inference).
        let (query_done, query_result) = mpsc::channel();
        let search_engine = engine.clone();
        scope.spawn(move || {
            let _ = query_done.send(search_engine.search(&SearchRequest {
                query: "renewal".into(),
                limit: Some(5),
            }));
        });
        assert!(query_gate.wait_entered(Duration::from_secs(20)));
        // 4. The first batch finishes; the second is claimed but must not start
        //    a window while the query is in flight.
        first_gate.release();
        assert!(
            wait_until(|| {
                let status = control.status();
                status.lanes[1].pending == 1 && status.lanes[1].in_flight == 1
            }),
            "the second batch is queued behind the query: {:?}",
            control.status()
        );
        for _ in 0..2_000 {
            assert_eq!(
                recorder.calls.lock().unwrap().len(),
                1,
                "a queued batch does not start while a query runs"
            );
            std::thread::yield_now();
        }
        // 5. The query finishes and the queued batch runs.
        query_gate.release();
        assert!(query_result.recv_timeout(Duration::from_secs(20)).is_ok());
        assert!(
            wait_until(|| recorder.calls.lock().unwrap().len() >= 2),
            "the queued batch starts after the query: {:?}",
            control.status()
        );
        Ok::<(), Box<dyn std::error::Error>>(())
    })?;
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R21: active generation first, a building generation behind it
// ---------------------------------------------------------------------------

/// Build the recipe the engine uses for the fake space.
fn generation_recipe(space: seeky_core::SpaceRecipe) -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: Some(space),
        chunking_key: Some(TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: Modality::Text,
            backend: defaults.vector,
            encoding: "int8".to_string(),
            metric: seeky_core::Metric::Dot,
        }],
    }
}

fn building_generation_recipe(embedder: &FakeEmbedder) -> GenerationRecipe {
    generation_recipe(
        embedder
            .descriptor()
            .space_recipe(TEXT_INPUT_RECIPE_VERSION)
            .expect("the fake descriptor has a space"),
    )
}

/// Seed the durable state without running any lane: two committed fast files,
/// one active and one building generation of the fake space, and one semantic
/// job per generation. Nothing is cached, so the ordering is observable.
fn seed_two_generations(
    test_dir: &TestDir,
    corpus: &Path,
    embedder: &FakeEmbedder,
) -> Result<(i64, i64), Box<dyn std::error::Error>> {
    let store = open_store(test_dir)?;
    let root = add_root_unwatched(&store, corpus)?;
    for name in ["alpha.txt", "beta.txt"] {
        let path = corpus.join(name);
        let content = std::fs::read_to_string(&path)?;
        let (size, modified, modified_ns) = on_disk_signature(&path)?;
        let passages: Vec<seeky_store::PassageRecord> = seeky_extract::chunk_text(&content)
            .into_iter()
            .enumerate()
            .map(|(ordinal, (text, start, end))| seeky_store::PassageRecord {
                ordinal: ordinal as i64,
                token_len: Some(seeky_extract::estimate_tokens(&text)),
                text,
                page: None,
                start: start as i64,
                end: end as i64,
                locator: None,
                heading_path: None,
            })
            .collect();
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: seeky_store::FileRecord {
                    root_id: root.clone(),
                    path,
                    title: name.trim_end_matches(".txt").to_string(),
                    ext: "txt".into(),
                    size,
                    modified,
                    modified_ns,
                    file_key: None,
                    language: Some("pt".into()),
                    doc_context: None,
                    lossy_replacements: 0,
                    extract_recipe: None,
                    content,
                },
                passages,
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    // One active and one building generation of the same space.
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(building_generation_recipe(
            embedder,
        )))?
        .wait()?;
    let active = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == seeky_core::ChannelId::text())
        .and_then(|status| status.building)
        .expect("a first generation")
        .0;
    store
        .writer()
        .submit(WriteCommand::Promote(seeky_core::GenerationId(active)))?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(building_generation_recipe(
            embedder,
        )))?
        .wait()?;
    let building = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == seeky_core::ChannelId::text())
        .and_then(|status| status.building)
        .expect("a building generation")
        .0;
    // The active job is older and has the worse band; the building job is newer
    // and band 0. Only the generation ordering rule can put the active first.
    let now = seeky_engine::indexing::now_ms();
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![
            seeky_core::NewJob {
                root_id: root.clone(),
                rel_path: RelPath("alpha.txt".into()),
                lane: Lane::Semantic,
                trigger: seeky_core::JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation: seeky_core::GenerationId(active),
                enqueued_at_ms: now,
            },
            seeky_core::NewJob {
                root_id: root,
                rel_path: RelPath("beta.txt".into()),
                lane: Lane::Semantic,
                trigger: seeky_core::JobTrigger::Watcher,
                priority: seeky_core::BAND_USER_OPEN,
                generation: seeky_core::GenerationId(building),
                enqueued_at_ms: now + 1,
            },
        ]))?
        .wait()?;
    store.shutdown()?;
    Ok((active, building))
}
// SPEC-0007-R21: the active generation's backlog is served before a building
// generation's, whatever the bands say.
#[test]
fn active_generation_backlog_outranks_building_generation() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-generation-order")?;
    let corpus = two_file_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let probe = FakeEmbedder::new(recorder.clone());
    let (active, building) = seed_two_generations(&test_dir, &corpus, &probe)?;

    let engine = store_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    // Settle the startup walk before observing the claim order: watching is off
    // and the signatures match, so it enqueues nothing, but waiting removes the
    // one nondeterministic actor.
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    let settled = wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[1].pending == 0
    });
    assert!(
        settled,
        "the semantic lane drains: {:?}",
        engine.index_control().status()
    );
    let calls = recorder.calls.lock().unwrap().clone();
    assert!(calls.len() >= 2, "{} calls", calls.len());
    let first = &calls[0];
    assert!(
        first.iter().all(|text| text.contains("Parágrafo")),
        "the active generation's file goes first (seeded active={active} \
         building={building}, {} calls)",
        calls.len()
    );
    // Both jobs settled, and the building job survived the active completion.
    // The completed build is then promoted and the superseded generation is
    // collected (SPEC-0006-R35, R37), so wait for the lifecycle, not just for
    // an empty queue: coverage must name the former building generation as the
    // active one. The ordering assertion above is what this test is about.
    let promoted = wait_until(|| {
        engine
            .index_control()
            .status()
            .coverage
            .iter()
            .any(|coverage| coverage.generation.0 == building && coverage.active)
    });
    assert!(
        promoted,
        "the completed build serves: {:?}",
        engine.index_control().status()
    );
    assert_eq!(engine.index_control().status().lanes[1].failed, 0);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R21: finishing the active job leaves the building generation's job
// alive and it completes behind it.
#[test]
fn building_generation_job_survives_active_job_completion() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-generation-survives")?;
    let corpus = two_file_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let probe = FakeEmbedder::new(recorder.clone());
    let (active, building) = seed_two_generations(&test_dir, &corpus, &probe)?;
    let engine = store_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    assert!(wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[1].pending == 0
    }));
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.first().expect("root").id.clone();
    let active_row = snapshot
        .job_row(
            &root,
            "alpha.txt",
            Lane::Semantic,
            seeky_core::GenerationId(active),
        )?
        .expect("the active row");
    let building_row = snapshot
        .job_row(
            &root,
            "beta.txt",
            Lane::Semantic,
            seeky_core::GenerationId(building),
        )?
        .expect("the building row");
    assert_eq!(active_row.state, JobState::Done, "{active_row:?}");
    assert_eq!(
        building_row.state,
        JobState::Done,
        "the building job completes after the active one: {building_row:?}"
    );
    let space = snapshot
        .generation_space(seeky_core::GenerationId(building))?
        .expect("the building generation");
    assert!(
        space.live && space.space_key.is_some(),
        "the building generation keeps its space: {space:?}"
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R12/R22: cancel between windows, resume without rework
// ---------------------------------------------------------------------------

// SPEC-0007-R12/R22: cancelling stops the semantic lane at the next window and
// the resumed run embeds only the passages the cache does not hold.
#[test]
fn cancel_stops_semantic_between_windows_and_resumes_without_rework() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-cancel")?;
    let corpus = long_document_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder.clone()).park_at(1, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let control = engine.index_control();

    let cancelled = std::thread::scope(|scope| {
        let worker = engine.clone();
        let corpus = corpus.clone();
        let index = scope.spawn(move || worker.index_path(&corpus));
        assert!(gate.wait_entered(Duration::from_secs(20)));
        control.cancel(&ReindexScope::All);
        gate.release();
        index.join().expect("index thread")
    })?;
    assert!(cancelled.cancelled, "{cancelled:?}");
    let partial = control.status();
    let coverage = partial
        .coverage
        .iter()
        .find(|coverage| coverage.active)
        .expect("one live generation");
    assert!(
        coverage.passages_embedded < coverage.passages_total,
        "the cancelled run stops before the last window: {coverage:?}"
    );
    assert_eq!(partial.lanes[0].failed, 0, "nothing fails on cancel");
    assert_eq!(partial.lanes[1].failed, 0, "nothing fails on cancel");

    // Resume: the pending job replays, cache hits skip every committed window.
    engine.index_path(&corpus)?;
    let done = wait_until(|| coverage_complete(&engine, 1));
    assert!(done, "resumed status={:?}", control.status());
    let calls = recorder.calls.lock().unwrap().clone();
    let passed: Vec<String> = calls.iter().flatten().cloned().collect();
    let unique: HashSet<String> = passed.iter().cloned().collect();
    assert_eq!(
        passed.len(),
        unique.len(),
        "no passage is embedded twice across the cancel and the resume"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R12: the job that a cancel stopped goes on in the next session, and
// nobody asks for the folder again. The vectors from before stay.
#[test]
fn cancelled_lane_resumes_without_rework() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-cancel-restart")?;
    let corpus = long_document_corpus(&test_dir)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(recorder.clone()).park_at(1, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let cancelled = std::thread::scope(|scope| {
        let index = scope.spawn(|| engine.index_path(&corpus));
        assert!(gate.wait_entered(Duration::from_secs(60)));
        engine.cancel_indexing();
        gate.release();
        index.join().expect("index thread")
    })?;
    assert!(cancelled.cancelled);
    let lane = || engine.index_control().status().lanes[1];
    assert!(wait_until(|| lane().in_flight == 0));
    assert_eq!((lane().pending, lane().failed), (1, 0));
    engine.shutdown()?;
    let before = recorder.passages.load(Ordering::SeqCst);

    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    engine.shutdown()?;
    let calls = recorder.calls.lock().unwrap();
    let passages: Vec<&String> = calls.iter().flatten().collect();
    let once: HashSet<&&String> = passages.iter().collect();
    assert!(before > 0 && passages.len() > before, "both sessions work");
    assert_eq!(passages.len(), once.len(), "no passage is embedded twice");
    Ok(())
}

// ---------------------------------------------------------------------------
// R22/R24: a cache hit still materializes the vector for a new passage id
// ---------------------------------------------------------------------------

// SPEC-0007-R17/R22/R24: when a file is re-committed with the same text, the
// chunks keep their cache entries but get new passage ids; the semantic lane
// must write the cached vectors again, or those passages are never searchable.
#[test]
fn cache_hit_rewrites_the_vector_for_a_new_passage_id() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-cache-new-id")?;
    let corpus = test_dir.join("corpus");
    let path = corpus.join("renewal.txt");
    write(
        &path,
        "The renewal of the annual contract requires thirty days of written notice. \
         The budget must be approved before the notice period begins.",
    )?;
    let first = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::new(Arc::new(Recorder::default()))),
    )?;
    first.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&first, 1)));
    first.shutdown()?;

    // Re-commit the identical text under a new signature: the file row is
    // replaced, so every passage gets a fresh id while its preimage stays the
    // same. The cache must not leave the new ids without vectors.
    let recorder = Arc::new(Recorder::default());
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    let modified = std::fs::metadata(&path)?.modified()?;
    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    file.set_times(std::fs::FileTimes::new().set_modified(modified + Duration::from_secs(2)))?;
    engine.index_path(&corpus)?;
    assert!(
        wait_until(|| coverage_complete(&engine, 1)),
        "the re-committed file is fully covered: {:?}",
        engine.index_control().status()
    );
    assert_eq!(
        recorder.passages.load(Ordering::SeqCst),
        0,
        "a cache hit performs no inference"
    );
    let status = engine.index_control().status();
    assert!(
        status.cache.hits > 0,
        "the cache served the passages: {status:?}"
    );
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R37: kill boundaries
// ---------------------------------------------------------------------------

fn corpus_for_crash(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("crash.txt"),
        "The crash document mentions renewal, notice, and the annual contract terms.",
    )?;
    Ok(corpus)
}

fn seed_root_and_job(
    test_dir: &TestDir,
    corpus: &Path,
    lane: Lane,
) -> Result<String, Box<dyn std::error::Error>> {
    let store = open_store(test_dir)?;
    let root = add_root_unwatched(&store, corpus)?;
    let generation = if lane == Lane::Fast {
        seeky_core::GenerationId(0)
    } else {
        store
            .read()?
            .text()
            .map(|text| text.generation)
            .unwrap_or(seeky_core::GenerationId(0))
    };
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root.clone(),
            rel_path: RelPath("crash.txt".into()),
            lane,
            trigger: seeky_core::JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        }]))?
        .wait()?;
    store.shutdown()?;
    Ok(root)
}

// SPEC-0007-R37: a kill during the fast-lane commit leaves the job pending and
// the replay commits the file exactly once.
#[test]
fn kill_during_fast_commit_replays_job() -> common::TestResult {
    if let Ok(dir) = std::env::var("SEEKY_TWO_SPEED_DIR") {
        // Child: replay the pending fast job and abort inside the commit.
        let engine = Engine::open_lexical_for_test(
            EngineConfig {
                data_dir: PathBuf::from(dir),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
        )?;
        let _ = wait_until(|| {
            engine
                .index_control()
                .status()
                .coverage
                .iter()
                .any(|coverage| coverage.files_total == 1)
        });
        let _ = engine.shutdown();
        std::process::exit(0);
    }
    let test_dir = TestDir::new("two-speed-crash-fast")?;
    let corpus = corpus_for_crash(&test_dir)?;
    seed_root_and_job(&test_dir, &corpus, Lane::Fast)?;

    let output = std::process::Command::new(std::env::current_exe()?)
        .arg("--exact")
        .arg("kill_during_fast_commit_replays_job")
        .arg("--nocapture")
        .env("SEEKY_TWO_SPEED_DIR", data_dir(&test_dir))
        .env("SEEKY_TWO_SPEED_ABORT", "fast-commit")
        .env("RUST_BACKTRACE", "1")
        .output()?;
    assert!(
        !output.status.success(),
        "the child aborts before the fast commit: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    // The startup reconcile may enqueue (and re-arm) this path from the state
    // its walk read before the replay committed; wait for it, then for the
    // lanes, so the row state observed below is the settled one.
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    assert!(wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
            && status
                .coverage
                .iter()
                .any(|coverage| coverage.files_total == 1)
    }));
    let response = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
    })?;
    assert!(!response.hits.is_empty(), "the replayed commit indexes it");
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.first().expect("root").id.clone();
    let paths = snapshot.file_paths_under_root(&root)?;
    assert_eq!(paths.len(), 1, "exactly one file row");
    let counts = snapshot.job_counts()?;
    assert_eq!(counts[0].pending, 0, "{counts:?}");
    assert_eq!(counts[0].done, 1, "one fast job, replayed once: {counts:?}");
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R37: a kill after a partial semantic commit keeps its vectors and
// the replay embeds only the passages the cache does not hold.
#[test]
fn kill_during_semantic_batch_keeps_vectors_and_replays() -> common::TestResult {
    if let Ok(dir) = std::env::var("SEEKY_TWO_SPEED_DIR") {
        // Child: fill the pending semantic job and abort after the first
        // committed window (the fail point lives in `commit_vectors`).
        let recorder = Arc::new(Recorder::default());
        let engine = Engine::open_with_embedder_for_test(
            EngineConfig {
                data_dir: PathBuf::from(dir),
                resource_dir: None,
            },
            Arc::new(NoopEvents),
            Arc::new(FakeEmbedder::new(recorder)),
        )?;
        let _ = wait_until(|| {
            engine
                .index_control()
                .status()
                .coverage
                .iter()
                .any(|coverage| coverage.passages_embedded > 0)
        });
        let _ = engine.shutdown();
        std::process::exit(0);
    }

    let test_dir = TestDir::new("two-speed-crash-semantic")?;
    let corpus = test_dir.join("corpus");
    let content = long_document(800);
    write(&corpus.join("long.txt"), &content)?;
    let path = corpus.join("long.txt");
    // Seed the durable state directly: one committed fast file, one active
    // semantic generation, and its pending job. No lane runs in the parent.
    let store = open_store(&test_dir)?;
    let root = add_root_unwatched(&store, &corpus)?;
    let passages: Vec<seeky_store::PassageRecord> = seeky_extract::chunk_text(&content)
        .into_iter()
        .enumerate()
        .map(|(ordinal, (text, start, end))| seeky_store::PassageRecord {
            ordinal: ordinal as i64,
            token_len: Some(seeky_extract::estimate_tokens(&text)),
            text,
            page: None,
            start: start as i64,
            end: end as i64,
            locator: None,
            heading_path: None,
        })
        .collect();
    let total = passages.len() as u64;
    assert!(total > 0);
    let (size, modified, modified_ns) = on_disk_signature(&path)?;
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: seeky_store::FileRecord {
                root_id: root.clone(),
                path: path.clone(),
                title: "long".into(),
                ext: "txt".into(),
                size,
                modified,
                modified_ns,
                file_key: None,
                language: Some("pt".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: content.clone(),
            },
            passages,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    let probe = FakeEmbedder::new(Arc::new(Recorder::default()));
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(building_generation_recipe(
            &probe,
        )))?
        .wait()?;
    let generation = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == seeky_core::ChannelId::text())
        .and_then(|status| status.building)
        .expect("a semantic generation");
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root,
            rel_path: RelPath("long.txt".into()),
            lane: Lane::Semantic,
            trigger: seeky_core::JobTrigger::Reconcile,
            priority: seeky_core::BAND_RECONCILE,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        }]))?
        .wait()?;
    store.shutdown()?;

    let output = std::process::Command::new(std::env::current_exe()?)
        .arg("--exact")
        .arg("kill_during_semantic_batch_keeps_vectors_and_replays")
        .arg("--nocapture")
        .env("SEEKY_TWO_SPEED_DIR", data_dir(&test_dir))
        .env("SEEKY_TWO_SPEED_ABORT", "semantic-window")
        .env("RUST_BACKTRACE", "1")
        .output()?;
    assert!(
        !output.status.success(),
        "the child aborts after the first committed window: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // The committed window survived; the replay fills only the rest.
    let recorder = Arc::new(Recorder::default());
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())))?;
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    assert!(
        wait_until(|| coverage_complete(&engine, 1)),
        "the replay completes the file: {:?}",
        engine.index_control().status()
    );
    let coverage = engine.index_control().status().coverage[0].clone();
    assert_eq!(coverage.passages_embedded, coverage.passages_total);
    assert_eq!(coverage.passages_total, total);
    let replayed = recorder.passages.load(Ordering::SeqCst);
    assert!(
        replayed > 0 && replayed < usize::try_from(total).unwrap(),
        "the replay embeds only the cache-missing passages: replayed={replayed} total={total}"
    );
    assert!(
        engine.index_control().status().cache.hits > 0,
        "the committed window came from the cache"
    );
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R3: full speed lifts the bounds the pipeline actually uses
// ---------------------------------------------------------------------------

// SPEC-0007-R3: a user request for full speed raises the indexing thread and
// batch bounds the pipeline hands to the fake embedder, so the same file
// continues in fewer, larger windows instead of finishing under the default
// cap. The first window is computed before the mode change and is parked, which
// makes the before/after bound observable without sleeps.
#[test]
fn full_speed_raises_thread_priority_and_batch_bounds() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-r3")?;
    let corpus = test_dir.join("corpus");
    write(&corpus.join("long-a.txt"), &long_document(1600))?;
    write(
        &corpus.join("long-b.txt"),
        &format!("Second document. {}", long_document(1601)),
    )?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let engine = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::new(recorder.clone()).park_at(0, gate.clone())),
    )?;
    let default_hint = engine.index_control().mode().hint();

    let full_hint = std::thread::scope(
        |scope| -> Result<GovernorHint, Box<dyn std::error::Error>> {
            let worker = engine.clone();
            let corpus = corpus.clone();
            let index = scope.spawn(move || worker.index_path(&corpus));
            assert!(
                gate.wait_entered(Duration::from_secs(20)),
                "the default-mode window reached the fake embedder"
            );
            let status = engine
                .index_control()
                .set_mode(GovernorMode::FullSpeed)
                .expect("full speed");
            assert_eq!(status.mode, GovernorMode::FullSpeed);
            gate.release();
            let summary = index.join().expect("index thread")?;
            assert!(summary.files >= 2, "{summary:?}");
            Ok(status.hint())
        },
    )?;
    assert!(wait_until(|| coverage_complete(&engine, 2)));

    let calls = recorder.calls.lock().unwrap().clone();
    let first = calls.first().map(Vec::len).unwrap_or(0);
    let full_batch = calls.iter().skip(1).map(Vec::len).max().unwrap_or(0);
    assert!(
        first <= GovernorHint::default().indexing_max_batch_size,
        "the first window respects the default bound: {first}"
    );
    assert!(
        full_batch > first,
        "full speed allows a larger window: first={first} full={full_batch}"
    );
    assert!(
        full_batch <= full_hint.indexing_max_batch_size,
        "the window stays inside the lifted bound: {full_batch}"
    );
    assert!(
        full_hint.indexing_threads > default_hint.indexing_threads,
        "full speed raises the indexing thread bound"
    );
    assert!(
        full_hint.indexing_max_batch_tokens > default_hint.indexing_max_batch_tokens,
        "full speed raises the token bound"
    );
    assert!(full_hint.allow_discrete_gpu);
    assert!(!default_hint.allow_discrete_gpu);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R10: replaying a committed job writes and embeds nothing
// ---------------------------------------------------------------------------

// SPEC-0007-R10: a replay whose data commit already happened finds the
// committed signature and the warm cache: no second lexical write, no second
// embedding, and no inference call at all.
#[test]
fn replaying_a_completed_job_writes_nothing_and_embeds_nothing() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-replay")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("renewal.txt"),
        "The renewal of the annual contract requires thirty days of written notice.",
    )?;
    let first_recorder = Arc::new(Recorder::default());
    let first = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::new(first_recorder.clone())),
    )?;
    first.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&first, 1)));
    assert!(first_recorder.passages.load(Ordering::SeqCst) > 0);
    first.shutdown()?;

    let (root, fast_ids, passage_ids, generation) = {
        let store = open_store(&test_dir)?;
        let snapshot = store.read()?;
        let root = snapshot.list_roots()?.first().expect("root").id.clone();
        let stored_path = snapshot
            .file_paths_under_root(&root)?
            .into_iter()
            .find(|path| path.ends_with("renewal.txt"))
            .expect("the committed path");
        let file = *snapshot
            .file_ids_under_path(&root, Path::new(&stored_path))?
            .first()
            .expect("the committed file");
        let passages = snapshot.passages_for_file(file)?;
        let generation = snapshot
            .text()
            .expect("an active text generation")
            .generation;
        let ids = passages
            .iter()
            .map(|passage| passage.id)
            .collect::<Vec<_>>();
        drop(snapshot);
        // Re-arm both terminal rows exactly as a replay does.
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![
                seeky_core::NewJob {
                    root_id: root.clone(),
                    rel_path: RelPath("renewal.txt".into()),
                    lane: Lane::Fast,
                    trigger: seeky_core::JobTrigger::Reconcile,
                    priority: seeky_core::BAND_RECONCILE,
                    generation: seeky_core::GenerationId(0),
                    enqueued_at_ms: seeky_engine::indexing::now_ms(),
                },
                seeky_core::NewJob {
                    root_id: root.clone(),
                    rel_path: RelPath("renewal.txt".into()),
                    lane: Lane::Semantic,
                    trigger: seeky_core::JobTrigger::Reconcile,
                    priority: seeky_core::BAND_RECONCILE,
                    generation,
                    enqueued_at_ms: seeky_engine::indexing::now_ms(),
                },
            ]))?
            .wait()?;
        store.shutdown()?;
        (root, file, ids, generation)
    };

    let replay_recorder = Arc::new(Recorder::default());
    let replay = fake_engine(
        &test_dir,
        Arc::new(FakeEmbedder::new(replay_recorder.clone())),
    )?;
    let settled = wait_until(|| {
        let status = replay.index_control().status();
        status.lanes[0].pending == 0
            && status.lanes[0].in_flight == 0
            && status.lanes[1].pending == 0
            && status.lanes[1].in_flight == 0
            && coverage_complete(&replay, 1)
    });
    assert!(
        settled,
        "the replay settles: {:?}",
        replay.index_control().status()
    );
    assert_eq!(
        replay_recorder.passages.load(Ordering::SeqCst),
        0,
        "a cached passage is never embedded twice"
    );
    assert!(
        replay_recorder.calls.lock().unwrap().is_empty(),
        "no inference call is made at all"
    );
    assert!(
        replay.index_control().status().cache.hits > 0,
        "the replay is served by the cache"
    );
    replay.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let stored_path = snapshot
        .file_paths_under_root(&root)?
        .into_iter()
        .find(|path| path.ends_with("renewal.txt"))
        .expect("the committed path");
    let file = *snapshot
        .file_ids_under_path(&root, Path::new(&stored_path))?
        .first()
        .expect("the file row");
    assert_eq!(file, fast_ids, "the file row is not rewritten");
    let after = snapshot
        .passages_for_file(file)?
        .iter()
        .map(|passage| passage.id)
        .collect::<Vec<_>>();
    assert_eq!(
        after, passage_ids,
        "the replay writes no second lexical passages"
    );
    let active = snapshot.text().expect("the generation");
    assert_eq!(active.generation, generation);
    store.shutdown()?;
    Ok(())
}

// SPEC-0007-R9: the two rows of an indexed file wait again, in place, only when
// the file is no longer the one that was indexed.
#[test]
fn done_job_rearms_on_a_signature_change() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-rearm")?;
    let corpus = test_dir.join("corpus");
    let path = corpus.join("renewal.txt");
    write(&path, "The renewal of the annual contract requires notice.")?;
    let root = {
        let store = open_store(&test_dir)?;
        let root = add_root_unwatched(&store, &corpus)?;
        store.shutdown()?;
        root
    };
    let recorder = Arc::new(Recorder::default());
    let open = || fake_engine(&test_dir, Arc::new(FakeEmbedder::new(recorder.clone())));
    let rows = || -> Result<[seeky_core::IndexJob; 2], Box<dyn std::error::Error>> {
        let store = open_store(&test_dir)?;
        let snapshot = store.read()?;
        let generation = snapshot.text().ok_or("a text generation")?.generation;
        let row = |lane, generation| snapshot.job_row(&root, "renewal.txt", lane, generation);
        let fast = row(Lane::Fast, seeky_core::GenerationId(0))?.ok_or("a fast row")?;
        let semantic = row(Lane::Semantic, generation)?.ok_or("a semantic row")?;
        drop(snapshot);
        store.shutdown()?;
        Ok([fast, semantic])
    };
    let report = |engine: &Engine| {
        submit(engine, &root, "renewal.txt", ChangeKind::Modified);
        assert!(engine.wait_for_changes_for_test(Duration::from_secs(60)));
    };

    let engine = open()?;
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    engine.shutdown()?;
    let indexed = rows()?;
    assert_eq!(indexed.each_ref().map(|row| row.state), [JobState::Done; 2]);

    // While the lanes are paused, a row that is armed stays pending.
    let engine = open()?;
    engine.index_control().set_mode(GovernorMode::Paused)?;
    report(&engine);
    engine.shutdown()?;
    assert_eq!(rows()?, indexed, "the same file: nothing waits again");

    let engine = open()?;
    engine.index_control().set_mode(GovernorMode::Paused)?;
    write(
        &path,
        "The renewal now requires sixty days of written notice.",
    )?;
    report(&engine);
    engine.shutdown()?;
    let armed = rows()?;
    assert_eq!(
        armed.each_ref().map(|row| row.state),
        [JobState::Pending; 2]
    );
    let ids = |rows: &[seeky_core::IndexJob; 2]| rows.each_ref().map(|row| row.id);
    assert_eq!(ids(&armed), ids(&indexed), "the same rows wait again");

    let engine = open()?;
    engine.index_control().set_mode(GovernorMode::Default)?;
    let settled = || {
        let status = engine.index_control().status();
        coverage_complete(&engine, 1) && status.lanes.iter().all(|lane| lane.pending == 0)
    };
    assert!(wait_until(settled), "{:?}", engine.index_control().status());
    engine.shutdown()?;
    let again = rows()?;
    assert_eq!(again.each_ref().map(|row| row.state), [JobState::Done; 2]);
    assert_eq!(ids(&again), ids(&indexed));
    let calls = recorder.calls.lock().unwrap().clone();
    let texts: Vec<String> = calls.into_iter().flatten().collect();
    assert_eq!(texts.len(), 2, "each version once: {texts:?}");
    assert!(texts[1].contains("sixty days"), "{texts:?}");
    Ok(())
}

// ---------------------------------------------------------------------------
// R7: a mode change moves no model, no generation, and no file
// ---------------------------------------------------------------------------

// SPEC-0007-R7: every change from one mode to another, while files wait for
// their vectors, keeps the model and the generation, queues nothing, and walks
// no folder.
#[test]
fn mode_change_keeps_model_and_generation() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-mode-change")?;
    let corpus = two_file_corpus(&test_dir)?;
    let root = {
        let store = open_store(&test_dir)?;
        let root = add_root_unwatched(&store, &corpus)?;
        store.shutdown()?;
        root
    };
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    // A parked window keeps the backlog, which full speed would end with.
    let embedder = FakeEmbedder::new(recorder.clone()).park_at(0, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let control = engine.index_control();
    assert!(gate.wait_entered(Duration::from_secs(60)));
    assert!(wait_until(|| engine.reconcile_runs_for_test() == 1));
    assert!(wait_until(|| {
        let fast = &control.status().lanes[0];
        fast.pending == 0 && fast.in_flight == 0
    }));

    // The recipe names the model.
    let served = || -> Result<_, Box<dyn std::error::Error>> {
        let status = engine.generation_status_for_test()?;
        let generations = status.into_iter();
        let generations = generations.map(|it| (it.active, it.active_recipe_key, it.building));
        Ok(generations.collect::<Vec<_>>())
    };
    let facts = || -> Result<_, Box<dyn std::error::Error>> {
        let lanes = control.status().lanes;
        let lanes = lanes.map(|lane| (lane.pending, lane.in_flight, lane.failed));
        Ok((served()?, lanes, engine.reconcile_runs_for_test()))
    };
    let before = facts()?;
    // Every ordered pair of two modes.
    for mode in [
        GovernorMode::FullSpeed,
        GovernorMode::Paused,
        GovernorMode::Default,
        GovernorMode::Paused,
        GovernorMode::FullSpeed,
        GovernorMode::Default,
    ] {
        assert_eq!(control.set_mode(mode)?.mode, mode);
        assert_eq!(facts()?, before, "{mode:?}");
    }
    gate.release();
    assert!(
        wait_until(|| coverage_complete(&engine, 2)),
        "{:?}",
        control.status()
    );
    let embedded = recorder.passages.load(Ordering::SeqCst);
    let inputs: HashSet<String> = {
        let calls = recorder.calls.lock().unwrap();
        calls.iter().flatten().cloned().collect()
    };
    assert_eq!(embedded, inputs.len(), "no passage is embedded again");

    // The same model takes the next file, into the same generation.
    write(
        &corpus.join("gamma.txt"),
        "A third file, after the changes.",
    )?;
    submit(&engine, &root, "gamma.txt", ChangeKind::Created);
    assert!(wait_until(|| coverage_complete(&engine, 3)));
    assert_eq!(recorder.passages.load(Ordering::SeqCst), embedded + 1);
    assert_eq!(served()?, before.0);
    assert_eq!(engine.reconcile_runs_for_test(), before.2, "no new check");
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R42: a removed file leaves every index at once
// ---------------------------------------------------------------------------

// SPEC-0007-R42: as soon as the change is applied, no search and no count sees
// the file any more, and a later check has nothing left to do.
#[test]
fn deleted_file_is_absent_from_the_next_snapshot() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-deleted")?;
    let corpus = two_file_corpus(&test_dir)?;
    let engine = fake_engine(&test_dir, Arc::new(FakeEmbedder::new(Arc::default())))?;
    let root = engine.add_root(&corpus)?;
    // Only this test reports changes.
    engine.set_root_watching(&root.id, false)?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| coverage_complete(&engine, 2)));
    let coverage = || {
        let status = engine.index_control().status();
        let active = status.coverage.into_iter().find(|coverage| coverage.active);
        active.expect("a generation answers queries")
    };
    let found = |query: &str| -> Result<bool, Box<dyn std::error::Error>> {
        let request = SearchRequest {
            query: query.into(),
            limit: Some(20),
        };
        let hits = engine.search(&request)?.hits;
        Ok(hits.iter().any(|hit| hit.path.ends_with("beta.txt")))
    };
    // By name, and by words that only this file has.
    for query in ["beta", "rescisão"] {
        assert!(found(query)?, "{query}");
    }
    let before = coverage();

    std::fs::remove_file(corpus.join("beta.txt"))?;
    submit(&engine, &root.id, "beta.txt", ChangeKind::Removed);
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(60)));
    for query in ["beta", "rescisão"] {
        assert!(!found(query)?, "{query}");
    }
    let after = coverage();
    assert_eq!((after.files_total, after.files_complete), (1, 1));
    assert!(after.passages_total < before.passages_total, "{after:?}");
    assert_eq!(after.passages_embedded, after.passages_total);
    assert_eq!(engine.known_paths_for_test(&root.id)?, ["alpha.txt"]);

    let check = engine.index_control().reconcile(ReconcileScope::All);
    assert!(check.is_noop(), "{check:?}");
    assert_eq!(check.unchanged, 1, "{check:?}");
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R33: disk pressure pauses indexing, keeps search, and resumes on backoff
// ---------------------------------------------------------------------------

const DISK_CHILD_ENV: &str = "SEEKY_DISK_TEST_DIR";

fn commit_file_with_passages(
    store: &Store,
    root: &str,
    path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string(path)?;
    let (size, modified, modified_ns) = on_disk_signature(path)?;
    let passages: Vec<seeky_store::PassageRecord> = seeky_extract::chunk_text(&content)
        .into_iter()
        .enumerate()
        .map(|(ordinal, (text, start, end))| seeky_store::PassageRecord {
            ordinal: ordinal as i64,
            token_len: Some(seeky_extract::estimate_tokens(&text)),
            text,
            page: None,
            start: start as i64,
            end: end as i64,
            locator: None,
            heading_path: None,
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: seeky_store::FileRecord {
                root_id: root.to_string(),
                path: path.to_path_buf(),
                title: path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
                    .unwrap_or_default(),
                ext: "txt".into(),
                size,
                modified,
                modified_ns,
                file_key: None,
                language: Some("en".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content,
            },
            passages,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

/// Seed two committed files, one active fake-space generation, and a pending
/// semantic job for each. The startup reconcile sees both files unchanged and
/// the open-time backfill finds every unembedded file already pending (field
/// bug F2), so the first writer commit after the child opens is the semantic
/// batch. A file with neither a vector nor a semantic job would be the F2 bug
/// state itself, which the open now repairs with a write of its own.
fn seed_disk_pressure(test_dir: &TestDir, corpus: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let probe = FakeEmbedder::new(Arc::new(Recorder::default()));
    let store = open_store(test_dir)?;
    let root = add_root_unwatched(&store, corpus)?;
    for name in ["alpha.txt", "beta.txt"] {
        commit_file_with_passages(&store, &root, &corpus.join(name))?;
    }
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(building_generation_recipe(
            &probe,
        )))?
        .wait()?;
    let generation = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel == seeky_core::ChannelId::text())
        .and_then(|status| status.building)
        .expect("a text generation");
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()?;
    let jobs = ["alpha.txt", "beta.txt"]
        .into_iter()
        .map(|name| seeky_core::NewJob {
            root_id: root.clone(),
            rel_path: RelPath(name.into()),
            lane: Lane::Semantic,
            trigger: seeky_core::JobTrigger::Reconcile,
            priority: seeky_core::BAND_RECONCILE,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(jobs))?
        .wait()?;
    store.shutdown()?;
    Ok(())
}

fn disk_full_child() -> ! {
    let dir = std::env::var(DISK_CHILD_ENV).expect("SEEKY_DISK_TEST_DIR");
    let recorder = Arc::new(Recorder::default());
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: PathBuf::from(dir),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder)),
    )
    .expect("child engine");
    let paused = wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[1].paused == Some(seeky_core::PauseReason::DiskFull)
    });
    assert!(
        paused,
        "the semantic lane pauses on the full disk: {:?}",
        engine.index_control().status()
    );
    // Search serves the already committed file while indexing is paused.
    let response = engine
        .search(&SearchRequest {
            query: "alpha".into(),
            limit: Some(5),
        })
        .expect("search while paused");
    assert!(
        response
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("alpha.txt")),
        "search never waits for indexing: {response:?}"
    );
    let resumed = wait_until(|| {
        let status = engine.index_control().status();
        status.lanes[1].paused.is_none() && coverage_complete(&engine, 2)
    });
    assert!(
        resumed,
        "the backoff resumes and the job completes: {:?}",
        engine.index_control().status()
    );
    assert_eq!(engine.index_control().status().lanes[1].failed, 0);
    engine.shutdown().expect("child shutdown");
    std::process::exit(0);
}

// SPEC-0007-R33: a full disk pauses indexing without losing jobs, search keeps
// serving, and the pipeline resumes automatically when writes are accepted
// again. The fail point is one-shot and lives in a child process because the
// store reads it from the environment at open (the crash-harness pattern).
#[test]
fn disk_full_pauses_indexing_and_search_continues() -> common::TestResult {
    if std::env::var(DISK_CHILD_ENV).is_ok() {
        disk_full_child();
    }
    let test_dir = TestDir::new("two-speed-disk-full")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("alpha.txt"),
        "The alpha agreement is committed before the disk fills.",
    )?;
    write(
        &corpus.join("beta.txt"),
        "The beta schedule describes the budget after the pause.",
    )?;
    seed_disk_pressure(&test_dir, &corpus)?;

    let output = std::process::Command::new(std::env::current_exe()?)
        .arg("--exact")
        .arg("disk_full_pauses_indexing_and_search_continues")
        .arg("--nocapture")
        .env(DISK_CHILD_ENV, data_dir(&test_dir))
        .env("SEEKY_STORE_FAIL_POINT", "sqlite_full")
        .env("RUST_BACKTRACE", "1")
        .output()?;
    assert!(
        output.status.success(),
        "the pipe resumes after the one-shot disk failure: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

// SPEC-0007-R45: while a file still lacks vectors, all its words are found, also
// those of a passage that the model has not seen yet.
#[test]
fn partial_semantic_coverage_keeps_lexical_results() -> common::TestResult {
    let test_dir = TestDir::new("two-speed-partial-words")?;
    let corpus = test_dir.join("corpus");
    let last_line = "O epílogo menciona a zirconita.";
    let text = format!("{}\n\n{last_line}", long_document(800));
    write(&corpus.join("long.txt"), &text)?;
    let recorder = Arc::new(Recorder::default());
    let gate = Gate::new();
    let embedder = FakeEmbedder::new(Arc::clone(&recorder)).park_at(1, gate.clone());
    let engine = fake_engine(&test_dir, Arc::new(embedder))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    let control = engine.index_control();
    let handle = control.reindex(ReindexScope::Root(root.id))?;
    assert!(gate.wait_entered(Duration::from_secs(60)));
    let found = || -> Result<bool, Box<dyn std::error::Error>> {
        let request = SearchRequest {
            query: "zirconita".into(),
            limit: Some(5),
        };
        let hits = engine.search(&request)?.hits;
        Ok(hits.iter().any(|hit| hit.snippet.contains("zirconita")))
    };
    let embedded = || {
        let calls = recorder.calls.lock().unwrap();
        let mut texts = calls.iter().flatten();
        texts.any(|text| text.contains("zirconita"))
    };
    assert!(!embedded() && !coverage_complete(&engine, 1));
    assert!(found()?, "the words of a passage without a vector");

    gate.release();
    assert!(!handle.wait().cancelled);
    assert!(wait_until(|| coverage_complete(&engine, 1)));
    assert!(embedded() && found()?);
    engine.shutdown()?;
    Ok(())
}
