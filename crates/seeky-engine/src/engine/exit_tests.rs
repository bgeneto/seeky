//! The exit of the engine and what the next start does after it
//! (SPEC-0007-R66, R67, ADR-0099).

use super::*;
use crate::diagnostics::capture::{capture, named};
use seeky_core::{ActiveModelDescriptor, CancelToken, GovernorHint, InferError, TaggedVector};
use seeky_store::{FileRecord, PassageRecord, StoreConfig, TestHooks, VolumeDiskSpace};

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}
    fn index_health(&self, _health: &IndexHealth) {}
}

/// A directory of one test, removed at its end.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("seeky-engine-exit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("scratch dir");
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn config(&self) -> EngineConfig {
        EngineConfig {
            data_dir: self.data(),
            resource_dir: None,
        }
    }

    fn open(&self) -> Engine {
        Engine::open_lexical_for_test(self.config(), Arc::new(NoopEvents)).expect("engine")
    }

    /// A folder with `files` text files.
    fn folder(&self, name: &str, files: usize) -> PathBuf {
        let folder = self.0.join(name);
        std::fs::create_dir_all(&folder).expect("folder");
        for file in 0..files {
            std::fs::write(
                folder.join(format!("note-{file}.txt")),
                format!("Note {file} is about the renewal of the annual contract."),
            )
            .expect("file");
        }
        folder
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn write(engine: &Engine, command: WriteCommand) {
    let pending = engine.inner.store.writer().submit(command).expect("submit");
    pending.wait().expect("applied");
}

fn root_id(engine: &Engine, folder: &Path) -> RootId {
    let path = canonical_local_root(folder).expect("folder");
    let snapshot = engine.inner.store.read().expect("snapshot");
    let root = snapshot
        .get_root_by_path(path.to_str().expect("utf-8"))
        .expect("read");
    root.expect("listed").id
}

fn documents(engine: &Engine) -> i64 {
    let snapshot = engine.inner.store.read().expect("snapshot");
    snapshot.counts().expect("counts").documents
}

fn embedded(engine: &Engine) -> i64 {
    let snapshot = engine.inner.store.read().expect("snapshot");
    snapshot.counts().expect("counts").embeddings
}

/// A thread that ends when the returned sender is dropped.
fn stuck_thread() -> (Sender<()>, std::thread::JoinHandle<()>) {
    let (release, released) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let _ = released.recv();
    });
    (release, thread)
}

// SPEC-0007-R67: watchers that cannot be stopped and two workers that never end
// cost the budget once.
#[test]
fn engine_shutdown_has_one_deadline() {
    let dir = Scratch::new("one-deadline");
    let engine = dir.open();
    let (_watcher, thread) = stuck_thread();
    *engine.inner.watch_worker.lock().expect("lock") = Some(thread);
    let (_checks, thread) = stuck_thread();
    *engine.inner.store_checks.lock().expect("lock") = Some(thread);

    // As if a folder on a drive that does not answer was being watched.
    let watchers = engine.inner.watcher.watchers.lock().expect("lock");

    let budget = Duration::from_secs(2);
    let events = capture(|| {
        assert!(engine.shutdown_with_budget(budget));
    });

    let waited = |name: &str| {
        let steps = named(&events, "index.shutdown");
        let step = steps
            .iter()
            .find(|step| step.get("step") == Some(name))
            .expect("step");
        let ms = step.get("elapsed_ms").expect("time").parse().expect("ms");
        Duration::from_millis(ms)
    };
    assert!(waited("watcher") > budget / 2, "{:?}", waited("watcher"));
    for late in ["lanes", "store_checks"] {
        assert!(waited(late) < budget / 2, "{late}: {:?}", waited(late));
    }
    drop(watchers);
    drop(engine);
    dir.open().shutdown().expect("the lock is free");
}

