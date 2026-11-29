//! Inspection test for SPEC-0006-R20 (§6.1, §6.3).
//!
//! The search crate reaches first-stage retrieval only through the
//! `seeky-core` index traits: it has no `rusqlite` dependency, no store
//! dependency, no SQL statement, and no reference to the PoC `SearchStore`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn rust_files(directory: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .expect("read directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no source files in {}",
        directory.display()
    );
    files
}

#[test]
fn search_crate_has_no_sql_and_no_store_dependency() {
    let root = manifest_dir();
    let manifest = read(&root.join("Cargo.toml"));
    for forbidden in ["rusqlite", "seeky-store"] {
        assert!(
            !manifest.contains(forbidden),
            "seeky-search Cargo.toml must not depend on {forbidden}"
        );
    }
    let sql = [
        "SELECT ",
        "INSERT INTO",
        "UPDATE ",
        "DELETE FROM",
        "CREATE TABLE",
        "MATCH ?",
    ];
    for file in rust_files(&root.join("src")) {
        let source = read(&file);
        assert!(
            !source.contains("rusqlite::"),
            "{} names a rusqlite type",
            file.display()
        );
        assert!(
            !source.contains("SearchStore"),
            "{} still names the PoC SearchStore",
            file.display()
        );
        for statement in sql {
            assert!(
                !source.contains(statement),
                "{} contains SQL ({statement})",
                file.display()
            );
        }
    }
}

#[test]
fn core_crate_has_no_sql_or_store_dependency() {
    // SPEC-0006 §6.3: seeky-core depends only on serde and thiserror.
    let manifest = read(&manifest_dir().join("../seeky-core/Cargo.toml"));
    for forbidden in ["rusqlite", "seeky-store", "seeky-search"] {
        assert!(
            !manifest.contains(forbidden),
            "seeky-core Cargo.toml must not depend on {forbidden}"
        );
    }
    for file in rust_files(&manifest_dir().join("../seeky-core/src")) {
        assert!(
            !read(&file).contains("rusqlite::"),
            "{} names a rusqlite type",
            file.display()
        );
    }
}
