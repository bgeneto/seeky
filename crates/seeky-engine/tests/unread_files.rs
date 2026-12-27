//! A file that could not be read, because its disk went away, is read when the disk is
//! back, though nothing about the file changed (SPEC-0007-R75). The next walk of the
//! folder asks for it: a reconcile and a manual reindex in the same way. Scans are in
//! `ocr_integration.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, TestResult, config};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService, ReindexScope,
};
use seeky_engine::indexing::ReconcileScope;
use seeky_engine::{Engine, SearchRequest};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(60);

/// The folder's disk: away under another name, or back.
struct Disk {
    folder: PathBuf,
    away: PathBuf,
}

impl Disk {
    fn new(dir: &TestDir) -> std::io::Result<Self> {
        let folder = dir.join("corpus");
        std::fs::create_dir_all(&folder)?;
        Ok(Self {
            folder,
            away: dir.join("away"),
        })
    }

    fn leaves(&self) -> std::io::Result<()> {
        std::fs::rename(&self.folder, &self.away)
    }

    fn comes_back(&self) -> std::io::Result<()> {
        std::fs::rename(&self.away, &self.folder)
    }
}

/// The product's reader with shorter passes and a recipe of its own. While it reads for
/// the `leaves_at`th time, the disk goes away.
struct Reader {
    inner: seeky_extract::InProcessExtraction,
    disk: Arc<Disk>,
    recipe: u32,
    leaves_at: usize,
    reads: AtomicUsize,
}

impl Reader {
    fn new(disk: &Arc<Disk>, recipe: u32, leaves_at: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: seeky_extract::InProcessExtraction::new(),
            disk: Arc::clone(disk),
            recipe,
            leaves_at,
            reads: AtomicUsize::new(0),
        })
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl ExtractionService for Reader {
    fn recipe_versions(
        &self,
        _format: DocumentFormat,
        _extension: &str,
    ) -> Option<seeky_core::RecipeVersions> {
        Some(seeky_core::RecipeVersions::same(self.recipe))
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        if self.reads.fetch_add(1, Ordering::SeqCst) + 1 == self.leaves_at {
            self.disk.leaves().unwrap();
        }
        let limits = ExtractLimits {
            max_chars: 400,
            ..*limits
        };
        self.inner.extract(input, &limits, cancel)
    }
}

fn open(dir: &TestDir, reader: &Arc<Reader>) -> Engine {
    Engine::open_lexical_with_extraction_for_test(
        config(dir),
        Arc::new(NoopEvents),
        Arc::clone(reader) as Arc<dyn ExtractionService>,
    )
    .unwrap()
}

/// Wait until no walk runs and no job is left.
fn settle(engine: &Engine) {
    let control = engine.index_control();
    let _ = control.wait_for_reconcile(PATIENCE);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = control.status();
        let done = status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0);
        if done {
            return;
        }
        assert!(Instant::now() < deadline, "jobs are left: {status:?}");
        std::thread::yield_now();
    }
}

fn walk(engine: &Engine, root: &str, by_hand: bool) {
    if by_hand {
        let scope = ReindexScope::Root(root.to_string());
        let summary = engine.index_control().reindex(scope).unwrap().wait();
        assert_eq!(summary.errors, 0, "{summary:?}");
    } else {
        let report = engine.index_control().reconcile(ReconcileScope::All);
        assert!(report.failed.is_none(), "{report:?}");
        settle(engine);
    }
}

fn finds(engine: &Engine, word: &str) -> bool {
    let request = SearchRequest {
        query: word.to_string(),
        limit: Some(5),
        utc_offset_minutes: None,
        typing: false,
    };
    !engine.search(&request).unwrap().hits.is_empty()
}

fn write_long_text(path: &Path) -> std::io::Result<()> {
    let filler = "The survey of the northern bank went on for several weeks. ".repeat(4);
    let text = format!("firstneedle {filler}\n\n{filler}\n\n{filler}\n\nlastneedle {filler}");
    std::fs::write(path, text)
}

// SPEC-0007-R75: a long text is read in passes. The rest of it is read when the disk is
// back.
#[test]
fn a_long_text_is_read_to_its_end_when_its_disk_is_back() -> TestResult {
    for by_hand in [false, true] {
        let dir = TestDir::new("unread-long")?;
        let disk = Arc::new(Disk::new(&dir)?);
        write_long_text(&disk.folder.join("survey.txt"))?;
        let reader = Reader::new(&disk, 1, 2);
        let engine = open(&dir, &reader);
        let root = engine.add_root(&disk.folder)?;
        engine.set_root_watching(&root.id, false)?;
        walk(&engine, &root.id, true);
        assert!(finds(&engine, "firstneedle"), "the first pass is in");
        assert!(
            !finds(&engine, "lastneedle"),
            "the disk left before the end"
        );

        disk.comes_back()?;
        walk(&engine, &root.id, by_hand);
        assert!(finds(&engine, "firstneedle") && finds(&engine, "lastneedle"));
        let reads = reader.reads();
        walk(&engine, &root.id, by_hand);
        assert_eq!(reader.reads(), reads, "what is known is not asked again");
        engine.shutdown()?;
    }
    Ok(())
}

// SPEC-0007-R75, R62: after an update that reads a format better, its files are read once
// more. One whose disk goes away just then is read when the disk is back.
#[test]
fn a_file_to_read_again_after_an_update_waits_for_its_disk() -> TestResult {
    for by_hand in [false, true] {
        let dir = TestDir::new("unread-update")?;
        let disk = Arc::new(Disk::new(&dir)?);
        std::fs::write(
            disk.folder.join("notes.txt"),
            "Field notes about the river, written along the northern bank.",
        )?;
        let engine = open(&dir, &Reader::new(&disk, 1, 0));
        let root = engine.add_root(&disk.folder)?;
        engine.set_root_watching(&root.id, false)?;
        walk(&engine, &root.id, true);
        engine.shutdown()?;

        let reader = Reader::new(&disk, 2, 1);
        let engine = open(&dir, &reader);
        settle(&engine);
        assert_eq!(reader.reads(), 1, "the disk left while the file was read");
        assert!(finds(&engine, "northern"), "the old text stays");

        disk.comes_back()?;
        walk(&engine, &root.id, by_hand);
        assert_eq!(reader.reads(), 2, "the file is read again");
        walk(&engine, &root.id, by_hand);
        assert_eq!(reader.reads(), 2, "what is known is not asked again");
        engine.shutdown()?;
    }
    Ok(())
}
