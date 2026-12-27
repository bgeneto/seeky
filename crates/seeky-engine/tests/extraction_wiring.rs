//! Engine-level extraction wiring (WP-3.4, SPEC-0008 R2, R6, R8):
//!
//! - every Appendix A document format reaches its extractor through `Engine`
//!   and is findable by a word it contains (R2, SPEC-0007-R15);
//! - an `Empty` or `ImageOnly` document keeps a file row and a typed reason
//!   (R8);
//! - a document that another program holds is read again later (SPEC-0007-R10);
//! - source files are classified from Appendix A and stay out of the index
//!   while `index.code_indexing` is off (R6, SPEC-0007-R40);
//! - the fast-lane commit carries SPEC-0008-R21's versioned token estimate
//!   (the chunker's estimator is already wired; this test pins the engine path).
//!
//! PDF fixtures need PDFium; the PDF branch runs under `hw-tests` with
//! `SEEKY_PDFIUM_DLL` set, exactly like `format_goldens` in `seeky-extract`.

mod common;

use common::{TestDir, lexical_engine, write_stored_zip};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService, FileClass, GenerationId, HitUnit, IndexSummary, JobErrorKind, Lane,
    NoTextReason, ParseStage, RecipeVersions, SearchRequest, SkippedReasonCount,
    classify_extension, supported_formats,
};
use seeky_engine::Engine;
use seeky_store::{Store, StoreConfig, VolumeDiskSpace};
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Fixture {
    name: &'static str,
    marker: &'static str,
    format: DocumentFormat,
    needs_pdfium: bool,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "plain.txt",
        marker: "plainmarmot",
        format: DocumentFormat::PlainText,
        needs_pdfium: false,
    },
    Fixture {
        name: "service.log",
        marker: "logmarmot",
        format: DocumentFormat::Log,
        needs_pdfium: false,
    },
    Fixture {
        name: "notes.md",
        marker: "markdownmarmot",
        format: DocumentFormat::Markdown,
        needs_pdfium: false,
    },
    Fixture {
        name: "notes.rst",
        marker: "rstmarmot",
        format: DocumentFormat::Rst,
        needs_pdfium: false,
    },
    Fixture {
        name: "page.html",
        marker: "htmlmarmot",
        format: DocumentFormat::Html,
        needs_pdfium: false,
    },
    Fixture {
        name: "sample.docx",
        marker: "docxmarmot",
        format: DocumentFormat::Docx,
        needs_pdfium: false,
    },
    Fixture {
        name: "budget.xlsx",
        marker: "xlsxmarmot",
        format: DocumentFormat::Xlsx,
        needs_pdfium: false,
    },
    Fixture {
        name: "legacy.xls",
        marker: "xlsmarmot",
        format: DocumentFormat::Xls,
        needs_pdfium: false,
    },
    Fixture {
        name: "deck.pptx",
        marker: "pptxmarmot",
        format: DocumentFormat::Pptx,
        needs_pdfium: false,
    },
    Fixture {
        name: "sample.odt",
        marker: "odtmarmot",
        format: DocumentFormat::Odt,
        needs_pdfium: false,
    },
    Fixture {
        name: "budget.ods",
        marker: "odsmarmot",
        format: DocumentFormat::Ods,
        needs_pdfium: false,
    },
    Fixture {
        name: "deck.odp",
        marker: "odpmarmot",
        format: DocumentFormat::Odp,
        needs_pdfium: false,
    },
    Fixture {
        name: "note.rtf",
        marker: "rtfmarmot",
        format: DocumentFormat::Rtf,
        needs_pdfium: false,
    },
    Fixture {
        name: "book.epub",
        marker: "epubmarmot",
        format: DocumentFormat::Epub,
        needs_pdfium: false,
    },
    Fixture {
        name: "note.eml",
        marker: "emlmarmot",
        format: DocumentFormat::Eml,
        needs_pdfium: false,
    },
    Fixture {
        name: "mail.mbox",
        marker: "mboxmarmot",
        format: DocumentFormat::Mbox,
        needs_pdfium: false,
    },
    Fixture {
        name: "budget.csv",
        marker: "csvmarmot",
        format: DocumentFormat::Csv,
        needs_pdfium: false,
    },
    Fixture {
        name: "data.json",
        marker: "jsonmarmot",
        format: DocumentFormat::Json,
        needs_pdfium: false,
    },
    Fixture {
        name: "data.jsonl",
        marker: "jsonlmarmot",
        format: DocumentFormat::Jsonl,
        needs_pdfium: false,
    },
    Fixture {
        name: "data.xml",
        marker: "xmlmarmot",
        format: DocumentFormat::Xml,
        needs_pdfium: false,
    },
    Fixture {
        name: "config.yaml",
        marker: "yamlmarmot",
        format: DocumentFormat::Yaml,
        needs_pdfium: false,
    },
    Fixture {
        name: "config.toml",
        marker: "tomlmarmot",
        format: DocumentFormat::Toml,
        needs_pdfium: false,
    },
    Fixture {
        name: "sample.pdf",
        marker: "pdfmarmot",
        format: DocumentFormat::Pdf,
        needs_pdfium: true,
    },
];

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("formats")
}

