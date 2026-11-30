//! Path handling for the H1 security review (WP-8.4): roots are canonical,
//! a review of what the engine agrees to index, and symlink behavior.
//!
//! These tests never touch the network and never leave the per-test temporary
//! directory. The traversal and UNC findings of the review are about paths the
//! engine currently accepts and are recorded in
//! `docs/validation/h1-security-review.md`; a test cannot assert behavior that
//! does not exist yet, so the review owns those rows.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_engine::{Engine, SearchRequest};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_until(seconds: u64, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn indexed_files(engine: &Engine) -> u64 {
    engine
        .index_control()
        .status()
        .coverage
        .first()
        .map(|coverage| coverage.files_total)
        .unwrap_or(0)
}

/// `corpus`, created empty, with a nested directory and a file to point at.
fn corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(corpus.join("nested"))?;
    std::fs::write(corpus.join("inside.txt"), "inside path handling token\n")?;
    Ok(corpus)
}

// WP-8.4: a registered root is the canonical, absolute directory, so no stored
// path carries `..` or a relative prefix for a later join to reinterpret.
#[test]
fn registered_roots_are_canonical() -> common::TestResult {
    // WP-8.4 path handling
    let test_dir = TestDir::new("paths-canonical")?;
    let corpus = corpus(&test_dir)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let traversal = corpus.join("nested").join("..");
    let root = engine.add_root(&traversal)?;
    let stored = Path::new(&root.path);
    assert!(
        stored.is_absolute(),
        "a root is stored absolute: {stored:?}"
    );
    assert!(
        !root.path.contains(".."),
        "a root is stored without a parent component: {}",
        root.path
    );
    assert_eq!(
        stored,
        std::fs::canonicalize(&corpus)?,
        "the root is the canonical directory"
    );
    engine.shutdown()?;
    Ok(())
}

/// Create a directory symlink, or report that this host refuses it. Windows
/// needs developer mode or elevation; the Unix CI runner does not.
fn try_symlink_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link).is_ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        false
    }
}

// WP-8.4: the walker never follows a directory symlink, so a link inside a root
// cannot pull a file from outside the root into the index.
#[test]
fn symlinked_directory_outside_the_root_is_not_indexed() -> common::TestResult {
    // WP-8.4 path handling
    let test_dir = TestDir::new("paths-symlink")?;
    let corpus = corpus(&test_dir)?;
    let outside = test_dir.join("outside");
    std::fs::create_dir_all(&outside)?;
    std::fs::write(outside.join("secret.txt"), "outside secret token\n")?;
    if !try_symlink_dir(&outside, &corpus.join("escape")) {
        // The host refuses symlink creation; the Unix CI job runs this row.
        return Ok(());
    }
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.set_root_watching(
        &engine
            .add_root(&corpus)
            .map_err(|error| format!("add_root: {error}"))?
            .id,
        false,
    )?;
    engine.index_path(&corpus)?;
    assert!(
        wait_until(30, || indexed_files(&engine) == 1),
        "only the file inside the root is indexed, got {} files",
        indexed_files(&engine)
    );
    let response = engine.search(&SearchRequest {
        query: "secret".into(),
        limit: Some(10),
    })?;
    assert!(
        response.hits.is_empty(),
        "a symlinked directory leaked an outside file into the index"
    );
    let response = engine.search(&SearchRequest {
        query: "inside".into(),
        limit: Some(10),
    })?;
    assert!(!response.hits.is_empty(), "the inside file is indexed");
    engine.shutdown()?;
    Ok(())
}
