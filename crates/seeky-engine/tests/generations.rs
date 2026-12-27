//! Generation lifecycle through the engine: a model swap builds in the
//! background while search keeps answering (SPEC-0006-R36), an interrupted
//! build resumes without re-embedding what is already committed or cached
//! (R38), and a provider change inside one parity group never starts a
//! generation (R40).
//!
//! Hardware-free: a scripted `TextEmbedder` stands in for inference, the corpus
//! is synthetic, and every wait is a condition on observable state or a
//! channel, never a sleep.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

mod common;

use common::volume::{GIB, Volume};
use common::{NoopEvents, TestDir, config, wait_until};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, PauseReason,
    Precision, ProviderKind, TaggedVector, TextEmbedder, UnitRef,
};
use seeky_engine::{Engine, SearchRequest, StandIns, TestWatchEvent};
use seeky_store::{
    BackendDefaults, FileRecord, GenerationId, GenerationRecipe, Store, StoreConfig,
    TEXT_CHUNKING_KEY, TEXT_INPUT_RECIPE_VERSION, VectorChoice, VolumeDiskSpace, WriteCommand,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

// ---------------------------------------------------------------------------
// Scripted embedder with a park point
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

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

#[derive(Default)]
struct Recorder {
    passages: AtomicUsize,
    calls: AtomicUsize,
}

struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    recorder: Arc<Recorder>,
    gate: Option<Arc<Gate>>,
}

impl FakeEmbedder {
    fn new(recorder: Arc<Recorder>, descriptor: ActiveModelDescriptor) -> Self {
        Self {
            descriptor,
            recorder,
            gate: None,
        }
    }
    fn gated(mut self, gate: Arc<Gate>) -> Self {
        self.gate = Some(gate);
        self
    }

    fn descriptor(
        space_id: &str,
        provider: ProviderKind,
        precision: Precision,
    ) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "fake/generations".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: format!(
                "{}-{}",
                precision_label(precision),
                provider_label(provider)
            ),
            precision,
            provider,
            dimension: Some(u32::try_from(DIMENSION).unwrap()),
            space_id: Some(space_id.into()),
            parity_group: Some("pg-fake-generations".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        }
    }
}

fn precision_label(precision: Precision) -> &'static str {
    precision.label()
}

fn provider_label(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Cpu => "cpu",
        ProviderKind::WebGpu => "webgpu",
        ProviderKind::OpenVino => "openvino",
        ProviderKind::CoreMl => "coreml",
        ProviderKind::Qnn => "qnn",
        ProviderKind::VitisAi => "vitisai",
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

impl TextEmbedder for FakeEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.recorder.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            gate.park();
        }
        self.recorder
            .passages
            .fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: self.descriptor.parity_group.clone(),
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

fn write(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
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

fn on_disk_signature(path: &Path) -> Result<(i64, i64, i64), Box<dyn std::error::Error>> {
    let metadata = std::fs::metadata(path)?;
    let duration = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?;
    Ok((
        metadata.len() as i64,
        duration.as_secs() as i64,
        duration.as_nanos().min(i64::MAX as u128) as i64,
    ))
}

/// The recipe the engine builds for one descriptor (SPEC-0006 §4.3).
fn recipe_for(descriptor: &ActiveModelDescriptor) -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: Some(
            descriptor
                .space_recipe(TEXT_INPUT_RECIPE_VERSION)
                .expect("a space"),
        ),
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

fn active_of(engine: &Engine) -> GenerationId {
    engine
        .generation_status_for_test()
        .expect("status")
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.active)
        .expect("an active generation")
}

fn building_of(engine: &Engine) -> Option<GenerationId> {
    engine
        .generation_status_for_test()
        .expect("status")
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
}

// ---------------------------------------------------------------------------
// R36: search keeps answering through a model swap
// ---------------------------------------------------------------------------

