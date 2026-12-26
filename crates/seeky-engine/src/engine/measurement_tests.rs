//! The engine that a measurement opens on the copy of an index, and what it
//! reads from it (SPEC-0003-R46 to R48).

use super::*;
use crate::SearchPoll;
use crate::indexing::{
    DocumentRasterizers, NoMemoryPressure, OcrLane, OcrPassHooks, OcrRunConfig, SystemClock,
};
use crate::{IndexedFile, SearchSessionOptions};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, GovernorMode, ImageInput, InferError,
    JobErrorKind, JobOutcome, JobTrigger, Lane, Modality, ModelRole, NewJob, OcrCapabilityIdentity,
    OcrEngine, OcrPageText, Precision, RelPath, TaggedVector,
};
use std::ops::ControlFlow;

const PATIENCE: Duration = Duration::from_secs(60);
const DIMENSION: usize = 8;

struct NoopEvents;
impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}
    fn index_health(&self, _health: &IndexHealth) {}
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("seeky-measurement-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("corpus")).expect("corpus");
        Self(path)
    }

    fn config(&self) -> EngineConfig {
        EngineConfig {
            data_dir: self.0.join("data"),
            resource_dir: None,
        }
    }

    fn corpus(&self) -> PathBuf {
        self.0.join("corpus")
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        std::fs::write(self.corpus().join(name), contents).expect("write");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Vectors that depend on the text, so that the dense channel has an order.
struct ByteEmbedder(ActiveModelDescriptor);

impl ByteEmbedder {
    fn new() -> Arc<Self> {
        Self::of_space("fake/measurement")
    }

    fn of_space(space: &str) -> Arc<Self> {
        Arc::new(Self(ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "fake-measurement".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fake".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(8),
            space_id: Some(space.into()),
            parity_group: Some("pg-fake-measurement".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        }))
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.0_f32; DIMENSION];
        for (index, byte) in text.bytes().enumerate() {
            values[index % DIMENSION] += f32::from(byte % 32);
        }
        let norm = values.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        values.iter_mut().for_each(|x| *x /= norm);
        TaggedVector {
            space_id: self.0.space_id.clone().unwrap_or_default(),
            parity_group: self.0.parity_group.clone(),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for ByteEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }
    fn dimension(&self) -> u32 {
        8
    }
    fn embed_query(&self, text: &str) -> std::result::Result<TaggedVector, InferError> {
        Ok(self.vector(text))
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> std::result::Result<(), InferError> {
        Ok(())
    }
}

/// Text recognition that gives one text for every image.
struct OneText(OcrCapabilityIdentity);

impl OcrEngine for OneText {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.0
    }
    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> std::result::Result<OcrPageText, InferError> {
        Ok(OcrPageText {
            text: "Fatura de energia eletrica com vencimento em dezembro".into(),
            mean_confidence: Some(0.92),
            lines: Vec::new(),
            stage_timings: None,
        })
    }
}

/// A white 24-bit BMP of 160 by 160 pixels.
fn image() -> Vec<u8> {
    const SIDE: u32 = 160;
    let pixels = SIDE * SIDE * 3;
    let mut out = Vec::new();
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + pixels).to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&54_u32.to_le_bytes());
    out.extend_from_slice(&40_u32.to_le_bytes());
    out.extend_from_slice(&SIDE.to_le_bytes());
    out.extend_from_slice(&SIDE.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&24_u16.to_le_bytes());
    out.resize(54, 0);
    out.resize(54 + pixels as usize, 255);
    out
}

fn drain(engine: &Engine) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = engine.index_control().status();
        if status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
        {
            return;
        }
        assert!(Instant::now() < deadline, "the lanes did not settle");
        std::thread::yield_now();
    }
}

fn files(engine: &Engine) -> Vec<IndexedFile> {
    let mut files = Vec::new();
    engine
        .visit_indexed_files(&mut |file| {
            files.push(file);
            ControlFlow::Continue(())
        })
        .expect("visit");
    files
}

/// What identifies the state of each file, comparable.
fn state(engine: &Engine) -> Vec<(i64, String, i64, Vec<String>)> {
    files(engine)
        .into_iter()
        .map(|file| (file.file_id, file.relative_path, file.bytes, file.passages))
        .collect()
}

