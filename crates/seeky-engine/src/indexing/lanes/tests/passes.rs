//! What one pass of a lane commits, and when a file is complete (SPEC-0007-R16,
//! R45).

use super::*;
use seeky_core::{FilenameQuery, JobState, LexicalQuery, UnitFilter, WordStart};
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

// SPEC-0007-R16: the name, the words, the passages, and the end of the job come in
// one transaction, so no reader ever finds a part of a file.
#[test]
fn fast_commit_uses_one_writer_transaction_per_batch() {
    let (dir, store, root) = recipe_store("one-commit");
    let text = "The renewal of the contract requires thirty days of notice.";
    std::fs::write(dir.join("corpus/agreement.txt"), text).unwrap();
    let job = recipe_job(&store, &root, "agreement.txt");
    let found = || {
        let snapshot = store.read().unwrap();
        let names = snapshot.filename().unwrap().expect("an index of names");
        let name = FilenameQuery::substring("agreement");
        let words = snapshot.lexical().unwrap().expect("an index of words");
        let word = LexicalQuery::of_words("renewal", WordStart::Never);
        let file = snapshot.file_id_by_rel_path(&root, "agreement.txt");
        let passages = file
            .unwrap()
            .map_or(0, |file| snapshot.passages_for_file(file).unwrap().len());
        (
            names.search(&name, UnitFilter::All, 5).unwrap().files.len(),
            words
                .search(&word, UnitFilter::All, 5)
                .unwrap()
                .passages
                .len(),
            passages,
            state_of(&store, &job),
        )
    };
    assert_eq!(found(), (0, 0, 0, JobState::Pending));
    let before = store.commit_seq().0;
    recipe_executor(&store, Arc::new(seeky_extract::InProcessExtraction::new())).fast(&job);
    assert_eq!(found(), (1, 1, 1, JobState::Done));
    assert_eq!(store.commit_seq().0, before + 1, "one transaction");
    store.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();

    // A long file comes in ranges, and each of them in one transaction.
    with_fast_lane_file(|store, control, job, _| {
        let ranges = Arc::new(ShortExtractionPasses(|| {}));
        let executor = fast_lane_for_test(store.clone(), control, ranges);
        for range in 1..=EXTRACTION_RANGES.len() {
            assert_eq!(state_of(&store, &job), JobState::Pending);
            let before = store.commit_seq().0;
            executor.fast(&job);
            assert_eq!(store.commit_seq().0, before + 1, "range {range}");
        }
        assert_eq!(state_of(&store, &job), JobState::Done);
    });
}

fn state_of(store: &Store, job: &IndexJob) -> JobState {
    let snapshot = store.read().unwrap();
    let row = snapshot.job_row(&job.root_id, &job.rel_path.0, job.lane, job.generation);
    row.unwrap().expect("the row of a job stays").state
}

/// A model that keeps every text it was given.
struct TextRecorder {
    model: RecordingEmbedder,
    given: Mutex<Vec<String>>,
}

impl TextEmbedder for TextRecorder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.model.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.model.dimension()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.model.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let mut given = self.given.lock().unwrap();
        given.extend(passages.iter().map(|text| (*text).to_string()));
        self.model.embed_passages(passages, cancel)
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
        self.model.apply_governor_hint(hint)
    }
}