// SPEC-0006-R36: a swap builds in the background; no search fails or waits for
// the build, and the new generation serves once it is promoted.
#[test]
fn search_continues_through_model_swap() -> common::TestResult {
    let test_dir = TestDir::new("generations-model-swap")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("renewal.txt"),
        "The renewal of the annual contract requires thirty days of written notice.",
    )?;
    let corpus_files = 1_u64;
    let recorder = Arc::new(Recorder::default());
    let first_descriptor =
        FakeEmbedder::descriptor("fake/space-a", ProviderKind::Cpu, Precision::Fp32);
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder.clone(), first_descriptor)),
    )?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| {
        engine
            .index_control()
            .status()
            .coverage
            .iter()
            .any(|coverage| coverage.active && coverage.files_complete == corpus_files)
    }));
    let active_before = active_of(&engine);
    let before = engine.search(&SearchRequest {
        query: "renewal".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        before.semantic_used,
        "the first model answers dense queries"
    );

    // The swap: a new space, parked inside inference so the build is provably
    // in flight while the search runs.
    let gate = Gate::new();
    let second_descriptor =
        FakeEmbedder::descriptor("fake/space-b", ProviderKind::Cpu, Precision::Fp32);
    engine.install_embedder_for_test(Arc::new(
        FakeEmbedder::new(recorder.clone(), second_descriptor).gated(gate.clone()),
    ))?;
    assert!(
        gate.wait_entered(Duration::from_secs(30)),
        "the build must reach inference"
    );
    assert_eq!(
        active_of(&engine),
        active_before,
        "the old generation still serves while the new one builds"
    );

    // A search during the build must return, and must not fail.
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let worker = engine.clone();
        scope.spawn(move || {
            let _ = sender.send(worker.search(&SearchRequest {
                query: "renewal".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            }));
        });
        let response = receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("a search must not wait for the build")
            .expect("a search must not fail during a build");
        assert!(
            response
                .hits
                .iter()
                .any(|hit| hit.path.ends_with("renewal.txt")),
            "the active generation keeps answering: {response:?}"
        );
    });

    // Completing the build promotes it, and dense search moves to it.
    gate.release();
    assert!(
        wait_until(|| active_of(&engine) != active_before),
        "the completed build becomes active"
    );
    assert!(wait_until(|| {
        engine
            .search(&SearchRequest {
                query: "renewal".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            })
            .is_ok_and(|response| response.semantic_used)
    }));
    engine.shutdown()?;
    Ok(())
}