// A measuring tool opens or deletes the folder next, so it waits longer than the
// application does at its exit.
#[test]
fn a_tool_waits_for_the_end_of_the_exit() {
    let dir = Scratch::new("tool-exit");
    let engine = dir.open();
    let (release, thread) = stuck_thread();
    *engine.inner.store_checks.lock().expect("lock") = Some(thread);
    let of_the_application = SchedulerConfig::default().shutdown_budget_ms;

    let started = Instant::now();
    let exit = std::thread::spawn(move || engine.shutdown_and_wait());
    while started.elapsed() < Duration::from_millis(of_the_application + 500) {
        assert!(!exit.is_finished(), "left the worker behind");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(release);

    exit.join().expect("no panic").expect("closed");
    dir.open().shutdown_and_wait().expect("the lock is free");
}

// SPEC-0007-R67: the steps after a failed one still run, down to the lock.
#[test]
fn failed_step_does_not_end_the_exit() {
    let dir = Scratch::new("failed-step");
    let engine = dir.open();
    let state = Arc::clone(&engine.inner);
    let poisoned = std::thread::spawn(move || {
        let _slot = state.watch_worker.lock();
        panic!("poisons the lock");
    });
    assert!(poisoned.join().is_err());
    *engine
        .inner
        .watch_worker
        .lock()
        .unwrap_or_else(PoisonError::into_inner) =
        Some(std::thread::spawn(|| panic!("a worker that failed")));

    let events = capture(|| engine.shutdown().expect("shutdown"));

    let steps = named(&events, "index.shutdown");
    assert_eq!(
        steps.last().and_then(|step| step.get("step")),
        Some("store")
    );
    dir.open().shutdown().expect("the lock is free");
}

// SPEC-0007-R67: while the writer runs, no other process may open the store.
#[test]
fn lock_is_kept_when_the_writer_does_not_end() {
    let dir = Scratch::new("lock-kept");
    let (parked_sender, parked) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let armed = Arc::new(AtomicBool::new(false));
    let (hook, released) = (Arc::clone(&armed), Mutex::new(released));
    let store = Store::open_with(
        StoreConfig::new(dir.data()),
        Arc::new(VolumeDiskSpace::new(dir.data())),
        TestHooks {
            before_commit: Some(Arc::new(move || {
                if hook.swap(false, Ordering::SeqCst) {
                    let _ = parked_sender.send(());
                    let _ = released.lock().expect("lock").recv();
                }
            })),
            stop_limit: Some(Duration::from_millis(50)),
            ..TestHooks::default()
        },
    )
    .expect("store");
    let lock = InstanceLock::acquire(&dir.data()).expect("lock");
    armed.store(true, Ordering::SeqCst);
    let _pending = store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: "removed-at-the-exit".into(),
        })
        .expect("submit");
    parked.recv().expect("the writer is inside its commit");

    let kept = close_store(store.clone(), Deadline::after(Duration::ZERO), Some(lock));

    assert!(kept.is_some());
    assert!(InstanceLock::acquire(&dir.data()).is_err(), "still held");
    drop(release);
    let left = close_store(store, Deadline::after(Duration::from_secs(60)), kept);
    assert!(left.is_none());
    assert!(
        InstanceLock::acquire(&dir.data()).is_ok(),
        "released with the writer"
    );
}

// SPEC-0007-R66: the next start finishes a removal that an exit stopped.
#[test]
fn stopped_folder_removal_is_finished_after_reopen() {
    let dir = Scratch::new("removal-reopen");
    let (removed, kept) = (dir.folder("removed", 3), dir.folder("kept", 2));
    let engine = dir.open();
    engine.index_path(&removed).expect("index");
    engine.index_path(&kept).expect("index");
    assert_eq!(documents(&engine), 5);
    let id = root_id(&engine, &removed);
    write(&engine, WriteCommand::RecordRootRemoval { id });
    engine.shutdown().expect("shutdown");

    let engine = dir.open();

    assert_eq!(engine.list_roots().expect("roots").len(), 1);
    assert!(wait_until(
        || !root_removal_pending(&engine.inner).expect("read")
    ));
    assert_eq!(documents(&engine), 2, "only the files of the kept folder");
    engine.shutdown().expect("shutdown");
}

// SPEC-0007-R66: files of a folder inside the removed one belong to it as soon
// as the removal has let them go.
#[test]
fn folder_inside_a_recorded_removal_is_indexed() {
    let dir = Scratch::new("removal-inner");
    let (outer, inner) = (dir.folder("outer", 2), dir.folder("outer/inner", 3));
    let engine = dir.open();
    engine.index_path(&outer).expect("index");
    assert_eq!(documents(&engine), 5);
    let id = root_id(&engine, &outer);
    write(&engine, WriteCommand::RecordRootRemoval { id });
    let inner = engine.add_root(&inner).expect("root");

    finish_root_removals(&engine.inner);

    let owned = || {
        let roots = engine.list_roots().expect("roots");
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].id, inner.id);
        roots[0].documents
    };
    assert!(wait_until(|| owned() == 3), "{} files", owned());
    assert_eq!(documents(&engine), 3);
    engine.shutdown().expect("shutdown");
}

