//! An exit with a limit (ADR-0099, SPEC-0006-R68, R69).
//!
//! The hooks make the writer hang exactly where a test needs it, so nothing
//! here waits for time to pass.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_core::{EntityKind, GenerationId, JobId, JobTrigger, Lane, NewJob, RelPath};
use seeky_store::{
    Pending, SavedList, Store, StoreConfig, StoreError, StoreShutdown, TestHooks, WriteCommand,
};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ENDLESS_READ: &str = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n)
     SELECT COUNT(*) FROM n;";
const ENDLESS_WRITE: &str = "INSERT OR REPLACE INTO store_meta(key, value)
     WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n)
     SELECT 'endless', x FROM n;";
const ENDLESS_ROWS: &str = "SELECT COUNT(*) FROM store_meta WHERE key = 'endless'";

/// Far more than any test needs, for exits that must not stop the writer.
const LONG: Duration = Duration::from_secs(600);

/// Longer than the shipped 5 s from the stop to the return. A test that expects
/// the writer to end must not fail because the disk of the machine stalls.
const SLOW_DISK: Duration = Duration::from_secs(60);

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;
type Reply = Pending<seeky_core::ChangeSeq>;

struct World {
    dir: TestDir,
    store: Store,
    /// What the next commits run first.
    sql: Arc<Mutex<VecDeque<Option<&'static str>>>>,
    /// Told when a commit is about to run such a statement.
    running: Receiver<()>,
    /// Whether the next commit waits for `release`.
    park: Arc<AtomicBool>,
    parked: Receiver<()>,
    release: Sender<()>,
}

impl World {
    fn new() -> Outcome<Self> {
        Self::with(|_, _| {})
    }

    fn with(change: impl FnOnce(&mut StoreConfig, &mut TestHooks)) -> Outcome<Self> {
        let dir = TestDir::new()?;
        let sql: Arc<Mutex<VecDeque<Option<&'static str>>>> = Arc::default();
        let park = Arc::new(AtomicBool::new(false));
        let (parked_sender, parked) = channel();
        let (running_sender, running) = channel();
        let (release, released) = channel();
        let (sql_hook, park_hook) = (Arc::clone(&sql), Arc::clone(&park));
        let released = Mutex::new(released);
        let mut hooks = TestHooks {
            before_commit: Some(Arc::new(move || {
                if park_hook.swap(false, Ordering::SeqCst) {
                    let _ = parked_sender.send(());
                    let _ = released.lock().unwrap().recv();
                }
            })),
            before_commit_sql: Some(Arc::new(move || {
                let sql = sql_hook.lock().unwrap().pop_front().flatten()?;
                let _ = running_sender.send(());
                Some(sql.to_owned())
            })),
            stop_limit: Some(SLOW_DISK),
            ..TestHooks::default()
        };
        let mut config = common::config(&dir);
        change(&mut config, &mut hooks);
        let store = Store::open_with(config, common::disk(), hooks)?;
        Ok(Self {
            dir,
            store,
            sql,
            running,
            park,
            parked,
            release,
        })
    }

    fn folder(&self, name: &str) -> Outcome<(String, PathBuf)> {
        let path = self.dir.join(name);
        std::fs::create_dir_all(&path)?;
        Ok((common::add_root(&self.store, &path)?, path))
    }

    /// Hold the writer inside a transaction until [`Self::release`].
    fn park(&self) -> Outcome<()> {
        self.park.store(true, Ordering::SeqCst);
        self.store.writer().submit(setting("parked", "1"))?;
        self.parked.recv()?;
        Ok(())
    }

    /// Returns with the writer in the middle of a statement without end, in the
    /// transaction of all `commands`.
    fn hang_in(&self, sql: &'static str, commands: Vec<WriteCommand>) -> Outcome<Vec<Reply>> {
        self.park()?;
        let writer = self.store.writer();
        let replies = commands
            .into_iter()
            .map(|command| writer.submit(command))
            .collect::<Result<_, _>>()?;
        self.sql.lock().unwrap().extend([None, Some(sql)]);
        self.release.send(())?;
        self.running.recv()?;
        Ok(replies)
    }

    fn reopen(&self) -> Result<Store, StoreError> {
        common::open(&self.dir)
    }