// SPEC-0006-R39, SPEC-0007-R33: the disk has no room for the index of a new model.
// The model is loaded all the same, the old index answers, the user sees what waits,
// and the build goes on by itself when there is room.
#[test]
fn the_index_of_a_new_model_waits_for_room() -> common::TestResult {
    type Happens = fn(&Volume);
    let low: Happens = |volume| volume.free.store(GIB - 1, Ordering::SeqCst);
    let waits = Some(PauseReason::DiskFull);
    // Only a full disk stops the other files too.
    for (what, runs, happens, paused) in [
        ("low before it begins", false, low, [None, waits, None]),
        ("low while it runs", true, low, [None, waits, None]),
        (
            "full right after it began",
            false,
            |volume| volume.refuse_after(1),
            [waits, waits, None],
        ),
    ] {
        let test_dir = TestDir::new("generations-no-room")?;
        let corpus = test_dir.join("corpus");
        write(&corpus.join("one.txt"), "The first note is about renewal.")?;
        let embedder = |space: &str| {
            let descriptor = FakeEmbedder::descriptor(space, ProviderKind::Cpu, Precision::Fp32);
            FakeEmbedder::new(Arc::default(), descriptor)
        };
        let volume = Volume::new();
        let stand_ins = StandIns {
            embedder: Some(Arc::new(embedder("fake/space-a"))),
            volume: Some((Arc::new(volume.clone()), volume.hooks())),
            ..StandIns::default()
        };
        let engine = Engine::open_with_stand_ins_for_test(
            config(&test_dir),
            Arc::new(NoopEvents),
            stand_ins,
        )?;
        engine.index_path(&corpus)?;
        let lanes = || engine.index_control().status().lanes;
        assert!(wait_until(|| lanes().iter().all(|lane| lane.pending == 0)));
        let before = active_of(&engine);
        // No commit of the start is still to come.
        let _ = engine.store_commit_seq_for_test();

        let gate = Gate::new();
        if !runs {
            happens(&volume);
        }
        let model = Arc::new(embedder("fake/space-b").gated(gate.clone()));
        engine.install_embedder_for_test(model)?;
        if runs {
            assert!(gate.wait_entered(Duration::from_secs(30)), "{what}");
            happens(&volume);
        }
        gate.release();
        let now = || lanes().map(|lane| lane.paused);
        assert!(wait_until(|| now() == paused), "{what}: {:?}", lanes());
        let search = || {
            engine.search(&SearchRequest {
                query: "renewal".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            })
        };
        assert_eq!(search()?.hits.len(), 1, "{what}");
        assert_eq!(active_of(&engine), before, "{what}");

        volume.make_room();
        // The end of a search wakes the lanes, which look at the disk.
        search()?;
        assert!(wait_until(|| active_of(&engine) != before), "{what}");
        assert!(search()?.semantic_used, "{what}");
        assert_eq!(now(), [None; 3], "{what}");
        assert_eq!(lanes().map(|lane| lane.failed), [0; 3], "{what}");
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0006-R34, SPEC-0007-R21: a file that is new or that changes while a build
// runs gets its vectors in the generation being built too, so that the build
// ends without a restart.
#[test]
fn files_that_change_during_a_build_reach_the_new_generation() -> common::TestResult {
    let test_dir = TestDir::new("generations-change-during-build")?;
    let corpus = test_dir.join("corpus");
    write(&corpus.join("one.txt"), "The first note is about renewal.")?;
    write(
        &corpus.join("two.txt"),
        "The second note is about a budget.",
    )?;
    let recorder = Arc::new(Recorder::default());
    let embedder = |space: &str| {
        let descriptor = FakeEmbedder::descriptor(space, ProviderKind::Cpu, Precision::Fp32);
        FakeEmbedder::new(recorder.clone(), descriptor)
    };
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(embedder("fake/space-a")),
    )?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    engine.index_path(&corpus)?;
    let idle = || {
        let lanes = engine.index_control().status().lanes;
        lanes[0].pending + lanes[1].pending == 0
    };
    assert!(wait_until(idle), "{:?}", engine.index_control().status());
    let before = active_of(&engine);

    let gate = Gate::new();
    engine.install_embedder_for_test(Arc::new(embedder("fake/space-b").gated(gate.clone())))?;
    assert!(gate.wait_entered(Duration::from_secs(30)), "the build runs");
    let watched = Path::new(&root.path);
    write(
        &watched.join("one.txt"),
        "The first note is now about an office atlas.",
    )?;
    write(&watched.join("three.txt"), "The third note is new.")?;
    engine.submit_watch_events_for_test(
        &root.id,
        vec![
            TestWatchEvent::Modify(watched.join("one.txt")),
            TestWatchEvent::Create(watched.join("three.txt")),
        ],
    )?;
    assert!(engine.wait_for_changes_for_test(Duration::from_secs(30)));
    assert!(wait_until(|| engine.index_control().status().lanes[0]
        .pending
        == 0));
    gate.release();
    assert!(
        wait_until(|| active_of(&engine) != before),
        "the build ends: {:?}",
        engine.index_control().status()
    );
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R38: an interrupted build resumes without re-embedding
// ---------------------------------------------------------------------------

// SPEC-0006-R38: reopening with a `building` generation fills only the files
// that still lack a vector; a vector committed before the stop is reused.
#[test]
fn build_resumes_after_restart_without_reembedding() -> common::TestResult {
    let test_dir = TestDir::new("generations-resume")?;
    let corpus = test_dir.join("corpus");
    for (name, text) in [
        (
            "one.txt",
            "the first synthetic passage about renewal and notice",
        ),
        (
            "two.txt",
            "the second synthetic passage about the annual budget",
        ),
        (
            "three.txt",
            "the third synthetic passage about the office atlas",
        ),
    ] {
        write(&corpus.join(name), text)?;
    }
    let descriptor_b = FakeEmbedder::descriptor("fake/resume", ProviderKind::Cpu, Precision::Fp32);
    // Seed the durable state directly, as an interrupted run would leave it: an
    // active generation of space A, and a building generation of space B whose
    // first file is already embedded.
    let (partial_units, remaining_units) = {
        let store = open_store(&test_dir)?;
        let root = add_root_unwatched(&store, &corpus)?;
        let mut units = Vec::new();
        for name in ["one.txt", "two.txt", "three.txt"] {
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
                    file: FileRecord {
                        root_id: root.clone(),
                        path: path.clone(),
                        title: name.trim_end_matches(".txt").to_string(),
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
            let snapshot = store.read()?;
            let file = *snapshot
                .file_ids_under_path(&root, &path)?
                .first()
                .expect("a file row");
            for passage in snapshot.passages_for_file(file)? {
                let input = seeky_engine::indexing::embedding_input(
                    passage.heading_path.as_deref(),
                    &passage.text,
                );
                units.push((
                    name.to_string(),
                    UnitRef::Passage(seeky_core::PassageId(passage.id)),
                    input,
                ));
            }
        }
        let mut first_descriptor =
            FakeEmbedder::descriptor("fake/other", ProviderKind::Cpu, Precision::Fp32);
        first_descriptor.revision = "other".into();
        let first = begin_and_promote(&store, recipe_for(&first_descriptor))?;
        commit_vectors(&store, first, &units, "pg-fake-generations")?;
        // The interrupted build: its recipe must equal what the engine will ask
        // for, so the reopen resumes it instead of abandoning it.
        let second = begin(&store, recipe_for(&descriptor_b))?;
        let partial: Vec<_> = units
            .iter()
            .filter(|(name, _, _)| name == "one.txt")
            .cloned()
            .collect();
        commit_vectors(&store, second, &partial, "pg-fake-generations")?;
        store.shutdown()?;
        let remaining: usize = units
            .iter()
            .filter(|(name, _, _)| name != "one.txt")
            .count();
        (partial.len(), remaining)
    };
    assert!(partial_units > 0);

    // Reopen with the same model B: the build resumes and fills the rest.
    let recorder = Arc::new(Recorder::default());
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder.clone(), descriptor_b)),
    )?;
    assert!(
        wait_until(|| active_of(&engine) != GenerationId(0) && building_of(&engine).is_none()),
        "the resumed build completes and is promoted"
    );
    let status = engine.generation_status_for_test()?;
    let text = status
        .iter()
        .find(|status| status.channel.0 == "text")
        .expect("text channel");
    assert!(text.active.is_some());
    assert_eq!(
        recorder.passages.load(Ordering::SeqCst),
        remaining_units,
        "only the files without a committed vector are embedded again"
    );
    let lanes = engine.index_control().status().lanes;
    assert_eq!(lanes[1].failed, 0, "no job failed: {lanes:?}");
    engine.shutdown()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// F2: files indexed before the first model loaded are backfilled
// ---------------------------------------------------------------------------

/// Commit one text file through the fast-lane write path, with no semantic
/// job, as the keyword pass leaves it when no model is installed yet. Returns
/// the number of passages it committed.
fn commit_keyword_only(
    store: &Store,
    root: &str,
    path: &Path,
) -> Result<usize, Box<dyn std::error::Error>> {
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
    let count = passages.len();
    let title = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_default();
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: FileRecord {
                root_id: root.to_string(),
                path: path.to_path_buf(),
                title,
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
    Ok(count)
}

// Field bug F2 (plan §16): a corpus indexed by the keyword pass before any
// model was installed has no semantic job. The first model's generation is
// promoted at zero vectors, so opening the engine with a model must queue every
// file that still lacks a vector in the active generation; before the fix
// coverage stayed at zero and nothing was ever embedded.
#[test]
fn first_model_backfills_files_indexed_before_it_loaded() -> common::TestResult {
    let test_dir = TestDir::new("generations-first-model-backfill")?;
    let corpus = test_dir.join("corpus");
    let names = ["alpha.txt", "beta.txt", "gamma.txt"];
    for (name, text) in names.iter().zip([
        "the alpha note about the renewal of the annual contract",
        "the beta note about the quarterly budget review",
        "the gamma note about the office atlas and its maps",
    ]) {
        write(&corpus.join(name), text)?;
    }
    let total_passages = {
        let store = open_store(&test_dir)?;
        let root = add_root_unwatched(&store, &corpus)?;
        let mut total = 0;
        for name in names {
            total += commit_keyword_only(&store, &root, &corpus.join(name))?;
        }
        store.shutdown()?;
        total
    };
    assert!(total_passages >= names.len());

    let recorder = Arc::new(Recorder::default());
    let descriptor = FakeEmbedder::descriptor("fake/backfill", ProviderKind::Cpu, Precision::Fp32);
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder.clone(), descriptor)),
    )?;
    let files = names.len() as u64;
    assert!(
        wait_until(|| {
            engine
                .index_control()
                .status()
                .coverage
                .iter()
                .any(|coverage| coverage.active && coverage.files_complete == files)
        }),
        "every keyword-indexed file gets embedded into the first model's generation: {:?}",
        engine.index_control().status().coverage
    );
    assert_eq!(
        recorder.passages.load(Ordering::SeqCst),
        total_passages,
        "each passage is embedded exactly once"
    );
    let lanes = engine.index_control().status().lanes;
    assert_eq!(lanes[1].failed, 0, "no semantic job failed: {lanes:?}");
    engine.shutdown()?;
    Ok(())
}