/// Gives every text the same vector.
struct ConstantEmbedder(ActiveModelDescriptor);

impl ConstantEmbedder {
    fn vector(&self) -> TaggedVector {
        TaggedVector {
            space_id: self.0.space_id.clone().unwrap_or_default(),
            parity_group: self.0.parity_group.clone(),
            modality: seeky_core::Modality::Text,
            values: vec![1.0, 0.0, 0.0, 0.0],
        }
    }
}

impl TextEmbedder for ConstantEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }
    fn dimension(&self) -> u32 {
        4
    }
    fn embed_query(&self, _text: &str) -> std::result::Result<TaggedVector, InferError> {
        Ok(self.vector())
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> std::result::Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|_| self.vector()).collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> std::result::Result<(), InferError> {
        Ok(())
    }
}

/// An engine whose model answers at once, and an unwatched folder in it with one
/// file that has no vector and no job.
fn engine_with_a_missing_vector(dir: &Scratch) -> (Engine, PathBuf, RootId) {
    let folder = canonical_local_root(&dir.folder("again", 0)).expect("folder");
    let descriptor = crate::test_model::fake_descriptor_for_cache_test();
    let engine = Engine::open_with_embedder_for_test(
        dir.config(),
        Arc::new(NoopEvents),
        Arc::new(ConstantEmbedder(descriptor)),
    )
    .expect("engine");
    let root = engine.add_root(&folder).expect("root");
    engine
        .set_root_watching(&root.id, false)
        .expect("unwatched");
    let text = "The note about the renewal of the annual contract.";
    write(
        &engine,
        WriteCommand::CommitFile {
            file: FileRecord {
                root_id: root.id.clone(),
                path: folder.join("note.txt"),
                title: "note".into(),
                ext: "txt".into(),
                size: text.len() as i64,
                modified: 1,
                modified_ns: 1,
                file_key: None,
                language: Some("en".into()),
                doc_context: None,
                lossy_replacements: 0,
                extract_recipe: None,
                content: text.into(),
            },
            passages: vec![PassageRecord {
                ordinal: 0,
                token_len: Some(10),
                text: text.into(),
                page: None,
                start: 0,
                end: text.len() as i64,
                locator: None,
                heading_path: None,
            }],
            jobs_done: Vec::new(),
        },
    );
    (engine, folder, root.id)
}

// SPEC-0007-R66: the jobs of a folder went with its removal; adding the folder
// again queues the vectors that its files still miss.
#[test]
fn folder_added_again_gets_its_missing_vectors() {
    let dir = Scratch::new("removal-vectors");
    let (engine, folder, id) = engine_with_a_missing_vector(&dir);
    write(&engine, WriteCommand::RecordRootRemoval { id });
    assert_eq!(embedded(&engine), 0);

    let again = engine.add_root(&folder).expect("root");

    assert_eq!(again.documents, 1, "its file is still there");
    assert!(
        wait_until(|| embedded(&engine) == 1),
        "the file gets its vector"
    );
    engine.shutdown().expect("shutdown");
}

// SPEC-0007-R66: a new model waits for the vectors of every file, also of those
// that a recorded removal takes away.
#[test]
fn finished_removal_lets_the_new_generation_take_over() {
    let dir = Scratch::new("removal-promotes");
    let (engine, _folder, id) = engine_with_a_missing_vector(&dir);
    let state = &engine.inner;
    queue_missing_work(state);
    assert!(wait_until(|| embedded(&engine) == 1));
    let mut descriptor = crate::test_model::fake_descriptor_for_cache_test();
    descriptor.space_id = Some("fake/next".into());
    ensure_semantic_generation(&state.store, &descriptor, analyzer_policy(state))
        .expect("generation");
    let building = || {
        let channels = state.store.generation_status().expect("status");
        channels.iter().any(|channel| channel.building.is_some())
    };
    write(&engine, WriteCommand::RecordRootRemoval { id });
    crate::generations::try_promote(&state.store).expect("not yet");
    assert!(building(), "a file of the folder has no new vector");

    finish_root_removals(state);

    assert!(wait_until(|| !building()));
    engine.shutdown().expect("shutdown");
}
