//! Where the work of the semantic lane runs (SPEC-0007-R76).

use super::*;
use crate::indexing::{LaneWork, Scheduler, SchedulerConfig};
use seeky_core::Processor;
use std::sync::mpsc;

/// How a window of [`PlacedModel`] ends.
#[derive(Clone, Copy)]
enum Ending {
    Vectors,
    Failure,
    Cancelled,
}

/// A model on a chosen provider, with one passage per window, which keeps what
/// the lane reports while a window runs.
struct PlacedModel {
    model: RecordingEmbedder,
    provider: Mutex<ProviderKind>,
    /// The provider in force once a window has run.
    then: ProviderKind,
    ending: Ending,
    control: Control,
    seen: Mutex<Vec<Option<LaneWork>>>,
}

impl PlacedModel {
    fn new(provider: ProviderKind, then: ProviderKind, ending: Ending) -> Arc<Self> {
        Arc::new(Self {
            model: RecordingEmbedder::new(),
            provider: Mutex::new(provider),
            then,
            ending,
            control: Control::new(),
            seen: Mutex::default(),
        })
    }

    /// The processors that the lane reported, window by window.
    fn processors(&self) -> Vec<Option<Processor>> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .map(|work| work.expect("a window has an activity").processor)
            .collect()
    }
}

impl TextEmbedder for PlacedModel {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.model.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.model.dimension()
    }

    fn indexing_provider(&self) -> ProviderKind {
        *self.provider.lock().unwrap()
    }

    fn recommended_indexing_batch(&self) -> Option<(usize, usize)> {
        Some((1, 8192))
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.model.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.seen
            .lock()
            .unwrap()
            .push(self.control.activity(Lane::Semantic));
        *self.provider.lock().unwrap() = self.then;
        match self.ending {
            Ending::Vectors => self.model.embed_passages(passages, cancel),
            Ending::Failure => Err(InferError::NonFiniteOutput),
            Ending::Cancelled => Err(InferError::Cancelled),
        }
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
        self.model.apply_governor_hint(hint)
    }
}

/// A store with one file of two passages, and its pending semantic job.
fn two_passages(name: &str, descriptor: &ActiveModelDescriptor) -> (PathBuf, Store, IndexJob) {
    let (dir, store, root) = recipe_store(name);
    let write = |command| store.writer().submit(command).unwrap().wait().unwrap();
    let generation = store.ensure_text_generation(recipe_of(descriptor)).unwrap();
    let path = dir.join("corpus/two.txt");
    std::fs::write(&path, "Two passages.").unwrap();
    let file = crate::indexer::file_row(&path, &std::fs::metadata(&path).unwrap());
    let passages = (0..2).map(|ordinal| seeky_store::PassageRecord {
        ordinal,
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
        rel_path: seeky_core::RelPath("two.txt".into()),
        lane: Lane::Semantic,
        generation,
        trigger: JobTrigger::Watcher,
        priority: seeky_core::BAND_WATCHER,
        enqueued_at_ms: 0,
    }]));
    let job = store
        .read()
        .unwrap()
        .job_row(&root, "two.txt", Lane::Semantic, generation)
        .unwrap()
        .unwrap();
    (dir, store, job)
}

struct AcPower;

impl crate::indexing::PowerStatus for AcPower {
    fn current(&self) -> seeky_core::PowerSource {
        seeky_core::PowerSource::Ac
    }
}

fn governor_of(control: &Control) -> Arc<Governor> {
    Governor::new(
        GovernorCeilings::default(),
        Arc::new(AcPower),
        Arc::new(crate::indexing::CpuOnlyProvider),
        Arc::new(crate::indexing::EventBus::default()),
        control.clone(),
        Arc::new(crate::indexing::SystemClock),
        false,
    )
}

fn executor_of(
    store: &Store,
    model: Arc<dyn TextEmbedder>,
    control: &Control,
    governor: Arc<Governor>,
) -> FileLaneExecutor {
    FileLaneExecutor::new(
        store.clone(),
        Arc::new(move || Some(Arc::clone(&model))),
        governor,
        Arc::new(IndexMetrics::default()),
        Arc::new(seeky_extract::InProcessExtraction::new()),
        false,
        None,
        control.clone(),
        None,
    )
}

/// Run the two-passage job with `model`, and give how it ended.
fn run(name: &str, model: &Arc<PlacedModel>) -> JobOutcome {
    let (dir, store, job) = two_passages(name, model.descriptor());
    let embedder = Arc::clone(model) as Arc<dyn TextEmbedder>;
    let governor = governor_of(&model.control);
    let executor = executor_of(&store, embedder, &model.control, governor);
    let outcome = executor.semantic(&job).outcome;
    drop(executor);
    store.shutdown().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    outcome
}