// Field bug F2, the installed app's state: a model generation is already
// active with zero vectors and no semantic job exists. The app loads its model
// lazily, only when a search or a queued semantic job asks for it, so opening
// the engine without a loaded model must itself queue the missing files.
#[test]
fn open_without_a_loaded_model_queues_the_active_backlog() -> common::TestResult {
    let test_dir = TestDir::new("generations-open-backfill")?;
    let corpus = test_dir.join("corpus");
    let names = ["one.txt", "two.txt"];
    for (name, text) in names.iter().zip([
        "the first note about the renewal of the annual contract",
        "the second note about the quarterly budget review",
    ]) {
        write(&corpus.join(name), text)?;
    }
    {
        let store = open_store(&test_dir)?;
        let root = add_root_unwatched(&store, &corpus)?;
        for name in names {
            commit_keyword_only(&store, &root, &corpus.join(name))?;
        }
        let descriptor =
            FakeEmbedder::descriptor("fake/open-backfill", ProviderKind::Cpu, Precision::Fp32);
        begin_and_promote(&store, recipe_for(&descriptor))?;
        assert_eq!(
            store.read()?.job_counts()?[1].pending,
            0,
            "the seeded state has no semantic job"
        );
        store.shutdown()?;
    }

    // No model is loaded, so each row may be pending, deferred, or failed by
    // the time the lane looks at it; what the fix guarantees is that one
    // semantic row exists per file, so count the rows after a clean shutdown.
    common::lexical_engine(&test_dir, Arc::new(NoopEvents))?.shutdown()?;
    let store = open_store(&test_dir)?;
    let semantic = store.read()?.job_counts()?[1];
    store.shutdown()?;
    assert_eq!(
        semantic.pending + semantic.done + semantic.skipped + semantic.failed,
        names.len() as u64,
        "every file without a vector is queued at open: {semantic:?}"
    );
    Ok(())
}

