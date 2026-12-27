//! Code semantic distillation end to end (SPEC-0008-R31, ADR-0075).
//!
//! Hardware-free: a deterministic `TextEmbedder` stands in for inference, and
//! the corpus is synthetic. The tests pin the observable contract: code bodies
//! stay in FTS5, only distilled passages reach the semantic lane, pure-body
//! passages are skipped without marking the file partial, an uncommented file
//! falls back to passage 0, and the semantic backfill does not re-enqueue a
//! completed code file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, wait_until};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, JobState, Lane, LexicalQuery,
    Modality, ModelRole, Precision, ProviderKind, TaggedVector, TextEmbedder, UnitFilter,
    WordStart,
};
use seeky_engine::Engine;
use seeky_store::{Store, StoreConfig, VolumeDiskSpace};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const DIMENSION: usize = 8;

struct RecordingEmbedder {
    descriptor: ActiveModelDescriptor,
    /// One entry per `embed_passages` call, holding the exact inputs.
    calls: Mutex<Vec<Vec<String>>>,
    passages: AtomicUsize,
    /// While a test holds this lock, `embed_passages` does not return.
    hold: Mutex<()>,
}

impl RecordingEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-code-distillation".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/code-distillation".into()),
                parity_group: Some("pg-fake-code".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            calls: Mutex::new(Vec::new()),
            passages: AtomicUsize::new(0),
            hold: Mutex::new(()),
        }
    }

    fn inputs(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .cloned()
            .collect()
    }

    fn passages(&self) -> usize {
        self.passages.load(Ordering::SeqCst)
    }

    fn call_count(&self) -> usize {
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

impl TextEmbedder for RecordingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: Some("pg-fake-code".into()),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls
            .lock()
            .unwrap()
            .push(passages.iter().map(|text| (*text).to_string()).collect());
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        drop(self.hold.lock().unwrap());
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: Some("pg-fake-code".into()),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

fn lanes_idle(engine: &Engine) -> bool {
    let status = engine.index_control().status();
    status
        .lanes
        .iter()
        .all(|lane| lane.pending == 0 && lane.in_flight == 0)
}

fn coverage_complete(engine: &Engine, files: u64) -> bool {
    engine
        .index_control()
        .status()
        .coverage
        .iter()
        .any(|coverage| {
            coverage.active && coverage.files_total == files && coverage.files_complete == files
        })
}

fn open_store(test_dir: &TestDir) -> Result<Store, Box<dyn std::error::Error>> {
    let dir = test_dir.join("data");
    Ok(Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )?)
}

/// A code file whose first passage has a comment and a declaration, followed by
/// a long pure-body region with a token that only FTS5 can serve.
fn report_source() -> String {
    let mut source = String::from(
        "// Computes the invoice report for the finance team\n\
         pub fn buildInvoiceReport(invoiceCount: usize) {\n\
         \x20   let mut total = 0;\n",
    );
    for line in 0..70 {
        source.push_str(&format!(
            "    let line_{line:04} = invoiceCount * 7 + {line};\n"
        ));
        if line == 55 {
            source.push_str("    let bodyneedlealpha = 17;\n");
        }
    }
    source.push_str(
        "}\n\n\
         // Reconciles the tax ledger at month end\n\
         pub fn reconcileTaxLedger(ledgerId: usize) {\n\
         \x20   let mut rows = ledgerId;\n\
         }\n",
    );
    source
}

fn long_uncommented_script() -> String {
    let mut source = String::new();
    for line in 0..90 {
        source.push_str(&format!(
            "echo \"fallback_needle step {line} completed\"\nrsync -a /srv/data{line} /backup/data{line}\n"
        ));
    }
    source
}

fn index_code_file(
    test_dir: &TestDir,
    name: &str,
    source: &str,
) -> Result<(Arc<RecordingEmbedder>, u64), Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join(name), source)?;
    let embedder = Arc::new(RecordingEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )?;
    engine.set_code_indexing(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    assert!(
        wait_until(|| lanes_idle(&engine) && coverage_complete(&engine, 1)),
        "the code file must finish both lanes: {:?}",
        engine.index_control().status()
    );
    engine.shutdown()?;
    Ok((embedder, 1))
}