#[test]
fn an_engine_for_measurement_leaves_the_roots_alone() {
    let scratch = Scratch::new("roots");
    scratch.write("kept.txt", "The kept file stays as it is in every run.");
    scratch.write("changed.txt", "The changed file has its first text here.");
    scratch.write("deleted.txt", "The deleted file is here at indexing time.");
    let removed = scratch.0.join("removed");
    std::fs::create_dir_all(&removed).expect("removed");
    std::fs::write(
        removed.join("gone.txt"),
        "A file of a folder whose removal an exit stopped.",
    )
    .expect("write");

    let engine = Engine::open_lexical(scratch.config(), Arc::new(NoopEvents)).expect("open");
    engine.index_path(&scratch.corpus()).expect("index");
    engine.index_path(&removed).expect("index");
    drain(&engine);
    let removed_root = engine
        .store()
        .read()
        .expect("read")
        .list_roots()
        .expect("roots")
        .into_iter()
        .find(|root| root.path.ends_with("removed"))
        .expect("the second root");
    // As an exit leaves it: the removal is recorded, and no file is deleted.
    engine
        .store()
        .writer()
        .submit(WriteCommand::RecordRootRemoval {
            id: removed_root.id,
        })
        .expect("submit")
        .wait()
        .expect("record");
    let before = state(&engine);
    assert_eq!(before.len(), 3, "the removed folder is left out");
    engine.shutdown().expect("shutdown");

    scratch.write("new.txt", "A new file that no index knows yet.");
    scratch.write(
        "changed.txt",
        "The changed file has another, longer text now.",
    );
    std::fs::remove_file(scratch.corpus().join("deleted.txt")).expect("delete");

    type Open = fn(EngineConfig) -> Result<Engine>;
    let opens: [Open; 2] = [
        |config| Engine::open_for_measurement_without_model(config, Arc::new(NoopEvents)),
        |config| Engine::open_for_measurement(config, Arc::new(NoopEvents), None, None, None),
    ];
    for open in opens {
        let engine = open(scratch.config()).expect("open");
        // Both waits end at once when nothing runs, and after the work when
        // something does.
        assert!(
            engine
                .index_control()
                .wait_for_reconcile(PATIENCE)
                .is_none(),
            "no reconcile ran"
        );
        drain(&engine);
        assert_eq!(engine.inner.watcher.count(), 0, "no folder is watched");
        assert_eq!(state(&engine), before);
        assert!(
            engine
                .store()
                .read()
                .expect("read")
                .root_removal_pending()
                .expect("pending"),
            "the removal is left as it was"
        );
        engine.shutdown().expect("shutdown");
    }
}

fn session_hits(engine: &Engine, query: &str) -> (bool, Vec<(String, i64, f64)>) {
    let request = SearchRequest {
        query: query.into(),
        limit: Some(10),
    };
    let session = engine
        .start_search(&request, &SearchSessionOptions::default())
        .expect("search");
    let mut last = None;
    loop {
        match session.next() {
            SearchPoll::Update(update) => last = Some(update),
            SearchPoll::Timeout => {}
            SearchPoll::Finished(_) => break,
        }
    }
    let response = last.expect("a list").response;
    (
        response.semantic_used,
        response
            .hits
            .into_iter()
            .map(|hit| (hit.doc_id, hit.chunk_id, hit.score))
            .collect(),
    )
}