fn begin(
    store: &Store,
    recipe: GenerationRecipe,
) -> Result<GenerationId, Box<dyn std::error::Error>> {
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe))?
        .wait()?;
    Ok(store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
        .expect("a building generation"))
}

fn begin_and_promote(
    store: &Store,
    recipe: GenerationRecipe,
) -> Result<GenerationId, Box<dyn std::error::Error>> {
    let generation = begin(store, recipe)?;
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()?;
    Ok(generation)
}

fn commit_vectors(
    store: &Store,
    generation: GenerationId,
    units: &[(String, UnitRef, String)],
    parity_group: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if units.is_empty() {
        return Ok(());
    }
    let entries = units
        .iter()
        .map(|(_, unit, input)| seeky_store::EmbeddedUnit {
            unit: *unit,
            parity_group: parity_group.to_string(),
            input: input.clone(),
            values: vector_for(input),
        })
        .collect();
    store
        .writer()
        .submit(WriteCommand::CommitEmbeddings {
            generation,
            entries,
            jobs_done: Vec::new(),
        })?
        .wait()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// R40: a provider change inside one parity group keeps the generation
// ---------------------------------------------------------------------------

// SPEC-0006-R40: only an explicit recipe change starts a generation; a variant
// or provider change that passed parity writes into the same one.
#[test]
fn provider_change_in_parity_group_keeps_generation() -> common::TestResult {
    let test_dir = TestDir::new("generations-parity")?;
    let corpus = test_dir.join("corpus");
    write(
        &corpus.join("alpha.txt"),
        "the alpha passage describes the annual contract renewal",
    )?;
    let recorder = Arc::new(Recorder::default());
    let cpu = FakeEmbedder::descriptor("fake/parity", ProviderKind::Cpu, Precision::Fp32);
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder.clone(), cpu)),
    )?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| {
        engine
            .index_control()
            .status()
            .coverage
            .iter()
            .any(|coverage| coverage.active && coverage.files_complete == 1)
    }));
    let active = active_of(&engine);

    // The same space, another provider and precision: parity-passing variants.
    let accelerated =
        FakeEmbedder::descriptor("fake/parity", ProviderKind::WebGpu, Precision::Fp16);
    engine.install_embedder_for_test(Arc::new(FakeEmbedder::new(recorder, accelerated)))?;
    assert_eq!(
        active_of(&engine),
        active,
        "a provider change inside the parity group never starts a generation"
    );
    assert_eq!(
        building_of(&engine),
        None,
        "and never leaves a build behind"
    );
    let status = engine.generation_status_for_test()?;
    let text = status
        .iter()
        .find(|status| status.channel.0 == "text")
        .expect("text channel");
    assert_eq!(text.active, Some(active));
    engine.shutdown()?;
    Ok(())
}

