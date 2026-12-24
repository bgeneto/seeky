//! The excluded subfolders of a root (ADR-0101, SPEC-0006-R70).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{TestDir, TestResult, raw};
use seeky_store::{SavedList, Store, WriteCommand};

fn set(store: &Store, root: &str, subfolders: &[&str]) -> TestResult {
    store
        .writer()
        .submit(WriteCommand::SetRootExclusions {
            id: root.to_owned(),
            subfolders: subfolders.iter().map(|text| (*text).to_owned()).collect(),
        })?
        .wait()?;
    Ok(())
}

fn saved(store: &Store, root: &str) -> Result<SavedList, Box<dyn std::error::Error>> {
    let all = store.read()?.root_exclusions()?;
    let found = all.into_iter().find(|(id, _)| id == root);
    Ok(found.expect("a known root").1)
}

fn entries(texts: &[&str]) -> SavedList {
    SavedList::Entries(texts.iter().map(|text| (*text).to_owned()).collect())
}

#[test]
fn exclusions_survive_a_restart() -> TestResult {
    // SPEC-0006-R70
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let first = common::add_root(&store, &dir.join("first"))?;
    let second = common::add_root(&store, &dir.join("second"))?;
    set(&store, &first, &["old", "a \"b\"/ção"])?;
    drop(store);
    let store = common::open(&dir)?;
    assert_eq!(saved(&store, &first)?, entries(&["old", "a \"b\"/ção"]));
    assert_eq!(saved(&store, &second)?, entries(&[]));
    set(&store, &first, &[])?;
    assert_eq!(saved(&store, &first)?, entries(&[]));
    assert!(set(&store, "no such root", &["x"]).is_err());
    Ok(())
}

#[test]
fn unreadable_exclusions_are_an_error_not_an_empty_list() -> TestResult {
    // SPEC-0006-R70
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &dir.join("docs"))?;
    for damaged in [
        "'[\"old\"'",
        "''",
        "'{}'",
        "'[1]'",
        "'null'",
        "x'ff00'",
        "7",
    ] {
        raw(&dir).execute(&format!("UPDATE roots SET exclusions = {damaged}"), [])?;
        assert_eq!(saved(&store, &root)?, SavedList::Unreadable, "{damaged}");
    }
    set(&store, &root, &["old"])?;
    assert_eq!(saved(&store, &root)?, entries(&["old"]));
    Ok(())
}

#[test]
fn an_index_without_exclusions_opens_unchanged() -> TestResult {
    // SPEC-0006-R70: the column was always there, and always NULL.
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &dir.join("docs"))?;
    let version = |dir: &TestDir| -> rusqlite::Result<(i64, Option<String>)> {
        raw(dir).query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), exclusions FROM roots",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    };
    let before = version(&dir)?;
    assert_eq!(before.1, None);
    drop(store);
    let store = common::open(&dir)?;
    assert_eq!(version(&dir)?, before);
    assert_eq!(saved(&store, &root)?, entries(&[]));
    Ok(())
}

#[test]
fn a_folder_added_again_has_no_exclusions() -> TestResult {
    // SPEC-0006-R70: an exit stopped the removal, and the folder is new again.
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let path = dir.join("docs");
    let root = common::add_root(&store, &path)?;
    set(&store, &root, &["old"])?;
    store
        .writer()
        .submit(WriteCommand::RecordRootRemoval { id: root.clone() })?
        .wait()?;
    assert_eq!(common::add_root(&store, &path)?, root);
    assert_eq!(saved(&store, &root)?, entries(&[]));
    // Adding a folder that is there keeps its list.
    set(&store, &root, &["old"])?;
    assert_eq!(common::add_root(&store, &path)?, root);
    assert_eq!(saved(&store, &root)?, entries(&["old"]));
    Ok(())
}

#[test]
fn a_deferred_job_is_ready_when_its_reason_is_gone() -> TestResult {
    // SPEC-0007-R70
    use seeky_core::{GenerationId, JobErrorKind, JobTrigger, Lane, NewJob, RelPath};
    let dir = TestDir::new()?;
    let store = common::open(&dir)?;
    let root = common::add_root(&store, &dir.join("root"))?;
    let submit = |command| -> TestResult {
        store.writer().submit(command)?.wait()?;
        Ok(())
    };
    for (path, reason) in [("a.txt", JobErrorKind::Busy), ("b.txt", JobErrorKind::Io)] {
        submit(WriteCommand::EnqueueJobs(vec![NewJob {
            root_id: root.clone(),
            rel_path: RelPath::from(path),
            lane: Lane::Fast,
            trigger: JobTrigger::Watcher,
            priority: 0,
            generation: GenerationId(0),
            enqueued_at_ms: 1,
        }]))?;
        let id = store.read()?.job_ids_for_path(&root, path)?[0];
        submit(WriteCommand::DeferJob {
            id,
            attempts: 1,
            not_before_ms: i64::MAX,
            reason,
        })?;
    }
    let ready = || -> Result<Vec<(String, u32)>, Box<dyn std::error::Error>> {
        let jobs = store.read()?.ready_jobs(Lane::Fast, None, 10)?;
        Ok(jobs
            .into_iter()
            .map(|job| (job.rel_path.as_str().to_owned(), job.attempts))
            .collect())
    };
    assert_eq!(ready()?, []);
    submit(WriteCommand::ReleaseDeferredJobs {
        reason: JobErrorKind::Busy,
    })?;
    assert_eq!(ready()?, [("a.txt".to_owned(), 1)]);
    Ok(())
}
