//! Applies a changed file-class switch off the caller's thread (SPEC-0008
//! R6 and R33).
//!
//! Turning source code or standalone images on queues the files already under
//! the roots; turning a class off removes its entries. Both grow with the
//! index, so the switch answers once the setting is durable and one worker
//! does the rest. The worker follows the live flag, never the request that
//! woke it: however often a switch moves, the last value wins. A sweep that a
//! shutdown interrupts needs no record of its own, because the next reconcile
//! compares the roots with the persisted setting (SPEC-0007-R27).
//!
//! The same worker applies changed exclusions (SPEC-0007-R70). Their sweep does
//! keep a record, because it also reaches a folder whose disk is not there.

use crate::exclusions::{
    ChangeError, ExclusionChange, RefusedExclusion, SWEEP_KEY, SavedExclusions,
};
use crate::indexing::FileClass;
use crate::indexing::scheduler::Scheduler;
use seeky_core::Root;
use seeky_store::{Store, WriteCommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Files removed per transaction: large enough to share the commit, small
/// enough that a lane's own commit does not wait long behind it.
const REMOVE_BATCH: usize = 32;
/// Files examined, and then queued in one transaction, at a time.
const ENQUEUE_BATCH: usize = 256;

pub(crate) struct ClassChanges {
    shared: Arc<Shared>,
    /// Keeps the persisted value and the live flag of a switch in one order.
    publishing: Mutex<()>,
}

struct Shared {
    store: Store,
    scheduler: Arc<Scheduler>,
    queue: Mutex<Queue>,
    settled: Condvar,
    /// Held by a test to keep the worker from starting a sweep.
    #[cfg(test)]
    gate: Mutex<()>,
}

#[derive(Default)]
struct Queue {
    pending: Vec<FileClass>,
    /// A change of the exclusions to apply, with the folders to read again
    /// afterwards because something was taken out of a list.
    exclusions: Option<HashSet<String>>,
    running: bool,
    stopping: bool,
}

impl Queue {
    fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.exclusions.is_none()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClassChanges {
    pub(crate) fn new(store: Store, scheduler: Arc<Scheduler>) -> Self {
        Self {
            shared: Arc::new(Shared {
                store,
                scheduler,
                queue: Mutex::default(),
                settled: Condvar::new(),
                #[cfg(test)]
                gate: Mutex::default(),
            }),
            publishing: Mutex::default(),
        }
    }

    /// Persist `enabled` under `key`, publish it to the lanes, and leave the
    /// index work to the worker.
    pub(crate) fn set(
        &self,
        class: FileClass,
        key: &str,
        enabled: bool,
    ) -> Result<(), seeky_store::StoreError> {
        let publishing = locked(&self.publishing);
        let value = if enabled { "1" } else { "0" };
        self.shared
            .store
            .writer()
            .submit(WriteCommand::Settings(vec![(
                key.to_owned(),
                value.to_owned(),
            )]))?
            .wait()?;
        match class {
            FileClass::Code => self.shared.scheduler.set_code_indexing(enabled),
            FileClass::Image => self.shared.scheduler.set_image_ocr(enabled),
            FileClass::Document => {}
        }
        drop(publishing);
        self.request(class);
        Ok(())
    }

    fn request(&self, class: FileClass) {
        let mut queue = locked(&self.shared.queue);
        if queue.stopping {
            return;
        }
        if !queue.pending.contains(&class) {
            queue.pending.push(class);
        }
        self.start(queue);
    }

    /// Save changed exclusions, put them in force, and leave the index work to
    /// the worker (SPEC-0007-R70). A refused change saves nothing.
    pub(crate) fn set_exclusions(
        &self,
        change: &ExclusionChange,
    ) -> Result<(SavedExclusions, Vec<RefusedExclusion>), ChangeError> {
        let live = self.shared.scheduler.live_exclusions();
        let changing = live.lock();
        let saved = SavedExclusions::read(&self.shared.store.read()?)?;
        let next = match saved.changed(change)? {
            Ok(next) => next,
            Err(refused) => return Ok((saved, refused)),
        };
        let mut writes = saved.writes(&next);
        if writes.is_empty() {
            return Ok((saved, Vec::new()));
        }
        writes.insert(0, sweep_pending(true));
        for write in writes {
            self.shared.store.writer().submit(write)?.wait()?;
        }
        live.publish(next.compile());
        if saved.is_unreadable() {
            // The jobs that waited for a readable list.
            self.shared
                .store
                .writer()
                .submit(WriteCommand::ReleaseDeferredJobs {
                    reason: seeky_core::JobErrorKind::Busy,
                })?
                .wait()?;
            self.shared.scheduler.wake();
        }
        drop(changing);
        self.request_exclusions(saved.loosened_in(&next));
        Ok((next, Vec::new()))
    }

    /// Finish a change of the exclusions that the last run could not. The
    /// reconcile of the open reads every folder again by itself.
    pub(crate) fn resume_exclusions(&self) -> Result<(), seeky_store::StoreError> {
        let pending = self.shared.store.read()?.get_setting(SWEEP_KEY)?;
        if pending.as_deref() == Some("1") {
            self.request_exclusions(Vec::new());
        }
        Ok(())
    }

    fn request_exclusions(&self, walk: Vec<String>) {
        let mut queue = locked(&self.shared.queue);
        if queue.stopping {
            return;
        }
        queue.exclusions.get_or_insert_default().extend(walk);
        self.start(queue);
    }

    /// Apply the switches that moved while the store's pages were unchecked
    /// (SPEC-0007-R64). The reconcile would miss a folder that is not there.
    pub(crate) fn page_check_passed(&self) {
        self.start(locked(&self.shared.queue));
    }

    fn start(&self, mut queue: MutexGuard<'_, Queue>) {
        if queue.running || queue.is_empty() || !self.shared.scheduler.pages_sound() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        match std::thread::Builder::new()
            .name("seeky-class-change".to_owned())
            .spawn(move || shared.run())
        {
            Ok(_) => queue.running = true,
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "class change worker did not start");
            }
        }
    }

    /// End the worker at its next batch boundary and refuse further work.
    pub(crate) fn stop(&self) {
        let mut queue = locked(&self.shared.queue);
        queue.stopping = true;
        queue.pending.clear();
        queue.exclusions = None;
    }

    /// Wait until no change is queued or running; false on timeout.
    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut queue = locked(&self.shared.queue);
        while queue.running || !queue.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            queue = self
                .shared
                .settled
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    #[cfg(test)]
    fn hold(&self) -> MutexGuard<'_, ()> {
        locked(&self.shared.gate)
    }
}