/// A lexical-only compatibility helper: the seeded recipe keeps the engine's
/// default text components, which this asserts so a future default change is a
/// deliberate test edit.
#[test]
fn recipe_helper_matches_the_engine_defaults() {
    let descriptor = FakeEmbedder::descriptor("fake/helper", ProviderKind::Cpu, Precision::Fp32);
    let recipe = recipe_for(&descriptor);
    let defaults = BackendDefaults::default();
    assert_eq!(recipe.channel, seeky_core::ChannelId::text());
    assert_eq!(recipe.lexical.as_ref(), Some(&defaults.lexical));
    assert_eq!(recipe.filename.as_ref(), Some(&defaults.filename));
    assert_eq!(recipe.vectors[0].backend, defaults.vector);
    assert_eq!(
        recipe.space.as_ref().expect("space").dimension,
        u32::try_from(DIMENSION).unwrap()
    );
}

// ---------------------------------------------------------------------------
// S5 measurement (ignored by default: it is a report generator, not a test)
// ---------------------------------------------------------------------------

/// Measure search-latency interference during a background rebuild.
///
/// This is the engine-side half of gate S5: the same query run while idle and
/// while a blue/green rebuild commits windows. The scripted embedder does no
/// ONNX work, so the numbers isolate the store, scheduler, and writer
/// interference from inference; a model-as-deployed S5 run is still owed (see
/// `docs/benchmarks/results/2026-11-29-generations/report.md`).
///
/// ```text
/// SEEKY_S5_CORPUS=200 SEEKY_S5_QUERIES=300 cargo test -p seeky-engine \
///   --test generations s5_interference_during_rebuild -- --ignored --nocapture
/// ```
#[test]
#[ignore = "report generator: measures S5 interference, prints JSON (WP-3.7)"]
fn s5_interference_during_rebuild() -> common::TestResult {
    let files: usize = std::env::var("SEEKY_S5_CORPUS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(200);
    let queries: usize = std::env::var("SEEKY_S5_QUERIES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(300);
    let test_dir = TestDir::new("generations-s5")?;
    let corpus = test_dir.join("corpus");
    for index in 0..files {
        write(
            &corpus.join(format!("doc-{index:04}.txt")),
            &format!(
                "Documento {index} descreve a renovação do contrato anual com aviso prévio, \
                 orçamento aprovado e responsáveis distintos para cada fase do projeto."
            ),
        )?;
    }
    let recorder = Arc::new(Recorder::default());
    let first = FakeEmbedder::descriptor("fake/s5-a", ProviderKind::Cpu, Precision::Fp32);
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        Arc::new(FakeEmbedder::new(recorder.clone(), first)),
    )?;
    engine.index_path(&corpus)?;
    assert!(wait_until(|| {
        engine
            .index_control()
            .status()
            .coverage
            .iter()
            .any(|coverage| coverage.active && coverage.files_complete == files as u64)
    }));

    let measure = |count: usize| -> Vec<Duration> {
        let mut samples = Vec::with_capacity(count);
        for index in 0..count {
            let query = if index % 2 == 0 {
                "renovação do contrato"
            } else {
                "orçamento aprovado"
            };
            let started = Instant::now();
            let response = engine
                .search(&SearchRequest {
                    query: query.into(),
                    limit: Some(10),
                    utc_offset_minutes: None,
                    typing: false,
                })
                .expect("a search during the measurement");
            samples.push(started.elapsed());
            assert!(!response.hits.is_empty(), "the query must find documents");
        }
        samples
    };
    let idle = measure(queries);

    // The swap: a second space rebuilds in the background while the same query
    // runs. Queries stop when the build is promoted (or after the sample).
    let second = FakeEmbedder::descriptor("fake/s5-b", ProviderKind::Cpu, Precision::Fp32);
    engine.install_embedder_for_test(Arc::new(FakeEmbedder::new(recorder, second)))?;
    let active_before = active_of(&engine);
    let mut during = Vec::with_capacity(queries);
    for index in 0..queries {
        let query = if index % 2 == 0 {
            "renovação do contrato"
        } else {
            "orçamento aprovado"
        };
        let started = Instant::now();
        engine.search(&SearchRequest {
            query: query.into(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?;
        during.push(started.elapsed());
        if active_of(&engine) != active_before {
            break;
        }
    }
    let promoted = active_of(&engine) != active_before;
    engine.shutdown()?;

    let percentile = |samples: &mut Vec<Duration>, fraction: f64| -> f64 {
        samples.sort_unstable();
        let index = ((samples.len().saturating_sub(1)) as f64 * fraction).round() as usize;
        samples
            .get(index)
            .copied()
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0
    };
    let idle_p50 = percentile(&mut idle.clone(), 0.50);
    let idle_p95 = percentile(&mut idle.clone(), 0.95);
    let during_p50 = percentile(&mut during.clone(), 0.50);
    let during_p95 = percentile(&mut during.clone(), 0.95);
    println!(
        "SEEKY_S5 {}",
        serde_json::json!({
            "files": files,
            "queries_idle": idle.len(),
            "queries_during": during.len(),
            "idle_p50_ms": idle_p50,
            "idle_p95_ms": idle_p95,
            "during_p50_ms": during_p50,
            "during_p95_ms": during_p95,
            "p95_ratio": if idle_p95 > 0.0 { during_p95 / idle_p95 } else { 0.0 },
            "promoted_during_sample": promoted,
            "embedder": "scripted (no ONNX inference)",
        })
    );
    Ok(())
}
