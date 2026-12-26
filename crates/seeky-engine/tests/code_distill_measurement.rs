//! Measurement harness for the code semantic distillation mini-evaluation.
//!
//! Run explicitly:
//!
//! ```text
//! SEEKY_CODE_DISTILL_CORPUS=bench/corpora/sdc/code-semantic-distill \
//!   cargo test -p seeky-engine --test code_distill_measurement -- --ignored --nocapture
//! ```
//!
//! It is not a gate: a deterministic fake embedder stands in for inference so
//! the vector-count and preimage-size deltas are measurable on any CPU. The
//! hybrid semantic quality run needs a local model and is queued in
//! `docs/plans/maintainer-queue.md`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, TaggedVector, TextEmbedder,
};
use seeky_engine::{Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DIMENSION: usize = 8;

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

struct FakeEmbedder {
    descriptor: ActiveModelDescriptor,
    calls: Mutex<Vec<usize>>,
    passages: AtomicUsize,
    characters: AtomicUsize,
}

impl FakeEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-code-distill-measure".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/code-distill-measure".into()),
                parity_group: Some("pg-fake-code-measure".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            calls: Mutex::new(Vec::new()),
            passages: AtomicUsize::new(0),
            characters: AtomicUsize::new(0),
        }
    }

    fn passages(&self) -> usize {
        self.passages.load(Ordering::SeqCst)
    }

    fn characters(&self) -> usize {
        self.characters.load(Ordering::SeqCst)
    }

    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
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
            space_id: "fake/code-distill-measure".into(),
            parity_group: Some("pg-fake-code-measure".into()),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.lock().unwrap().push(passages.len());
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        self.characters.fetch_add(
            passages.iter().map(|text| text.chars().count()).sum(),
            Ordering::SeqCst,
        );
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: "fake/code-distill-measure".into(),
                parity_group: Some("pg-fake-code-measure".into()),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    condition()
}

fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn corpus_root() -> PathBuf {
    std::env::var_os("SEEKY_CODE_DISTILL_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("bench/corpora/sdc/code-semantic-distill")
        })
}

#[test]
#[ignore = "measurement harness; run with --ignored --nocapture"]
#[allow(clippy::print_stdout)]
fn measure_code_distillation_vector_count() {
    let corpus = corpus_root();
    assert!(
        corpus.join("files").is_dir(),
        "corpus root {} is missing",
        corpus.display()
    );
    let base = std::env::temp_dir().join(format!(
        "seeky-code-measure-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let indexed_root = base.join("corpus");
    let data_dir = base.join("data");
    std::fs::create_dir_all(&indexed_root).expect("temp corpus");
    copy_tree(&corpus.join("files"), &indexed_root.join("files")).expect("copy corpus");

    let embedder = Arc::new(FakeEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        EngineConfig {
            data_dir: data_dir.clone(),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
        embedder.clone(),
    )
    .expect("engine");
    // The trait method is the only engine event sink a test needs; the helper
    // above keeps this harness independent of `tests/common`.
    engine
        .set_code_indexing(true)
        .expect("code indexing setting");
    assert!(engine.wait_for_class_changes(std::time::Duration::from_secs(30)));

    let started = Instant::now();
    engine.index_path(&indexed_root).expect("index");
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    assert!(
        wait_until(|| {
            let status = engine.index_control().status();
            status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
                && status.coverage.iter().any(|coverage| {
                    coverage.active
                        && coverage.files_total > 0
                        && coverage.files_total == coverage.files_complete
                })
        }),
        "the corpus must settle: {:?}",
        engine.index_control().status()
    );
    let status = engine.index_control().status();
    let coverage = status
        .coverage
        .iter()
        .find(|coverage| coverage.active)
        .expect("active coverage");
    let baseline_vectors = coverage.passages_total;
    let distilled_vectors = coverage.passages_embedded;
    let reduction = if baseline_vectors == 0 {
        0.0
    } else {
        100.0 * (1.0 - distilled_vectors as f64 / baseline_vectors as f64)
    };
    println!(
        "{}",
        serde_json::json!({
            "corpus": "code-semantic-distill",
            "files_total": coverage.files_total,
            "files_complete": coverage.files_complete,
            "passages_total": coverage.passages_total,
            "baseline_vectors": baseline_vectors,
            "distilled_vectors": distilled_vectors,
            "vector_reduction_percent": reduction,
            "embed_calls": embedder.calls(),
            "embed_inputs": embedder.passages(),
            "embed_input_chars": embedder.characters(),
            "index_ms": elapsed_ms,
        })
    );
    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&base);
}
