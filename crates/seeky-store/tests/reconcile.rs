//! The startup reconcile read and the rename path (SPEC-0007-R23, R27, R28).
//!
//! Additive surface only: `reconcile_files` reads the committed signatures and
//! the persisted OS identity; `RenameFile` updates the title with the path so
//! the filename channel follows the move without a re-index.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use seeky_core::FileId;
use seeky_store::WriteCommand;
use std::path::Path;

// SPEC-0007-R27/R28: the read returns every committed row of one root with its
// signature and persisted identity.
#[test]
fn reconcile_files_returns_signatures_and_keys() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    let first = corpus.join("a.txt");
    let second = corpus.join("b.txt");
    let mut record = file_record(&root, &first, "a", "renewal");
    record.file_key = Some("00112233445566778899aabbccddeeff".into());
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: record,
            passages: passages("renewal"),
            jobs_done: Vec::new(),
        })?
        .wait()?;
    write_file(&store, &root, &second, "b", "budget")?;

    let files = store.read()?.reconcile_files(&root)?;
    assert_eq!(files.len(), 2);
    let a = files
        .iter()
        .find(|file| file.path.ends_with("a.txt"))
        .unwrap();
    assert_eq!(a.size, 7);
    assert_eq!(a.modified_ns, 1_700_000_000_000_000_000);
    assert_eq!(
        a.file_key.as_deref(),
        Some("00112233445566778899aabbccddeeff")
    );
    let b = files
        .iter()
        .find(|file| file.path.ends_with("b.txt"))
        .unwrap();
    assert_eq!(b.file_key, None);
    assert!(b.rel_path.ends_with("b.txt"));
    Ok(())
}

// SPEC-0007-R23: a rename keeps the row and its passages, and the title follows
// the new path so the filename channel does not keep the old name.
#[test]
fn rename_file_keeps_the_row_and_updates_the_title() -> TestResult {
    let test_dir = TestDir::new()?;
    let store = open(&test_dir)?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let root = add_root(&store, &corpus)?;
    let old = corpus.join("renewal.txt");
    let new = corpus.join("contract.md");
    write_file(&store, &root, &old, "renewal", "renewal text")?;
    let file = store
        .read()?
        .file_ids_under_path(&root, &old)?
        .into_iter()
        .next()
        .ok_or("file row")?;
    assert!(matches!(file, FileId(_)));

    store
        .writer()
        .submit(WriteCommand::RenameFile {
            id: file,
            rel_path: "contract.md".into(),
            path: new.to_string_lossy().to_string(),
        })?
        .wait()?;

    let snapshot = store.read()?;
    assert!(snapshot.file_ids_under_path(&root, &old)?.is_empty());
    let moved = snapshot.file_ids_under_path(&root, &new)?;
    assert_eq!(moved, vec![file], "the row keeps its identity");
    let passages = snapshot.passages_for_file(file)?;
    assert_eq!(passages.len(), 1, "no re-extraction happens");
    let files = snapshot.reconcile_files(&root)?;
    let moved = files.iter().find(|entry| entry.file_id == file).unwrap();
    assert!(moved.path.ends_with("contract.md"));
    assert!(moved.rel_path.ends_with("contract.md"));
    // The filename channel resolves the title from the row, so the new name is
    // findable and the old one is not.
    let connection = raw(&test_dir);
    let title: String =
        connection.query_row("SELECT title FROM files WHERE id = ?1", [file.0], |row| {
            row.get(0)
        })?;
    assert_eq!(title, "contract");
    let ext: String =
        connection.query_row("SELECT ext FROM files WHERE id = ?1", [file.0], |row| {
            row.get(0)
        })?;
    assert_eq!(ext, "md");
    Ok(())
}

// The raw connection helper is local so the test never reaches through the
// engine for internals.
fn raw(test_dir: &TestDir) -> rusqlite::Connection {
    rusqlite::Connection::open(test_dir.data_dir().join("seeky.db")).expect("raw connection")
}

// Keeps the `Path` import used when a future case needs an OS-form path.
#[allow(dead_code)]
fn os_path(path: &Path) -> String {
    path.to_string_lossy().to_string()
}
