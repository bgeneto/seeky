//! What the indexing pipeline writes to the log. It has a program of its own, because
//! the listener hears every thread (SPEC-0007-R39).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::ocr::{CountingEmbedder, CountingOcrEngine, ocr_lane};
use common::volume::{MIB, Volume};
use common::{NoopEvents, TestDir, TestResult, config, settle_class_changes};
use seeky_core::{OcrEngine, PauseReason};
use seeky_engine::indexing::{OcrRunConfig, ReconcileScope};
use seeky_engine::{
    Engine, ExclusionChange, SearchRequest, StandIns, TestWatchError, TestWatchEvent,
};
use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

/// In the path of the index, in every name, in every text, and in the query.
const PRIVATE: &str = "private";

/// All that is written: the name of a span or an event, and its fields.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }
}

impl Log {
    fn add(&self, name: &str, fields: impl FnOnce(&mut Line)) {
        let mut line = Line(name.to_owned());
        fields(&mut line);
        self.0.lock().unwrap().push(line.0);
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Log {
    fn on_new_span(&self, span: &Attributes<'_>, _id: &Id, _context: Context<'_, S>) {
        self.add(span.metadata().name(), |line| span.record(line));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        let span = context.span(id).expect("the span");
        self.add(span.name(), |line| values.record(line));
    }

    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        self.add("event", |line| event.record(line));
    }
}

fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !condition() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

// SPEC-0007-R39: whatever happens to the files, nothing in the log tells a name, a
// path, a text, or a query.
#[test]
fn indexer_spans_contain_no_sentinels() -> TestResult {
    let log = Log::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(log.clone()))?;

    let dir = TestDir::new(PRIVATE)?;
    let folder = dir.join("private folder");
    std::fs::create_dir_all(folder.join("private subfolder"))?;
    let scan = "<html><body><img src=\"private.png\" alt=\"\"></body></html>";
    for (name, text) in [
        ("private note.txt", "A private note."),
        ("private tool.rs", "fn private() {}"),
        ("private broken.docx", "Not a private container."),
        ("private scan.html", scan),
        (
            "private subfolder/private other.txt",
            "One more private note.",
        ),
    ] {
        std::fs::write(folder.join(name), text)?;
    }
    let volume = Volume::new();
    let stand_ins = StandIns {
        embedder: Some(Arc::new(CountingEmbedder::new())),
        ocr: Some(ocr_lane(OcrRunConfig::default())),
        volume: Some((Arc::new(volume.clone()), volume.hooks())),
        ..StandIns::default()
    };
    let engine =
        Engine::open_with_stand_ins_for_test(config(&dir), Arc::new(NoopEvents), stand_ins)?;
    let ocr = Arc::new(CountingOcrEngine::new("private words"));
    engine.install_ocr_engine(Arc::clone(&ocr) as Arc<dyn OcrEngine>)?;
    let paused = |lane: usize| engine.index_control().status().lanes[lane].paused;
    let idle = || {
        let lanes = engine.index_control().status().lanes;
        lanes.iter().all(|lane| lane.pending + lane.in_flight == 0)
    };
    let search = SearchRequest {
        query: "private words".into(),
        limit: None,
        utc_offset_minutes: None,
        typing: false,
    };

    // Both lanes read every file, and the last pages are those of the scan.
    engine.index_path(&folder)?;
    assert!(wait_until(|| ocr.calls() == [1]), "the scan is read");
    assert!(wait_until(|| engine
        .search(&search)
        .is_ok_and(|found| !found.hits.is_empty())));
    let root = engine.list_roots()?.remove(0);

    // A file comes, gets another name, and leaves.
    let (first, second) = (folder.join("private a.txt"), folder.join("private b.txt"));
    let watched = |events| {
        engine.submit_watch_events_for_test(&root.id, events)?;
        assert!(engine.wait_for_changes_for_test(Duration::from_secs(60)));
        assert!(wait_until(idle), "{:?}", engine.index_control().status());
        TestResult::Ok(())
    };
    std::fs::write(&first, "A new private note.")?;
    watched(vec![TestWatchEvent::Create(first.clone())])?;
    std::fs::rename(&first, &second)?;
    watched(vec![
        TestWatchEvent::RenameFrom(first),
        TestWatchEvent::RenameTo(second.clone()),
    ])?;
    std::fs::remove_file(&second)?;
    watched(vec![TestWatchEvent::Remove(second)])?;

    // The user excludes a folder and switches the code off or on.
    let patterns = vec!["private subfolder/".to_owned()];
    engine.set_exclusions(&ExclusionChange::Patterns { patterns })?;
    engine.set_code_indexing(!engine.code_indexing())?;
    settle_class_changes(&engine);

    // The watcher fails, the disk is full, and the folder goes away.
    let denied = TestWatchError::PermissionDenied(folder.join("private subfolder"));
    engine.inject_watch_error_for_test(&root.id, &denied)?;
    engine.set_root_watching(&root.id, false)?;
    volume.fill();
    let note = folder.join("private late.txt");
    std::fs::write(&note, "A late private note.")?;
    engine.submit_watch_events_for_test(&root.id, vec![TestWatchEvent::Create(note)])?;
    assert!(wait_until(|| paused(0) == Some(PauseReason::DiskFull)));
    volume.make_room();
    let has_room = || {
        // More each time: a write that was refused before can end only now.
        volume.free.fetch_add(16 * MIB, Ordering::SeqCst);
        engine.search(&search).is_ok() && paused(0).is_none()
    };
    assert!(wait_until(has_room), "the end of a search wakes the lanes");
    // Windows refuses it while a lane reads one of the files.
    let moved = dir.join("private folder that moved");
    assert!(wait_until(|| std::fs::rename(&folder, &moved).is_ok()));
    let report = engine.index_control().reconcile(ReconcileScope::All);
    assert!(report.failed.is_some(), "{report:?}");
    engine.remove_root(&root.id)?;
    engine.shutdown()?;

    let lines = log.lines();
    for expected in [
        "index.path",
        "index.scan",
        "index.lane lane=\"fast\"",
        "index.lane lane=\"semantic\"",
        "index.job lane=\"fast\"",
        "index.job lane=\"semantic\"",
        "index.fast.extract",
        "index.extract",
        "index.chunk",
        "watch.batch",
        "store.open",
        "store.read",
        "store.write_batch",
    ] {
        let written = lines.iter().any(|line| line.starts_with(expected));
        assert!(written, "{expected}: {lines:#?}");
    }
    let told = |line: &&String| line.to_lowercase().contains(PRIVATE);
    let told: Vec<_> = lines.iter().filter(told).collect();
    assert!(told.is_empty(), "{told:#?}");
    Ok(())
}
