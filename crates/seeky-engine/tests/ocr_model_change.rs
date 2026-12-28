//! Another OCR model leaves an index as it is (SPEC-0009-R20, ADR-0129): the whole
//! engine, over a real store and scheduler, with stand-ins for both models.
//!
//! Every table of the store is compared, so that none is left out.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::ocr::{CountingEmbedder, NoPressure};
use common::{NoopEvents, TestDir, TestResult, config, settle_class_changes, tiff_of, wait_until};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, FileId, GovernorHint, GovernorMode, ImageInput,
    IndexerEvent, InferError, OcrCapabilityIdentity, OcrEngine, OcrPageText, SearchRequest,
    TaggedVector, TextEmbedder,
};
use seeky_engine::Engine;
use seeky_engine::indexing::{
    DocumentRasterizers, FakeClock, OcrLane, OcrPassHooks, OcrRasterizers, OcrRunConfig,
    ReconcileScope,
};
use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use seeky_store::{Store, StoreConfig, VolumeDiskSpace, every_row};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Every page of every scan has one colour, and its green says which page it is.
/// Each has a word of its own.
const WORDS: [(u8, &str); 13] = [
    (10, "moradia"),
    (20, "condominio"),
    (30, "senhorio"),
    (40, "carimbo"),
    (50, "portaria"),
    (60, "rasura"),
    (70, "escritura"),
    (80, "hipoteca"),
    (90, "penhora"),
    (100, "cartorio"),
    (110, "testamento"),
    (25, "garagem"),
    (120, "procuracao"),
];

fn page(green: u8) -> [u8; 3] {
    [220, green, 220]
}

fn word(green: u8) -> &'static str {
    let found = WORDS.iter().find(|(known, _)| *known == green);
    found.expect("a page of the corpus").1
}

/// The pages of the long scan, and the one on which the first model stops.
const LONG: [u8; 5] = [70, 80, 90, 100, 110];
const HALT_AT: u8 = 80;
/// The page on which the first model fails.
const FAILS: u8 = 60;

struct Model {
    identity: OcrCapabilityIdentity,
    says: &'static str,
    /// The green of each page that the model was given.
    calls: Mutex<Vec<u8>>,
    /// Raised when the model reads [`HALT_AT`].
    halt: Option<Arc<AtomicBool>>,
}

impl Model {
    fn new(name: &str, says: &'static str, halt: Option<Arc<AtomicBool>>) -> Arc<Self> {
        Arc::new(Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: format!("fake-ocr-{name}"),
                revision: format!("rev-{name}"),
            },
            says,
            calls: Mutex::new(Vec::new()),
            halt,
        })
    }

    fn calls(&self) -> Vec<u8> {
        let mut calls = self.calls.lock().unwrap().clone();
        calls.sort_unstable();
        calls
    }
}

impl OcrEngine for Model {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        let green = bytes[1];
        self.calls.lock().unwrap().push(green);
        if green == HALT_AT
            && let Some(halt) = &self.halt
        {
            halt.store(true, Ordering::SeqCst);
        }
        if green == FAILS {
            return Err(InferError::NonFiniteOutput);
        }
        Ok(OcrPageText {
            text: format!("{} {}", self.says, word(green)),
            lines: Vec::new(),
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

/// The embedding model: its vectors depend on the text, and it keeps what it was
/// given.
struct Embedder {
    model: CountingEmbedder,
    texts: Mutex<Vec<String>>,
}

impl Embedder {
    fn texts(&self) -> Vec<String> {
        self.texts.lock().unwrap().clone()
    }

    fn has_read(&self, green: u8) -> bool {
        self.texts().iter().any(|text| text.contains(word(green)))
    }
}

impl TextEmbedder for Embedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        self.model.descriptor()
    }

    fn dimension(&self) -> u32 {
        self.model.dimension()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        self.model.embed_query(text)
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let texts = passages.iter().map(|text| (*text).to_string());
        self.texts.lock().unwrap().extend(texts);
        self.model.embed_passages(passages, cancel)
    }

    fn apply_governor_hint(&self, hint: GovernorHint) -> Result<(), InferError> {
        self.model.apply_governor_hint(hint)
    }
}

/// File name and page of each page that was drawn.
type Drawn = Arc<Mutex<Vec<(String, u32)>>>;

struct CountingRasterizers {
    documents: DocumentRasterizers,
    drawn: Drawn,
}

impl OcrRasterizers for CountingRasterizers {
    fn supports_path(&self, path: &Path) -> bool {
        self.documents.supports_path(path)
    }

