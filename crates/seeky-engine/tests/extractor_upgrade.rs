//! Extractor recipe upgrades end to end (SPEC-0007-R62, SPEC-0006-R59,
//! ADR-0091): after a recipe bump, the reconcile re-extracts the bumped
//! formats' unchanged files once, through the normal lanes, and nothing else.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{NoopEvents, TestDir, config, wait_until, write_stored_zip};
use seeky_core::{
    CancelToken, Coverage, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractRecipe, ExtractedDocument, ExtractionService, FileSignature, ParseStage, PartialReason,
    RecipeVersions, TIFF_EXTENSIONS,
};
use seeky_engine::{Engine, SearchRequest};
use seeky_store::{FileRecord, PassageRecord, Store, StoreConfig, VolumeDiskSpace, WriteCommand};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const NOTES: &str = "Alpha beta gamma field notes about the river survey, written over \
    several weeks of careful measurement along the northern bank of the valley.";

/// The real extractor with chosen recipe versions, counting extractions per
/// format and optionally holding plain-text extractions at a gate.
struct Counting {
    inner: seeky_extract::InProcessExtraction,
    versions: HashMap<DocumentFormat, RecipeVersions>,
    /// The versions of TIFF, when they differ from the build's.
    tiff: Option<RecipeVersions>,
    /// An extension that this build cannot read, as a damaged file.
    refuses: Option<&'static str>,
    counts: Mutex<HashMap<DocumentFormat, usize>>,
    gate: Option<Arc<(Mutex<bool>, Condvar)>>,
}

impl Counting {
    fn new(versions: &[(DocumentFormat, u32)]) -> Arc<Self> {
        Arc::new(Self::with(versions.iter().map(|&(format, version)| {
            (format, RecipeVersions::same(version))
        })))
    }

    fn with(versions: impl IntoIterator<Item = (DocumentFormat, RecipeVersions)>) -> Self {
        Self {
            inner: seeky_extract::InProcessExtraction::new(),
            versions: versions.into_iter().collect(),
            tiff: None,
            refuses: None,
            counts: Mutex::new(HashMap::new()),
            gate: None,
        }
    }

    fn count(&self, format: DocumentFormat) -> usize {
        self.counts
            .lock()
            .unwrap()
            .get(&format)
            .copied()
            .unwrap_or(0)
    }

    fn total(&self) -> usize {
        self.counts.lock().unwrap().values().sum()
    }
}

impl ExtractionService for Counting {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        *self.counts.lock().unwrap().entry(input.format).or_default() += 1;
        let extension = input.path.extension().and_then(|value| value.to_str());
        if self.refuses.is_some() && extension == self.refuses {
            return Err(ExtractError::Malformed {
                format: input.format,
                stage: ParseStage::Open,
            });
        }
        if input.format == DocumentFormat::PlainText
            && let Some(gate) = &self.gate
        {
            let (open, opened) = &**gate;
            let mut released = open.lock().unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while !*released && Instant::now() < deadline {
                released = opened
                    .wait_timeout(released, deadline - Instant::now())
                    .unwrap()
                    .0;
            }
        }
        self.inner.extract(input, limits, cancel)
    }

    fn recipe_versions(&self, format: DocumentFormat, extension: &str) -> Option<RecipeVersions> {
        let chosen = if TIFF_EXTENSIONS.contains(&extension) {
            self.tiff
        } else {
            self.versions.get(&format).copied()
        };
        chosen.or_else(|| self.inner.recipe_versions(format, extension))
    }
}

/// Wait for the startup reconcile (and its upgrade sweep) and for every lane
/// to drain.
fn settle(engine: &Engine) {
    engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30))
        .expect("startup reconcile runs when a root exists");
    assert!(wait_until(|| {
        let status = engine.index_control().status();
        status.queued_since_ms.is_none()
            && status
                .lanes
                .iter()
                .all(|lane| lane.pending == 0 && lane.in_flight == 0)
    }));
}