    fn count(&self, sql: &str) -> i64 {
        raw(&self.dir).query_row(sql, [], |row| row.get(0)).unwrap()
    }
}

fn setting(key: &str, value: &str) -> WriteCommand {
    WriteCommand::Settings(vec![(key.to_owned(), value.to_owned())])
}

fn file(root: &str, folder: &Path, name: &str, jobs_done: Vec<JobId>) -> WriteCommand {
    let body = format!("alpha in {name}\nbeta");
    WriteCommand::CommitFile {
        file: common::file_record(root, &folder.join(name), name, &body),
        passages: common::passages(&body),
        jobs_done,
    }
}

fn job(root: &str, name: &str) -> NewJob {
    NewJob {
        root_id: root.to_owned(),
        rel_path: RelPath(name.to_owned()),
        lane: Lane::Fast,
        trigger: JobTrigger::Watcher,
        priority: 2,
        generation: GenerationId(0),
        enqueued_at_ms: 1,
    }
}

fn refused(reply: Reply) -> bool {
    matches!(reply.wait(), Err(StoreError::WriterClosed))
}

fn stored(store: &Store, key: &str) -> Option<String> {
    store.read().unwrap().get_setting(key).unwrap()
}

#[test]
fn shutdown_stops_a_statement_that_never_ends() -> TestResult {
    // SPEC-0006-R68: whether it reads or writes, and also outside a batch.
    for sql in [ENDLESS_READ, ENDLESS_WRITE] {
        let world = World::new()?;
        let (root, folder) = world.folder("corpus")?;
        let replies = world.hang_in(sql, vec![file(&root, &folder, "a.txt", Vec::new())])?;
        let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
        assert_eq!(outcome, StoreShutdown::Stopped);
        assert!(replies.into_iter().all(refused));
        assert_eq!(world.count("SELECT COUNT(*) FROM files"), 0);
        assert_eq!(world.count(ENDLESS_ROWS), 0);
    }
    Ok(())
}

#[test]
fn stopped_batch_loses_no_committed_data() -> TestResult {
    // SPEC-0006-R68: the work of the batch is still to be done, and what was
    // there before is sound.
    let world = World::new()?;
    let (root, folder) = world.folder("corpus")?;
    for name in ["a.txt", "b.txt", "c.txt"] {
        world
            .store
            .writer()
            .submit(file(&root, &folder, name, Vec::new()))?
            .wait()?;
    }
    world
        .store
        .writer()
        .submit(WriteCommand::EnqueueJobs(vec![job(&root, "d.txt")]))?
        .wait()?;
    let snapshot = world.store.read()?;
    let id = snapshot.job_ids_for_path(&root, "d.txt")?[0];
    let removed = snapshot.file_ids_under_path(&root, &folder.join("a.txt"))?[0];
    let commit_seq = snapshot.commit_seq();
    drop(snapshot);
    let replies = world.hang_in(
        ENDLESS_WRITE,
        vec![
            file(&root, &folder, "d.txt", vec![id]),
            WriteCommand::DeleteFile(removed),
        ],
    )?;
    let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
    assert_eq!(outcome, StoreShutdown::Stopped);
    assert!(replies.into_iter().all(refused));

    let check: String =
        raw(&world.dir).query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    assert_eq!(check, "ok");
    let store = world.reopen()?;
    let snapshot = store.read()?;
    assert_eq!(common::lexical_ids(&snapshot, "alpha", 10)?.len(), 3);
    assert_eq!(snapshot.ready_jobs(Lane::Fast, None, 10)?.len(), 1);
    // The commit that was held up is the only one since.
    assert_eq!(snapshot.commit_seq().0, commit_seq.0 + 1);
    Ok(())
}