    fn rasterizer(&self, path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        let (pages, count) = self.documents.rasterizer(path)?;
        let counting = CountingPages {
            pages,
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            drawn: Arc::clone(&self.drawn),
        };
        Ok((Arc::new(counting), count))
    }
}

struct CountingPages {
    pages: Arc<dyn PageRasterizer>,
    name: String,
    drawn: Drawn,
}

impl PageRasterizer for CountingPages {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        self.drawn.lock().unwrap().push((self.name.clone(), page));
        self.pages.render(page, request)
    }

    fn page_count(&self) -> Result<u32, RasterError> {
        self.pages.page_count()
    }
}

/// One start of the application.
struct Session {
    engine: Engine,
    embedder: Arc<Embedder>,
    drawn: Drawn,
}

impl Session {
    /// Open the index; the lanes of the recognition pause while `halt` is raised.
    fn open(test_dir: &TestDir, halt: &Arc<AtomicBool>) -> Self {
        let drawn = Drawn::default();
        let halt = Arc::clone(halt);
        let lane = Arc::new(OcrLane::production(
            OcrRunConfig::default(),
            Arc::new(CountingRasterizers {
                documents: DocumentRasterizers::new(None),
                drawn: Arc::clone(&drawn),
            }),
            Arc::new(FakeClock::new(1_000)),
            Arc::new(NoPressure(AtomicBool::new(false))),
            Arc::new(move || {
                if halt.load(Ordering::SeqCst) {
                    GovernorMode::Paused
                } else {
                    GovernorMode::Default
                }
            }),
            OcrPassHooks::default(),
        ));
        let embedder = Arc::new(Embedder {
            model: CountingEmbedder::new(),
            texts: Mutex::new(Vec::new()),
        });
        let engine = Engine::open_with_ocr_for_test(
            config(test_dir),
            Arc::new(NoopEvents),
            Arc::clone(&embedder) as Arc<dyn TextEmbedder>,
            lane,
        )
        .expect("open the engine");
        Self {
            engine,
            embedder,
            drawn,
        }
    }

    /// Install `model`; returns how many files the search for files queued.
    fn install(&self, model: &Arc<Model>) -> usize {
        self.engine
            .install_ocr_engine(Arc::clone(model) as Arc<dyn OcrEngine>)
            .expect("install the recognition")
    }

    /// Wait for the walk of the folders and then for idle lanes.
    fn rest(&self) {
        let control = self.engine.index_control();
        control
            .wait_for_reconcile(Duration::from_secs(120))
            .expect("startup reconcile");
        let idle = wait_until(|| {
            let lanes = control.status().lanes;
            lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
        });
        assert!(idle, "lanes did not settle: {:?}", control.status());
    }

    fn walk(&self) {
        let _ = self.engine.index_control().reconcile(ReconcileScope::All);
        self.rest();
    }

    fn drawn(&self) -> Vec<(String, u32)> {
        let mut drawn = self.drawn.lock().unwrap().clone();
        drawn.sort();
        drawn
    }