// SPEC-0007-R45: a long file gets its vectors in passes. A pass computes 4,000 at
// most, and the next one goes on where it ended: no passage is computed twice, and
// the file counts as partial until its last vector is there.
#[test]
fn semantic_coverage_reaches_complete_over_multiple_passes() {
    let (dir, store, root) = recipe_store("passes");
    let write = |command| store.writer().submit(command).unwrap().wait().unwrap();
    let model = Arc::new(TextRecorder {
        model: RecordingEmbedder::new(),
        given: Mutex::default(),
    });
    let generation = store
        .ensure_text_generation(recipe_of(model.descriptor()))
        .unwrap();
    let path = dir.join("corpus/long.txt");
    std::fs::write(&path, "A long file.").unwrap();
    let file = crate::indexer::file_row(&path, &std::fs::metadata(&path).unwrap());
    let total = SEMANTIC_CHUNKS_PER_PASS + 1;
    let passages = (0..total).map(|ordinal| seeky_store::PassageRecord {
        ordinal: i64::try_from(ordinal).unwrap(),
        text: format!("Passage number {ordinal}."),
        page: None,
        start: 0,
        end: 1,
        token_len: None,
        locator: None,
        heading_path: None,
    });
    write(WriteCommand::CommitFile {
        file: file_record_of(&root, &file),
        passages: passages.collect(),
        jobs_done: Vec::new(),
    });
    write(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
        root_id: root.clone(),
        rel_path: seeky_core::RelPath("long.txt".into()),
        lane: Lane::Semantic,
        generation,
        trigger: JobTrigger::Watcher,
        priority: seeky_core::BAND_WATCHER,
        enqueued_at_ms: 0,
    }]));
    let job = || {
        let snapshot = store.read().unwrap();
        let row = snapshot.job_row(&root, "long.txt", Lane::Semantic, generation);
        row.unwrap().unwrap()
    };
    let coverage = || {
        let coverage = store.read().unwrap().coverage().unwrap().remove(0);
        (
            coverage.files_partial,
            coverage.files_complete,
            usize::try_from(coverage.passages_embedded).unwrap(),
        )
    };
    let control = Control::new();
    let governor = Governor::new(
        GovernorCeilings::default(),
        Arc::new(crate::indexing::SystemPower),
        Arc::new(crate::indexing::EventBus::default()),
        control.clone(),
        Arc::new(crate::indexing::SystemClock),
        false,
    );
    let installed = Arc::clone(&model);
    let executor = FileLaneExecutor::new(
        store.clone(),
        Arc::new(move || Some(Arc::clone(&installed) as Arc<dyn TextEmbedder>)),
        governor,
        Arc::new(IndexMetrics::default()),
        Arc::new(seeky_extract::InProcessExtraction::new()),
        false,
        None,
        control,
        None,
    );

    assert!(executor.semantic(&job()).partial);
    assert_eq!(coverage(), (1, 0, SEMANTIC_CHUNKS_PER_PASS));
    let waits = job();
    assert_eq!((waits.state, waits.attempts), (JobState::Pending, 0));

    assert!(!executor.semantic(&waits).partial);
    assert_eq!(coverage(), (0, 1, total));
    assert_eq!(job().state, JobState::Done);
    let given = model.given.lock().unwrap();
    let different: HashSet<&String> = given.iter().collect();
    assert_eq!((given.len(), different.len()), (total, total));
    drop(given);
    drop(executor);
    store.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A model that notes, as each call begins, what was counted so far.
struct CountWatcher {
    model: RecordingEmbedder,
    metrics: Arc<IndexMetrics>,
    /// Passages embedded, cache misses, and the size of the window.
    calls: Mutex<Vec<(u64, u64, usize)>>,
    fails: AtomicBool,
}

impl TextEmbedder for CountWatcher {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.model.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.model.dimension()
    }

    fn recommended_indexing_batch(&self) -> Option<(usize, usize)> {
        Some((4, 8192))
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.model.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.lock().unwrap().push((
            self.metrics.embedded.load(Ordering::SeqCst),
            self.metrics.misses.load(Ordering::SeqCst),
            passages.len(),
        ));
        if self.fails.load(Ordering::SeqCst) {
            return Err(InferError::NonFiniteOutput);
        }
        self.model.embed_passages(passages, cancel)
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
        self.model.apply_governor_hint(hint)
    }
}