fn open(test_dir: &TestDir, extraction: Arc<Counting>) -> Engine {
    Engine::open_lexical_with_extraction_for_test(
        config(test_dir),
        Arc::new(NoopEvents),
        extraction,
    )
    .unwrap()
}

fn open_store(test_dir: &TestDir) -> Store {
    let data = config(test_dir).data_dir;
    Store::open(
        StoreConfig::new(data.clone()),
        Arc::new(VolumeDiskSpace::new(data)),
    )
    .unwrap()
}

/// A corpus with `notes.txt` and `memo.docx` under one registered root.
fn corpus(test_dir: &TestDir) -> (PathBuf, String) {
    let corpus = test_dir.0.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root = std::fs::canonicalize(&corpus).unwrap();
    std::fs::write(root.join("notes.txt"), NOTES).unwrap();
    write_docx(
        &root.join("memo.docx"),
        &[
            "Quarterly",
            "Revenue grows in every region this year, says the finance team.",
        ],
    );
    let store = open_store(test_dir);
    store
        .writer()
        .submit(WriteCommand::AddRoot {
            path: root.to_string_lossy().into_owned(),
        })
        .unwrap()
        .wait()
        .unwrap();
    let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
    store.shutdown().unwrap();
    (root, root_id)
}

/// Index the corpus once at the build's recipes, then close.
fn index_once(test_dir: &TestDir) {
    let engine = open(test_dir, Counting::new(&[]));
    settle(&engine);
    engine.shutdown().unwrap();
}

fn stamp(test_dir: &TestDir, root_id: &str, rel_path: &str) -> Option<ExtractRecipe> {
    let store = open_store(test_dir);
    let snapshot = store.read().unwrap();
    let file = snapshot
        .file_id_by_rel_path(root_id, rel_path)
        .unwrap()
        .unwrap();
    let recipe = snapshot.file_extract_recipe(file).unwrap();
    drop(snapshot);
    store.shutdown().unwrap();
    recipe
}

fn hits(engine: &Engine, query: &str) -> Vec<String> {
    engine
        .search(&SearchRequest {
            query: query.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })
        .map(|response| response.hits.into_iter().map(|hit| hit.title).collect())
        .unwrap_or_default()
}

// SPEC-0007-R62: a bump of one format re-extracts only that format's files,
// once, and restamps them.
#[test]
fn recipe_bump_reenqueues_only_the_bumped_formats() {
    let test_dir = TestDir::new("recipe-bump").unwrap();
    let (_root, root_id) = corpus(&test_dir);
    index_once(&test_dir);

    let counting = Counting::new(&[(DocumentFormat::PlainText, 2)]);
    let engine = open(&test_dir, counting.clone());
    settle(&engine);
    assert_eq!(counting.count(DocumentFormat::PlainText), 1);
    assert_eq!(counting.count(DocumentFormat::Docx), 0);
    assert_eq!(counting.total(), 1);
    engine.shutdown().unwrap();
    assert_eq!(
        stamp(&test_dir, &root_id, "notes.txt").map(|recipe| recipe.version),
        Some(2)
    );
}

// SPEC-0007-R62: unchanged recipes cost no extraction and no job.
#[test]
fn unchanged_recipes_do_no_upgrade_work() {
    let test_dir = TestDir::new("recipe-unchanged").unwrap();
    let (_root, root_id) = corpus(&test_dir);
    index_once(&test_dir);

    let counting = Counting::new(&[]);
    let engine = open(&test_dir, counting.clone());
    let report = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30))
        .expect("startup reconcile");
    assert_eq!(report.enqueued, 0, "no upgrade jobs");
    settle(&engine);
    assert_eq!(counting.total(), 0);
    engine.shutdown().unwrap();
    let store = open_store(&test_dir);
    assert!(
        store
            .read()
            .unwrap()
            .root_extract_recipes(&root_id)
            .unwrap()
            .is_some()
    );
    store.shutdown().unwrap();
}

