//! How an exit ends the writer (ADR-0099, SPEC-0006-R68).
//!
//! Almost everything the writer is given can be done again: a job stays pending
//! until the transaction that completes it. An exit that has waited long enough
//! therefore stops the writer, and keeps only what the user would have to
//! repeat.

use crate::{StoreInner, WriteCommand, history};
use rusqlite::Connection;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;
use std::time::Duration;

/// How [`crate::Store::shutdown_within`] ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum StoreShutdown {
    /// Every command was applied.
    Drained,
    /// Indexing work was dropped, to be done again after the next open. What the
    /// user asked for is applied or, for the removal of a folder, noted.
    Stopped,
    /// The writer did not end in time and may still write. The data directory
    /// must stay locked until the process ends.
    StillRunning,
}

/// The writer thread, and a channel that closes when it ends.
pub(crate) struct WriterThread {
    pub(crate) handle: JoinHandle<()>,
    pub(crate) done: Receiver<()>,
}

/// Longest time from the stop to the return of the exit.
pub(crate) const STOP_LIMIT: Duration = Duration::from_secs(5);

/// A larger `EnqueueJobs` comes from a resume or a backfill, which queue the
/// same jobs again.
const MOST_JOBS_OF_A_REQUEST: usize = 512;

/// Virtual machine steps between two looks at the flag.
const STEPS_BETWEEN_LOOKS: std::ffi::c_int = 1_000;

/// What the exit still applies of a command that it stopped or found in the
/// queue. `None` abandons the command: something else does the work again.
///
/// Never abandon what only the user can repeat, and keep nothing that is long:
/// what this returns cannot be stopped.
pub(crate) fn kept(command: WriteCommand) -> Option<WriteCommand> {
    match command {
        WriteCommand::Settings(_)
        | WriteCommand::AddRoot { .. }
        | WriteCommand::SetRootWatching { .. }
        | WriteCommand::SetRootExclusions { .. }
        | WriteCommand::InvalidateInstance(_) => Some(command),
        WriteCommand::EnqueueJobs(ref jobs) => {
            (jobs.len() <= MOST_JOBS_OF_A_REQUEST).then_some(command)
        }
        // Too long to finish: noted, and done after the next open.
        WriteCommand::RemoveRoot { id } | WriteCommand::RecordRootRemoval { id } => {
            Some(WriteCommand::RecordRootRemoval { id })
        }
        WriteCommand::CommitFile { .. }
        | WriteCommand::CommitFileWithCoverage { .. }
        | WriteCommand::CommitFileSegment { .. }
        | WriteCommand::CommitEmbeddings { .. }
        | WriteCommand::CacheEmbeddings { .. }
        | WriteCommand::CommitOcr(_)
        | WriteCommand::RepairOcrDocContext(_)
        | WriteCommand::MarkOcrDocContextRepaired
        | WriteCommand::PrepareEncodingBackfill { .. }
        | WriteCommand::MarkEncodingBackfillDone
        | WriteCommand::MarkShortDocumentBackfillDone
        | WriteCommand::RepairFileIdentities { .. }
        | WriteCommand::DeleteFile(_)
        | WriteCommand::RemovePath { .. }
        | WriteCommand::RemovePaths { .. }
        | WriteCommand::RenameFile { .. }
        | WriteCommand::MoveFile { .. }
        | WriteCommand::RenamePrefix { .. }
        | WriteCommand::RecordRootExtractRecipes { .. }
        | WriteCommand::PruneJobs { .. }
        | WriteCommand::PruneDeadRows
        | WriteCommand::RemoveDataVectors { .. }
        | WriteCommand::UpgradeSchema
        | WriteCommand::FinishJob { .. }
        | WriteCommand::DeferJob { .. }
        | WriteCommand::ReleaseDeferredJobs { .. }
        | WriteCommand::BeginGeneration(_)
        | WriteCommand::Promote(_)
        | WriteCommand::Abandon(_)
        | WriteCommand::CollectGarbage
        | WriteCommand::SweepCacheOrphans { .. }
        | WriteCommand::RebuildLexical
        | WriteCommand::RebuildLexicalInstance(_)
        | WriteCommand::RebuildInvalidExternal
        | WriteCommand::ReplayOutbox
        | WriteCommand::FinishRootRemovals { .. }
        | WriteCommand::MergeLexical { .. }
        | WriteCommand::IncrementalVacuum { .. }
        | WriteCommand::ShrinkMemory
        | WriteCommand::WarmHighDf { .. }
        | WriteCommand::StampClean => None,
    }
}