impl Shared {
    fn run(&self) {
        loop {
            #[cfg(test)]
            drop(locked(&self.gate));
            let class = {
                let mut queue = locked(&self.queue);
                if queue.is_empty() {
                    queue.running = false;
                    self.settled.notify_all();
                    return;
                }
                if let Some(walk) = queue.exclusions.take() {
                    drop(queue);
                    self.apply_exclusions(walk);
                    continue;
                }
                queue.pending.remove(0)
            };
            let started = Instant::now();
            let enabled = self.enabled(class);
            let outcome = if enabled {
                self.enqueue(class)
            } else {
                self.remove(class)
            };
            let class = class_label(class);
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            match outcome {
                Ok(files) => {
                    tracing::info!(class, enabled, files, elapsed_ms, "index.class_change");
                }
                Err(error) => {
                    tracing::warn!(class, enabled, elapsed_ms, error = %error, "index.class_change");
                }
            }
        }
    }

    /// Take out what the exclusions in force leave out, then read again the
    /// folders in `walk` and those that share files with a changed one.
    fn apply_exclusions(&self, mut walk: HashSet<String>) {
        let started = Instant::now();
        let outcome = self.remove_excluded(&mut walk);
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match outcome {
            Ok(files) => {
                tracing::info!(
                    files,
                    folders = walk.len(),
                    elapsed_ms,
                    "index.exclusions_change"
                );
            }
            Err(error) => {
                tracing::warn!(elapsed_ms, error = %error, "index.exclusions_change");
                // The walk finds the rest, and the next open tries again.
                self.scheduler
                    .start_reconcile(crate::indexing::ReconcileScope::All);
                return;
            }
        }
        for root_id in walk {
            self.scheduler
                .start_reconcile(crate::indexing::ReconcileScope::Root(root_id));
        }
    }