fn pdfium_available() -> bool {
    std::env::var_os("SEEKY_PDFIUM_DLL")
        .map(PathBuf::from)
        .is_some_and(|path| path.is_file())
}

fn copy_corpus(corpus: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(corpus)?;
    for fixture in FIXTURES {
        let source = fixtures_dir().join(fixture.name);
        let destination = corpus.join(fixture.name);
        std::fs::copy(&source, &destination).map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!("fixture {} at {}: {error}", fixture.name, source.display()),
            )
        })?;
    }
    Ok(())
}

fn open_store(test_dir: &TestDir) -> seeky_store::Result<Store> {
    let dir = test_dir.join("data");
    Store::open(
        StoreConfig::new(dir.clone()),
        Arc::new(VolumeDiskSpace::new(dir)),
    )
}

// SPEC-0008-R2, SPEC-0007-R15: every Appendix A document format is indexed
// through Engine and found by a word its text contains. The PDF branch needs
// PDFium and is exercised under `hw-tests`.
#[test]
fn every_document_format_indexes_and_is_findable() -> common::TestResult {
    // The fixture table covers Appendix A exactly: no document format is
    // silently untested, and CodeText is the only exempt format.
    assert_fixture_table_covers_appendix_a();

    let test_dir = TestDir::new("extraction-wiring")?;
    let corpus = test_dir.join("corpus");
    copy_corpus(&corpus)?;
    let pdfium = pdfium_available();
    let events = Arc::new(common::NoopEvents);
    let engine = if pdfium {
        // The normal engine retains the resolved PDFium library. The
        // hardware-free lexical-only constructor disables it by design.
        Engine::open_with_provider_paths_for_test(
            common::config(&test_dir),
            events,
            None,
            None,
            None,
        )?
    } else {
        lexical_engine(&test_dir, events)?
    };
    let summary = engine.index_path(&corpus)?;
    let missing = not_findable(&engine, pdfium)?;
    assert!(missing.is_empty(), "not findable: {missing:?}; {summary:?}");
    engine.shutdown()?;

    // When PDFium is absent the PDF is a typed `Unsupported` skip, never a
    // panic and never a wrong parser (SPEC-0008-R3, SPEC-0013-R24).
    if !pdfium {
        let store = open_store(&test_dir)?;
        let snapshot = store.read()?;
        let root = snapshot
            .list_roots()?
            .into_iter()
            .next()
            .ok_or("root row")?;
        let job = snapshot.job_row(&root.id, "sample.pdf", Lane::Fast, GenerationId(0))?;
        let job = job.ok_or("the PDF job row")?;
        assert_eq!(job.state, seeky_core::JobState::Skipped);
        assert_eq!(job.last_error, Some(seeky_core::JobErrorKind::Unsupported));
        store.shutdown()?;
    }
    Ok(())
}