// SPEC-0007-R76: each window says where it runs.
#[test]
fn an_embedding_window_says_where_it_runs() {
    for (provider, processor) in [
        (ProviderKind::Cpu, Processor::Cpu),
        (ProviderKind::WebGpu, Processor::Gpu),
    ] {
        let model = PlacedModel::new(provider, provider, Ending::Vectors);
        let outcome = run("window-processor", &model);
        assert!(matches!(outcome, JobOutcome::Done { .. }), "{outcome:?}");
        assert_eq!(model.processors(), vec![Some(processor); 2]);
    }
}

// SPEC-0007-R76: a fallback inside a window shows at the next one.
#[test]
fn a_fallback_shows_at_the_next_window() {
    let model = PlacedModel::new(ProviderKind::WebGpu, ProviderKind::Cpu, Ending::Vectors);
    let outcome = run("window-fallback", &model);
    assert!(matches!(outcome, JobOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(
        model.processors(),
        vec![Some(Processor::Gpu), Some(Processor::Cpu)]
    );
}

// SPEC-0007-R76: nothing old stays after the end, a cancel, or a failure.
#[test]
fn the_processor_leaves_with_the_activity() {
    for (name, ending) in [
        ("leaves-at-the-end", Ending::Vectors),
        ("leaves-at-a-failure", Ending::Failure),
        ("leaves-at-a-cancel", Ending::Cancelled),
    ] {
        let model = PlacedModel::new(ProviderKind::WebGpu, ProviderKind::WebGpu, ending);
        let outcome = run(name, &model);
        match ending {
            Ending::Vectors => assert!(matches!(outcome, JobOutcome::Done { .. }), "{outcome:?}"),
            Ending::Failure => {
                assert!(matches!(outcome, JobOutcome::Failed { .. }), "{outcome:?}");
            }
            Ending::Cancelled => {}
        }
        assert_eq!(model.processors().first(), Some(&Some(Processor::Gpu)));
        assert_eq!(model.control.activity(Lane::Semantic), None, "{name}");
    }
}

/// A model whose window holds the lock that the question for its provider takes,
/// as the indexing session of a real one does.
struct LockedModel {
    model: RecordingEmbedder,
    session: Mutex<()>,
    opened: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl TextEmbedder for LockedModel {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.model.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.model.dimension()
    }

    fn indexing_provider(&self) -> ProviderKind {
        let _session = self.session.lock().unwrap();
        ProviderKind::WebGpu
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.model.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let _session = self.session.lock().unwrap();
        let _ = self.opened.send(());
        // Also ends when the test fails and drops the sender.
        let _ = self.release.lock().unwrap().recv();
        self.model.embed_passages(passages, cancel)
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
        self.model.apply_governor_hint(hint)
    }
}

// SPEC-0007-R76: a status read copies the value, so a window that runs does not
// hold it.
#[test]
fn reading_the_status_asks_no_model() {
    // The deadline is for a hang: a loaded machine can be very slow.
    const HANG: Duration = Duration::from_secs(60);
    let (opened, is_open) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let model = Arc::new(LockedModel {
        model: RecordingEmbedder::new(),
        session: Mutex::new(()),
        opened,
        release: Mutex::new(released),
    });
    let (dir, store, _job) = two_passages("status-asks-no-model", model.descriptor());
    let control = Control::new();
    let governor = governor_of(&control);
    let embedder = Arc::clone(&model) as Arc<dyn TextEmbedder>;
    let executor = executor_of(&store, embedder, &control, governor.clone());
    let events = Arc::new(crate::indexing::EventBus::default());
    let clock = Arc::new(crate::indexing::SystemClock);
    let code_indexing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reconcile = crate::indexing::ReconcileCoordinator::new(
        store.clone(),
        governor.clone(),
        events.clone(),
        clock.clone(),
        crate::indexing::ReconcileConfig::default(),
        Arc::clone(&code_indexing),
    );
    let scheduler = Arc::new(Scheduler::start(
        store.clone(),
        governor,
        Arc::new(executor),
        events,
        control,
        clock,
        SchedulerConfig::default(),
        code_indexing,
        Arc::new(IndexMetrics::default()),
        Arc::new(crate::indexing::UnknownMemory),
        reconcile,
    ));
    is_open.recv_timeout(HANG).expect("a window opens");

    // Not a scoped thread: a status that waits must fail the test, not hang it.
    let (read, is_read) = mpsc::channel();
    let reader = Arc::clone(&scheduler);
    std::thread::spawn(move || {
        let _ = read.send(reader.status());
    });
    let status = is_read
        .recv_timeout(HANG)
        .expect("the status does not wait for the window");
    let lane = status.lane(Lane::Semantic);
    assert_eq!(lane.processor, Some(Processor::Gpu));
    assert_eq!(
        lane.activity,
        Some(LaneActivity::Embedding { done: 0, total: 2 })
    );

    drop(release);
    let _ = scheduler.shutdown(HANG);
    store.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