    fn remove_excluded(
        &self,
        walk: &mut HashSet<String>,
    ) -> Result<usize, seeky_store::StoreError> {
        let live = self.scheduler.live_exclusions();
        let mut removed = 0;
        loop {
            let set = live.current();
            let is_current = || Arc::ptr_eq(&set, &live.current());
            let roots = self.store.read()?.list_roots()?;
            for root in &roots {
                let rules = set.root(&root.id);
                if rules.blocked() {
                    continue;
                }
                let paths: Vec<String> = self
                    .store
                    .read()?
                    .known_rel_paths(&root.id)?
                    .into_iter()
                    .filter(|path| rules.excludes(path, false))
                    .collect();
                if paths.is_empty() {
                    continue;
                }
                // Another added folder that shares files with this one may
                // still want them.
                walk.extend(
                    roots
                        .iter()
                        .filter(|other| other.id != root.id && share_files(other, root))
                        .map(|other| other.id.clone()),
                );
                let gone = self.remove_paths(root, &paths, || is_current() && !self.stopping())?;
                removed += gone;
                self.scheduler
                    .on_paths_removed(&root.id, &paths.into_iter().take(gone).collect());
            }
            if self.stopping() {
                return Ok(removed);
            }
            let _changing = live.lock();
            if is_current() {
                self.store.writer().submit(sweep_pending(false))?.wait()?;
                return Ok(removed);
            }
        }
    }

    fn stopping(&self) -> bool {
        locked(&self.queue).stopping
    }

    /// Remove the paths in small transactions while `wanted` holds.
    fn remove_paths(
        &self,
        root: &Root,
        paths: &[String],
        wanted: impl Fn() -> bool,
    ) -> Result<usize, seeky_store::StoreError> {
        let mut removed = 0;
        for batch in paths.chunks(REMOVE_BATCH) {
            if !wanted() {
                break;
            }
            self.store
                .writer()
                .submit(WriteCommand::RemovePaths {
                    root_id: root.id.clone(),
                    rel_paths: batch.to_vec(),
                })?
                .wait()?;
            removed += batch.len();
        }
        Ok(removed)
    }

    fn enabled(&self, class: FileClass) -> bool {
        match class {
            FileClass::Code => self.scheduler.code_indexing(),
            FileClass::Image => self.scheduler.image_ocr(),
            FileClass::Document => true,
        }
    }

    /// Whether the sweep that began with `enabled` no longer applies. A moved
    /// switch has queued its class again, so stopping here loses nothing.
    fn superseded(&self, class: FileClass, enabled: bool) -> bool {
        self.enabled(class) != enabled || locked(&self.queue).stopping
    }

    /// Queue the class's files already under the roots at background priority
    /// (SPEC-0007 band 4). Other classes are left alone.
    fn enqueue(&self, class: FileClass) -> Result<usize, seeky_store::StoreError> {
        let mut queued = 0;
        for root in self.store.read()?.list_roots()? {
            if self.superseded(class, true) {
                break;
            }
            let exclusions = self.scheduler.exclusions().root(&root.id);
            if exclusions.blocked() {
                continue;
            }
            let root_path = PathBuf::from(&root.path);
            let files: Vec<(PathBuf, seeky_core::RelPath)> =
                crate::indexer::scan_root(&root_path, &root_path, &exclusions)
                    .files
                    .into_iter()
                    .filter_map(|path| {
                        let rel_path = crate::indexer::relative_rel_path(&root_path, &path);
                        (rel_path.is_safe_root_relative()
                            && crate::indexing::class_of_rel_path(rel_path.as_str()) == Some(class))
                        .then_some((path, rel_path))
                    })
                    .collect();
            for batch in files.chunks(ENQUEUE_BATCH) {
                if self.superseded(class, true) {
                    return Ok(queued);
                }
                queued += self.enqueue_batch(&root, batch)?;
            }
        }
        Ok(queued)
    }

