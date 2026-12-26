//! Path handling for the H1 security review (WP-8.4): canonical roots, what the
//! engine agrees to index, and symlink containment.
//!
//! These tests never touch the network and never leave the per-test temporary
//! directory. The traversal and UNC findings of the review are about paths the
//! engine currently accepts and are recorded in
//! `docs/validation/h1-security-review.md`; the UNC finding (F-1) is closed by
//! ADR-0052 and its refusal tests live at the end of this file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use seeky_core::RelPath;
use seeky_engine::indexing::{ChangeKind, FileChangeEvent};
use seeky_engine::{Engine, SearchRequest};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The inside document must clear the pipeline's 40-character chunk floor, or
/// the fast lane drops it as `NoChunks` and the row proves nothing.
const INSIDE_TEXT: &str = "inside path handling token for the symlink containment test\n";
/// The outside document is long enough to be indexed if the walker ever followed
/// the link, so the negative assertion is meaningful.
const OUTSIDE_TEXT: &str = "outside secret token that must never be indexed by the walker\n";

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

/// `corpus`, created with a nested directory and one document to point at.
fn corpus(test_dir: &TestDir) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(corpus.join("nested"))?;
    std::fs::write(corpus.join("inside.txt"), INSIDE_TEXT)?;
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

/// Create a directory symlink, or return the OS error that refused it. Windows
/// needs developer mode or elevation; the Unix CI runner does not.
fn try_symlink_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this platform has no directory-symlink API",
        ))
    }
}

/// Search for one term and report whether any hit came back.
fn finds(engine: &Engine, query: &str) -> bool {
    engine
        .search(&SearchRequest {
            query: query.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })
        .map(|response| !response.hits.is_empty())
        .unwrap_or(false)
}