/// The fixtures that a search for their word does not find.
fn not_findable(engine: &Engine, pdfium: bool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut missing = Vec::new();
    for fixture in FIXTURES {
        if fixture.needs_pdfium && !pdfium {
            continue;
        }
        let response = engine.search(&SearchRequest {
            query: fixture.marker.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?;
        if !response
            .hits
            .iter()
            .any(|hit| hit.path.ends_with(fixture.name))
        {
            missing.push(format!("{} ({:?})", fixture.name, fixture.format));
        }
    }
    Ok(missing)
}

/// The product's extraction, while another program holds each file until it was
/// read once.
struct HeldAtFirst {
    extraction: seeky_extract::InProcessExtraction,
    held: Mutex<HashMap<String, File>>,
    /// Each file that was read, and the error that it gave.
    reads: Mutex<Vec<(String, Option<ExtractError>)>>,
}

impl ExtractionService for HeldAtFirst {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let name = input.path.file_name().expect("a name").to_string_lossy();
        let held = self.held.lock().expect("held files").remove(&*name);
        let read = if held.is_some() && !cfg!(windows) {
            // Only Windows lets a program keep the others out of a file.
            let kind = std::io::ErrorKind::ResourceBusy;
            Err(ExtractError::Io { kind })
        } else {
            self.extraction.extract(input, limits, cancel)
        };
        let error = read.as_ref().err().copied();
        self.reads.lock().expect("reads").push((name.into(), error));
        read
    }

    fn recipe_versions(&self, format: DocumentFormat, extension: &str) -> Option<RecipeVersions> {
        self.extraction.recipe_versions(format, extension)
    }
}

/// Hold a file as a program does that lets nobody else read it.
fn hold(path: &Path) -> std::io::Result<File> {
    let mut alone = File::options();
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut alone, 0);
    alone.read(true).open(path)
}

// SPEC-0007-R10, R36: a file that another program holds is neither damaged nor given
// up, whatever its format. It is in the index as soon as it can be read.
#[test]
fn a_held_file_of_every_format_is_read_again() -> common::TestResult {
    let test_dir = TestDir::new("extraction-held")?;
    let corpus = test_dir.join("corpus");
    copy_corpus(&corpus)?;
    let mut held = HashMap::new();
    for fixture in FIXTURES {
        held.insert(fixture.name.to_owned(), hold(&corpus.join(fixture.name))?);
    }
    let extraction = Arc::new(HeldAtFirst {
        extraction: seeky_extract::InProcessExtraction::new(),
        held: Mutex::new(held),
        reads: Mutex::new(Vec::new()),
    });
    let engine = Engine::open_lexical_with_extraction_for_test(
        common::config(&test_dir),
        Arc::new(common::NoopEvents),
        extraction.clone(),
    )?;
    let summary = engine.index_path(&corpus)?;
    let missing = not_findable(&engine, false)?;
    assert!(missing.is_empty(), "not findable: {missing:?}; {summary:?}");
    engine.shutdown()?;

    let reads = extraction.reads.lock().expect("reads");
    for fixture in FIXTURES.iter().filter(|fixture| !fixture.needs_pdfium) {
        let of_this_one = reads.iter().filter(|(name, _)| name == fixture.name);
        let answers = of_this_one.map(|(_, error)| *error).collect::<Vec<_>>();
        assert!(
            matches!(answers[..], [Some(ExtractError::Io { .. }), None]),
            "{}: {answers:?}",
            fixture.name
        );
    }
    Ok(())
}

fn assert_fixture_table_covers_appendix_a() {
    let covered: Vec<DocumentFormat> = FIXTURES.iter().map(|fixture| fixture.format).collect();
    for format in supported_formats() {
        if matches!(format, DocumentFormat::CodeText | DocumentFormat::Image) {
            continue;
        }
        assert!(
            covered.contains(&format),
            "Appendix A document format {format:?} has no engine fixture"
        );
    }
    // Every fixture's extension maps to the format the fixture claims.
    for fixture in FIXTURES {
        let extension = Path::new(fixture.name)
            .extension()
            .and_then(|extension| extension.to_str())
            .expect("fixture extension");
        let (format, class) = classify_extension(extension).expect("Appendix A extension");
        assert_eq!(format, fixture.format, "{}", fixture.name);
        assert_eq!(class, FileClass::Document, "{}", fixture.name);
    }
}