    fn enqueue_batch(
        &self,
        root: &Root,
        files: &[(PathBuf, seeky_core::RelPath)],
    ) -> Result<usize, seeky_store::StoreError> {
        let now = crate::indexing::now_ms();
        let mut queued = 0;
        let mut jobs = Vec::new();
        {
            let snapshot = self.store.read()?;
            let generation = snapshot
                .text()
                .filter(|text| text.space_key.is_some())
                .map(|text| text.generation);
            for (path, rel_path) in files {
                let Some(observed) = signature(path) else {
                    continue;
                };
                if snapshot.document_signature(path)? == Some(observed) {
                    continue;
                }
                jobs.extend(jobs_for(&root.id, rel_path, generation, now));
                queued += 1;
            }
        }
        if !jobs.is_empty() {
            self.store
                .writer()
                .submit(WriteCommand::EnqueueJobs(jobs))?
                .wait()?;
        }
        Ok(queued)
    }

    /// Remove every entry and every waiting job of the class. The store's own
    /// rows name them, so an unreadable folder or an offline root hides
    /// nothing and the disk is not walked.
    fn remove(&self, class: FileClass) -> Result<usize, seeky_store::StoreError> {
        let mut removed = 0;
        for root in self.store.read()?.list_roots()? {
            let paths: Vec<String> = self
                .store
                .read()?
                .known_rel_paths(&root.id)?
                .into_iter()
                .filter(|path| crate::indexing::class_of_rel_path(path) == Some(class))
                .collect();
            removed += self.remove_paths(&root, &paths, || !self.superseded(class, false))?;
        }
        Ok(removed)
    }
}

fn sweep_pending(pending: bool) -> WriteCommand {
    let value = if pending { "1" } else { "0" };
    WriteCommand::Settings(vec![(SWEEP_KEY.to_owned(), value.to_owned())])
}

/// Whether one of two added folders lies in the other.
fn share_files(one: &Root, other: &Root) -> bool {
    let (one, other) = (Path::new(&one.path), Path::new(&other.path));
    one.starts_with(other) || other.starts_with(one)
}

fn signature(path: &Path) -> Option<seeky_core::FileSignature> {
    let metadata = std::fs::metadata(path).ok()?;
    metadata
        .is_file()
        .then(|| seeky_core::FileSignature::from_metadata(&metadata))
}

fn class_label(class: FileClass) -> &'static str {
    match class {
        FileClass::Document => "document",
        FileClass::Code => "code",
        FileClass::Image => "image",
    }
}