    /// Page and text of the first hit for the word of a page.
    fn first_hit(&self, green: u8) -> (Option<i64>, String) {
        let request = SearchRequest {
            query: word(green).into(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        };
        let hits = self.engine.search(&request).expect("search").hits;
        let first = hits.into_iter().next().expect("a hit");
        (first.page, first.snippet)
    }

    fn off_and_on(&self) {
        self.engine.set_ocr_enabled(false).expect("off");
        self.engine.set_ocr_enabled(true).expect("on");
        self.rest();
    }
}

/// One row of a table, and the file that it belongs to when it belongs to one.
type Row = (Option<String>, String);

/// Every row of every table of the index, as [`every_row`] gives them.
type Picture = BTreeMap<String, Vec<Row>>;

/// How many transactions have written to the store.
fn writes(test_dir: &TestDir) -> i64 {
    every_row(&config(test_dir).data_dir).unwrap().writes
}

fn picture(test_dir: &TestDir) -> Picture {
    every_row(&config(test_dir).data_dir).unwrap().tables
}

/// The rows of all files but `name`, in the tables whose rows belong to a file.
fn of_other_files(picture: &Picture, name: &str) -> Picture {
    picture
        .iter()
        .map(|(table, rows)| {
            let rows: Vec<Row> = rows
                .iter()
                .filter(|(owner, _)| owner.as_ref().is_some_and(|owner| owner != name))
                .cloned()
                .collect();
            (table.clone(), rows)
        })
        .collect()
}

/// The model in each page row of one file, in page order.
fn models_of(test_dir: &TestDir, name: &str) -> Vec<String> {
    let data = config(test_dir).data_dir;
    let store = Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )
    .unwrap();
    let snapshot = store.read().unwrap();
    let root = snapshot.list_roots().unwrap().remove(0);
    let file: FileId = snapshot
        .file_id_by_rel_path(&root.id, name)
        .unwrap()
        .expect("the file");
    let (_, pages) = snapshot.ocr_provenance(file).unwrap();
    drop(snapshot);
    store.shutdown().unwrap();
    pages.into_iter().map(|page| page.engine_revision).collect()
}

fn scan(pages: &[u8]) -> Vec<u8> {
    let pages: Vec<_> = pages.iter().map(|green| Some(page(*green))).collect();
    tiff_of(&pages)
}

/// An uncompressed 24-bit picture of one colour. A smaller file than this is taken
/// for an icon and is never read (SPEC-0008-R33).
fn picture_of(colour: [u8; 3]) -> Vec<u8> {
    const SIDE: u32 = 160;
    let pixels = SIDE * SIDE * 3;
    let mut out = b"BM".to_vec();
    for field in [54 + pixels, 0, 54, 40, SIDE, SIDE] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    // One plane, 24 bits, no compression, no palette.
    out.extend_from_slice(&[1, 0, 24, 0]);
    out.extend_from_slice(&[0; 24]);
    let [red, green, blue] = colour;
    out.extend([blue, green, red].iter().cycle().take(pixels as usize));
    out
}