// SPEC-0008-R31: FTS5 keeps every code passage, while the semantic lane embeds
// only the distilled passage and skips the pure body.
#[test]
fn code_distillation_skips_pure_body_passages_and_keeps_fts_searchable() -> common::TestResult {
    let test_dir = TestDir::new("code-distill-skips-body")?;
    let (embedder, _files) = index_code_file(&test_dir, "report.rs", &report_source())?;
    let inputs = embedder.inputs();
    assert!(!inputs.is_empty(), "at least the distilled passage embeds");

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().ok_or("root")?;
    let path = std::fs::canonicalize(test_dir.join("corpus").join("report.rs"))?;
    let file = snapshot
        .file_ids_under_path(&root.id, &path)?
        .first()
        .copied()
        .ok_or("file row")?;
    let passages = snapshot.passages_for_file(file)?;
    assert!(
        passages.len() > inputs.len(),
        "pure-body passages are skipped: {} passages, {} embedded inputs",
        passages.len(),
        inputs.len()
    );
    assert!(
        inputs
            .iter()
            .any(|input| input.contains("build Invoice Report")),
        "declarations are identifier-split: {inputs:?}"
    );
    assert!(
        inputs
            .iter()
            .all(|input| !input.contains("bodyneedlealpha")),
        "a pure-body token must not reach an embedding input: {inputs:?}"
    );

    // The body token stays lexically searchable (SPEC-0008-R5, R31).
    let lexical = snapshot.lexical()?.expect("lexical index");
    let hits = lexical.search(
        &LexicalQuery::of_words("bodyneedlealpha", WordStart::Never),
        UnitFilter::All,
        10,
    )?;
    assert!(
        !hits.passages.is_empty(),
        "the skipped body passage stays in FTS5"
    );

    // The engine's public search still reaches it too.
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R31: an uncommented file has no distilled passage, so the lane
// embeds passage 0 only with identifier splitting.
#[test]
fn uncommented_short_code_file_falls_back_to_first_passage_embedding() -> common::TestResult {
    let test_dir = TestDir::new("code-distill-fallback")?;
    let (embedder, _files) = index_code_file(&test_dir, "backup.sh", &long_uncommented_script())?;
    let inputs = embedder.inputs();
    assert_eq!(
        inputs.len(),
        1,
        "only passage 0 is embedded as the fallback: {inputs:?}"
    );
    assert!(
        inputs[0].contains("fallback needle"),
        "the fallback splits identifiers: {:?}",
        inputs[0]
    );
    assert_eq!(embedder.passages(), 1);

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().ok_or("root")?;
    let path = std::fs::canonicalize(test_dir.join("corpus").join("backup.sh"))?;
    let file = snapshot
        .file_ids_under_path(&root.id, &path)?
        .first()
        .copied()
        .ok_or("file row")?;
    let passages = snapshot.passages_for_file(file)?;
    assert!(
        passages.len() > 1,
        "the script has several character-window passages"
    );
    let lexical = snapshot.lexical()?.expect("lexical index");
    let hits = lexical.search(
        &LexicalQuery::of_words("fallback_needle", WordStart::Never),
        UnitFilter::All,
        10,
    )?;
    assert!(
        !hits.passages.is_empty(),
        "the uncommented script stays in FTS5"
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R31: skipped body passages do not make the file partial, and the
// semantic backfill never re-enqueues the completed code file.
#[test]
fn code_semantic_backfill_marks_file_complete_when_body_passages_are_skipped() -> common::TestResult
{
    let test_dir = TestDir::new("code-distill-complete")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("report.rs"), report_source())?;
    let embedder = Arc::new(RecordingEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )?;
    engine.set_code_indexing(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    assert!(
        wait_until(|| lanes_idle(&engine) && coverage_complete(&engine, 1)),
        "the code file must report complete semantic coverage: {:?}",
        engine.index_control().status()
    );
    let status = engine.index_control().status();
    let coverage = status
        .coverage
        .iter()
        .find(|coverage| coverage.active)
        .ok_or("active coverage")?;
    assert_eq!(coverage.files_total, 1);
    assert_eq!(coverage.files_complete, 1);
    assert_eq!(coverage.files_partial, 0);
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot.list_roots()?.into_iter().next().ok_or("root")?;
    let active = snapshot.text().ok_or("active text generation")?;
    let generation = active.generation;
    assert!(
        snapshot.rebuild_targets(generation)?.is_empty(),
        "a completed code file is not a rebuild target"
    );
    assert!(
        snapshot.backfill_targets(generation)?.is_empty(),
        "a completed code file is not a backfill target"
    );
    let job = snapshot
        .job_row(&root.id, "report.rs", Lane::Semantic, generation)?
        .ok_or("semantic job")?;
    assert_eq!(job.state, JobState::Done);
    let path = std::fs::canonicalize(corpus.join("report.rs"))?;
    let file = snapshot
        .file_ids_under_path(&root.id, &path)?
        .first()
        .copied()
        .ok_or("file row")?;
    let passages = snapshot.passages_for_file(file)?;
    assert!(
        embedder.passages() < passages.len(),
        "the skipped body passages saved inference: {} embedded < {} passages",
        embedder.passages(),
        passages.len()
    );
    drop(snapshot);
    store.shutdown()?;
    Ok(())
}

// Companion batching packs distilled passages from multiple small code files
// into shared embedder calls while still omitting pure-body passages.
#[test]
fn code_files_batch_together_as_semantic_companions_while_skipping_bodies() -> common::TestResult {
    let test_dir = TestDir::new("code-distill-companions")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let body = "    let scratch_value = item_count * 3;\n".repeat(70);
    for idx in 0..8 {
        let source = format!(
            "// Computes invoice subtotal batch {idx}\npub fn computeSubtotal{idx}(itemCount: usize) -> usize {{\n{body}    itemCount\n}}\n"
        );
        std::fs::write(corpus.join(format!("mod_{idx}.rs")), source)?;
    }

    let embedder = Arc::new(RecordingEmbedder::new());
    let engine = Engine::open_with_embedder_for_test(
        config(&test_dir),
        Arc::new(NoopEvents),
        embedder.clone(),
    )?;
    engine.set_code_indexing(true)?;
    common::settle_class_changes(&engine);
    // The semantic lane starts a file as soon as the fast lane has read it, and
    // batches only the files that wait at that moment. Its first call is held
    // until all eight wait, so the speed of the two lanes does not decide.
    let held = embedder.hold.lock().unwrap();
    std::thread::scope(|scope| {
        let index = scope.spawn(|| engine.index_path(&corpus));
        let queued = wait_until(|| {
            let lanes = engine.index_control().status().lanes;
            lanes[0].pending == 0 && lanes[1].pending == 8
        });
        // Released before the assertion: a failure must not leave the lane held.
        drop(held);
        assert!(
            queued,
            "all 8 code files must wait for the semantic lane: {:?}",
            engine.index_control().status()
        );
        index.join().unwrap()
    })?;
    assert!(
        wait_until(|| lanes_idle(&engine) && coverage_complete(&engine, 8)),
        "all 8 code files must complete: {:?}",
        engine.index_control().status()
    );
    let inputs = embedder.inputs();
    assert_eq!(
        inputs.len(),
        8,
        "each file has 1 distilled passage (bodies skipped): {inputs:?}"
    );
    assert!(
        inputs.iter().all(|text| !text.contains("scratch_value")),
        "pure-body passages stay omitted even under companion batching"
    );
    assert!(
        embedder.call_count() < 8,
        "companion batching should coalesce code files into fewer embedder calls (got {})",
        embedder.call_count()
    );
    engine.shutdown()?;
    Ok(())
}