// SPEC-0007-R62: a sweep whose root table was never stored (an interruption
// after the jobs, before the table) runs again and finds nothing stale.
#[test]
fn upgrade_sweep_is_idempotent_after_an_interruption() {
    let test_dir = TestDir::new("recipe-idempotent").unwrap();
    let (_root, root_id) = corpus(&test_dir);
    index_once(&test_dir);
    let bump = [(DocumentFormat::PlainText, 2)];
    let first = Counting::new(&bump);
    let engine = open(&test_dir, first.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(first.total(), 1);

    // Lose the root's table, as an interrupted sweep leaves it.
    let store = open_store(&test_dir);
    store
        .writer()
        .submit(WriteCommand::RecordRootExtractRecipes {
            root_id: root_id.clone(),
            recipes: "{}".to_string(),
        })
        .unwrap()
        .wait()
        .unwrap();
    store.shutdown().unwrap();

    let again = Counting::new(&bump);
    let engine = open(&test_dir, again.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(again.total(), 0, "nothing is stale twice");
    let store = open_store(&test_dir);
    assert_ne!(
        store
            .read()
            .unwrap()
            .root_extract_recipes(&root_id)
            .unwrap()
            .as_deref(),
        Some("{}"),
        "the sweep stored the build's table"
    );
    store.shutdown().unwrap();
}

// SPEC-0007-R62: an unavailable root keeps its old table and is swept when it
// returns.
#[test]
fn offline_root_is_swept_when_it_becomes_available() {
    let test_dir = TestDir::new("recipe-offline").unwrap();
    let (root, root_id) = corpus(&test_dir);
    index_once(&test_dir);
    let table_before = {
        let store = open_store(&test_dir);
        let table = store
            .read()
            .unwrap()
            .root_extract_recipes(&root_id)
            .unwrap();
        store.shutdown().unwrap();
        table
    };
    let away = test_dir.0.join("away");
    std::fs::rename(&root, &away).unwrap();

    let bump = [(DocumentFormat::PlainText, 2)];
    let offline = Counting::new(&bump);
    let engine = open(&test_dir, offline.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(offline.total(), 0);
    let store = open_store(&test_dir);
    assert_eq!(
        store
            .read()
            .unwrap()
            .root_extract_recipes(&root_id)
            .unwrap(),
        table_before,
        "an offline root keeps its table"
    );
    store.shutdown().unwrap();

    std::fs::rename(&away, &root).unwrap();
    let online = Counting::new(&bump);
    let engine = open(&test_dir, online.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(online.count(DocumentFormat::PlainText), 1);
    assert_eq!(online.total(), 1);
}

// SPEC-0007-R62, budget S5: a query is served while an upgrade extraction is
// in flight.
#[test]
fn search_is_served_while_the_upgrade_sweep_runs() {
    let test_dir = TestDir::new("recipe-search").unwrap();
    let (_root, _root_id) = corpus(&test_dir);
    index_once(&test_dir);

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let counting = Arc::new(Counting {
        gate: Some(gate.clone()),
        ..Counting::with([(DocumentFormat::PlainText, RecipeVersions::same(2))])
    });
    let engine = open(&test_dir, counting.clone());
    assert!(
        wait_until(|| counting.count(DocumentFormat::PlainText) == 1),
        "the upgrade extraction started"
    );
    let started = Instant::now();
    let found = hits(&engine, "survey");
    assert!(found.iter().any(|title| title == "notes"), "{found:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    {
        let (open, opened) = &*gate;
        *open.lock().unwrap() = true;
        opened.notify_all();
    }
    settle(&engine);
    engine.shutdown().unwrap();
}

// SPEC-0007-R62, ADR-0091: a store upgraded from 0.7.3 (NULL stamps, no root
// table) re-extracts its `.docx` with today's recipe so glued words split,
// leaves the `.txt` alone, and a second open does no recipe work. The v11 to
// v14 schema step itself is covered by the store's migration tests.
#[test]
fn upgraded_0_7_3_store_reextracts_glued_docx_words_once() {
    let test_dir = TestDir::new("recipe-073").unwrap();
    let corpus = test_dir.0.join("corpus");
    std::fs::create_dir_all(&corpus).unwrap();
    let root = std::fs::canonicalize(&corpus).unwrap();
    let docx = root.join("memo.docx");
    write_docx(
        &docx,
        &[
            "Quarterly",
            "Revenue grows in every region this year, says the finance team.",
        ],
    );
    let txt = root.join("notes.txt");
    std::fs::write(&txt, NOTES).unwrap();
    let root_id = {
        let store = open_store(&test_dir);
        store
            .writer()
            .submit(WriteCommand::AddRoot {
                path: root.to_string_lossy().into_owned(),
            })
            .unwrap()
            .wait()
            .unwrap();
        let root_id = store.read().unwrap().list_roots().unwrap()[0].id.clone();
        seed_legacy(
            &store,
            &root_id,
            &docx,
            "docx",
            "QuarterlyRevenue grows in every region this year, says the finance team.",
        );
        seed_legacy(
            &store,
            &root_id,
            &txt,
            "txt",
            "seeded 0.7.3 notes text kept as is",
        );
        store.shutdown().unwrap();
        root_id
    };

    let counting = Counting::new(&[]);
    let engine = open(&test_dir, counting.clone());
    settle(&engine);
    let found = hits(&engine, "revenue");
    assert!(found.iter().any(|title| title == "memo"), "{found:?}");
    assert_eq!(counting.count(DocumentFormat::Docx), 1);
    assert_eq!(counting.total(), 1, "the .txt is not extracted");
    engine.shutdown().unwrap();
    {
        let store = open_store(&test_dir);
        let snapshot = store.read().unwrap();
        let notes = snapshot
            .file_id_by_rel_path(&root_id, "notes.txt")
            .unwrap()
            .unwrap();
        assert_eq!(
            snapshot.passages_for_file(notes).unwrap()[0].text,
            "seeded 0.7.3 notes text kept as is"
        );
        let memo = snapshot
            .file_id_by_rel_path(&root_id, "memo.docx")
            .unwrap()
            .unwrap();
        assert_eq!(
            snapshot.file_extract_recipe(memo).unwrap(),
            Some(ExtractRecipe {
                format: DocumentFormat::Docx,
                version: 2,
            })
        );
        drop(snapshot);
        store.shutdown().unwrap();
    }

    let second = Counting::new(&[]);
    let engine = open(&test_dir, second.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(second.total(), 0, "a second open does no recipe work");
}

/// The versions of the next build when it only reads more of what was refused.
fn second_raised(format: DocumentFormat) -> (DocumentFormat, RecipeVersions) {
    let build = seeky_extract::recipe_versions(format, "");
    let raised = RecipeVersions {
        with_text: build.with_text,
        without_text: build.without_text + 1,
    };
    (format, raised)
}

/// The jobs that the startup reconcile enqueued, once every lane has drained.
fn upgrade_jobs(engine: &Engine) -> u64 {
    let report = engine
        .index_control()
        .wait_for_reconcile(Duration::from_secs(30))
        .expect("startup reconcile");
    settle(engine);
    report.enqueued
}

fn swept_table(test_dir: &TestDir, root_id: &str) -> String {
    let store = open_store(test_dir);
    let table = store.read().unwrap().root_extract_recipes(root_id).unwrap();
    store.shutdown().unwrap();
    table.expect("the root was swept")
}

// SPEC-0008-R38, SPEC-0007-R62: a change for the files without text alone makes
// another stored table, so the sweep runs and enqueues what is stale.
#[test]
fn a_change_for_files_without_text_starts_the_sweep() {
    let test_dir = TestDir::new("recipe-second-sweep").unwrap();
    let (root, root_id) = corpus(&test_dir);
    std::fs::write(root.join("broken.docx"), "not a container").unwrap();
    index_once(&test_dir);
    let before = swept_table(&test_dir, &root_id);

    let engine = open(
        &test_dir,
        Arc::new(Counting::with([second_raised(DocumentFormat::Docx)])),
    );
    assert!(upgrade_jobs(&engine) > 0, "broken.docx is enqueued");
    engine.shutdown().unwrap();
    assert_ne!(swept_table(&test_dir, &root_id), before);
}

// SPEC-0008-R38, SPEC-0007-R62: a raise of the second version alone reads no
// file that has its text.
#[test]
fn a_file_with_text_is_not_read_again_for_the_files_without() {
    let test_dir = TestDir::new("recipe-with-text").unwrap();
    let (_root, _root_id) = corpus(&test_dir);
    index_once(&test_dir);

    let counting = Arc::new(Counting::with(
        [DocumentFormat::PlainText, DocumentFormat::Docx].map(second_raised),
    ));
    let engine = open(&test_dir, counting.clone());
    assert_eq!(upgrade_jobs(&engine), 0, "nothing is stale");
    engine.shutdown().unwrap();
    assert_eq!(counting.total(), 0);
}

// SPEC-0008-R38, SPEC-0007-R62: a raise of the second version reads each file
// without text once, whether it is read now or still refused, and stamps it.
#[test]
fn a_file_without_text_is_read_again_once() {
    let test_dir = TestDir::new("recipe-without-text").unwrap();
    let (root, root_id) = corpus(&test_dir);
    // One refused file that the next build reads, and one that stays refused.
    std::fs::write(root.join("late.text"), NOTES.replace("river", "glacier")).unwrap();
    std::fs::write(root.join("broken.docx"), "not a container").unwrap();
    let older = Arc::new(Counting {
        refuses: Some("text"),
        ..Counting::with([])
    });
    let engine = open(&test_dir, older);
    settle(&engine);
    assert!(hits(&engine, "glacier").is_empty());
    engine.shutdown().unwrap();

    let newer = || {
        Arc::new(Counting::with(
            [DocumentFormat::PlainText, DocumentFormat::Docx].map(second_raised),
        ))
    };
    let counting = newer();
    let engine = open(&test_dir, counting.clone());
    settle(&engine);
    let found = hits(&engine, "glacier");
    assert!(found.iter().any(|title| title == "late"), "{found:?}");
    assert_eq!(
        counting.count(DocumentFormat::PlainText),
        1,
        "late.text only"
    );
    assert_eq!(counting.count(DocumentFormat::Docx), 1, "broken.docx only");
    engine.shutdown().unwrap();
    for (name, format) in [
        ("late.text", DocumentFormat::PlainText),
        ("broken.docx", DocumentFormat::Docx),
    ] {
        assert_eq!(
            stamp(&test_dir, &root_id, name),
            Some(ExtractRecipe {
                format,
                version: second_raised(format).1.without_text,
            }),
            "{name}"
        );
    }

    let again = newer();
    let engine = open(&test_dir, again.clone());
    assert_eq!(upgrade_jobs(&engine), 0);
    engine.shutdown().unwrap();
    assert_eq!(again.total(), 0, "once");
}

// SPEC-0008-R38: TIFF is by itself in the stored table and in the stale query,
// so a change for TIFF reads no other image again.
#[test]
fn a_change_for_tiff_reads_no_other_image() {
    let test_dir = TestDir::new("recipe-tiff").unwrap();
    let (root, root_id) = corpus(&test_dir);
    std::fs::write(root.join("scan.tif"), "not an image").unwrap();
    std::fs::write(root.join("photo.png"), "not an image").unwrap();
    let engine = open(&test_dir, Counting::new(&[]));
    assert!(engine.set_image_ocr(true).unwrap());
    common::settle_class_changes(&engine);
    settle(&engine);
    engine.shutdown().unwrap();
    for name in ["scan.tif", "photo.png"] {
        assert_eq!(
            stamp(&test_dir, &root_id, name).map(|recipe| recipe.format),
            Some(DocumentFormat::Image),
            "{name} has a row without text"
        );
    }

    let build =
        |extension| seeky_extract::recipe_versions(DocumentFormat::Image, extension).without_text;
    let counting = Arc::new(Counting {
        tiff: Some(RecipeVersions::same(build("tif") + 1)),
        ..Counting::with([])
    });
    let engine = open(&test_dir, counting.clone());
    settle(&engine);
    engine.shutdown().unwrap();
    assert_eq!(counting.total(), 1, "scan.tif only");
    let version = |name| stamp(&test_dir, &root_id, name).map(|recipe| recipe.version);
    assert_eq!(version("scan.tif"), Some(build("tif") + 1));
    assert_eq!(version("photo.png"), Some(build("png")));
}

// SPEC-0007-R62, SPEC-0008-R26: an older build said that the file is damaged. That is
// written with the version of the file, so only a newer recipe opens it again.
#[test]
fn a_file_that_an_older_build_called_damaged_is_read_once_more() {
    let test_dir = TestDir::new("recipe-damaged").unwrap();
    let (root, root_id) = corpus(&test_dir);
    let docx = |version| {
        Some(ExtractRecipe {
            format: DocumentFormat::Docx,
            version,
        })
    };
    {
        let store = open_store(&test_dir);
        let mut file = legacy_record(&root_id, &root.join("memo.docx"), "docx", "");
        file.extract_recipe = docx(1);
        store
            .writer()
            .submit(WriteCommand::CommitFileWithCoverage {
                file,
                passages: Vec::new(),
                coverage: Coverage::partial(PartialReason::HardSkip),
                pending_job: None,
                jobs_done: Vec::new(),
            })
            .unwrap()
            .wait()
            .unwrap();
        store.shutdown().unwrap();
    }
    let counting = Counting::new(&[]);
    let engine = open(&test_dir, counting.clone());
    settle(&engine);
    assert_eq!(hits(&engine, "quarterly"), ["memo"]);
    assert_eq!(counting.count(DocumentFormat::Docx), 1);
    engine.shutdown().unwrap();
    assert_eq!(stamp(&test_dir, &root_id, "memo.docx"), docx(2));
}

/// The row of `path` as 0.7.3 wrote it: its real signature, `text`, no stamp.
fn legacy_record(root_id: &str, path: &Path, ext: &str, text: &str) -> FileRecord {
    let sig = FileSignature::from_metadata(&std::fs::metadata(path).unwrap());
    FileRecord {
        root_id: root_id.to_string(),
        path: path.to_path_buf(),
        title: path.file_stem().unwrap().to_string_lossy().into_owned(),
        ext: ext.to_string(),
        size: sig.size,
        modified: sig.modified_ns / 1_000_000_000,
        modified_ns: sig.modified_ns,
        file_key: None,
        language: Some("en".to_string()),
        doc_context: None,
        lossy_replacements: 0,
        extract_recipe: None,
        content: text.to_string(),
    }
}

fn seed_legacy(store: &Store, root_id: &str, path: &Path, ext: &str, text: &str) {
    store
        .writer()
        .submit(WriteCommand::CommitFile {
            file: legacy_record(root_id, path, ext, text),
            passages: vec![PassageRecord {
                ordinal: 0,
                text: text.to_string(),
                page: None,
                start: 0,
                end: i64::try_from(text.chars().count()).unwrap(),
                token_len: Some(12),
                locator: None,
                heading_path: None,
            }],
            jobs_done: Vec::new(),
        })
        .unwrap()
        .wait()
        .unwrap();
}

/// A minimal `.docx` with one paragraph per entry.
fn write_docx(path: &Path, paragraphs: &[&str]) {
    let body: String = paragraphs
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    write_stored_zip(
        path,
        &[
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            ("word/document.xml", document.as_bytes()),
        ],
    );
}
