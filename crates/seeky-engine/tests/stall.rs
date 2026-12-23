//! The stranded-backlog warning (SPEC-0017-R12, WP-8.6).
//!
//! Field bug F2 left 4,630 files with passages, no vector in the active
//! generation, and no semantic job: nothing would ever embed them, and nothing
//! said so. The F2 backfill now queues such files at open; this binary turns
//! that backfill off with a process-wide test hook (so it runs alone, in its
//! own test binary) to hold the stranded state open and prove the engine
//! names it in the log.
//!
//! Hardware-free: a lexical engine, a synthetic corpus, and a capture layer;
//! every wait is a condition variable with a deadline, never a sleep.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::{ActiveModelDescriptor, Modality, ModelRole, Precision, ProviderKind};
use seeky_store::{
    BackendDefaults, FileRecord, GenerationId, GenerationRecipe, PassageRecord, Store, StoreConfig,
    TEXT_CHUNKING_KEY, TEXT_INPUT_RECIPE_VERSION, VectorChoice, VolumeDiskSpace, WriteCommand,
};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;

/// One captured `index.stall` warning: (generation, files).
type Stall = (u64, u64);

#[derive(Clone, Default)]
struct Capture {
    stalls: Arc<(Mutex<Vec<Stall>>, Condvar)>,
}

impl Capture {
    /// Wait until at least `count` warnings arrived or `timeout` passed.
    fn wait_for(&self, count: usize, timeout: Duration) -> Vec<Stall> {
        let (lock, cv) = &*self.stalls;
        let deadline = Instant::now() + timeout;
        let mut stalls = lock.lock().unwrap();
        while stalls.len() < count {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            stalls = cv.wait_timeout(stalls, left).unwrap().0;
        }
        stalls.clone()
    }
}

#[derive(Default)]
struct StallFields {
    is_stall: bool,
    generation: Option<u64>,
    files: Option<u64>,
}

impl Visit for StallFields {
    fn record_u64(&mut self, field: &Field, value: u64) {
        match field.name() {
            "generation" => self.generation = Some(value),
            "files" => self.files = Some(value),
            _ => {}
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_u64(field, u64::try_from(value).unwrap_or(0));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "event" && value == "index.stall" {
            self.is_stall = true;
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
}

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        if *event.metadata().level() != Level::WARN {
            return;
        }
        let mut fields = StallFields::default();
        event.record(&mut fields);
        if let (true, Some(generation), Some(files)) =
            (fields.is_stall, fields.generation, fields.files)
        {
            let (lock, cv) = &*self.stalls;
            lock.lock().unwrap().push((generation, files));
            cv.notify_all();
        }
    }
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = test_dir.join("data");
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

fn descriptor() -> ActiveModelDescriptor {
    ActiveModelDescriptor {
        role: ModelRole::Embedding,
        id: "fake/stall".into(),
        revision: "test".into(),
        component: "text".into(),
        modality: Modality::Text,
        variant_id: "fp32-cpu".into(),
        precision: Precision::Fp32,
        provider: ProviderKind::Cpu,
        dimension: Some(8),
        space_id: Some("fake/stall".into()),
        parity_group: Some("pg-fake-stall".into()),
        tokenizer_revision: Some("fake-tokenizer".into()),
        preprocessing: "fake".into(),
        sha256: "0".repeat(64),
    }
}

fn recipe() -> GenerationRecipe {
    let defaults = BackendDefaults::default();
    GenerationRecipe {
        format: GenerationRecipe::FORMAT,
        channel: seeky_core::ChannelId::text(),
        space: Some(
            descriptor()
                .space_recipe(TEXT_INPUT_RECIPE_VERSION)
                .expect("a space"),
        ),
        chunking_key: Some(TEXT_CHUNKING_KEY.to_string()),
        lexical: Some(defaults.lexical),
        filename: Some(defaults.filename),
        vectors: vec![VectorChoice {
            modality: Modality::Text,
            backend: defaults.vector,
            encoding: "f32le".to_string(),
            metric: seeky_core::Metric::Dot,
        }],
    }
}

/// Commit one file through the keyword pass only: passages, no semantic job.
fn commit_keyword_only(
    store: &Store,
    root: &str,
    path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string(path)?;
    let metadata = std::fs::metadata(path)?;
    let passages: Vec<PassageRecord> = seeky_extract::chunk_text(&content)
        .into_iter()
        .enumerate()
        .map(|(ordinal, (text, start, end))| PassageRecord {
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
                root_id: root.to_string(),
                path: path.to_path_buf(),
                title: "note".into(),
                ext: "txt".into(),
                size: metadata.len() as i64,
                modified: 0,
                modified_ns: 0,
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

/// Seed the F2 state: an unwatched root, keyword-only files, and the first
/// model's generation promoted at zero vectors. Returns the generation.
fn seed_stranded(
    test_dir: &TestDir,
    files: &[(&str, &str)],
) -> Result<GenerationId, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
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
    for (name, text) in files {
        let path = corpus.join(name);
        std::fs::write(&path, text)?;
        commit_keyword_only(&store, &root, &path)?;
    }
    store
        .writer()
        .submit(WriteCommand::BeginGeneration(recipe()))?
        .wait()?;
    let generation = store
        .generation_status()?
        .into_iter()
        .find(|status| status.channel.0 == "text")
        .and_then(|status| status.building)
        .expect("a building generation");
    store
        .writer()
        .submit(WriteCommand::Promote(generation))?
        .wait()?;
    assert_eq!(
        store.read()?.job_counts()?[1].pending,
        0,
        "the seeded state has no semantic job"
    );
    store.shutdown()?;
    // The open's reconcile would queue these rows again (their recorded
    // signature is not the file's), and the semantic lane's first idle check
    // would race with it. An unavailable root is never touched (SPEC-0007 §7
    // Q11), so the stranded state holds.
    std::fs::remove_dir_all(&corpus)?;
    Ok(generation)
}

// SPEC-0017-R12: files without vectors and no semantic job produce exactly one
// `warn` `index.stall` event naming the generation and the file count.
#[test]
fn unembedded_backlog_without_jobs_warns_once() -> common::TestResult {
    seeky_engine::disable_backfill_for_test();
    let capture = Capture::default();
    // The warning comes from a scheduler lane thread, so the subscriber is
    // process-wide; this binary has one test and sets it once.
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(capture.clone()))?;

    let test_dir = TestDir::new("stall-warning")?;
    let generation = seed_stranded(
        &test_dir,
        &[
            (
                "one.txt",
                "the first note about the renewal of the annual contract",
            ),
            (
                "two.txt",
                "the second note about the quarterly budget review",
            ),
            (
                "three.txt",
                "the third note about the office move in spring",
            ),
        ],
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let stalls = capture.wait_for(1, Duration::from_secs(30));
    assert_eq!(
        stalls.first(),
        Some(&(generation.0 as u64, 3)),
        "one stall warning naming the generation and three files: {stalls:?}"
    );
    // The idle semantic lane polls many times in this window; the warning is
    // throttled and de-duplicated, so it does not repeat for the same count.
    let again = capture.wait_for(2, Duration::from_secs(2));
    engine.shutdown()?;
    assert_eq!(again.len(), 1, "the warning repeated: {again:?}");
    Ok(())
}