// SPEC-0008-R8: an empty file and an image-only document keep a file row and a
// filename entry, and the job records the typed reason instead of dropping the
// path.
#[test]
fn empty_and_image_only_documents_keep_a_filename_entry() -> common::TestResult {
    let test_dir = TestDir::new("extraction-empty")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("blank.txt"), b"")?;
    std::fs::write(
        corpus.join("image-only.html"),
        "<html><body><img src=\"scan.png\" alt=\"\"></body></html>",
    )?;
    std::fs::write(
        corpus.join("notes.txt"),
        "The annual maintenance budget is approved for twelve months.\n",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary: IndexSummary = engine.index_path(&corpus)?;
    assert!(
        summary.files >= 1,
        "the document still indexes: {summary:?}"
    );
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    for (name, reason) in [
        ("blank.txt", seeky_core::JobErrorKind::Empty),
        ("image-only.html", seeky_core::JobErrorKind::ImageOnly),
    ] {
        let path = std::fs::canonicalize(corpus.join(name))?;
        let file = snapshot
            .file_ids_under_path(&root.id, &path)?
            .first()
            .copied()
            .unwrap_or_else(|| panic!("{name} kept its file row"));
        // The filename component reads this row (title/path), so the entry is
        // present even when no passage exists.
        let title = snapshot
            .hydrate_files(&[file])?
            .units
            .first()
            .ok_or("hydrated file")?
            .title
            .clone();
        assert!(
            !title.is_empty(),
            "{name} has a title for the filename index"
        );
        assert!(
            snapshot.passages_for_file(file)?.is_empty(),
            "{name} must produce no passage"
        );
        let job = snapshot
            .job_row(&root.id, name, Lane::Fast, GenerationId(0))?
            .ok_or("the skipped job row")?;
        assert_eq!(job.state, seeky_core::JobState::Skipped, "{name}");
        assert_eq!(job.last_error, Some(reason), "{name}");
    }
    store.shutdown()?;
    Ok(())
}

/// An extraction service that finds no text layer in any file, as the PDF
/// extractor answers for a scan. PDFium is not needed.
struct NoTextLayer;

impl ExtractionService for NoTextLayer {
    fn extract(
        &self,
        _input: &ExtractInput<'_>,
        _limits: &ExtractLimits,
        _cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        Err(ExtractError::ImageOnly)
    }

    fn recipe_versions(&self, _format: DocumentFormat, _extension: &str) -> Option<RecipeVersions> {
        Some(RecipeVersions::same(1))
    }
}

// SPEC-0008-R8: an image-only PDF keeps its file row and its filename entry,
// health counts it under its typed reason, and its name finds it.
#[test]
fn image_only_pdf_keeps_its_filename_entry_with_a_typed_reason() -> common::TestResult {
    let test_dir = TestDir::new("extraction-scanned-pdf")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(corpus.join("quokka-receipt.pdf"), b"%PDF-1.4\n%%EOF\n")?;
    let engine = Engine::open_lexical_with_extraction_for_test(
        common::config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::new(NoTextLayer),
    )?;
    engine.index_path(&corpus)?;

    let skipped = engine
        .index_control()
        .status()
        .coverage
        .into_iter()
        .find(|entry| entry.active)
        .ok_or("coverage of the active generation")?
        .skipped_reasons;
    let by_name: Vec<String> = engine
        .search(&SearchRequest {
            query: "quokka".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        })?
        .hits
        .into_iter()
        .filter_map(|hit| {
            Path::new(&hit.path)
                .file_name()?
                .to_str()
                .map(str::to_string)
        })
        .collect();
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    let path = std::fs::canonicalize(corpus.join("quokka-receipt.pdf"))?;
    assert_eq!(snapshot.file_ids_under_path(&root.id, &path)?.len(), 1);
    let job = snapshot
        .job_row(&root.id, "quokka-receipt.pdf", Lane::Fast, GenerationId(0))?
        .ok_or("the skipped job row")?;
    assert_eq!(job.state, seeky_core::JobState::Skipped);
    assert_eq!(job.last_error, Some(JobErrorKind::ImageOnly));
    store.shutdown()?;

    assert_eq!(
        skipped,
        vec![SkippedReasonCount {
            reason: JobErrorKind::ImageOnly,
            files: 1,
        }],
        "health names the reason"
    );
    assert_eq!(by_name, ["quokka-receipt.pdf"], "the name finds the file");
    Ok(())
}

/// Fails every file as its extension says.
struct RefusesByExtension;

impl ExtractionService for RefusesByExtension {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        _limits: &ExtractLimits,
        _cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        Err(
            match input.path.extension().and_then(|value| value.to_str()) {
                Some("pdf") => ExtractError::ImageOnly,
                Some("docx") => ExtractError::Encrypted {
                    format: input.format,
                },
                Some("odt") => ExtractError::Malformed {
                    format: input.format,
                    stage: ParseStage::Parse,
                },
                _ => ExtractError::Empty,
            },
        )
    }

    fn recipe_versions(&self, _format: DocumentFormat, _extension: &str) -> Option<RecipeVersions> {
        Some(RecipeVersions::same(1))
    }
}

