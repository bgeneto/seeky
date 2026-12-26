//! The content-addressed embedding cache end to end (SPEC-0007 R22-R26, §5.5):
//! a rename, a move, and a copy reuse committed vectors and run no inference; a
//! text or generation change misses; the cache survives a reopen; and a kill at
//! either side of the embedding commit replays without duplication.
//!
//! Hardware-free: a counting `TextEmbedder` stands in for inference, every wait
//! is a condition on observable state (a counter, a status snapshot), and the
//! corpus is synthetic.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, rename_on_disk};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, RelPath, SpaceRecipe, TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::{ChangeKind, FileChangeEvent};
use seeky_engine::{Engine, EngineConfig, SearchRequest, TestWatchEvent};
use seeky_store::{
    BackendDefaults, GenerationRecipe, Store, StoreConfig, TEXT_CHUNKING_KEY,
    TEXT_INPUT_RECIPE_VERSION, VectorChoice, VolumeDiskSpace, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

// ---------------------------------------------------------------------------
// A deterministic embedder that counts inference
// ---------------------------------------------------------------------------

/// A fake text embedder whose vectors depend only on the input bytes, so a test
/// can prove the pipeline wrote what it returned, and whose counters prove how
/// many passages reached inference.
struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    /// Passages handed to `embed_passages` in total.
    passages: AtomicUsize,
    /// `embed_passages` calls made (a cache hit makes none).
    calls: AtomicUsize,
}

impl CountingEmbedder {
    fn new(space_id: &str) -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: format!("fake-cache-{space_id}"),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some(space_id.to_string()),
                parity_group: Some("pg-fake-cache".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            passages: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
        }
    }

    fn passages(&self) -> usize {
        self.passages.load(Ordering::SeqCst)
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn space(&self) -> SpaceRecipe {
        self.descriptor
            .space_recipe(TEXT_INPUT_RECIPE_VERSION)
            .expect("the fake descriptor has a space")
    }
}

fn vector_for(text: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIMENSION];
    for (index, byte) in text.bytes().enumerate() {
        values[index % DIMENSION] += f32::from(byte);
    }
    values[0] += text.len() as f32;
    values
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: Some("pg-fake-cache".into()),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: Some("pg-fake-cache".into()),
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

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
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