/// One file's background jobs: the fast lane, and the semantic lane when a
/// text generation has a space (SPEC-0007 §5.2).
fn jobs_for(
    root_id: &str,
    rel_path: &seeky_core::RelPath,
    generation: Option<seeky_core::GenerationId>,
    now_ms: i64,
) -> impl Iterator<Item = seeky_core::NewJob> {
    let trigger = seeky_core::JobTrigger::BulkScan;
    let priority = seeky_core::band_for_change(trigger, now_ms, None, None);
    let job = seeky_core::NewJob {
        root_id: root_id.to_owned(),
        rel_path: rel_path.clone(),
        lane: seeky_core::Lane::Fast,
        trigger,
        priority,
        generation: seeky_core::GenerationId(0),
        enqueued_at_ms: now_ms,
    };
    let semantic = generation.map(|generation| seeky_core::NewJob {
        lane: seeky_core::Lane::Semantic,
        generation,
        ..job.clone()
    });
    std::iter::once(job).chain(semantic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, EngineConfig, EngineEvents, GovernorMode, IndexHealth, IndexProgress};

    struct NoopEvents;
    impl EngineEvents for NoopEvents {
        fn index_progress(&self, _progress: &IndexProgress) {}
        fn index_health(&self, _health: &IndexHealth) {}
    }

    const PATIENCE: Duration = Duration::from_secs(30);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-class-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(directory.join("corpus")).expect("scratch dir");
            Self(directory)
        }

        /// `files` source files and one document, indexed with the class on.
        fn indexed(&self, files: usize) -> Engine {
            std::fs::write(self.corpus().join("note.txt"), "the annual budget note")
                .expect("document");
            for index in 0..files {
                std::fs::write(
                    self.corpus().join(format!("source_{index}.rs")),
                    format!("fn number_{index}() {{ let value = {index}; }}\n"),
                )
                .expect("source");
            }
            let engine = self.open();
            engine.set_code_indexing(true).expect("switch on");
            assert!(engine.class_changes().wait(PATIENCE));
            engine.index_path(&self.corpus()).expect("index");
            assert_eq!(source_rows(&engine), files);
            engine
        }

        fn open(&self) -> Engine {
            let config = EngineConfig {
                data_dir: self.0.join("data"),
                resource_dir: None,
            };
            Engine::open_lexical_for_test(config, Arc::new(NoopEvents)).expect("engine")
        }

        fn corpus(&self) -> PathBuf {
            self.0.join("corpus")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn source_rows(engine: &Engine) -> usize {
        let snapshot = engine.class_changes().shared.store.read().expect("read");
        let root = snapshot.list_roots().expect("roots").remove(0);
        snapshot
            .file_paths_under_root(&root.id)
            .expect("paths")
            .iter()
            .filter(|path| path.ends_with(".rs"))
            .count()
    }

    // SPEC-0008-R6: the switch answers once its value is durable and live; the
    // entries follow.
    #[test]
    fn class_toggle_returns_before_the_sweep() {
        let scratch = Scratch::new("returns-first");
        let engine = scratch.indexed(3);
        let held = engine.class_changes().hold();
        assert!(!engine.set_code_indexing(false).expect("switch off"));
        assert!(!engine.code_indexing());
        assert_eq!(source_rows(&engine), 3, "the sweep has not started");
        drop(held);
        assert!(engine.class_changes().wait(PATIENCE));
        assert_eq!(source_rows(&engine), 0);
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0008-R6: requests that arrive while the worker is busy collapse
    // into the value the switch ends on.
    #[test]
    fn last_class_toggle_wins() {
        let scratch = Scratch::new("last-wins");
        let engine = scratch.indexed(3);
        let held = engine.class_changes().hold();
        for enabled in [false, true, false, true] {
            engine.set_code_indexing(enabled).expect("switch");
        }
        drop(held);
        assert!(engine.class_changes().wait(PATIENCE));
        assert_eq!(source_rows(&engine), 3, "the switch ended on");

        let held = engine.class_changes().hold();
        for enabled in [false, true, false] {
            engine.set_code_indexing(enabled).expect("switch");
        }
        drop(held);
        assert!(engine.class_changes().wait(PATIENCE));
        assert_eq!(source_rows(&engine), 0, "the switch ended off");
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0008-R6: a shutdown before the sweep loses nothing.
    #[test]
    fn interrupted_class_sweep_is_finished_by_the_next_reconcile() {
        let scratch = Scratch::new("interrupted");
        let engine = scratch.indexed(3);
        let held = engine.class_changes().hold();
        engine.set_code_indexing(false).expect("switch off");
        engine.clone().shutdown().expect("shutdown");
        drop(held);
        assert!(engine.class_changes().wait(PATIENCE));
        drop(engine);

        let engine = scratch.open();
        assert!(!engine.code_indexing(), "the setting is durable");
        let _ = engine.index_control().wait_for_reconcile(PATIENCE);
        assert_eq!(source_rows(&engine), 0);
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0008-R6: files share a transaction, so a sweep does not queue one
    // commit per file ahead of the lanes.
    #[test]
    fn class_removal_batches_writes() {
        let scratch = Scratch::new("batches");
        let files = REMOVE_BATCH + 8;
        let engine = scratch.indexed(files);
        engine
            .index_control()
            .set_mode(GovernorMode::Paused)
            .expect("pause");
        assert!(engine.wait_for_backfills_for_test(PATIENCE));
        let before = engine.store_commit_seq_for_test().0;
        engine.set_code_indexing(false).expect("switch off");
        assert!(engine.class_changes().wait(PATIENCE));
        let commits = engine.store_commit_seq_for_test().0 - before;
        assert_eq!(source_rows(&engine), 0);
        assert!(commits <= 3, "{commits} commits for {files} files");
        engine.shutdown().expect("shutdown");
    }

    // SPEC-0008-R6: the store's rows name what to remove, so files that the
    // disk no longer shows go too.
    #[test]
    fn class_removal_reaches_an_offline_root() {
        let scratch = Scratch::new("offline");
        let engine = scratch.indexed(2);
        std::fs::remove_dir_all(scratch.corpus()).expect("take the root offline");
        engine.set_code_indexing(false).expect("switch off");
        assert!(engine.class_changes().wait(PATIENCE));
        assert_eq!(source_rows(&engine), 0);
        engine.shutdown().expect("shutdown");
    }
}