// SPEC-0007-R26: a passage counts as embedded when the model returned its
// vector. The cache is asked about the whole file before the first window, so
// its misses are ahead of the work.
#[test]
fn a_passage_counts_as_embedded_when_the_model_returned() {
    let (dir, store, root) = recipe_store("embedded-count");
    let write = |command| store.writer().submit(command).unwrap().wait().unwrap();
    let metrics = Arc::new(IndexMetrics::default());
    let model = Arc::new(CountWatcher {
        model: RecordingEmbedder::new(),
        metrics: metrics.clone(),
        calls: Mutex::default(),
        fails: AtomicBool::new(false),
    });
    let generation = store
        .ensure_text_generation(recipe_of(model.descriptor()))
        .unwrap();
    let add = |name: &str, texts: std::ops::Range<usize>| {
        let path = dir.join("corpus").join(name);
        std::fs::write(&path, "A file.").unwrap();
        let file = crate::indexer::file_row(&path, &std::fs::metadata(&path).unwrap());
        let passages = texts
            .enumerate()
            .map(|(ordinal, number)| seeky_store::PassageRecord {
                ordinal: i64::try_from(ordinal).unwrap(),
                text: format!("Passage number {number}."),
                page: None,
                start: 0,
                end: 1,
                token_len: None,
                locator: None,
                heading_path: None,
            });
        write(WriteCommand::CommitFile {
            file: file_record_of(&root, &file),
            passages: passages.collect(),
            jobs_done: Vec::new(),
        });
        write(WriteCommand::EnqueueJobs(vec![seeky_core::NewJob {
            root_id: root.clone(),
            rel_path: seeky_core::RelPath(name.into()),
            lane: Lane::Semantic,
            generation,
            trigger: JobTrigger::Watcher,
            priority: seeky_core::BAND_WATCHER,
            enqueued_at_ms: 0,
        }]));
    };
    let job = |name: &str| {
        let snapshot = store.read().unwrap();
        let row = snapshot.job_row(&root, name, Lane::Semantic, generation);
        row.unwrap().unwrap()
    };
    let control = Control::new();
    let governor = Governor::new(
        GovernorCeilings::default(),
        Arc::new(crate::indexing::SystemPower),
        Arc::new(crate::indexing::EventBus::default()),
        control.clone(),
        Arc::new(crate::indexing::SystemClock),
        false,
    );
    let installed = Arc::clone(&model);
    let executor = FileLaneExecutor::new(
        store.clone(),
        Arc::new(move || Some(Arc::clone(&installed) as Arc<dyn TextEmbedder>)),
        governor,
        metrics.clone(),
        Arc::new(seeky_extract::InProcessExtraction::new()),
        false,
        None,
        control,
        None,
    );
    let counts = || {
        (
            metrics.embedded.load(Ordering::SeqCst),
            metrics.misses.load(Ordering::SeqCst),
        )
    };

    // Ten passages in windows of four, and a short file that fills the last one.
    add("long.txt", 0..10);
    add("short.txt", 100..101);
    executor.semantic(&job("long.txt"));
    let calls = model.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3, "{calls:?}");
    let mut done = 0;
    for (embedded, misses, window) in &calls {
        assert_eq!(*embedded, done, "{calls:?}");
        assert!(*misses >= 10, "asked for the whole file first: {calls:?}");
        done += u64::try_from(*window).unwrap();
    }
    assert_eq!(done, 11, "the short file came along");
    assert_eq!(counts(), (11, 11));

    // Vectors from the cache are not embedded again.
    add("copy.txt", 0..10);
    executor.semantic(&job("copy.txt"));
    assert_eq!(model.calls.lock().unwrap().len(), 3);
    assert_eq!(counts(), (11, 11));
    assert_eq!(metrics.hits.load(Ordering::SeqCst), 10);

    // A call that failed returned nothing.
    add("broken.txt", 200..202);
    model.fails.store(true, Ordering::SeqCst);
    executor.semantic(&job("broken.txt"));
    assert_eq!(counts(), (11, 13));

    drop(executor);
    store.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