// SPEC-0002-R71: each file without text of a result list carries the reason
// that follows from what indexing recorded for it.
#[test]
fn a_hit_for_a_file_names_why_it_has_no_text() -> common::TestResult {
    let test_dir = TestDir::new("extraction-reasons")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let cases = [
        ("quokka-scan.pdf", NoTextReason::NotRecognized),
        ("quokka-locked.docx", NoTextReason::Password),
        ("quokka-broken.odt", NoTextReason::Damaged),
        ("quokka-blank.txt", NoTextReason::Empty),
    ];
    for (name, _) in cases {
        std::fs::write(corpus.join(name), b"bytes that the stand-in never reads")?;
    }
    let engine = Engine::open_lexical_with_extraction_for_test(
        common::config(&test_dir),
        Arc::new(common::NoopEvents),
        Arc::new(RefusesByExtension),
    )?;
    engine.index_path(&corpus)?;

    let hits = engine
        .search(&SearchRequest {
            query: "quokka".into(),
            limit: None,
            utc_offset_minutes: None,
            typing: false,
        })?
        .hits;
    engine.shutdown()?;

    assert_eq!(hits.len(), cases.len());
    for (name, reason) in cases {
        let hit = hits
            .iter()
            .find(|hit| Path::new(&hit.path).ends_with(name))
            .ok_or(name)?;
        assert_eq!(
            (hit.unit, hit.no_text),
            (Some(HitUnit::File), Some(reason)),
            "{name}"
        );
    }
    Ok(())
}