fn paragraph(index: usize) -> String {
    format!(
        "Parágrafo {index} descreve a renovação contratual com cláusulas de aviso prévio, \
         orçamento anual aprovado, prazos de entrega e responsabilidades das partes. \
         O texto é sintético e produz passagens distintas no índice local. "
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

fn fake_engine(
    test_dir: &TestDir,
    space_id: &str,
) -> Result<(Engine, Arc<CountingEmbedder>), Box<dyn std::error::Error>> {
    let embedder = Arc::new(CountingEmbedder::new(space_id));
    let engine = Engine::open_with_embedder_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )?;
    Ok((engine, embedder))
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = data_dir(test_dir);
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

fn generation_recipe(space: SpaceRecipe) -> GenerationRecipe {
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

fn submit(engine: &Engine, root_id: &str, rel_path: &str, kind: ChangeKind) {
    engine.submit_index_change_for_test(FileChangeEvent {
        root_id: root_id.to_string(),
        rel_path: RelPath(rel_path.to_string()),
        kind,
        observed_at_ms: seeky_engine::indexing::now_ms(),
        file_key: None,
    });
}

fn lanes_idle(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    status.lanes[0].pending == 0
        && status.lanes[0].in_flight == 0
        && status.lanes[1].pending == 0
        && status.lanes[1].in_flight == 0
}

fn coverage_complete(engine: &Engine, files: u64) -> bool {
    engine
        .index_control()
        .status()
        .coverage
        .iter()
        .any(|coverage| coverage.active && coverage.files_complete == files)
}

fn active_coverage(engine: &Engine) -> seeky_core::ChannelCoverage {
    engine
        .index_control()
        .status()
        .coverage
        .into_iter()
        .find(|coverage| coverage.active)
        .expect("an active generation")
}

fn status(engine: &Engine) -> seeky_core::IndexStatus {
    engine.index_control().status()
}

/// Index the corpus and wait until the semantic lane has covered `files`.
fn index_and_wait(
    engine: &Engine,
    corpus: &Path,
    files: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    engine.index_path(corpus)?;
    assert!(
        wait_until(|| coverage_complete(engine, files) && lanes_idle(engine)),
        "initial coverage: {:?}",
        status(engine)
    );
    Ok(())
}

/// Whether a content search returns a hit whose path ends with `suffix`.
fn indexed_path_ends_with(engine: &Engine, suffix: &str) -> bool {
    engine
        .search(&SearchRequest {
            query: "renovação contratual".into(),
            limit: Some(5),
            utc_offset_minutes: None,
            typing: false,
        })
        .is_ok_and(|response| response.hits.iter().any(|hit| hit.path.ends_with(suffix)))
}

/// Assert the active generation has a committed vector for every passage.
fn assert_full_coverage(engine: &Engine) {
    let coverage = active_coverage(engine);
    assert_eq!(
        coverage.passages_embedded, coverage.passages_total,
        "every passage has a committed vector: {coverage:?}"
    );
}

// ---------------------------------------------------------------------------
// R23: rename and move reuse committed vectors and run no inference
// ---------------------------------------------------------------------------

/// A corpus of one document with several passages.
fn reusable_corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    write(&corpus.join("renewal.txt"), &long_document(12))?;
    Ok(corpus)
}

// SPEC-0007-R23: a rename on disk updates the index without a second embedding.
#[test]
fn rename_keeps_vectors() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-rename")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-rename")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    assert!(embedded > 0, "the initial index embedded the file");
    let before = status(&engine).cache;
    assert_full_coverage(&engine);
    let root = engine.status()?.roots[0].id.clone();

    std::fs::rename(
        corpus.join("renewal.txt"),
        corpus.join("renewal-renamed.txt"),
    )?;
    submit(
        &engine,
        &root,
        "renewal-renamed.txt",
        ChangeKind::Renamed {
            from: RelPath("renewal.txt".into()),
        },
    );

    // SPEC-0007-R52: the row moves with the file, so there is no embedding
    // work at all, not even cache lookups.
    assert!(
        wait_until(|| lanes_idle(&engine) && indexed_path_ends_with(&engine, "renewal-renamed.txt")),
        "the rename reached the index: {:?}",
        status(&engine)
    );
    assert_eq!(embedder.passages(), embedded, "a rename embeds no passage");
    assert_full_coverage(&engine);
    let after = status(&engine).cache;
    assert_eq!(
        after.hits, before.hits,
        "a rename needs no cache lookup: {after:?}"
    );
    // The renamed path is the one the index holds and it is content-searchable.
    let response = engine.search(&SearchRequest {
        query: "renovação contratual".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        response
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("renewal-renamed.txt")),
        "the renamed file is findable: {response:?}"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R23: a move into a subdirectory is the same zero-inference path.
#[test]
fn move_keeps_vectors() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-move")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-move")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    let before = status(&engine).cache;
    let root = engine.status()?.roots[0].id.clone();

    std::fs::create_dir_all(corpus.join("archive"))?;
    std::fs::rename(
        corpus.join("renewal.txt"),
        corpus.join("archive/renewal.txt"),
    )?;
    submit(
        &engine,
        &root,
        "archive/renewal.txt",
        ChangeKind::Renamed {
            from: RelPath("renewal.txt".into()),
        },
    );

    assert!(
        wait_until(|| lanes_idle(&engine)
            && indexed_path_ends_with(&engine, "renewal.txt")
            && !indexed_path_ends_with(&engine, "corpus/renewal.txt")
            && !indexed_path_ends_with(&engine, "corpus\renewal.txt")),
        "the move reached the index: {:?}",
        status(&engine)
    );
    assert_eq!(embedder.passages(), embedded, "a move embeds no passage");
    assert_full_coverage(&engine);
    assert_eq!(
        status(&engine).cache.hits,
        before.hits,
        "a move needs no cache lookup"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R28/R51, ADR-0065: an unpaired move arrives as a removal and,
// later, a create. A cache sweep in between must keep the released rows for
// the grace period, so the create still embeds nothing.
#[test]
fn delete_then_create_within_grace_embeds_nothing() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-grace")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-grace")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    let root = engine.status()?.roots[0].id.clone();

    let parked = test_dir.join("parked.txt");
    std::fs::rename(corpus.join("renewal.txt"), &parked)?;
    submit(&engine, &root, "renewal.txt", ChangeKind::Removed);
    assert!(
        wait_until(|| coverage_complete(&engine, 0) && lanes_idle(&engine)),
        "the removal committed: {:?}",
        status(&engine)
    );
    engine.sweep_embedding_cache_for_test();

    let before = status(&engine).cache;
    std::fs::rename(&parked, corpus.join("moved.txt"))?;
    submit(&engine, &root, "moved.txt", ChangeKind::Created);
    assert!(
        wait_until(|| {
            coverage_complete(&engine, 1)
                && status(&engine).cache.hits > before.hits
                && lanes_idle(&engine)
        }),
        "the re-created file is covered from the cache: {:?}",
        status(&engine)
    );
    assert_eq!(
        embedder.passages(),
        embedded,
        "the swept cache still served every passage"
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R24: a copy reuses the cached vectors of the original
// ---------------------------------------------------------------------------

// SPEC-0007-R22/R24: a copy of an indexed file embeds nothing new; every one of
// its passages is a cache hit, and no inference call is made at all.
#[test]
fn copy_reuses_vectors() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-copy")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-copy")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    let calls = embedder.calls();
    let before = status(&engine).cache;
    let root = engine.status()?.roots[0].id.clone();

    std::fs::copy(corpus.join("renewal.txt"), corpus.join("renewal-copy.txt"))?;
    submit(&engine, &root, "renewal-copy.txt", ChangeKind::Created);

    assert!(
        wait_until(|| {
            coverage_complete(&engine, 2)
                && status(&engine).cache.hits > before.hits
                && lanes_idle(&engine)
        }),
        "the copy is covered from the cache: {:?}",
        status(&engine)
    );
    assert_eq!(embedder.passages(), embedded, "a copy embeds no passage");
    assert_eq!(
        embedder.calls(),
        calls,
        "a cache hit performs no inference call"
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R22/R25: a changed text or embedding space misses
// ---------------------------------------------------------------------------

// SPEC-0007-R22/R25: a changed passage is a miss, so exactly that new text is
// embedded and the old vectors do not hide it.
#[test]
fn text_change_misses() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-text-change")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-text-change")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    let before = status(&engine).cache;
    let root = engine.status()?.roots[0].id.clone();

    let changed = "Um texto completamente novo trata da renovação do aluguel, do \
                   inventário anual e do planejamento de viagens da equipe. ";
    write(&corpus.join("renewal.txt"), &changed.repeat(12))?;
    submit(&engine, &root, "renewal.txt", ChangeKind::Modified);

    assert!(
        wait_until(|| status(&engine).cache.misses > before.misses && lanes_idle(&engine)),
        "the changed text missed the cache: {:?}",
        status(&engine)
    );
    assert!(
        embedder.passages() > embedded,
        "the changed text is embedded once: before={embedded} after={}",
        embedder.passages()
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R25: a new generation in a different embedding space re-embeds every
// passage; the previous generation's cached vectors are unreachable.
#[test]
fn generation_change_misses() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-generation")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, first) = fake_engine(&test_dir, "fake/cache-space-a")?;
    index_and_wait(&engine, &corpus, 1)?;
    let passages = u64::try_from(first.passages())?;
    assert!(passages > 0);
    engine.shutdown()?;

    // Seed a generation in a second space with one semantic job for the file.
    // The engine's own generation for the new descriptor then already exists,
    // so opening it never replaces the seeded one.
    let second = CountingEmbedder::new("fake/cache-space-b");
    {
        let store = open_store(&test_dir)?;
        store
            .writer()
            .submit(WriteCommand::BeginGeneration(generation_recipe(
                second.space(),
            )))?
            .wait()?;
        // The generation stays `building`: a generation with fewer vector units
        // than the active one cannot be promoted (SPEC-0006-R35). The engine
        // fills it and promotes it once every passage has a vector.
        let generation = store
            .generation_status()?
            .into_iter()
            .find(|status| status.channel == seeky_core::ChannelId::text())
            .and_then(|status| status.building)
            .expect("a building generation");
        let root = store
            .read()?
            .list_roots()?
            .first()
            .expect("root")
            .id
            .clone();
        store
            .writer()
            .submit(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
                root_id: root,
                rel_path: RelPath("renewal.txt".into()),
                lane: seeky_core::Lane::Semantic,
                trigger: seeky_core::JobTrigger::Watcher,
                priority: seeky_core::BAND_WATCHER,
                generation,
                enqueued_at_ms: seeky_engine::indexing::now_ms(),
            }]))?
            .wait()?;
        store.shutdown()?;
    }

    let (engine, second) = {
        let embedder = Arc::new(second);
        let engine = Engine::open_with_embedder_for_test(
            config(&test_dir),
            Arc::new(NoopEvents),
            embedder.clone(),
        )?;
        (engine, embedder)
    };
    assert!(
        wait_until(|| {
            coverage_complete(&engine, 1) && status(&engine).cache.misses > 0 && lanes_idle(&engine)
        }),
        "the new space is filled: {:?}",
        status(&engine)
    );
    let coverage = active_coverage(&engine);
    assert_eq!(coverage.passages_total, passages);
    assert_eq!(
        u64::try_from(second.passages())?,
        passages,
        "a new space embeds every passage again"
    );
    assert_eq!(
        status(&engine).cache.hits,
        0,
        "no vector from the previous space is reused"
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R22/R26: durability and counters
// ---------------------------------------------------------------------------

// SPEC-0007-R22: the cache is durable through the store commit, so a reopen
// still serves a copy without inference.
#[test]
fn cache_survives_reopen() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-reopen")?;
    let corpus = reusable_corpus(&test_dir)?;
    {
        let (engine, embedder) = fake_engine(&test_dir, "fake/cache-reopen")?;
        index_and_wait(&engine, &corpus, 1)?;
        assert!(embedder.passages() > 0);
        engine.shutdown()?;
    }

    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-reopen")?;
    assert!(
        wait_until(|| lanes_idle(&engine)),
        "the reopened lanes are idle: {:?}",
        status(&engine)
    );
    assert_eq!(embedder.passages(), 0, "opening never embeds on its own");
    let root = engine.status()?.roots[0].id.clone();
    std::fs::copy(corpus.join("renewal.txt"), corpus.join("renewal-copy.txt"))?;
    submit(&engine, &root, "renewal-copy.txt", ChangeKind::Created);
    assert!(
        wait_until(|| {
            coverage_complete(&engine, 2) && status(&engine).cache.hits > 0 && lanes_idle(&engine)
        }),
        "the copy after reopen is served from the durable cache: {:?}",
        status(&engine)
    );
    assert_eq!(
        embedder.passages(),
        0,
        "the durable cache performed no inference"
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R22: a cache hit performs no inference for that passage, while the
// miss of the initial index does.
#[test]
fn no_inference_on_hit() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-no-inference")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-no-inference")?;
    index_and_wait(&engine, &corpus, 1)?;
    let embedded = embedder.passages();
    let calls = embedder.calls();
    assert!(embedded > 0 && calls > 0, "the miss embedded");
    let root = engine.status()?.roots[0].id.clone();

    std::fs::copy(corpus.join("renewal.txt"), corpus.join("renewal-copy.txt"))?;
    submit(&engine, &root, "renewal-copy.txt", ChangeKind::Created);
    assert!(
        wait_until(|| coverage_complete(&engine, 2) && lanes_idle(&engine)),
        "the copy is covered: {:?}",
        status(&engine)
    );
    assert_eq!(
        embedder.passages(),
        embedded,
        "no passage reached inference"
    );
    assert_eq!(embedder.calls(), calls, "no inference call was made");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R26: the status counters equal the lookup outcomes of the run.
#[test]
fn cache_counters_match_lookup_outcomes() -> common::TestResult {
    let test_dir = TestDir::new("embedding-cache-counters")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-counters")?;
    index_and_wait(&engine, &corpus, 1)?;
    let passages = u64::try_from(embedder.passages())?;
    let after_index = status(&engine).cache;
    assert_eq!(after_index.hits, 0, "{after_index:?}");
    assert_eq!(after_index.misses, passages, "{after_index:?}");
    assert_eq!(after_index.passages_reused, 0, "{after_index:?}");

    let root = engine.status()?.roots[0].id.clone();
    std::fs::copy(corpus.join("renewal.txt"), corpus.join("renewal-copy.txt"))?;
    submit(&engine, &root, "renewal-copy.txt", ChangeKind::Created);
    assert!(
        wait_until(|| coverage_complete(&engine, 2) && lanes_idle(&engine)),
        "the copy is covered: {:?}",
        status(&engine)
    );
    let after_copy = status(&engine).cache;
    // The copy's passages are the same preimages as the original's, so the copy
    // job is exactly `passages` hits and no miss; the original's misses stand.
    assert_eq!(after_copy.hits, passages, "{after_copy:?}");
    assert_eq!(after_copy.misses, passages, "{after_copy:?}");
    assert_eq!(after_copy.passages_reused, passages, "{after_copy:?}");
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R22: kill boundaries around the embedding commit
// ---------------------------------------------------------------------------

/// One committed fast file with several passages, one active semantic
/// generation, and one pending semantic job: the state every crash test starts
/// from. Returns the passage count.
fn seed_semantic_job(
    test_dir: &TestDir,
    space: SpaceRecipe,
    content: &str,
) -> Result<usize, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    write(&corpus.join("long.txt"), content)?;
    let path = corpus.join("long.txt");
    let store = open_store(test_dir)?;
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
    let passages: Vec<seeky_store::PassageRecord> = seeky_extract::chunk_text(content)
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
    let total = passages.len();
    assert!(total > 0);
    let metadata = std::fs::metadata(&path)?;
    let modified = metadata.modified()?;
    let duration = modified.duration_since(std::time::UNIX_EPOCH)?;
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: seeky_store::FileRecord {
                root_id: root.clone(),
                path,
                title: "long".into(),
                ext: "txt".into(),
                size: metadata.len() as i64,
                modified: duration.as_secs() as i64,
                modified_ns: duration.as_nanos().min(i64::MAX as u128) as i64,
                file_key: None,
                language: Some("pt".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: content.to_string(),
            },
            passages,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(generation_recipe(space)))?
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
            lane: seeky_core::Lane::Semantic,
            trigger: seeky_core::JobTrigger::Reconcile,
            priority: seeky_core::BAND_RECONCILE,
            generation,
            enqueued_at_ms: seeky_engine::indexing::now_ms(),
        }]))?
        .wait()?;
    store.shutdown()?;
    Ok(total)
}