// SPEC-0009-R20: after another OCR model arrives, no page that has a record is
// drawn, read, written, or embedded again, whatever calls the search for files.
#[test]
fn an_index_does_nothing_when_the_ocr_model_changes() -> TestResult {
    let test_dir = TestDir::new("ocr-model-change")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let notes = "Plain text with a text layer of its own, longer than the threshold of a scan.\n";
    std::fs::write(corpus.join("notes.txt"), notes)?;
    std::fs::write(corpus.join("lease.tif"), scan(&[10, 20, 30]))?;
    std::fs::write(corpus.join("stamp.bmp"), picture_of(page(40)))?;
    std::fs::write(corpus.join("damaged.tif"), scan(&[50, FAILS]))?;

    // The first model reads the folder, and only two pages of the long scan.
    let halt = Arc::new(AtomicBool::new(false));
    let first = Session::open(&test_dir, &halt);
    let a = Model::new("a", "escrito pelo primeiro modelo", Some(Arc::clone(&halt)));
    first.install(&a);
    first.engine.set_ocr_enabled(true)?;
    first.engine.set_image_ocr(true)?;
    settle_class_changes(&first.engine);
    let root = first.engine.add_root(&corpus)?;
    first.engine.set_root_watching(&root.id, false)?;
    first.walk();
    std::fs::write(corpus.join("long.tif"), scan(&LONG))?;
    let _ = first.engine.index_control().reconcile(ReconcileScope::All);
    // The text of its two pages has its vectors; the job waits for the rest.
    assert!(wait_until(
        || first.embedder.has_read(LONG[0]) && first.embedder.has_read(LONG[1])
    ));
    assert_eq!(a.calls(), [10, 20, 30, 40, 50, FAILS, 70, 80]);
    let answer = first.first_hit(20);
    assert_eq!(answer.0, Some(2));
    assert!(answer.1.contains("primeiro"), "{answer:?}");
    first.engine.shutdown()?;
    halt.store(false, Ordering::SeqCst);
    let before = picture(&test_dir);

    // A start without any OCR model: the job of the long scan ends without it.
    let none = Session::open(&test_dir, &halt);
    none.rest();
    assert!(none.drawn().is_empty(), "{:?}", none.drawn());
    assert!(none.embedder.texts().is_empty());
    none.engine.shutdown()?;
    assert_eq!(models_of(&test_dir, "long.tif"), ["rev-a", "rev-a"]);

    // The second model: it gets the rest of the long scan and nothing else.
    let second = Session::open(&test_dir, &halt);
    second.rest();
    let b = Model::new("b", "lido pelo segundo modelo", None);
    assert_eq!(second.install(&b), 1, "the long scan alone");
    second.rest();
    second.off_and_on();
    assert_eq!(b.calls(), [90, 100, 110]);
    let rest: Vec<_> = [3, 4, 5].map(|page| ("long.tif".to_string(), page)).into();
    assert_eq!(second.drawn(), rest);
    let embedded = second.embedder.texts();
    assert_eq!(embedded.len(), 3, "{embedded:?}");
    assert!(embedded.iter().all(|text| text.contains("segundo")));
    assert_eq!(second.first_hit(20), answer);
    second.engine.shutdown()?;
    let after = picture(&test_dir);
    assert_eq!(
        of_other_files(&after, "long.tif"),
        of_other_files(&before, "long.tif")
    );
    // What the first model read of the long scan stayed as well.
    for table in ["passages", "ocr_pages", "vector_entries"] {
        for row in &before[table] {
            assert!(after[table].contains(row), "{table}: {row:?}");
        }
    }
    assert_eq!(
        models_of(&test_dir, "long.tif"),
        ["rev-a", "rev-a", "rev-b", "rev-b", "rev-b"]
    );

    // Once more, with nothing unfinished: no job, no row, no call.
    let written = writes(&test_dir);
    let third = Session::open(&test_dir, &halt);
    let events = third.engine.index_control().subscribe();
    third.rest();
    let b = Model::new("b", "lido pelo segundo modelo", None);
    assert_eq!(third.install(&b), 0);
    third.rest();
    third.off_and_on();
    assert!(b.calls().is_empty(), "{:?}", b.calls());
    assert!(third.drawn().is_empty(), "{:?}", third.drawn());
    assert!(third.embedder.texts().is_empty());
    assert_eq!(third.first_hit(20), answer);
    let jobs: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| matches!(event, IndexerEvent::JobFinished { .. }))
        .collect();
    assert!(jobs.is_empty(), "{jobs:?}");
    third.engine.shutdown()?;
    assert_eq!(picture(&test_dir), after);
    assert_eq!(writes(&test_dir), written + 2, "OCR off, and on");

    // A new scan and one changed page are what the second model reads.
    let last = Session::open(&test_dir, &halt);
    last.rest();
    let b = Model::new("b", "lido pelo segundo modelo", None);
    last.install(&b);
    let lease = corpus.join("lease.tif");
    std::fs::write(&lease, scan(&[10, 25, 30]))?;
    std::fs::File::options()
        .write(true)
        .open(&lease)?
        .set_modified(SystemTime::now() + Duration::from_secs(10))?;
    std::fs::write(corpus.join("new.tif"), scan(&[120]))?;
    last.walk();
    assert_eq!(b.calls(), [25, 120]);
    assert!(last.first_hit(25).1.contains("segundo"));
    assert!(last.first_hit(10).1.contains("primeiro"));
    last.engine.shutdown()?;
    assert_eq!(
        models_of(&test_dir, "lease.tif"),
        ["rev-a", "rev-b", "rev-a"]
    );
    assert_eq!(models_of(&test_dir, "new.tif"), ["rev-b"]);
    assert_eq!(models_of(&test_dir, "stamp.bmp"), ["rev-a"]);
    assert_eq!(models_of(&test_dir, "damaged.tif"), ["rev-a", "rev-a"]);
    Ok(())
}