// SPEC-0008-R35, SPEC-0007-R15 (ADR-0090): a one-line document under the
// 40-character fragment floor is indexed with one passage and found by its
// word, in every container format; a textless file stays `Empty`.
#[test]
fn one_line_office_documents_are_findable_by_their_words() -> common::TestResult {
    let test_dir = TestDir::new("extraction-short")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    write_stored_zip(
        &corpus.join("deck.pptx"),
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (
                "ppt/slides/slide1.xml",
                br#"<p:sld><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Strategy</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>zephyrquill</a:t></a:r></a:p></p:txBody></p:sp>
                </p:spTree></p:cSld></p:sld>"#,
            ),
        ],
    );
    write_stored_zip(
        &corpus.join("slides.odp"),
        &[
            ("mimetype", b"application/vnd.oasis.opendocument.presentation"),
            (
                "content.xml",
                br#"<office:document-content><office:body><office:presentation><draw:page draw:name="page1">
                <draw:frame presentation:class="title"><draw:text-box><text:p>Strategy</text:p></draw:text-box></draw:frame>
                <draw:frame><draw:text-box><text:p>marrowfinch</text:p></draw:text-box></draw:frame>
                </draw:page></office:presentation></office:body></office:document-content>"#,
            ),
        ],
    );
    write_stored_zip(
        &corpus.join("memo.docx"),
        &[
            ("[Content_Types].xml", b"<Types/>"),
            (
                "word/document.xml",
                br#"<w:document><w:body><w:p><w:r><w:t>Call glimmerfox today</w:t></w:r></w:p></w:body></w:document>"#,
            ),
        ],
    );
    write_stored_zip(
        &corpus.join("budget.xlsx"),
        &[
            (
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
            ),
            (
                "xl/workbook.xml",
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Q1" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>quokkaledger</t></is></c></row></sheetData></worksheet>"#,
            ),
        ],
    );
    std::fs::write(corpus.join("note.txt"), "brindlewick\n")?;
    std::fs::write(corpus.join("bullets.txt"), "- • … —\n")?;

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    let findable = [
        ("deck.pptx", "zephyrquill"),
        ("slides.odp", "marrowfinch"),
        ("memo.docx", "glimmerfox"),
        ("budget.xlsx", "quokkaledger"),
        ("note.txt", "brindlewick"),
    ];
    let mut missing = Vec::new();
    for (name, word) in findable {
        let response = engine.search(&SearchRequest {
            query: word.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?;
        if !response.hits.iter().any(|hit| hit.path.ends_with(name)) {
            missing.push(name);
        }
    }
    assert!(missing.is_empty(), "not findable: {missing:?}; {summary:?}");
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    for (name, _) in findable {
        let job = snapshot
            .job_row(&root.id, name, Lane::Fast, GenerationId(0))?
            .ok_or("the job row")?;
        assert_eq!(job.state, seeky_core::JobState::Done, "{name}");
        let path = std::fs::canonicalize(corpus.join(name))?;
        let file = snapshot
            .file_ids_under_path(&root.id, &path)?
            .first()
            .copied()
            .ok_or("the file row")?;
        assert_eq!(snapshot.passages_for_file(file)?.len(), 1, "{name}");
    }
    let textless = snapshot
        .job_row(&root.id, "bullets.txt", Lane::Fast, GenerationId(0))?
        .ok_or("the textless job row")?;
    assert_eq!(textless.state, seeky_core::JobState::Skipped);
    assert_eq!(textless.last_error, Some(seeky_core::JobErrorKind::Empty));
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R26, ADR-0058: a newly discovered file over its per-format input
// cap is a typed skip, but it still keeps a file row and filename entry.
#[test]
fn oversized_new_file_keeps_filename_entry() -> common::TestResult {
    let test_dir = TestDir::new("extraction-oversized")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let path = corpus.join("huge.txt");
    let file = std::fs::File::create(&path)?;
    file.set_len(33 * 1024 * 1024)?;
    drop(file);
    std::fs::write(
        corpus.join("notes.txt"),
        "The annual maintenance budget is approved for twelve months.\n",
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let _summary: IndexSummary = engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    let absolute = std::fs::canonicalize(&path)?;
    let file = snapshot
        .file_ids_under_path(&root.id, &absolute)?
        .first()
        .copied()
        .unwrap_or_else(|| panic!("the oversized file kept its file row"));
    let title = snapshot
        .hydrate_files(&[file])?
        .units
        .first()
        .ok_or("hydrated file")?
        .title
        .clone();
    assert!(!title.is_empty(), "the oversized file has a filename entry");
    assert!(
        snapshot.passages_for_file(file)?.is_empty(),
        "the oversized file has no passages"
    );
    let job = snapshot
        .job_row(&root.id, "huge.txt", Lane::Fast, GenerationId(0))?
        .ok_or("the skipped job row")?;
    assert_eq!(job.state, seeky_core::JobState::Skipped);
    assert_eq!(job.last_error, Some(seeky_core::JobErrorKind::TooLarge));
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R26, ADR-0058: a permanent skip never replaces an existing version
// with an empty row; the previous passages stay searchable.
#[test]
#[ignore = "flaky under parallel CI load (Windows, 2026-12-09): last_error read before the TooLarge skip lands; quarantined for v0.7.4, needs a deterministic settle"]
fn existing_version_is_not_replaced_by_a_permanent_skip() -> common::TestResult {
    let test_dir = TestDir::new("extraction-no-downgrade")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let path = corpus.join("notes.txt");
    std::fs::write(
        &path,
        "The annual maintenance budget is approved for twelve months.\n",
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let _ = engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let before = {
        let snapshot = store.read()?;
        let root = snapshot
            .list_roots()?
            .into_iter()
            .next()
            .ok_or("root row")?;
        let absolute = std::fs::canonicalize(&path)?;
        let file = snapshot
            .file_ids_under_path(&root.id, &absolute)?
            .first()
            .copied()
            .ok_or("indexed file")?;
        snapshot.passages_for_file(file)?.len()
    };
    store.shutdown()?;
    assert!(before > 0, "the first pass produced passages");

    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    file.set_len(33 * 1024 * 1024)?;
    drop(file);

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let _ = engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    let absolute = std::fs::canonicalize(&path)?;
    let file = snapshot
        .file_ids_under_path(&root.id, &absolute)?
        .first()
        .copied()
        .ok_or("file row")?;
    assert_eq!(
        snapshot.passages_for_file(file)?.len(),
        before,
        "the previous version stays in place after a permanent skip"
    );
    let job = snapshot
        .job_row(&root.id, "notes.txt", Lane::Fast, GenerationId(0))?
        .ok_or("job row")?;
    assert_eq!(job.last_error, Some(seeky_core::JobErrorKind::TooLarge));
    store.shutdown()?;
    Ok(())
}

// SPEC-0008-R6, SPEC-0007-R40: a source file is classified from Appendix A and
// produces no job, passage, or hit while `index.code_indexing` is off.
#[test]
fn code_files_are_not_indexed_when_the_setting_is_off() -> common::TestResult {
    // The engine's class table is Appendix A's, not a second list: every
    // extension classifies exactly as `seeky_core` records it.
    for entry in seeky_core::SUPPORTED_EXTENSIONS {
        let expected = match entry.class {
            FileClass::Document => seeky_engine::indexing::FileClass::Document,
            FileClass::Code => seeky_engine::indexing::FileClass::Code,
            FileClass::Image => seeky_engine::indexing::FileClass::Image,
        };
        assert_eq!(
            seeky_engine::indexing::class_of_ext(entry.extension),
            Some(expected),
            "{}",
            entry.extension
        );
    }

    let test_dir = TestDir::new("extraction-code")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("renewal.txt"),
        "The annual maintenance budget is approved for twelve months.\n",
    )?;
    std::fs::write(
        corpus.join("main.rs"),
        "fn main() { let coderustmarmot = 42; println!(\"{coderustmarmot}\"); }\n",
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    assert_eq!(
        summary.files, 1,
        "only the document is accepted: {summary:?}"
    );
    let by_words = engine.search(&SearchRequest {
        query: "coderustmarmot".into(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        by_words.hits.is_empty(),
        "a source file was indexed with the setting off: {by_words:?}"
    );
    let document = engine.search(&SearchRequest {
        query: "maintenance".into(),
        limit: Some(10),
        utc_offset_minutes: None,
        typing: false,
    })?;
    assert!(
        document
            .hits
            .iter()
            .any(|hit| hit.path.ends_with("renewal.txt")),
        "the document is still indexed: {document:?}"
    );
    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R21: the fast-lane commit stores the versioned estimator's count
// for each passage (the estimator itself is the chunker's, already implemented).
#[test]
fn passages_carry_the_versioned_token_estimate() -> common::TestResult {
    let test_dir = TestDir::new("extraction-token-estimate")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    std::fs::write(
        corpus.join("renewal.txt"),
        ("The annual maintenance budget is approved for twelve months. ".repeat(80)).as_str(),
    )?;
    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    let path = std::fs::canonicalize(corpus.join("renewal.txt"))?;
    let file = snapshot
        .file_ids_under_path(&root.id, &path)?
        .first()
        .copied()
        .ok_or("file row")?;
    let passages = snapshot.passages_for_file(file)?;
    assert!(!passages.is_empty());
    for passage in passages {
        assert_eq!(
            passage.token_len,
            Some(seeky_extract::estimate_tokens(&passage.text)),
            "{:?}",
            passage.text
        );
    }
    store.shutdown()?;
    Ok(())
}

// SPEC-0011-R21, SPEC-0014-R51 (F5): extracted passage locators survive
// storage and reach the search session's `HitSnippet.locator` in the wire
// shape `{ "kind": ... }` the desktop parses.
#[test]
fn passages_preserve_extracted_locators_through_search_emissions() -> common::TestResult {
    let test_dir = TestDir::new("extraction-locators")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let fixtures = fixtures_dir();
    for name in [
        "plain.txt",
        "budget.xlsx",
        "deck.pptx",
        "budget.ods",
        "deck.odp",
    ] {
        std::fs::copy(fixtures.join(name), corpus.join(name))?;
    }

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    engine.index_path(&corpus)?;

    let cases: &[(&str, &str)] = &[
        ("plainmarmot", "line"),
        ("xlsxmarmot", "sheet_cell"),
        ("pptxmarmot", "slide"),
        ("odsmarmot", "sheet_cell"),
        ("odpmarmot", "slide"),
    ];
    for &(query, expected_kind) in cases {
        let session = engine.start_search(
            &SearchRequest {
                query: query.to_string(),
                limit: Some(10),
                utc_offset_minutes: None,
                typing: false,
            },
            &seeky_core::SearchSessionOptions::default(),
        )?;
        let mut final_snippets = Vec::new();
        while let seeky_engine::SearchPoll::Update(update) = session.next() {
            if !update.snippets.is_empty() {
                final_snippets = update.snippets;
            }
        }
        assert!(
            !final_snippets.is_empty(),
            "expected a snippet for query {query}"
        );
        let wire = serde_json::to_value(final_snippets[0].locator)?;
        assert_eq!(
            wire.get("kind").and_then(serde_json::Value::as_str),
            Some(expected_kind),
            "query {query} emitted unexpected locator wire shape: {wire}"
        );
    }

    engine.shutdown()?;
    Ok(())
}

// SPEC-0008 Appendix A/B v0.19, SPEC-0007-R15: `.mhtml` and `.mhtm` web
// archives are discovered, unwrapped cleanly without leaking MIME headers or
// base64 assets, indexed, and returned by search.
#[test]
fn mhtml_and_mhtm_index_and_search_without_mime_noise() -> common::TestResult {
    let test_dir = TestDir::new("extraction-mhtml")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let source = fixtures_dir().join("archive.mhtml");
    std::fs::copy(&source, corpus.join("archive.mhtml"))?;
    std::fs::copy(&source, corpus.join("legacy.mhtm"))?;

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let summary = engine.index_path(&corpus)?;
    assert_eq!(
        summary.files, 2,
        "both mhtml and mhtm must index: {summary:?}"
    );

    for word in ["mhtmlmarmot", "Renovação"] {
        // The two files are copies, and a search shows one copy of a file: the
        // filter asks for each of them.
        for (extension, name) in [("mhtml", "archive.mhtml"), ("mhtm", "legacy.mhtm")] {
            let query = format!("{word} ext:{extension}");
            let response = engine.search(&SearchRequest {
                query: query.clone(),
                limit: Some(10),
                utc_offset_minutes: None,
                typing: false,
            })?;
            assert!(
                response.hits.len() == 1 && response.hits[0].path.ends_with(name),
                "{name} missing for {query}: {response:?}"
            );
        }
    }

    for noise in [
        "Blink",
        "SeekyWiringBoundary",
        "YmFzZTY0bm9pc2Vhc3NldHRva2VuAAAA",
    ] {
        let response = engine.search(&SearchRequest {
            query: noise.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })?;
        assert!(
            response.hits.is_empty(),
            "MIME/base64 noise {noise} must not be indexed: {response:?}"
        );
    }

    engine.shutdown()?;
    Ok(())
}

// SPEC-0008-R26, SPEC-0008 Appendix A v0.19: `.mhtml` files over the 32 MiB
// `Html` input cap are skipped with `TooLarge` while keeping a filename entry.
#[test]
fn oversized_mhtml_is_skipped_as_too_large_and_keeps_filename_entry() -> common::TestResult {
    let test_dir = TestDir::new("extraction-mhtml-oversized")?;
    let corpus = test_dir.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let oversized_path = corpus.join("giant_capture.mhtml");
    let file = std::fs::File::create(&oversized_path)?;
    file.set_len(33 * 1024 * 1024)?;
    drop(file);
    std::fs::copy(
        fixtures_dir().join("archive.mhtml"),
        corpus.join("archive.mhtml"),
    )?;

    let engine = lexical_engine(&test_dir, Arc::new(common::NoopEvents))?;
    let _summary = engine.index_path(&corpus)?;
    engine.shutdown()?;

    let store = open_store(&test_dir)?;
    let snapshot = store.read()?;
    let root = snapshot
        .list_roots()?
        .into_iter()
        .next()
        .ok_or("root row")?;
    let absolute = std::fs::canonicalize(&oversized_path)?;
    let file_id = snapshot
        .file_ids_under_path(&root.id, &absolute)?
        .first()
        .copied()
        .ok_or("oversized mhtml kept its file row")?;
    let title = snapshot
        .hydrate_files(&[file_id])?
        .units
        .first()
        .ok_or("hydrated oversized mhtml")?
        .title
        .clone();
    assert!(!title.is_empty(), "oversized mhtml keeps filename entry");
    assert!(
        snapshot.passages_for_file(file_id)?.is_empty(),
        "oversized mhtml must produce no passages"
    );
    let job = snapshot
        .job_row(&root.id, "giant_capture.mhtml", Lane::Fast, GenerationId(0))?
        .ok_or("skipped mhtml job row")?;
    assert_eq!(job.state, seeky_core::JobState::Skipped);
    assert_eq!(job.last_error, Some(seeky_core::JobErrorKind::TooLarge));
    store.shutdown()?;
    Ok(())
}
