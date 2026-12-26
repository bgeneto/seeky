//! How files leave the index (SPEC-0007 §5.6, R70, R73, R74).
//!
//! A reconcile, a manual reindex, and a change of the exclusions or of a class
//! switch each make a list of the files that should leave. The list gets old
//! while it waits: a file comes back, a rule changes again, a disk goes away.
//! So each file is looked at once more right before it leaves.

use super::reconcile::ObservedFile;
use super::scheduler::absolute_path;
use super::{Control, FileKey, IndexerError, class_of_rel_path};
use crate::exclusions::{RootExclusions, fold};
use crate::indexer::{is_hidden_under, local_metadata};
use seeky_core::Root;
use seeky_store::{Store, WriteCommand};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

/// Files removed in the first transaction of many. A commit has a fixed cost, so
/// the next transactions take more files while they stay short.
pub(crate) const REMOVE_BATCH: usize = 32;
/// About how long a lane's own commit may wait behind one of them. It also keeps
/// the look at a file and its removal closer together than the watcher takes to
/// report that the file is back.
const REMOVE_BATCH_TIME: Duration = Duration::from_millis(50);

/// What a second look says about a file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Look {
    /// The index must not hold it.
    Leaves,
    /// Nothing is there. That is only known while the added folder is there.
    Gone,
    /// It belongs in the index, or nothing can be known about it.
    Stays,
}

/// Take files of one added folder out of the index, each with its waiting jobs,
/// while `goes_on` holds. Returns how many left.
///
/// `seen` are the files that a walk has just found. A file whose name changed
/// only in its capital letters is among them, and its old name can still open it.
///
/// # Errors
///
/// `Io` when the added folder is out of reach, and typed store errors.
pub(super) fn remove_files(
    store: &Store,
    control: &Control,
    root: &Root,
    files: &[String],
    seen: &[ObservedFile],
    goes_on: impl Fn() -> bool,
) -> Result<usize, IndexerError> {
    let names = OnceCell::new();
    let has_another_spelling = |rel_path: &str, metadata: &Metadata| {
        names
            .get_or_init(|| {
                seen.iter()
                    .map(|file| (fold(&file.rel_path), file.file_key))
                    .collect::<HashMap<_, _>>()
            })
            .get(&fold(rel_path))
            .is_some_and(|key| *key == FileKey::of_metadata(metadata))
    };
    let mut removed = HashSet::new();
    let mut remove = || -> Result<(), IndexerError> {
        let mut waiting = files;
        let mut batch = REMOVE_BATCH;
        while !waiting.is_empty() && goes_on() {
            let exclusions = control.exclusions.root(&root.id);
            if exclusions.blocked() {
                // Nothing leaves while a saved list cannot be read (R70).
                break;
            }
            let started = Instant::now();
            let mut looked = 0;
            let mut gone = false;
            let mut leaving = Vec::new();
            for rel_path in waiting.iter().take(batch) {
                if started.elapsed() > REMOVE_BATCH_TIME {
                    break;
                }
                looked += 1;
                match look(control, &exclusions, root, rel_path, has_another_spelling) {
                    Look::Stays => continue,
                    Look::Gone => gone = true,
                    Look::Leaves => {}
                }
                leaving.push(rel_path.clone());
            }
            if gone {
                check_in_reach(Path::new(&root.path))?;
            }
            if !leaving.is_empty() {
                store
                    .writer()
                    .submit(WriteCommand::RemovePaths {
                        root_id: root.id.clone(),
                        rel_paths: leaving.clone(),
                    })?
                    .wait()?;
                removed.extend(leaving);
            }
            waiting = &waiting[looked..];
            let took = started.elapsed();
            if took < REMOVE_BATCH_TIME / 2 {
                batch *= 2;
            } else if took > REMOVE_BATCH_TIME {
                batch = (batch / 2).max(1);
            }
        }
        Ok(())
    };
    let result = remove();
    // Their jobs are gone, so nobody may wait for them. The keys are not
    // cancelled: a path can be wanted again at any time.
    if !removed.is_empty()
        && let Ok(scopes) = control.scopes.lock()
    {
        for scope in scopes.iter() {
            let _ = scope
                .drop_keys(|key| key.root_id == root.id && removed.contains(key.rel_path.as_str()));
        }
    }
    result.map(|()| removed.len())
}

/// An error when the added folder is not there. Nothing is known about its files
/// then, so none of them leaves the index (SPEC-0007-R73).
pub(super) fn check_in_reach(folder: &Path) -> std::io::Result<()> {
    if std::fs::metadata(folder)?.is_dir() {
        Ok(())
    } else {
        Err(ErrorKind::NotADirectory.into())
    }
}

/// Look at one file as the walk would now (SPEC-0007 §5.6).
fn look(
    control: &Control,
    exclusions: &RootExclusions,
    root: &Root,
    rel_path: &str,
    has_another_spelling: impl Fn(&str, &Metadata) -> bool,
) -> Look {
    if exclusions.excludes(rel_path, false)
        || control.class_is_off(rel_path)
        || class_of_rel_path(rel_path).is_none()
    {
        return Look::Leaves;
    }
    let folder = Path::new(&root.path);
    let path = absolute_path(&root.path, rel_path);
    // Most files are gone, which one question answers. Every folder on the way
    // is asked only about a file that is there.
    let found = std::fs::symlink_metadata(&path).and_then(|_| local_metadata(folder, &path));
    match found {
        Ok(metadata)
            if metadata.is_file()
                && !is_hidden_under(folder, &path)
                && !has_another_spelling(rel_path, &metadata) =>
        {
            Look::Stays
        }
        Ok(_) => Look::Leaves,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Look::Gone
        }
        Err(_) => Look::Stays,
    }
}
