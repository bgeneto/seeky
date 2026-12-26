//! SPEC-0017-R4: a full hardware-free session through the real subscriber
//! and file writer leaves no document text, file name, query, or user path
//! in the log (WP-8.6).
//!
//! The engine threads emit on their own threads, so the subscriber is the
//! process-wide default; this is the only test in the shell binary that
//! installs one (the others use thread-local subscribers).

use crate::diagnostics::{SystemReadings, build_record, emit};
use crate::logging::{LogLimits, Redactor, build, filter_from};
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, SearchPoll, SearchRequest,
    SearchSessionOptions,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoopEvents;

impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}

    fn index_health(&self, _health: &IndexHealth) {}
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every sentinel shares this prefix, so one search finds any of them.
const PREFIX: &str = "SNTL";

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("dir");
    }
    std::fs::write(path, bytes).expect("file");
}

fn drain(engine: &Engine, query: &str) {
    let session = engine
        .start_search(
            &SearchRequest {
                query: query.to_string(),
                limit: Some(10),
                utc_offset_minutes: None,
                typing: false,
            },
            &SearchSessionOptions::default(),
        )
        .expect("session");
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let SearchPoll::Finished(_) = session.next_timeout(Duration::from_millis(50)) {
            return;
        }
    }
    panic!("the search session did not finish");
}

#[test]
fn full_session_log_contains_no_sentinels() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("seeky-{PREFIX}privacy-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    let logs = scratch.0.join("logs");
    let (subscriber, handle) = build(
        &logs,
        LogLimits::default(),
        Arc::new(Redactor::new([9; 32])),
        // Seeky's debug events too: the rule holds at every level.
        filter_from(Some("warn,seeky=debug")),
        false,
    )
    .expect("subscriber");
    tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");

    // A corpus whose every name and text is a sentinel: a text file, a
    // nested note, a file that is renamed, and files that fail to extract.
    let corpus = scratch.0.join(format!("{PREFIX}rootdir"));
    write(
        &corpus.join(format!("{PREFIX}fileone.txt")),
        format!("The {PREFIX}wordalpha appears in this note about the contract.").as_bytes(),
    );
    write(
        &corpus.join(format!("{PREFIX}subdir/{PREFIX}nested.md")),
        format!("# {PREFIX}heading\n\nA {PREFIX}wordbeta paragraph.").as_bytes(),
    );
    write(
        &corpus.join(format!("{PREFIX}moving.txt")),
        format!("A {PREFIX}wordgamma line that moves.").as_bytes(),
    );
    write(
        &corpus.join(format!("{PREFIX}broken.pdf")),
        format!("%PDF-1.7 {PREFIX}garbage not a real pdf").as_bytes(),
    );
    write(
        &corpus.join(format!("{PREFIX}broken.docx")),
        format!("PK {PREFIX}garbage not a real archive").as_bytes(),
    );

    let data_dir = scratch.0.join(format!("{PREFIX}datadir"));
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: data_dir.clone(),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )
    .expect("engine");
    engine.index_path(&corpus).expect("index");
    drain(&engine, &format!("{PREFIX}wordalpha"));
    drain(&engine, &format!("{PREFIX}querynohit"));
    let _ = engine.search(&SearchRequest {
        query: format!("{PREFIX}wordbeta"),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    });
    std::fs::rename(
        corpus.join(format!("{PREFIX}moving.txt")),
        corpus.join(format!("{PREFIX}renamed.txt")),
    )
    .expect("rename");
    engine.index_path(&corpus).expect("reindex");
    let status = engine.status().expect("status");
    let coverage = engine.semantic_coverage().unwrap_or_default();
    let system = SystemReadings::read(&data_dir);
    let hardware = engine.hardware_for_diagnostics();
    emit(&build_record(&status, &coverage, &hardware, &system));
    engine.shutdown().expect("shutdown");
    handle.flush(Duration::from_secs(5));

    let mut text = String::new();
    for entry in std::fs::read_dir(&logs).expect("logs").flatten() {
        text.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    // The session reached the log: the startup record and the search
    // summary written at shutdown.
    assert!(text.contains("event=\"startup\""), "{text}");
    assert!(text.contains("event=\"search.summary\""), "{text}");

    let scratch_text = scratch.0.display().to_string();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .filter(|name| name.len() >= 4);
    let host = std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| name.len() >= 4);
    for line in text.lines() {
        assert!(
            !line.to_ascii_uppercase().contains(PREFIX),
            "a sentinel reached the log: {line}"
        );
        assert!(
            !line.contains(&scratch_text),
            "a path reached the log: {line}"
        );
        if let Some(user) = &user {
            assert!(!line.contains(user.as_str()), "the user name: {line}");
        }
        if let Some(host) = &host {
            assert!(!line.contains(host.as_str()), "the host name: {line}");
        }
    }
}