/// Whether the writer is to stop, and whether what it does now may be stopped.
#[derive(Debug, Default)]
pub(crate) struct ExitSignal {
    stopping: AtomicBool,
    stoppable: AtomicBool,
}

impl ExitSignal {
    /// End the statement in flight, and begin no work that can be done again.
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Only the writer thread calls this, around work that it may lose.
    pub(crate) fn allow_stop(&self, stoppable: bool) {
        self.stoppable.store(stoppable, Ordering::SeqCst);
    }

    /// Whether what the writer does now has to end.
    pub(crate) fn stopped(&self) -> bool {
        self.stopping() && self.stoppable.load(Ordering::SeqCst)
    }

    /// Let the signal end statements of the writer's connection.
    ///
    /// The handler runs on the thread that runs the statement. So, unlike
    /// `sqlite3_interrupt`, it is not lost between two statements, and it cannot
    /// end a statement that must finish.
    pub(crate) fn watch(self: &Arc<Self>, conn: &mut Connection) -> rusqlite::Result<()> {
        let signal = Arc::clone(self);
        conn.progress_handler(STEPS_BETWEEN_LOOKS, Some(move || signal.stopped()))
    }
}

/// What is left to do to the files once the writer's connection is closed.
pub(crate) fn finish_files(inner: &StoreInner) {
    inner.readers.close_idle();
    let db_path = inner.data_dir.join("seeky.db");
    // If SQLite's last-connection checkpoint could not run, try without
    // waiting for a surviving reader. A pinned WAL prevents the stamp.
    if crate::has_non_empty_wal(&db_path)
        && let Ok(connection) = crate::open_write_connection(&db_path)
    {
        history::checkpoint_truncate_once(&connection);
    }
    // SPEC-0002-R55 requires a post-shutdown byte scan of the database. An
    // 8 KiB page can keep a pre-delete row image in a page split, which
    // `secure_delete` alone does not rewrite. Rebuilding only the small
    // history table (and freeing the old pages under secure_delete) removes
    // that image without a full-database VACUUM or its 2x disk requirement.
    if inner.history_deleted.load(Ordering::SeqCst)
        && let Ok(connection) = crate::open_write_connection(&db_path)
    {
        let _ = history::rebuild_storage(&connection);
        history::checkpoint_truncate(&connection, &|| inner.exit.stopping());
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{
        FileRecord, PassageRecord, Store, StoreConfig, StoreMessage, TestHooks, VolumeDiskSpace,
    };
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::channel;

    type Slot = Arc<OnceLock<Arc<ExitSignal>>>;

    fn open(dir: &tempfile::TempDir, before_command: impl Fn() + Send + Sync + 'static) -> Store {
        Store::open_with(
            StoreConfig {
                // Whatever waits is one batch.
                max_batch_units: usize::MAX,
                max_batch_ms: u64::MAX,
                ..StoreConfig::new(dir.path())
            },
            Arc::new(VolumeDiskSpace::new(dir.path())),
            TestHooks {
                before_command: Some(Arc::new(before_command)),
                ..TestHooks::default()
            },
        )
        .unwrap()
    }

    fn setting(key: &str) -> WriteCommand {
        WriteCommand::Settings(vec![(key.to_owned(), "1".to_owned())])
    }

    // SPEC-0006-R68: FTS5 writes the files of the batch when a savepoint begins.
    // SQLite may give up the transaction there, and the next savepoint would
    // begin and commit one of its own.
    #[test]
    fn stop_during_a_savepoint_flush_commits_nothing() {
        const FILES: usize = 3;
        let dir = tempfile::tempdir().unwrap();
        let slot = Slot::default();
        let commands = Arc::new(AtomicUsize::new(0));
        let (hold, held) = channel::<()>();
        let (entered_sender, entered) = channel();
        let (signal, seen) = (Arc::clone(&slot), Arc::clone(&commands));
        let held = std::sync::Mutex::new(held);
        let store = open(&dir, move || {
            match seen.fetch_add(1, Ordering::SeqCst) {
                // The files queue up behind the folder and become one batch.
                0 => {
                    entered_sender.send(()).unwrap();
                    held.lock().unwrap().recv().unwrap();
                }
                FILES => signal.get().unwrap().stop(),
                _ => {}
            }
        });
        slot.set(Arc::clone(&store.inner.exit)).unwrap();
        let folder = dir.path().join("corpus");
        let path = folder.to_string_lossy().into_owned();
        let writer = store.writer();
        let added = writer
            .submit(WriteCommand::AddRoot { path: path.clone() })
            .unwrap();
        entered.recv().unwrap();
        let replies: Vec<_> = (0..FILES)
            .map(|file| {
                let name = format!("{file}.txt");
                writer
                    .submit(WriteCommand::CommitFile {
                        file: FileRecord {
                            root_id: crate::hash_key(path.as_bytes()),
                            path: folder.join(&name),
                            title: name,
                            ext: "txt".into(),
                            size: 1,
                            modified: 1,
                            modified_ns: 1,
                            file_key: None,
                            language: None,
                            doc_context: None,
                            lossy_replacements: 0,
                            extract_recipe: None,
                            content: String::new(),
                        },
                        // Enough for the flush to take thousands of steps.
                        passages: (0..3_000)
                            .map(|ordinal| PassageRecord {
                                ordinal,
                                text: (0..60)
                                    .map(|word| format!("w{file}x{ordinal}x{word} "))
                                    .collect(),
                                page: None,
                                start: 0,
                                end: 1,
                                token_len: None,
                                locator: None,
                                heading_path: None,
                            })
                            .collect(),
                        jobs_done: Vec::new(),
                    })
                    .unwrap()
            })
            .collect();
        hold.send(()).unwrap();
        let commit_seq = added.wait().unwrap();
        for reply in replies {
            assert!(matches!(reply.wait(), Err(crate::StoreError::WriterClosed)));
        }
        assert_eq!(commands.load(Ordering::SeqCst), FILES + 1);
        assert_eq!(
            store.shutdown_within(Duration::ZERO).unwrap(),
            StoreShutdown::Stopped
        );
        let conn = Connection::open(dir.path().join("seeky.db")).unwrap();
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM files"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM passages"), 0);
        assert_eq!(crate::schema::read_commit_seq(&conn).unwrap(), commit_seq.0);
    }

    // SPEC-0006-R68: a search that waits behind the batch is kept, with the
    // settings around it.
    #[test]
    fn queued_search_history_is_kept_at_an_exit() {
        let dir = tempfile::tempdir().unwrap();
        let slot = Slot::default();
        let (hold, held) = channel::<()>();
        let held = std::sync::Mutex::new(held);
        let signal = Arc::clone(&slot);
        let first = AtomicUsize::new(0);
        let store = open(&dir, move || {
            if first.fetch_add(1, Ordering::SeqCst) == 0 {
                held.lock().unwrap().recv().unwrap();
                signal.get().unwrap().stop();
            }
        });
        slot.set(Arc::clone(&store.inner.exit)).unwrap();
        let writer = store.writer();
        let before = writer.submit(setting("before")).unwrap();
        let (reply, recorded) = channel();
        writer
            .sender
            .send(StoreMessage::History {
                request: history::HistoryRequest::Record {
                    query: "kept query".into(),
                    filters_json: history::empty_history_filter_json().into(),
                    now_ms: history::history_now_ms(),
                },
                reply,
            })
            .unwrap();
        let after = writer.submit(setting("after")).unwrap();
        hold.send(()).unwrap();
        before.wait().unwrap();
        assert!(recorded.recv().unwrap().is_ok());
        after.wait().unwrap();
        assert_eq!(
            store.shutdown_within(Duration::ZERO).unwrap(),
            StoreShutdown::Stopped
        );
        let conn = Connection::open(dir.path().join("seeky.db")).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM search_history", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }
}