#[test]
fn it_gives_the_same_list_as_the_usual_engine() {
    let scratch = Scratch::new("same-list");
    for (name, text) in [
        (
            "lease.txt",
            "The lease of the house runs for twelve months.",
        ),
        ("budget.txt", "The annual budget of the house association."),
        ("contract.txt", "O contrato de aluguel vence em dezembro."),
        ("notes.txt", "Meeting notes about the roof and the garden."),
    ] {
        scratch.write(name, text);
    }
    let embedder = ByteEmbedder::new();
    let usual = || {
        Engine::open_with_embedder_for_test(
            scratch.config(),
            Arc::new(NoopEvents),
            embedder.clone(),
        )
        .expect("open")
    };
    let engine = usual();
    engine.index_path(&scratch.corpus()).expect("index");
    drain(&engine);
    engine.shutdown().expect("shutdown");

    let queries = [
        "house",
        "annual budget",
        "lease.txt",
        "aluguel",
        "garden roof",
    ];
    let engine = usual();
    let expected: Vec<_> = queries
        .iter()
        .map(|query| session_hits(&engine, query))
        .collect();
    engine.shutdown().expect("shutdown");
    assert!(
        expected
            .iter()
            .all(|(dense, hits)| *dense && !hits.is_empty()),
        "every list has both channels: {expected:?}"
    );

    // A copy does not carry the stamp of a clean end.
    std::fs::remove_file(scratch.config().data_dir.join(".clean-shutdown")).expect("stamp");
    let mut resolved = resolve_without_model(&scratch.config()).expect("paths");
    resolved.background = Background::Off;
    let engine = Engine::open_resolved(
        resolved,
        Arc::new(NoopEvents),
        false,
        Some(embedder.clone()),
    )
    .expect("open");
    assert!(
        !engine.store().page_check_pending(),
        "the open checked the pages, because nothing else would"
    );
    assert!(
        engine
            .wait_for_derived_sets(PATIENCE)
            .expect("derived sets")
    );
    for (query, expected) in queries.iter().zip(&expected) {
        assert_eq!(&session_hits(&engine, query), expected, "{query}");
    }
    engine.shutdown().expect("shutdown");
}

/// The jobs and the generations of the index, comparable.
fn owed_work(engine: &Engine) -> (String, String) {
    let jobs = engine.store().read().expect("read").job_counts();
    let generations = engine.store().generation_status();
    (
        format!("{:?}", jobs.expect("jobs")),
        format!("{:?}", generations.expect("generations")),
    )
}

/// What a load of the text model does, without the files of a model.
fn load(engine: &Engine, embedder: &Arc<ByteEmbedder>) {
    *engine.inner.engine.lock().expect("slot") = Some(embedder.clone());
    take_up_text_model(&engine.inner, embedder.descriptor(), Backend::Auto).expect("load");
}

/// A semantic job that failed because no model was loaded, as a run of the
/// application without its model leaves it. A loaded model queues it again.
fn leave_a_failed_job(engine: &Engine, file: &str) {
    let store = engine.store();
    let snapshot = store.read().expect("read");
    let generation = snapshot.text().expect("vectors").generation;
    let root = snapshot.list_roots().expect("roots").remove(0);
    store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root.id,
            rel_path: RelPath(file.into()),
            lane: Lane::Semantic,
            trigger: JobTrigger::CapabilityReady,
            priority: 0,
            generation,
            enqueued_at_ms: 0,
        }]))
        .expect("submit")
        .wait()
        .expect("enqueue");
    let job = store
        .read()
        .expect("read")
        .ready_jobs(Lane::Semantic, Some(generation), 1)
        .expect("ready")
        .remove(0);
    store
        .writer()
        .submit(WriteCommand::FinishJob {
            id: job.id,
            outcome: JobOutcome::Failed {
                reason: JobErrorKind::ModelUnavailable,
                attempts: 1,
            },
        })
        .expect("submit")
        .wait()
        .expect("fail");
}

#[test]
fn a_model_that_loads_for_a_measurement_queues_no_job_and_starts_no_generation() {
    let scratch = Scratch::new("model-load");
    scratch.write(
        "lease.txt",
        "The lease of the house runs for twelve months.",
    );
    scratch.write("budget.txt", "The annual budget of the house association.");
    scratch.write("notes.txt", "Meeting notes about the roof and the garden.");
    let embedder = ByteEmbedder::new();
    let engine = Engine::open_with_embedder_for_test(
        scratch.config(),
        Arc::new(NoopEvents),
        embedder.clone(),
    )
    .expect("open");
    engine.index_path(&scratch.corpus()).expect("index");
    drain(&engine);
    let queries = ["house", "annual budget", "garden roof"];
    let expected: Vec<_> = queries
        .iter()
        .map(|query| session_hits(&engine, query))
        .collect();
    assert!(expected.iter().all(|(dense, _)| *dense), "{expected:?}");
    engine.shutdown().expect("shutdown");

    let mut resolved = resolve_without_model(&scratch.config()).expect("paths");
    resolved.background = Background::Off;
    let engine = Engine::open_resolved(resolved, Arc::new(NoopEvents), false, None).expect("open");
    leave_a_failed_job(&engine, "notes.txt");
    let before = owed_work(&engine);

    load(&engine, &embedder);
    assert_eq!(owed_work(&engine), before);
    for (query, expected) in queries.iter().zip(&expected) {
        assert_eq!(&session_hits(&engine, query), expected, "{query}");
    }

    // Another model: the application would start to build its vectors.
    load(&engine, &ByteEmbedder::of_space("fake/other"));
    assert_eq!(owed_work(&engine), before);
    engine.shutdown().expect("shutdown");
}