/// The child half of the crash tests: open the engine and let the pending
/// semantic job reach the fail point.
fn crash_child(space_id: &str, wait_for_commit: bool) -> ! {
    let dir = std::env::var("SEEKY_CACHE_CRASH_DIR").expect("SEEKY_CACHE_CRASH_DIR");
    let embedder = Arc::new(CountingEmbedder::new(space_id));
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: PathBuf::from(dir),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        embedder.clone(),
    )
    .expect("child engine");
    if wait_for_commit {
        let _ = wait_until(|| {
            engine
                .index_control()
                .status()
                .coverage
                .iter()
                .any(|coverage| coverage.passages_embedded > 0)
        });
    } else {
        let _ = wait_until(|| embedder.passages.load(Ordering::SeqCst) > 0);
    }
    // Shutdown waits for the in-flight lane; the lane's commit reaches the
    // fail point, which aborts this process.
    let _ = engine.shutdown();
    std::process::exit(0);
}

fn run_crash_child(test_name: &str, data_dir: &Path, fail_point: (&str, &str)) {
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .arg("--exact")
        .arg(test_name)
        .arg("--nocapture")
        .env("SEEKY_CACHE_CRASH_DIR", data_dir)
        .env(fail_point.0, fail_point.1)
        .env("RUST_BACKTRACE", "1")
        .output()
        .expect("child output");
    assert!(
        !output.status.success(),
        "the child aborts at {}: stdout={} stderr={}",
        fail_point.1,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

// SPEC-0007-R22: a kill after an embedding commit keeps the cache rows, so the
// replay does not embed the committed passages a second time.
#[test]
fn kill_after_embedding_commit_replays_without_a_second_embedding() -> common::TestResult {
    if std::env::var("SEEKY_CACHE_CRASH_DIR").is_ok() {
        crash_child("fake/cache-crash-after", true);
    }
    let test_dir = TestDir::new("embedding-cache-crash-after")?;
    let total = seed_semantic_job(
        &test_dir,
        CountingEmbedder::new("fake/cache-crash-after").space(),
        &long_document(800),
    )?;
    run_crash_child(
        "kill_after_embedding_commit_replays_without_a_second_embedding",
        &data_dir(&test_dir),
        ("SEEKY_TWO_SPEED_ABORT", "semantic-window"),
    );

    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-crash-after")?;
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    assert!(
        wait_until(|| coverage_complete(&engine, 1) && lanes_idle(&engine)),
        "the replay completes the file: {:?}",
        status(&engine)
    );
    let coverage = active_coverage(&engine);
    assert_eq!(coverage.passages_total, u64::try_from(total)?);
    let replayed = embedder.passages();
    assert!(
        replayed > 0 && replayed < total,
        "only the passages after the committed window are embedded again: \
         replayed={replayed} total={total}"
    );
    assert!(
        status(&engine).cache.hits > 0,
        "the committed window came from the cache: {:?}",
        status(&engine)
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R22: a kill between the embedding and its commit loses the vectors,
// so the replay embeds the whole file again and nothing is half-cached.
#[test]
fn kill_between_embed_and_commit_embeds_again_on_replay() -> common::TestResult {
    if std::env::var("SEEKY_CACHE_CRASH_DIR").is_ok() {
        crash_child("fake/cache-crash-between", false);
    }
    let test_dir = TestDir::new("embedding-cache-crash-between")?;
    let total = seed_semantic_job(
        &test_dir,
        CountingEmbedder::new("fake/cache-crash-between").space(),
        &long_document(800),
    )?;
    run_crash_child(
        "kill_between_embed_and_commit_embeds_again_on_replay",
        &data_dir(&test_dir),
        ("SEEKY_STORE_FAIL_POINT", "before_commit"),
    );

    let (engine, embedder) = fake_engine(&test_dir, "fake/cache-crash-between")?;
    let _ = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30));
    assert!(
        wait_until(|| coverage_complete(&engine, 1) && lanes_idle(&engine)),
        "the replay completes the file: {:?}",
        status(&engine)
    );
    let coverage = active_coverage(&engine);
    assert_eq!(coverage.passages_total, u64::try_from(total)?);
    assert_eq!(
        embedder.passages(),
        total,
        "the lost window is embedded again in full"
    );
    assert_eq!(
        status(&engine).cache.hits,
        0,
        "nothing was cached before the kill"
    );
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R52: watched renames keep the file row through the real watcher batch path
// ---------------------------------------------------------------------------

/// The root's id and its stored path (the watcher reports paths under it).
fn only_root(engine: &Engine) -> Result<(String, PathBuf), Box<dyn std::error::Error>> {
    let root = engine.status()?.roots.remove(0);
    Ok((root.id, PathBuf::from(root.path)))
}

/// Jobs that finished since the receiver was drained last, per lane.
fn finished_jobs(
    events: &seeky_core::IndexerEventReceiver,
) -> Vec<(seeky_core::Lane, seeky_core::JobOutcome)> {
    events
        .try_iter()
        .filter_map(|event| match event {
            seeky_core::IndexerEvent::JobFinished { lane, outcome, .. } => Some((lane, outcome)),
            _ => None,
        })
        .collect()
}

/// Feed one Windows-shaped rename through the watcher batch.
fn watch_rename(
    engine: &Engine,
    root_id: &str,
    from: &Path,
    to: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    engine.submit_watch_events_for_test(
        root_id,
        vec![
            TestWatchEvent::RenameFrom(from.to_path_buf()),
            TestWatchEvent::RenameTo(to.to_path_buf()),
        ],
    )?;
    Ok(())
}

/// Wait until the lanes drained and `rel_path` holds a file row.
fn wait_for_row(engine: &Engine, root_id: &str, rel_path: &str) -> bool {
    wait_until(|| {
        lanes_idle(engine)
            && engine
                .file_id_for_test(root_id, rel_path)
                .is_ok_and(|id| id.is_some())
    })
}

/// Wait until the lanes drained and `rel_path` holds no file row.
fn wait_for_no_row(engine: &Engine, root_id: &str, rel_path: &str) -> bool {
    wait_until(|| {
        lanes_idle(engine)
            && engine
                .file_id_for_test(root_id, rel_path)
                .is_ok_and(|id| id.is_none())
    })
}

// SPEC-0007-R23, R52: an unchanged file renamed under the watcher keeps its
// `FileId` and runs no extraction and no embedding.
#[test]
fn watched_rename_keeps_file_id_and_skips_extraction() -> common::TestResult {
    let test_dir = TestDir::new("watched-rename")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/watched-rename")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;
    let id = engine.file_id_for_test(&root_id, "renewal.txt")?;
    assert!(id.is_some());
    let embedded = embedder.passages();
    let events = engine.index_control().subscribe();

    std::fs::create_dir_all(root.join("archive"))?;
    std::fs::rename(
        root.join("renewal.txt"),
        root.join("archive/renewal-2026.txt"),
    )?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("archive").join("renewal-2026.txt"),
    )?;

    assert!(wait_for_row(&engine, &root_id, "archive/renewal-2026.txt"));
    assert_eq!(
        engine.file_id_for_test(&root_id, "archive/renewal-2026.txt")?,
        id,
        "the row moved with the file"
    );
    assert_eq!(engine.file_id_for_test(&root_id, "renewal.txt")?, None);
    assert_eq!(finished_jobs(&events), vec![], "no job ran for the rename");
    assert_eq!(embedder.passages(), embedded, "a rename embeds no passage");
    assert_full_coverage(&engine);
    assert!(indexed_path_ends_with(&engine, "renewal-2026.txt"));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R23, R52: a folder rename moves every row under it on a segment
// boundary; a sibling whose name only shares the prefix stays put.
#[test]
fn watched_folder_rename_keeps_every_file_id() -> common::TestResult {
    let test_dir = TestDir::new("watched-folder-rename")?;
    let corpus = test_dir.join("corpus");
    write(&corpus.join("docs/a.txt"), &long_document(3))?;
    write(&corpus.join("docs/deep/b.txt"), &long_document(4))?;
    write(&corpus.join("docs2/c.txt"), &long_document(5))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/watched-folder")?;
    index_and_wait(&engine, &corpus, 3)?;
    let (root_id, root) = only_root(&engine)?;
    let a = engine.file_id_for_test(&root_id, "docs/a.txt")?;
    let b = engine.file_id_for_test(&root_id, "docs/deep/b.txt")?;
    let c = engine.file_id_for_test(&root_id, "docs2/c.txt")?;
    let embedded = embedder.passages();
    let events = engine.index_control().subscribe();

    rename_on_disk(&root.join("docs"), &root.join("papers"))?;
    watch_rename(&engine, &root_id, &root.join("docs"), &root.join("papers"))?;

    assert!(wait_for_row(&engine, &root_id, "papers/deep/b.txt"));
    assert_eq!(engine.file_id_for_test(&root_id, "papers/a.txt")?, a);
    assert_eq!(engine.file_id_for_test(&root_id, "papers/deep/b.txt")?, b);
    assert_eq!(engine.file_id_for_test(&root_id, "docs2/c.txt")?, c);
    assert_eq!(engine.file_id_for_test(&root_id, "docs/a.txt")?, None);
    let embedding_jobs = finished_jobs(&events)
        .into_iter()
        .filter(|(_, outcome)| {
            matches!(outcome, seeky_core::JobOutcome::Done { embedded, .. } if *embedded > 0)
        })
        .count();
    assert_eq!(embedding_jobs, 0, "no job embedded anything");
    assert_eq!(
        embedder.passages(),
        embedded,
        "a folder rename embeds nothing"
    );
    assert!(coverage_complete(&engine, 3));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a folder rename that the system tells twice leaves the rows
// that the first message moved; a file that changed since is read again.
#[test]
fn a_folder_rename_told_twice_keeps_every_file_id() -> common::TestResult {
    let test_dir = TestDir::new("folder-rename-twice")?;
    let corpus = test_dir.join("corpus");
    write(&corpus.join("docs/a.txt"), &long_document(3))?;
    write(&corpus.join("docs/deep/b.txt"), &long_document(4))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/folder-rename-twice")?;
    index_and_wait(&engine, &corpus, 2)?;
    let (root_id, root) = only_root(&engine)?;
    let b = engine.file_id_for_test(&root_id, "docs/deep/b.txt")?;
    let (docs, papers) = (root.join("docs"), root.join("papers"));
    // The system tells the same changes at a time of its own.
    engine.set_root_watching(&root_id, false)?;

    rename_on_disk(&docs, &papers)?;
    watch_rename(&engine, &root_id, &docs, &papers)?;
    // The rows move before the files are looked at: wait for all of it.
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(60)));
    assert!(wait_for_row(&engine, &root_id, "papers/deep/b.txt"));
    let events = engine.index_control().subscribe();
    let embedded = embedder.passages();
    write(&papers.join("a.txt"), &paragraph(77))?;
    watch_rename(&engine, &root_id, &docs, &papers)?;

    assert!(engine.wait_for_changes_for_test(Duration::from_secs(60)));
    assert!(wait_until(
        || lanes_idle(&engine) && embedder.passages() > embedded
    ));
    assert_eq!(engine.file_id_for_test(&root_id, "papers/deep/b.txt")?, b);
    let fast = finished_jobs(&events)
        .into_iter()
        .filter(|(lane, _)| *lane == seeky_core::Lane::Fast)
        .count();
    assert_eq!(fast, 1, "only the changed file is read");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: the rename updates `doc_id`, so a new file at the old path
// indexes without a collision.
#[test]
fn rename_then_create_at_old_path_succeeds() -> common::TestResult {
    let test_dir = TestDir::new("rename-then-create")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/rename-create")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;
    let id = engine.file_id_for_test(&root_id, "renewal.txt")?;

    std::fs::rename(root.join("renewal.txt"), root.join("moved.txt"))?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("moved.txt"),
    )?;
    assert!(wait_for_row(&engine, &root_id, "moved.txt"));

    write(&root.join("renewal.txt"), &paragraph(99))?;
    engine.submit_watch_events_for_test(
        &root_id,
        vec![TestWatchEvent::Create(root.join("renewal.txt"))],
    )?;
    assert!(
        wait_until(|| coverage_complete(&engine, 2) && lanes_idle(&engine)),
        "both files are indexed: {:?}",
        status(&engine)
    );
    assert_eq!(engine.file_id_for_test(&root_id, "moved.txt")?, id);
    let created = engine.file_id_for_test(&root_id, "renewal.txt")?;
    assert!(
        created.is_some() && created != id,
        "a new row at the old path"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a rename whose content also changed falls back to a removal
// plus a create, which runs exactly one fast-lane job.
#[test]
fn renamed_with_changed_signature_gets_one_modify_job() -> common::TestResult {
    let test_dir = TestDir::new("rename-changed")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/rename-changed")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;
    // The system tells the same change at a time of its own.
    engine.set_root_watching(&root_id, false)?;
    let events = engine.index_control().subscribe();

    std::fs::rename(root.join("renewal.txt"), root.join("edited.txt"))?;
    write(&root.join("edited.txt"), &long_document(13))?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("edited.txt"),
    )?;

    assert!(
        wait_until(|| lanes_idle(&engine)
            && coverage_complete(&engine, 1)
            && engine
                .file_id_for_test(&root_id, "edited.txt")
                .is_ok_and(|id| id.is_some())),
        "the edited file is indexed: {:?}",
        status(&engine)
    );
    let fast = finished_jobs(&events)
        .into_iter()
        .filter(|(lane, _)| *lane == seeky_core::Lane::Fast)
        .count();
    assert_eq!(fast, 1, "one fast-lane job for the changed file");
    assert_eq!(engine.file_id_for_test(&root_id, "renewal.txt")?, None);
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a changed extension re-extracts with the new format.
#[test]
fn rename_changing_extension_reextracts() -> common::TestResult {
    let test_dir = TestDir::new("rename-ext")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/rename-ext")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;
    let events = engine.index_control().subscribe();

    std::fs::rename(root.join("renewal.txt"), root.join("renewal.md"))?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("renewal.md"),
    )?;

    assert!(wait_for_row(&engine, &root_id, "renewal.md"));
    assert!(coverage_complete(&engine, 1));
    assert!(
        finished_jobs(&events).iter().any(|(lane, outcome)| {
            *lane == seeky_core::Lane::Fast
                && matches!(outcome, seeky_core::JobOutcome::Done { passages, .. } if *passages > 0)
        }),
        "the file was extracted again"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R40, R42, R52: renamed to an extension the index does not take,
// the file leaves the index.
#[test]
fn rename_to_unaccepted_extension_removes_the_file() -> common::TestResult {
    let test_dir = TestDir::new("rename-unaccepted")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/rename-unaccepted")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;

    std::fs::rename(root.join("renewal.txt"), root.join("renewal.seekyunknown"))?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("renewal.seekyunknown"),
    )?;

    assert!(
        wait_for_no_row(&engine, &root_id, "renewal.txt"),
        "the old row left: {:?}",
        status(&engine)
    );
    assert_eq!(
        engine.file_id_for_test(&root_id, "renewal.seekyunknown")?,
        None
    );
    assert!(!indexed_path_ends_with(&engine, "renewal.txt"));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a rename into an ignored folder removes the source.
#[test]
fn rename_into_ignored_path_removes_the_file() -> common::TestResult {
    let test_dir = TestDir::new("rename-ignored")?;
    let corpus = reusable_corpus(&test_dir)?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/rename-ignored")?;
    index_and_wait(&engine, &corpus, 1)?;
    let (root_id, root) = only_root(&engine)?;

    std::fs::create_dir_all(root.join("node_modules"))?;
    std::fs::rename(
        root.join("renewal.txt"),
        root.join("node_modules").join("renewal.txt"),
    )?;
    watch_rename(
        &engine,
        &root_id,
        &root.join("renewal.txt"),
        &root.join("node_modules").join("renewal.txt"),
    )?;

    assert!(
        wait_for_no_row(&engine, &root_id, "renewal.txt"),
        "the old row left: {:?}",
        status(&engine)
    );
    assert_eq!(
        engine.file_id_for_test(&root_id, "node_modules/renewal.txt")?,
        None
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a rename over an indexed file replaces its row; the moved
// row survives and nothing is embedded.
#[test]
fn rename_over_existing_indexed_path_replaces_it() -> common::TestResult {
    let test_dir = TestDir::new("rename-over")?;
    let corpus = test_dir.join("corpus");
    write(&corpus.join("a.txt"), &long_document(3))?;
    write(&corpus.join("b.txt"), &paragraph(42))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/rename-over")?;
    index_and_wait(&engine, &corpus, 2)?;
    let (root_id, root) = only_root(&engine)?;
    let a = engine.file_id_for_test(&root_id, "a.txt")?;
    let embedded = embedder.passages();

    std::fs::remove_file(root.join("b.txt"))?;
    std::fs::rename(root.join("a.txt"), root.join("b.txt"))?;
    engine.submit_watch_events_for_test(
        &root_id,
        vec![
            TestWatchEvent::Remove(root.join("b.txt")),
            TestWatchEvent::RenameFrom(root.join("a.txt")),
            TestWatchEvent::RenameTo(root.join("b.txt")),
        ],
    )?;

    assert!(
        wait_until(|| lanes_idle(&engine) && coverage_complete(&engine, 1)),
        "one file is left: {:?}",
        status(&engine)
    );
    assert_eq!(engine.file_id_for_test(&root_id, "b.txt")?, a);
    assert_eq!(engine.file_id_for_test(&root_id, "a.txt")?, None);
    assert_eq!(embedder.passages(), embedded, "nothing is embedded");
    assert_full_coverage(&engine);
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R52: moves between two indexed roots, paired inside one watcher batch
// ---------------------------------------------------------------------------

/// One root's id and its stored path.
type RootAt = (String, PathBuf);

/// Index two roots, `one` and `two`, holding `files` files in all; returns
/// each root's id and stored path.
fn two_roots(
    engine: &Engine,
    test_dir: &TestDir,
    files: u64,
) -> Result<(RootAt, RootAt), Box<dyn std::error::Error>> {
    let one = test_dir.join("one");
    let two = test_dir.join("two");
    engine.index_path(&one)?;
    index_and_wait(engine, &two, files)?;
    let roots = engine.status()?.roots;
    let find = |dir: &str| {
        roots
            .iter()
            .find(|root| Path::new(&root.path).ends_with(dir))
            .map(|root| (root.id.clone(), PathBuf::from(&root.path)))
            .ok_or("root not found")
    };
    Ok((find("one")?, find("two")?))
}

/// Semantic coverage of one root as `(passages_total, passages_embedded)`.
fn root_passages(engine: &Engine, root_id: &str) -> Option<(u64, u64)> {
    engine
        .semantic_coverage()
        .ok()?
        .into_iter()
        .find(|reading| reading.root_id == root_id)
        .map(|reading| (reading.passages_total, reading.passages_embedded))
}

// SPEC-0007-R52: an unchanged file moved to another indexed root keeps its
// `FileId`, runs no job and no embedding, and both roots' counts follow.
#[test]
fn cross_root_move_keeps_file_id() -> common::TestResult {
    let test_dir = TestDir::new("cross-root-move")?;
    write(&test_dir.join("one/renewal.txt"), &long_document(12))?;
    write(&test_dir.join("two/other.txt"), &paragraph(7))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cross-root")?;
    let ((one_id, one), (two_id, two)) = two_roots(&engine, &test_dir, 2)?;
    let id = engine.file_id_for_test(&one_id, "renewal.txt")?;
    assert!(id.is_some());
    let (moved_passages, _) = root_passages(&engine, &one_id).ok_or("coverage of one")?;
    let (other_passages, _) = root_passages(&engine, &two_id).ok_or("coverage of two")?;
    let embedded = embedder.passages();
    let events = engine.index_control().subscribe();

    std::fs::rename(one.join("renewal.txt"), two.join("renewal.txt"))?;
    engine.submit_watch_batch_for_test(vec![
        (
            one_id.clone(),
            TestWatchEvent::Remove(one.join("renewal.txt")),
        ),
        (
            two_id.clone(),
            TestWatchEvent::Create(two.join("renewal.txt")),
        ),
    ])?;

    assert!(wait_for_row(&engine, &two_id, "renewal.txt"));
    assert_eq!(engine.file_id_for_test(&two_id, "renewal.txt")?, id);
    assert_eq!(engine.file_id_for_test(&one_id, "renewal.txt")?, None);
    assert_eq!(finished_jobs(&events), vec![], "no job ran for the move");
    assert_eq!(embedder.passages(), embedded, "a move embeds no passage");
    assert_eq!(root_passages(&engine, &one_id), Some((0, 0)));
    let total = moved_passages + other_passages;
    assert_eq!(root_passages(&engine, &two_id), Some((total, total)));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R24: files copied from one indexed root into another take their
// vectors from the cache, while a file with new text is still embedded.
#[test]
fn copy_of_an_indexed_file_embeds_no_new_passages() -> common::TestResult {
    let test_dir = TestDir::new("cross-root-copy")?;
    write(&test_dir.join("one/renewal.txt"), &long_document(12))?;
    write(&test_dir.join("two/other.txt"), &paragraph(70))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cross-root-copy")?;
    let ((one_id, one), (two_id, two)) = two_roots(&engine, &test_dir, 2)?;
    let (copied, _) = root_passages(&engine, &one_id).ok_or("coverage of one")?;
    let (other, _) = root_passages(&engine, &two_id).ok_or("coverage of two")?;
    assert!(copied > 1, "the original has several passages");
    let (embedded, calls) = (embedder.passages(), embedder.calls());

    std::fs::create_dir(two.join("docs"))?;
    let mut created = Vec::new();
    for name in ["renewal.txt", "another name.txt"] {
        let copy = two.join("docs").join(name);
        std::fs::copy(one.join("renewal.txt"), &copy)?;
        created.push((two_id.clone(), TestWatchEvent::Create(copy)));
    }
    engine.submit_watch_batch_for_test(created)?;

    let total = other + 2 * copied;
    assert!(
        wait_until(|| {
            root_passages(&engine, &two_id) == Some((total, total)) && lanes_idle(&engine)
        }),
        "the copies are covered: {:?}",
        status(&engine)
    );
    assert_eq!(embedder.passages(), embedded, "a copy embeds no passage");
    assert_eq!(embedder.calls(), calls, "a copy runs no inference");

    let fresh = two.join("docs/fresh.txt");
    write(&fresh, &paragraph(71))?;
    engine.submit_watch_batch_for_test(vec![(two_id.clone(), TestWatchEvent::Create(fresh))])?;
    assert!(
        wait_until(|| embedder.passages() > embedded && lanes_idle(&engine)),
        "a new text is embedded: {:?}",
        status(&engine)
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: two removed files share the arriving file's name, so the
// pair is ambiguous: removal plus create, served from the cache.
#[test]
fn ambiguous_cross_root_move_falls_back() -> common::TestResult {
    let test_dir = TestDir::new("cross-root-ambiguous")?;
    write(&test_dir.join("one/a/renewal.txt"), &long_document(12))?;
    write(&test_dir.join("one/b/renewal.txt"), &long_document(12))?;
    write(&test_dir.join("two/other.txt"), &paragraph(7))?;
    let (engine, embedder) = fake_engine(&test_dir, "fake/cross-root-ambiguous")?;
    let ((one_id, one), (two_id, two)) = two_roots(&engine, &test_dir, 3)?;
    let embedded = embedder.passages();
    let events = engine.index_control().subscribe();

    std::fs::rename(one.join("a/renewal.txt"), two.join("renewal.txt"))?;
    std::fs::remove_file(one.join("b/renewal.txt"))?;
    engine.submit_watch_batch_for_test(vec![
        (
            one_id.clone(),
            TestWatchEvent::Remove(one.join("a/renewal.txt")),
        ),
        (
            one_id.clone(),
            TestWatchEvent::Remove(one.join("b/renewal.txt")),
        ),
        (
            two_id.clone(),
            TestWatchEvent::Create(two.join("renewal.txt")),
        ),
    ])?;

    assert!(
        wait_until(|| lanes_idle(&engine)
            && coverage_complete(&engine, 2)
            && engine
                .file_id_for_test(&two_id, "renewal.txt")
                .is_ok_and(|id| id.is_some())),
        "the arriving file is indexed: {:?}",
        status(&engine)
    );
    assert_eq!(engine.file_id_for_test(&one_id, "a/renewal.txt")?, None);
    assert_eq!(engine.file_id_for_test(&one_id, "b/renewal.txt")?, None);
    assert!(
        finished_jobs(&events)
            .iter()
            .any(|(lane, _)| *lane == seeky_core::Lane::Fast),
        "the fallback extracted the file"
    );
    assert_eq!(
        embedder.passages(),
        embedded,
        "the fallback is served from the cache"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R52: a move into an ignored folder of another root removes the
// file and indexes nothing in its place.
#[test]
fn cross_root_move_into_excluded_path_removes_the_file() -> common::TestResult {
    let test_dir = TestDir::new("cross-root-excluded")?;
    write(&test_dir.join("one/renewal.txt"), &long_document(12))?;
    write(&test_dir.join("two/other.txt"), &paragraph(7))?;
    let (engine, _embedder) = fake_engine(&test_dir, "fake/cross-root-excluded")?;
    let ((one_id, one), (two_id, two)) = two_roots(&engine, &test_dir, 2)?;

    std::fs::create_dir_all(two.join("node_modules"))?;
    std::fs::rename(
        one.join("renewal.txt"),
        two.join("node_modules").join("renewal.txt"),
    )?;
    engine.submit_watch_batch_for_test(vec![
        (
            one_id.clone(),
            TestWatchEvent::Remove(one.join("renewal.txt")),
        ),
        (
            two_id.clone(),
            TestWatchEvent::Create(two.join("node_modules").join("renewal.txt")),
        ),
    ])?;

    assert!(
        wait_for_no_row(&engine, &one_id, "renewal.txt"),
        "the old row left: {:?}",
        status(&engine)
    );
    assert_eq!(
        engine.file_id_for_test(&two_id, "node_modules/renewal.txt")?,
        None
    );
    assert!(coverage_complete(&engine, 1));
    engine.shutdown()?;
    Ok(())
}