#[test]
fn user_writes_survive_a_stopped_batch() -> TestResult {
    // SPEC-0006-R68: in the batch that is stopped, and behind it.
    let world = World::new()?;
    let (root, folder) = world.folder("corpus")?;
    let added = world.dir.join("added").to_string_lossy().into_owned();
    let mut replies = world.hang_in(
        ENDLESS_WRITE,
        vec![
            file(&root, &folder, "a.txt", Vec::new()),
            setting("in the batch", "1"),
            WriteCommand::AddRoot {
                path: added.clone(),
            },
            WriteCommand::SetRootWatching {
                id: root.clone(),
                enabled: false,
            },
            WriteCommand::SetRootExclusions {
                id: root.clone(),
                subfolders: vec!["old".to_owned()],
            },
        ],
    )?;
    let writer = world.store.writer();
    let many = (0..600).map(|n| job(&root, &format!("{n}.txt"))).collect();
    replies.push(writer.submit(setting("behind it", "1"))?);
    replies.push(writer.submit(WriteCommand::EnqueueJobs(vec![job(&root, "asked.txt")]))?);
    // A resume or a backfill, which come again.
    replies.push(writer.submit(WriteCommand::EnqueueJobs(many))?);
    let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
    assert_eq!(outcome, StoreShutdown::Stopped);
    let done: Vec<bool> = replies.into_iter().map(|reply| !refused(reply)).collect();
    assert_eq!(done, [false, true, true, true, true, true, true, false]);

    let store = world.reopen()?;
    assert_eq!(stored(&store, "in the batch").as_deref(), Some("1"));
    assert_eq!(stored(&store, "behind it").as_deref(), Some("1"));
    let snapshot = store.read()?;
    assert!(snapshot.get_root_by_path(&added)?.is_some());
    assert!(!snapshot.get_root(&root)?.unwrap().watch_enabled);
    let excluded = SavedList::Entries(vec!["old".to_owned()]);
    assert!(snapshot.root_exclusions()?.contains(&(root, excluded)));
    let jobs = snapshot.ready_jobs(Lane::Fast, None, 1_000)?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 0);
    Ok(())
}

#[test]
fn stopped_folder_removal_is_recorded() -> TestResult {
    // SPEC-0006-R69: the removal in the batch and the one behind it, but not one
    // that had failed.
    let world = World::new()?;
    let (first, folder) = world.folder("first")?;
    let (second, _) = world.folder("second")?;
    let (kept, _) = world.folder("kept")?;
    world
        .store
        .writer()
        .submit(file(&first, &folder, "a.txt", Vec::new()))?
        .wait()?;
    let remove = |id: &str| WriteCommand::RemoveRoot { id: id.to_owned() };
    let mut replies = world.hang_in(ENDLESS_READ, vec![remove("unknown"), remove(&first)])?;
    replies.push(world.store.writer().submit(remove(&second))?);
    let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
    assert_eq!(outcome, StoreShutdown::Stopped);
    let mut replies = replies.into_iter().map(Pending::wait);
    assert!(matches!(
        replies.next(),
        Some(Err(StoreError::NotFound(EntityKind::Root)))
    ));
    assert!(replies.all(|reply| reply.is_ok()));
    assert_eq!(
        world.count("SELECT COUNT(*) FROM store_meta WHERE key LIKE 'root_removal:%'"),
        2
    );
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 1);

    let store = world.reopen()?;
    let listed = store.read()?.list_roots()?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, kept);
    while store.read()?.root_removal_pending()? {
        store
            .writer()
            .submit(WriteCommand::FinishRootRemovals { max_passages: 1 })?
            .wait()?;
    }
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 0);
    assert_eq!(world.count("SELECT COUNT(*) FROM roots"), 1);
    Ok(())
}

#[test]
fn exit_commands_are_applied_in_order() -> TestResult {
    // SPEC-0006-R68: the last word on each folder and setting is the last one
    // submitted.
    let world = World::new()?;
    let (again, folder) = world.folder("removed and added")?;
    let gone = world.dir.join("added and removed");
    let gone = gone.to_string_lossy().into_owned();
    world
        .store
        .writer()
        .submit(file(&again, &folder, "a.txt", Vec::new()))?
        .wait()?;
    let gone_id = {
        // An id depends on the path only.
        let writer = world.store.writer();
        writer
            .submit(WriteCommand::AddRoot { path: gone.clone() })?
            .wait()?;
        let id = world.store.read()?.get_root_by_path(&gone)?.unwrap().id;
        writer
            .submit(WriteCommand::RemoveRoot { id: id.clone() })?
            .wait()?;
        id
    };
    let mut replies = world.hang_in(
        ENDLESS_WRITE,
        vec![
            WriteCommand::RemoveRoot { id: again.clone() },
            WriteCommand::AddRoot { path: gone },
            setting("key", "1"),
        ],
    )?;
    for command in [
        WriteCommand::AddRoot {
            path: folder.to_string_lossy().into_owned(),
        },
        WriteCommand::RemoveRoot { id: gone_id },
        setting("key", "2"),
    ] {
        replies.push(world.store.writer().submit(command)?);
    }
    let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
    assert_eq!(outcome, StoreShutdown::Stopped);
    for reply in replies {
        reply.wait()?;
    }
    let store = world.reopen()?;
    let listed = store.read()?.list_roots()?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, again);
    assert_eq!(stored(&store, "key").as_deref(), Some("2"));
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 1);
    Ok(())
}

