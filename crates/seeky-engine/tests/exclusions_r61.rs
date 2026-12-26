//! End-to-end integration tests for ADR-0079 / SPEC-0007-R61 default indexing
//! exclusions across initial scan, startup reconcile, and live watcher events.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, lexical_engine};
use seeky_core::ReconcileReport;
use seeky_engine::{Engine, SearchRequest, TestWatchEvent};
use seeky_store::{FileRecord, PassageRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

fn wait_for_reconcile(engine: &Engine) -> ReconcileReport {
    engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30))
        .expect("startup reconcile runs when a root exists")
}

fn wait_for_drain(engine: &Engine) -> bool {
    wait_until(|| {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    })
}

fn write_file(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(())
}

fn only_root(engine: &Engine) -> Result<(String, PathBuf), Box<dyn std::error::Error>> {
    let roots = engine.list_roots()?;
    assert_eq!(roots.len(), 1, "expected one root: {roots:?}");
    let root = &roots[0];
    Ok((root.id.clone(), PathBuf::from(&root.path)))
}

#[cfg(windows)]
fn set_hidden(path: &Path, hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    let flag = if hidden { "+H" } else { "-H" };
    let raw = path.to_string_lossy();
    let plain = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let status = std::process::Command::new("attrib")
        .arg(flag)
        .arg(plain)
        .status()?;
    assert!(status.success(), "attrib {flag} failed for {plain}");
    Ok(())
}

#[cfg(target_os = "macos")]
fn set_hidden(path: &Path, hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    let flag = if hidden { "hidden" } else { "nohidden" };
    let status = std::process::Command::new("chflags")
        .arg(flag)
        .arg(path)
        .status()?;
    assert!(status.success(), "chflags {flag} failed for {path:?}");
    Ok(())
}