#[test]
fn every_file_of_the_index_is_visited_once() {
    let scratch = Scratch::new("visit");
    let long: String = (0..600)
        .map(|part| format!("Section {part} of the long report says part{part:03}. "))
        .collect();
    scratch.write("long.txt", &long);
    scratch.write("copy.txt", &long);
    scratch.write("empty.txt", "");
    scratch.write("scan.bmp", image());

    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(DocumentRasterizers::new(None)),
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    let engine = Engine::open_with_ocr_for_test(
        scratch.config(),
        Arc::new(NoopEvents),
        ByteEmbedder::new(),
        lane,
    )
    .expect("open");
    engine
        .install_ocr_engine(Arc::new(OneText(OcrCapabilityIdentity::Asset {
            asset_id: "fake-ocr".into(),
            revision: "r1".into(),
        })))
        .expect("recognition");
    engine.set_image_ocr(true).expect("images");
    assert!(engine.wait_for_class_changes(PATIENCE));
    engine.index_path(&scratch.corpus()).expect("index");
    drain(&engine);

    let files = files(&engine);
    assert!(
        files
            .windows(2)
            .all(|pair| pair[0].file_id < pair[1].file_id),
        "in the order of the file numbers, each once"
    );
    let named = |name: &str| {
        files
            .iter()
            .find(|file| file.relative_path == name)
            .unwrap_or_else(|| panic!("{name} is visited"))
    };
    assert_eq!(files.len(), 4);

    let report = named("long.txt");
    assert_eq!(report.root_name, "corpus");
    assert!(report.root.ends_with("corpus"));
    assert_eq!(report.extension, "txt");
    assert_eq!(report.bytes, long.len() as i64);
    assert!(!report.recognized);
    assert!(report.passages.len() > 1);
    assert!(
        report
            .passages
            .first()
            .is_some_and(|text| text.contains("part000"))
    );
    assert!(
        report
            .passages
            .last()
            .is_some_and(|text| text.contains("part599"))
    );

    let copy = named("copy.txt");
    assert!(copy.content_hash.is_some());
    assert_eq!(copy.content_hash, report.content_hash);
    assert_ne!(copy.document_id, report.document_id);

    let empty = named("empty.txt");
    assert!(empty.passages.is_empty());
    // A file without text has its identifier too: a search can give such a
    // file by its name.
    let named_by_it = engine
        .store()
        .read()
        .expect("read")
        .document(&empty.document_id)
        .expect("document");
    assert!(
        named_by_it.is_some_and(|document| document.path.ends_with("empty.txt")),
        "the identifier names the file"
    );
    assert_eq!(empty.content_hash, None);

    let scan = named("scan.bmp");
    assert!(scan.recognized);
    assert!(scan.passages.iter().any(|text| text.contains("Fatura")));

    // The identifier is the one that a search gives. It shows one of two
    // copies.
    let (_, hits) = session_hits(&engine, "part599");
    assert!(
        hits.iter()
            .any(|hit| hit.0 == report.document_id || hit.0 == copy.document_id)
    );

    let mut seen = 0;
    engine
        .visit_indexed_files(&mut |_| {
            seen += 1;
            ControlFlow::Break(())
        })
        .expect("visit");
    assert_eq!(seen, 1, "a break ends the visit");
    engine.shutdown().expect("shutdown");
}