#[test]
fn short_batch_is_finished_not_stopped() -> TestResult {
    // SPEC-0006-R68: within the grace nothing is lost, and the stamp is written.
    let world = World::new()?;
    let (root, folder) = world.folder("corpus")?;
    world.park()?;
    let replies = ["a.txt", "b.txt"].map(|name| {
        world
            .store
            .writer()
            .submit(file(&root, &folder, name, Vec::new()))
    });
    let store = world.store.clone();
    let exit = std::thread::spawn(move || store.shutdown_within(LONG));
    world.release.send(())?;
    assert_eq!(exit.join().unwrap()?, StoreShutdown::Drained);
    for reply in replies {
        reply?.wait()?;
    }
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 2);
    assert!(world.dir.data_dir().join(".clean-shutdown").exists());
    Ok(())
}

#[test]
fn shutdown_does_not_block_on_a_full_queue() -> TestResult {
    // SPEC-0006-R68: neither with a writer that goes on nor with one that hangs.
    for (sql, grace) in [(None, LONG), (Some(ENDLESS_READ), Duration::ZERO)] {
        let world = World::with(|config, _| config.writer_queue = 1)?;
        let (root, folder) = world.folder("corpus")?;
        world.park()?;
        let queued = world
            .store
            .writer()
            .submit(file(&root, &folder, "a.txt", Vec::new()))?;
        world.sql.lock().unwrap().push_back(sql);
        let store = world.store.clone();
        let exit = std::thread::spawn(move || store.shutdown_within(grace));
        world.release.send(())?;
        let outcome = exit.join().unwrap()?;
        if sql.is_some() {
            assert_eq!(outcome, StoreShutdown::Stopped);
            assert!(refused(queued));
        } else {
            assert_eq!(outcome, StoreShutdown::Drained);
            queued.wait()?;
        }
    }
    Ok(())
}

#[test]
fn shutdown_with_a_held_reader_is_bounded() -> TestResult {
    // SPEC-0006-R68: a checkpoint waits for the reader for 25 s, but no longer
    // than the exit does.
    let world = World::new()?;
    let (root, folder) = world.folder("corpus")?;
    let reader = world.store.read()?;
    world
        .store
        .writer()
        .submit(file(&root, &folder, "a.txt", Vec::new()))?
        .wait()?;
    let started = Instant::now();
    let outcome = world
        .store
        .clone()
        .shutdown_within(Duration::from_millis(50))?;
    assert_eq!(outcome, StoreShutdown::Stopped);
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(
        !world.dir.data_dir().join(".clean-shutdown").exists(),
        "the reader keeps the log"
    );
    drop(reader);
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 1);
    Ok(())
}

#[test]
fn shutdown_returns_when_the_writer_does_not_end() -> TestResult {
    // SPEC-0006-R68: as when the disk does not answer.
    let world = World::with(|_, hooks| hooks.stop_limit = Some(Duration::from_millis(20)))?;
    let (root, folder) = world.folder("corpus")?;
    world.park()?;
    let queued = world
        .store
        .writer()
        .submit(file(&root, &folder, "a.txt", Vec::new()))?;
    let stamp = world.dir.data_dir().join(".clean-shutdown");
    std::fs::write(&stamp, "from before")?;
    let outcome = world.store.clone().shutdown_within(Duration::ZERO)?;
    assert_eq!(outcome, StoreShutdown::StillRunning);
    assert!(!stamp.exists());

    // It ends when it can, and begins nothing more.
    world.release.send(())?;
    world.store.clone().shutdown()?;
    assert!(refused(queued));
    assert_eq!(world.count("SELECT COUNT(*) FROM files"), 0);
    assert_eq!(stored(&world.reopen()?, "parked").as_deref(), Some("1"));
    Ok(())
}