// SPEC-0007-R61 (ADR-0079): initial scan and startup reconcile exclude
// dotfiles/dotfolders, `.env` variants, encrypted/vault/key files, lockfiles,
// Office temp files, disk images (`.vhd`), and build/output/dependency dirs,
// while indexing ordinary documents and `.vhdl` code files.
#[test]
fn scan_and_reconcile_exclude_dotfiles_env_encrypted_lockfiles_and_build_dirs() -> common::TestResult
{
    let test_dir = TestDir::new("exclusions-scan-reconcile")?;
    let corpus = test_dir.join("corpus");

    // Allowed files (Document + Code `.vhdl`).
    write_file(
        &corpus.join("docs/report.txt"),
        "Quarterly financial report with alloweddocneedle and complete prose for indexing.",
    )?;
    write_file(
        &corpus.join("rtl/alu.vhdl"),
        "-- Arithmetic logic unit allowedvhdlneedle\nentity alu is\nend entity alu;\n",
    )?;

    // Excluded files across every ADR-0079 category (using unique needles).
    let excluded = [
        ".env",
        ".env.example",
        ".env.age",
        ".env.json",
        "dev.env",
        "prod.env",
        "prod.env.json",
        "staging.env.yaml",
        "secrets.sops.yaml",
        "db.vault.yml",
        "notes.age.txt",
        "payload.enc.json",
        "credentials.json",
        "secrets.yaml",
        "service-account-prod.json",
        ".codex/instructions.md",
        ".gitignore",
        ".dockerignore",
        ".clinerules/rules.md",
        ".github/workflows/ci.yml",
        ".vscode/settings.json",
        ".pytest_cache/README.md",
        "package-lock.json",
        "pnpm-lock.yaml",
        "docs/~$Report.docx",
        "assets/app.min.js",
        "dist/bundle.txt",
        "build/artifact.txt",
        "out/generated.md",
        "coverage/summary.json",
        "vendor/third_party.rs",
        "bin/tool.txt",
        "obj/intermediate.txt",
        "images/disk.vhd",
    ];
    for (idx, rel) in excluded.iter().enumerate() {
        write_file(
            &corpus.join(rel),
            &format!(
                "Excluded payload {idx} carrying forbiddenneedle{idx} and enough text to chunk if ever read."
            ),
        )?;
    }

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.set_code_indexing(true)?;
    common::settle_class_changes(&engine);
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine), "fast lane drains");

    let (root_id, _) = only_root(&engine)?;
    assert!(
        engine
            .file_id_for_test(&root_id, "docs/report.txt")?
            .is_some()
    );
    assert!(engine.file_id_for_test(&root_id, "rtl/alu.vhdl")?.is_some());
    for rel in &excluded {
        assert_eq!(
            engine.file_id_for_test(&root_id, rel)?,
            None,
            "excluded path must not be indexed: {rel}"
        );
    }

    let doc_hits = engine.search(&SearchRequest {
        query: "alloweddocneedle".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert_eq!(doc_hits.hits.len(), 1);
    let vhdl_hits = engine.search(&SearchRequest {
        query: "allowedvhdlneedle".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert_eq!(vhdl_hits.hits.len(), 1);
    let forbidden_hits = engine.search(&SearchRequest {
        query: "forbiddenneedle0".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(forbidden_hits.hits.is_empty());
    engine.shutdown()?;

    // Reopen and verify startup reconcile observes only the two allowed files.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(report.created, 0, "no excluded files created: {report:?}");
    assert_eq!(report.removed, 0, "no allowed files removed: {report:?}");
    assert_eq!(
        report.unchanged, 2,
        "only the two allowed files: {report:?}"
    );
    assert!(wait_for_drain(&engine), "reconcile drains");
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R61 (ADR-0079): previously indexed files under paths that are now
// excluded are pruned automatically on the next startup reconcile.
#[test]
fn reconcile_prunes_previously_indexed_files_under_newly_excluded_paths() -> common::TestResult {
    let test_dir = TestDir::new("exclusions-reconcile-prune")?;
    let corpus = test_dir.join("corpus");
    write_file(
        &corpus.join("notes/keep.txt"),
        "Ordinary document with keeppruneok token and enough prose to index.",
    )?;
    write_file(
        &corpus.join(".github/workflows/ci.yml"),
        "name: ci\n# legacyindexedgithub token with enough prose to index.",
    )?;
    write_file(
        &corpus.join("dev.env.json"),
        "{\"secret\": \"legacyindexedenv token with enough prose to index.\"}",
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine), "initial index drains");
    let (root_id, root_path) = only_root(&engine)?;
    engine.shutdown()?;

    // Simulate a pre-ADR-0079 store that already had rows for `.github/workflows/ci.yml`
    // and `dev.env.json` on disk.
    let cfg = config(&test_dir);
    let store = Store::open(
        StoreConfig::new(cfg.data_dir.clone()),
        Arc::new(VolumeDiskSpace::new(cfg.data_dir)),
    )?;
    for (rel, needle) in [
        (".github/workflows/ci.yml", "legacyindexedgithub"),
        ("dev.env.json", "legacyindexedenv"),
    ] {
        let abs = root_path.join(rel);
        let text = format!("Legacy stored row carrying {needle} and enough characters to store.");
        let row = FileRecord {
            root_id: root_id.clone(),
            path: abs,
            title: rel.to_string(),
            ext: rel.rsplit('.').next().unwrap_or("txt").to_string(),
            size: text.len() as i64,
            modified: 1_700_000_000,
            modified_ns: 1_700_000_000_000_000_000,
            file_key: None,
            language: Some("en".to_string()),
            doc_context: None,
            lossy_replacements: 0,
            extract_recipe: None,
            content: text.clone(),
        };
        let passages = vec![PassageRecord {
            ordinal: 0,
            text: text.clone(),
            page: None,
            start: 0,
            end: text.len() as i64,
            token_len: None,
            locator: None,
            heading_path: None,
        }];
        store
            .writer()
            .submit(WriteCommand::CommitFile {
                file: row,
                passages,
                jobs_done: Vec::new(),
            })?
            .wait()?;
    }
    store.shutdown()?;

    // Reopen the engine: startup reconcile must prune both legacy rows and keep `notes/keep.txt`.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(
        report.removed, 2,
        "both newly excluded rows pruned: {report:?}"
    );
    assert_eq!(report.unchanged, 1, "normal file kept: {report:?}");
    assert!(wait_for_drain(&engine), "reconcile drain completes");

    assert!(
        engine
            .file_id_for_test(&root_id, "notes/keep.txt")?
            .is_some()
    );
    assert_eq!(
        engine.file_id_for_test(&root_id, ".github/workflows/ci.yml")?,
        None
    );
    assert_eq!(engine.file_id_for_test(&root_id, "dev.env.json")?, None);

    let kept = engine.search(&SearchRequest {
        query: "keeppruneok".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert_eq!(kept.hits.len(), 1);
    let pruned_gh = engine.search(&SearchRequest {
        query: "legacyindexedgithub".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(pruned_gh.hits.is_empty());
    let pruned_env = engine.search(&SearchRequest {
        query: "legacyindexedenv".into(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(pruned_env.hits.is_empty());
    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R61, SPEC-0007-R52 (ADR-0079): watcher ignores creates/modifies
// under excluded or hidden paths and removes the indexed row when a file is
// renamed into an excluded or hidden destination.
#[test]
fn watcher_ignores_excluded_and_hidden_paths_and_removes_on_rename_into_excluded()
-> common::TestResult {
    let test_dir = TestDir::new("exclusions-watcher")?;
    let corpus = test_dir.join("corpus");
    write_file(
        &corpus.join("keep.txt"),
        "Stable file with watcherkeepneedle and enough prose to index.",
    )?;
    write_file(
        &corpus.join("movable.txt"),
        "Movable file with watchermovableneedle and enough prose to index.",
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine), "initial index drains");
    let (root_id, root) = only_root(&engine)?;

    // 1. Live creates/modifies under excluded paths are ignored.
    let ignored_creates = [
        ".github/workflows/live.yml",
        "prod.env.json",
        "package-lock.json",
        "dist/live.txt",
    ];
    let mut create_events = Vec::new();
    for rel in &ignored_creates {
        let full = root.join(rel);
        write_file(
            &full,
            "Watcher excluded file carrying watcherignoredneedle and enough text.",
        )?;
        create_events.push(TestWatchEvent::Modify(full));
    }
    engine.submit_watch_events_for_test(&root_id, create_events)?;
    assert!(wait_for_drain(&engine), "drain after ignored creates");
    for rel in &ignored_creates {
        assert_eq!(
            engine.file_id_for_test(&root_id, rel)?,
            None,
            "watcher must ignore {rel}"
        );
    }

    // 2. Rename into a dotfolder removes the indexed source row.
    std::fs::create_dir_all(root.join(".codex"))?;
    let src = root.join("movable.txt");
    let dst = root.join(".codex/movable.txt");
    std::fs::rename(&src, &dst)?;
    engine.submit_watch_events_for_test(
        &root_id,
        vec![
            TestWatchEvent::RenameFrom(src),
            TestWatchEvent::RenameTo(dst),
        ],
    )?;
    assert!(
        wait_until(|| {
            engine
                .file_id_for_test(&root_id, "movable.txt")
                .is_ok_and(|id| id.is_none())
        }),
        "movable.txt must be removed after rename into .codex"
    );
    assert_eq!(
        engine.file_id_for_test(&root_id, ".codex/movable.txt")?,
        None
    );

    // 3. On Windows/macOS, renaming an indexed file into an OS-hidden directory
    // also removes the source row.
    #[cfg(any(windows, target_os = "macos"))]
    {
        let hidden_dir = root.join("concealed_dest");
        std::fs::create_dir_all(&hidden_dir)?;
        set_hidden(&hidden_dir, true)?;
        let src_keep = root.join("keep.txt");
        let dst_hidden = hidden_dir.join("keep.txt");
        std::fs::rename(&src_keep, &dst_hidden)?;
        engine.submit_watch_events_for_test(
            &root_id,
            vec![
                TestWatchEvent::RenameFrom(src_keep),
                TestWatchEvent::RenameTo(dst_hidden),
            ],
        )?;
        assert!(
            wait_until(|| {
                engine
                    .file_id_for_test(&root_id, "keep.txt")
                    .is_ok_and(|id| id.is_none())
            }),
            "keep.txt must be removed after rename into OS-hidden directory"
        );
        assert_eq!(
            engine.file_id_for_test(&root_id, "concealed_dest/keep.txt")?,
            None
        );
        let _ = set_hidden(&hidden_dir, false);
    }

    engine.shutdown()?;
    Ok(())
}

// SPEC-0007-R61 (ADR-0079): initial scan and startup reconcile skip OS-hidden
// files and folders (Windows `FILE_ATTRIBUTE_HIDDEN`, macOS `UF_HIDDEN`, Linux
// dot-prefix).
#[test]
fn scan_and_reconcile_skip_os_hidden_files_and_folders() -> common::TestResult {
    let test_dir = TestDir::new("exclusions-os-hidden")?;
    let corpus = test_dir.join("corpus");
    write_file(
        &corpus.join("visible.txt"),
        "Ordinary visible document with visibleonlyneedle and enough text to index.",
    )?;

    #[cfg(any(windows, target_os = "macos"))]
    let (hidden_file, hidden_dir, nested_in_hidden) = {
        let hf = corpus.join("secret_attr.txt");
        let hd = corpus.join("concealed_folder");
        let nested = hd.join("nested.txt");
        write_file(
            &hf,
            "OS hidden file with oshiddenfileneedle and enough text to index.",
        )?;
        write_file(
            &nested,
            "File inside OS hidden folder with oshiddendirneedle and enough text.",
        )?;
        set_hidden(&hf, true)?;
        set_hidden(&hd, true)?;
        (hf, hd, nested)
    };

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        write_file(
            &corpus.join(".secret_attr.txt"),
            "Dotfile with oshiddenfileneedle and enough text to index.",
        )?;
        write_file(
            &corpus.join(".concealed_folder/nested.txt"),
            "Dotfolder file with oshiddendirneedle and enough text.",
        )?;
    }

    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    engine.index_path(&corpus)?;
    assert!(wait_for_drain(&engine), "initial index drains");
    let (root_id, _) = only_root(&engine)?;

    assert!(engine.file_id_for_test(&root_id, "visible.txt")?.is_some());
    assert!(
        engine
            .search(&SearchRequest {
                query: "visibleonlyneedle".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            })?
            .hits
            .len()
            == 1
    );
    assert!(
        engine
            .search(&SearchRequest {
                query: "oshiddenfileneedle".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            })?
            .hits
            .is_empty()
    );
    assert!(
        engine
            .search(&SearchRequest {
                query: "oshiddendirneedle".into(),
                limit: Some(5),
                utc_offset_minutes: None,
                typing: false,
            })?
            .hits
            .is_empty()
    );
    engine.shutdown()?;

    // Reopen and verify startup reconcile skips the OS-hidden entries too.
    let engine = lexical_engine(&test_dir, Arc::new(NoopEvents))?;
    let report = wait_for_reconcile(&engine);
    assert_eq!(report.created, 0, "hidden files not created: {report:?}");
    assert_eq!(report.unchanged, 1, "only visible.txt observed: {report:?}");
    assert!(wait_for_drain(&engine), "reconcile drains");
    engine.shutdown()?;

    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = nested_in_hidden;
        let _ = set_hidden(&hidden_file, false);
        let _ = set_hidden(&hidden_dir, false);
    }

    Ok(())
}