// WP-8.4: the walker never follows a directory symlink, so a link inside a root
// cannot pull a file from outside the root into the index.
//
// The two assertions are the actual security property (the inside file is
// indexed, the outside target is not). `index_path`'s summary and the lane
// statuses are in the failure message so a regression names the stage that
// broke instead of only the count.
#[test]
#[allow(clippy::print_stderr)] // an explicit skip names the OS error; tests must not be silent
fn symlinked_directory_outside_the_root_is_not_indexed() -> common::TestResult {
    // WP-8.4 path handling
    let test_dir = TestDir::new("paths-symlink")?;
    let corpus = corpus(&test_dir)?;
    let outside = test_dir.join("outside");
    std::fs::create_dir_all(&outside)?;
    std::fs::write(outside.join("secret.txt"), OUTSIDE_TEXT)?;
    if let Err(error) = try_symlink_dir(&outside, &corpus.join("escape")) {
        eprintln!(
            "path_handling: skipping the symlink row: this OS refused to create a \
             directory symlink ({error}); the Unix CI job runs it"
        );
        return Ok(());
    }

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    // The OS watcher would add nondeterministic events; `index_path` is the
    // explicit walk this test judges.
    engine.set_root_watching(&root.id, false)?;
    let summary = engine.index_path(&corpus)?;
    let status = engine.index_control().status();

    assert_eq!(
        summary.scanned, 1,
        "the walk must see the inside document and not descend the link: {summary:?}"
    );
    assert!(
        wait_until(30, || finds(&engine, "inside")),
        "the file inside the root never became searchable: \
         scanned={} files={} unchanged={} skipped={} errors={} details={:?}; \
         lanes={:?} (a document shorter than the 40-character chunk floor is \
         skipped as NoChunks, so the fixture must stay long enough)",
        summary.scanned,
        summary.files,
        summary.unchanged,
        summary.skipped,
        summary.errors,
        summary.details,
        status.lanes
    );
    assert_eq!(
        indexed_files(&engine),
        1,
        "only the inside file is in the coverage: scanned={} files={} details={:?}",
        summary.scanned,
        summary.files,
        summary.details
    );
    assert!(
        !finds(&engine, "secret"),
        "a symlinked directory leaked an outside file into the index"
    );
    let response = engine.search(&SearchRequest {
        query: "inside".into(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    })?;
    for hit in &response.hits {
        assert!(
            !hit.path.contains("outside") && !hit.path.contains("escape"),
            "a hit names the outside target: {}",
            hit.path
        );
    }
    engine.shutdown()?;
    Ok(())
}

// ADR-0006, SPEC-0002-R6: opening by ID also checks the current path. This
// exercises the resolver without opening any document with an OS handler.
#[test]
#[allow(clippy::print_stderr)]
fn indexed_document_resolver_rejects_a_linked_parent() -> common::TestResult {
    let test_dir = TestDir::new("paths-open-linked-parent")?;
    let corpus = corpus(&test_dir)?;
    let nested = corpus.join("nested");
    let relocated = test_dir.join("relocated");
    std::fs::write(nested.join("note.txt"), OUTSIDE_TEXT)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    engine.index_path(&corpus)?;
    let response = engine.search(&SearchRequest {
        query: "walker".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    let hit = response
        .hits
        .iter()
        .find(|hit| hit.path.ends_with("note.txt"))
        .expect("the indexed file has a result");
    assert!(engine.document_path(&hit.doc_id)?.is_some());
    std::fs::rename(&nested, &relocated)?;
    if let Err(error) = try_symlink_dir(&relocated, &nested) {
        eprintln!("path_handling: linked parent fixture unavailable ({error})");
    } else {
        assert!(engine.document_path(&hit.doc_id)?.is_none());
    }
    engine.shutdown()?;
    Ok(())
}

/// H1 finding F-2: a watcher event is rejected before its root-relative path
/// can be joined to the root, so `..` and absolute names never read outside it.
#[test]
fn watcher_events_cannot_escape_the_root() -> common::TestResult {
    // WP-8.4 path handling, SPEC-0002 §9.5.5
    let test_dir = TestDir::new("paths-watch-escape")?;
    let corpus = corpus(&test_dir)?;
    let outside = test_dir.join("outside.txt");
    std::fs::write(&outside, OUTSIDE_TEXT)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    engine.set_root_watching(&root.id, false)?;
    engine.index_path(&corpus)?;
    assert!(
        wait_until(30, || finds(&engine, "inside")),
        "the inside document never became searchable"
    );

    for rel_path in [
        "../outside.txt".to_string(),
        outside.to_string_lossy().to_string(),
    ] {
        engine.submit_index_change_for_test(FileChangeEvent {
            root_id: root.id.clone(),
            rel_path: RelPath(rel_path),
            kind: ChangeKind::Created,
            observed_at_ms: seeky_engine::indexing::now_ms(),
            file_key: None,
        });
    }
    assert!(
        wait_until(30, || {
            let status = engine.index_control().status();
            status.queued_since_ms.is_none()
                && status
                    .lanes
                    .iter()
                    .all(|lane| lane.pending == 0 && lane.in_flight == 0)
        }),
        "the rejected events never drained"
    );
    assert!(
        !finds(&engine, "secret"),
        "a watcher event read an outside file"
    );
    assert_eq!(
        indexed_files(&engine),
        1,
        "a rejected event must not create a file row"
    );
    engine.shutdown()?;
    Ok(())
}

/// UNC and device paths the engine must refuse before touching them
/// (ADR-0052, D-0147, H1 finding F-1). The `.invalid` host can never resolve,
/// so even a regression fails without reaching a real server.
#[cfg(windows)]
const UNC_ROOTS: &[&str] = &[
    r"\\seeky-refused.invalid\share",
    r"\\seeky-refused.invalid\share\docs",
    r"\\?\UNC\seeky-refused.invalid\share\docs",
];

#[cfg(windows)]
const DEVICE_ROOTS: &[&str] = &[
    r"\\.\pipe\seeky-refused",
    r"\\.\PhysicalDrive0",
    r"\\?\GLOBALROOT\Device\Null",
    r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
];

#[cfg(windows)]
fn assert_network_root_refused(
    result: Result<impl std::fmt::Debug, seeky_engine::EngineError>,
    path: &str,
) {
    match result {
        Err(seeky_engine::EngineError::NetworkRoot) => {}
        other => panic!("{path} must be refused as a network root, got {other:?}"),
    }
}

// ADR-0052 §1-3: a UNC root is refused with a typed error and nothing is
// registered.
#[cfg(windows)]
#[test]
fn unc_root_is_refused() -> common::TestResult {
    let test_dir = TestDir::new("paths-unc")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    for path in UNC_ROOTS {
        assert_network_root_refused(engine.add_root(Path::new(path)), path);
    }
    assert!(engine.list_roots()?.is_empty(), "no network root is stored");
    engine.shutdown()?;
    Ok(())
}

// ADR-0052 §1: device namespaces and non-disk verbatim paths are refused too.
#[cfg(windows)]
#[test]
fn device_root_is_refused() -> common::TestResult {
    let test_dir = TestDir::new("paths-device")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    for path in DEVICE_ROOTS {
        assert_network_root_refused(engine.add_root(Path::new(path)), path);
    }
    assert!(engine.list_roots()?.is_empty(), "no device root is stored");
    engine.shutdown()?;
    Ok(())
}

// ADR-0052 §2: `index_path` applies the same refusal as `add_root`.
#[cfg(windows)]
#[test]
fn index_path_refuses_a_network_root() -> common::TestResult {
    let test_dir = TestDir::new("paths-index-unc")?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    for path in UNC_ROOTS.iter().chain(DEVICE_ROOTS) {
        assert_network_root_refused(engine.index_path(Path::new(path)), path);
    }
    assert!(engine.list_roots()?.is_empty(), "index_path stored nothing");
    engine.shutdown()?;
    Ok(())
}

// ADR-0052 §1: a local folder, given plainly or (on Windows) in its verbatim
// `\?\C:` form, is still accepted.
#[test]
fn local_root_still_accepted() -> common::TestResult {
    let test_dir = TestDir::new("paths-local")?;
    let corpus = corpus(&test_dir)?;
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let root = engine.add_root(&corpus)?;
    assert_eq!(Path::new(&root.path), std::fs::canonicalize(&corpus)?);
    // `canonicalize` yields the `\?\C:` verbatim-disk form on Windows.
    let verbatim = std::fs::canonicalize(&corpus)?;
    let again = engine.add_root(&verbatim)?;
    assert_eq!(again.id, root.id, "the verbatim form is the same root");
    engine.index_path(&corpus)?;
    assert_eq!(
        engine.list_roots()?.len(),
        1,
        "one local root, registered once"
    );
    engine.shutdown()?;
    Ok(())
}
