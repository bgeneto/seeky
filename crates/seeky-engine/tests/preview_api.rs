//! Integration tests for `Engine` preview capabilities, rendering,
//! highlights, missing-PDFium fallbacks, and log privacy (SPEC-0002-R64..R66, SPEC-0017).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::write_stored_zip;

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorMode, ImageInput, InferError, Modality, ModelRole,
    OcrCapabilityIdentity, OcrEngine, OcrPageText, Precision, ProviderKind, TaggedVector,
    TextEmbedder,
};
use seeky_engine::indexing::{
    DocumentRasterizers, NoMemoryPressure, OcrLane, OcrPassHooks, OcrRunConfig, SystemClock,
};
use seeky_engine::{
    Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, Mark, PreviewInfo, PreviewKind,
    PreviewOffice, SearchRequest,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;

struct NoopEvents;
impl EngineEvents for NoopEvents {
    fn index_progress(&self, _progress: &IndexProgress) {}
    fn index_health(&self, _health: &IndexHealth) {}
}

struct StubEmbedder {
    descriptor: ActiveModelDescriptor,
}

impl StubEmbedder {
    fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "preview-stub-embed".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(4),
                space_id: Some("fake/preview-space".into()),
                parity_group: Some("pg-preview".into()),
                tokenizer_revision: Some("fake-tok".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
        }
    }
}

impl TextEmbedder for StubEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        4
    }

    fn embed_query(&self, _query: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: vec![1.0, 0.0, 0.0, 0.0],
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        let space = self.descriptor.space_id.clone().unwrap_or_default();
        Ok(passages
            .iter()
            .map(|_| TaggedVector {
                space_id: space.clone(),
                parity_group: self.descriptor.parity_group.clone(),
                modality: Modality::Text,
                values: vec![1.0, 0.0, 0.0, 0.0],
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: seeky_core::GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

struct StubOcr {
    identity: OcrCapabilityIdentity,
}

impl StubOcr {
    fn new() -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "ppocrv6-preview-test".into(),
                revision: "r1".into(),
            },
        }
    }
}

impl OcrEngine for StubOcr {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn recognize_page_detailed(
        &self,
        _image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        Ok(OcrPageText {
            text: "Diagrama architecture blueprint quarterly overview document".to_string(),
            mean_confidence: Some(0.95),
            lines: Vec::new(),
            stage_timings: None,
        })
    }
}

fn make_bmp(width: u32, height: u32) -> Vec<u8> {
    let row_bytes = width * 3;
    let pad = (4 - (row_bytes % 4)) % 4;
    let stride = row_bytes + pad;
    let pixel_bytes = stride * height;
    let file_size = 54 + pixel_bytes;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]);
    out.resize(file_size as usize, 210);
    out
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("seeky-preview-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn open_lexical_test_engine(root: &std::path::Path) -> (Engine, PathBuf) {
    let data_dir = root.join("data");
    let docs_dir = root.join("docs");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    std::fs::create_dir_all(&docs_dir).expect("docs dir");
    let config = EngineConfig {
        data_dir,
        resource_dir: None,
    };
    let engine = Engine::open_lexical(config, Arc::new(NoopEvents)).expect("open lexical");
    (engine, docs_dir)
}

fn open_ocr_test_engine(root: &std::path::Path) -> (Engine, PathBuf) {
    let data_dir = root.join("data");
    let docs_dir = root.join("docs");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    std::fs::create_dir_all(&docs_dir).expect("docs dir");
    let config = EngineConfig {
        data_dir,
        resource_dir: None,
    };
    let lane = Arc::new(OcrLane::production(
        OcrRunConfig::default(),
        Arc::new(DocumentRasterizers::new(None)),
        Arc::new(SystemClock),
        Arc::new(NoMemoryPressure),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ));
    let engine = Engine::open_with_ocr_for_test(
        config,
        Arc::new(NoopEvents),
        Arc::new(StubEmbedder::new()),
        lane,
    )
    .expect("open ocr engine");
    engine
        .install_ocr_engine(Arc::new(StubOcr::new()))
        .expect("install stub ocr");
    (engine, docs_dir)
}

fn wait_for_idle(engine: &Engine) {
    let control = engine.index_control();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut quiet_since: Option<Instant> = None;
    while Instant::now() < deadline {
        let status = control.status();
        let idle = status
            .lanes
            .iter()
            .all(|lane| lane.pending == 0 && lane.in_flight == 0);
        if idle {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(20) {
                return;
            }
        } else {
            quiet_since = None;
        }
        std::thread::yield_now();
    }
}

fn mark(text: &str) -> Mark {
    Mark {
        text: text.into(),
        start: false,
    }
}

fn search_query(engine: &Engine, query: &str) -> Vec<seeky_core::SearchHit> {
    engine
        .search(&SearchRequest {
            query: query.to_string(),
            limit: Some(10),
            utc_offset_minutes: None,
            typing: false,
        })
        .expect("search")
        .hits
}

// SPEC-0009-R17, ADR-0107: a picture with text and a hit has a preview, also
// when the recognizer got it reduced.
#[test]
fn the_preview_shows_a_picture_above_the_limit_of_the_recognizer() {
    let root = temp_dir("large-picture");
    let (engine, docs_dir) = open_ocr_test_engine(&root);
    std::fs::write(
        docs_dir.join("plan.bmp"),
        // 25 million pixels: more bytes than a decoder for the recognizer's
        // limit may take.
        common::one_color_bmp(5_000, 5_000, [220, 40, 40]),
    )
    .expect("write bmp");
    engine.set_image_ocr(true).expect("enable image ocr");
    common::settle_class_changes(&engine);
    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let hits = search_query(&engine, "blueprint");
    let id = &hits.first().expect("picture hit").doc_id;
    let page = engine
        .preview_page(id, 1, 100)
        .expect("render")
        .expect("a page");
    assert_eq!((page.width, page.height), (100, 100));

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0009-R39, SPEC-0002-R64 and R65
#[test]
fn the_preview_shows_the_page_of_a_tiff() {
    let root = temp_dir("tiff-pages");
    let (engine, docs_dir) = open_ocr_test_engine(&root);
    let colours = [[200, 10, 10], [10, 200, 10], [10, 10, 200]];
    std::fs::write(
        docs_dir.join("scan.tif"),
        common::tiff_of(&colours.map(Some)),
    )
    .expect("write tiff");
    engine.set_image_ocr(true).expect("enable image ocr");
    common::settle_class_changes(&engine);
    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let hits = search_query(&engine, "blueprint");
    let id = &hits.first().expect("picture hit").doc_id;
    assert_eq!(
        engine.preview_info(id).expect("info"),
        Some(PreviewInfo {
            kind: PreviewKind::Image,
            pages: Some(3),
        })
    );
    // A page outside the range is the nearest one.
    for (asked, shown) in [(1, 1), (2, 2), (3, 3), (0, 1), (99, 3)] {
        let page = engine
            .preview_page(id, asked, 100)
            .expect("render")
            .expect("a page");
        assert_eq!((page.page, page.page_count), (shown, 3), "asked {asked}");
        assert_eq!(page.rgb[..3], colours[shown as usize - 1], "asked {asked}");
    }

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R64
#[test]
fn preview_info_reports_pdf_pages_and_image_single_page() {
    let root = temp_dir("info");
    let (engine, docs_dir) = open_ocr_test_engine(&root);
    let txt = docs_dir.join("notes.txt");
    std::fs::write(
        &txt,
        "Confidential salary notes prepared for the annual compensation review meeting.",
    )
    .expect("write txt");
    let bmp = docs_dir.join("diagram.bmp");
    std::fs::write(&bmp, make_bmp(160, 160)).expect("write bmp");
    engine.set_image_ocr(true).expect("enable image ocr");
    common::settle_class_changes(&engine);

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let txt_hits = search_query(&engine, "compensation");
    let txt_id = &txt_hits
        .iter()
        .find(|h| h.path.ends_with("notes.txt"))
        .expect("txt hit")
        .doc_id;
    assert_eq!(
        engine.preview_info(txt_id).expect("txt info"),
        Some(PreviewInfo {
            kind: PreviewKind::Text,
            pages: None,
        })
    );

    let img_hits = search_query(&engine, "blueprint");
    let img_id = &img_hits
        .iter()
        .find(|h| h.path.ends_with("diagram.bmp"))
        .expect("img hit")
        .doc_id;
    assert_eq!(
        engine.preview_info(img_id).expect("img info"),
        Some(PreviewInfo {
            kind: PreviewKind::Image,
            pages: Some(1),
        })
    );
    let rendered_img = engine
        .preview_page(img_id, 99, 100)
        .expect("render bmp")
        .expect("bmp page");
    assert_eq!(rendered_img.page, 1);
    assert_eq!(rendered_img.page_count, 1);
    assert_eq!((rendered_img.width, rendered_img.height), (100, 100));

    // Unknown doc ID returns None.
    assert_eq!(
        engine
            .preview_info(&"nonexistent".to_string())
            .expect("missing"),
        None
    );

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R65
#[test]
fn preview_page_rejects_a_non_previewable_document() {
    let root = temp_dir("reject-text");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    let txt = docs_dir.join("readme.md");
    std::fs::write(
        &txt,
        "# Roadmap\n\nThis secret roadmap alpha document describes quarterly milestones in detail.",
    )
    .expect("write md");
    engine.index_path(&docs_dir).expect("index docs");

    let hits = search_query(&engine, "milestones");
    assert_eq!(hits.len(), 1, "hits: {hits:?}");
    let txt_id = &hits[0].doc_id;
    assert_eq!(engine.preview_page(txt_id, 1, 800).expect("no error"), None);

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R64, R65
#[test]
fn preview_page_without_pdfium_returns_no_preview() {
    let root = temp_dir("no-pdfium");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    let pdf = docs_dir.join("contract.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").expect("write pdf");
    let _ = engine.index_path(&docs_dir);

    let hits = search_query(&engine, "contract");
    if let Some(hit) = hits.first() {
        assert_eq!(engine.preview_info(&hit.doc_id).expect("info"), None);
        assert_eq!(
            engine.preview_page(&hit.doc_id, 1, 800).expect("page"),
            None
        );
    }

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> Layer<S> for LogCapture {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        struct Visitor(String);
        impl tracing::field::Visit for Visitor {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                use std::fmt::Write;
                let _ = write!(self.0, "{}={value:?} ", field.name());
            }
        }
        let mut visitor = Visitor(String::new());
        event.record(&mut visitor);
        if let Ok(mut guard) = self.0.lock() {
            guard.push(visitor.0);
        }
    }
}

// SPEC-0002-R65, SPEC-0017
#[test]
fn preview_page_does_not_log_terms_text_or_paths() {
    let root = temp_dir("privacy");
    let (engine, docs_dir) = open_ocr_test_engine(&root);
    let secret_dir = docs_dir.join("secret-client-folder");
    std::fs::create_dir_all(&secret_dir).expect("secret dir");
    let bmp = secret_dir.join("confidential_diagram_xyz.bmp");
    std::fs::write(&bmp, make_bmp(160, 160)).expect("write bmp");
    let txt = secret_dir.join("secret_notes.txt");
    std::fs::write(
        &txt,
        "ULTRA_SECRET_BODY_CONTENT_999 stored inside a local text document for verification.",
    )
    .expect("write txt");
    engine.set_image_ocr(true).expect("enable image ocr");
    common::settle_class_changes(&engine);

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let _all = common::keep_log_statements_on();
    let _guard = tracing::subscriber::set_default(subscriber);

    let img_hits = search_query(&engine, "blueprint");
    let img_id = &img_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_diagram_xyz.bmp"))
        .expect("img hit")
        .doc_id;
    let _ = engine.preview_info(img_id);
    let _ = engine.preview_page(img_id, 1, 800);
    let _ = engine.preview_page_highlights(img_id, 1, &[mark("CONFIDENTIAL_QUERY_TERM_888")]);

    let txt_hits = search_query(&engine, "ULTRA_SECRET_BODY_CONTENT_999");
    let txt_hit = txt_hits
        .iter()
        .find(|h| h.path.ends_with("secret_notes.txt"))
        .expect("txt hit");
    let _ = engine.preview_text_context(
        &txt_hit.doc_id,
        Some(txt_hit.chunk_id),
        Some(0),
        Some(5),
        None,
    );
    let _ = engine.preview_page(&txt_hit.doc_id, 1, 800);
    let _ =
        engine.preview_page_highlights(&txt_hit.doc_id, 1, &[mark("CONFIDENTIAL_QUERY_TERM_888")]);

    let logged = capture.0.lock().expect("logs").join("\n");
    for forbidden in [
        "secret-client-folder",
        "confidential_diagram_xyz",
        "secret_notes",
        "ULTRA_SECRET_BODY_CONTENT_999",
        "CONFIDENTIAL_QUERY_TERM_888",
    ] {
        assert!(
            !logged.contains(forbidden),
            "preview logs must not contain {forbidden:?}; got:\n{logged}"
        );
    }

    drop(_guard);
    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R76, SPEC-0017: a mark is text of the query.
#[test]
fn marks_are_never_logged() {
    let root = temp_dir("marks_privacy");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    std::fs::write(
        docs_dir.join("report.html"),
        "<p>SecretMarkWord111 and more.</p>",
    )
    .expect("write html");
    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let _all = common::keep_log_statements_on();
    let _guard = tracing::subscriber::set_default(subscriber);

    let hits = search_query(&engine, "SecretMarkWord111");
    let doc_id = &hits.first().expect("html hit").doc_id;
    let marks = [mark("secretmarkword111")];
    let preview = engine
        .preview_html(doc_id, &marks, Some("SecretMarkWord111 and more."), None)
        .expect("preview_html")
        .expect("html preview");
    assert_eq!(preview.match_count, 1);
    assert!(preview.has_passage);
    engine
        .preview_page_highlights(doc_id, 1, &marks)
        .expect("highlights");

    let logged = capture.0.lock().expect("logs").join("\n");
    // The preview was logged, and the word is in none of its lines.
    assert!(logged.contains("mark_count=1"), "{logged}");
    assert!(
        !logged.to_lowercase().contains("secretmarkword111"),
        "{logged}"
    );

    drop(_guard);
    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

/// The folded words of a text, with one space between them.
fn folded_words(text: &str) -> String {
    seeky_core::fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The final update of a session for `query`, with a bounded wait per step.
fn final_update(engine: &Engine, query: &str) -> seeky_engine::SearchUpdate {
    let request = SearchRequest {
        query: query.to_string(),
        limit: Some(50),
        utc_offset_minutes: None,
        typing: false,
    };
    let session = engine
        .start_search(&request, &seeky_engine::SearchSessionOptions::default())
        .expect("session");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "the session did not finish");
        match session.next_timeout(Duration::from_millis(50)) {
            seeky_engine::SearchPoll::Update(update) if update.is_final => return *update,
            seeky_engine::SearchPoll::Finished(_) => panic!("no final update"),
            _ => {}
        }
    }
}

// SPEC-0010-R78, SPEC-0002-R76, SPEC-0011-R9: the full text, the snippet, and
// the preview find the same forms of the words of a query.
#[test]
fn search_snippet_and_preview_agree_on_every_form() {
    const FILES: [&str; 16] = [
        "O contrato foi assinado.",
        "Os contratos foram arquivados.",
        "A reunião foi ontem.",
        "As reuniões são longas.",
        "O ORÇAMENTO seguiu.",
        "Dois orcamentos chegaram.",
        "Ver NotaFiscal123 anexa.",
        "Peça XT-6578 em estoque.",
        "Peça XT 6578 em falta.",
        "Casos de covid-19 caíram.",
        "A garantia acabou.",
        "Um boleto vencido.",
        "Vários boletos pagos.",
        "Segue a ata assinada.",
        "Informe a data certa.",
        "Guardamos as atas antigas.",
    ];
    // A query, and the files that the full text finds for it, by number.
    let cases: [(&str, &[usize]); 12] = [
        ("contrato", &[0, 1]),
        ("Contratos", &[0, 1]),
        ("reunião", &[2, 3]),
        ("REUNIOES", &[2, 3]),
        ("orçamento", &[4, 5]),
        ("NotaFiscal123", &[6]),
        ("XT-6578", &[7, 8]),
        ("XT 6578", &[7, 8]),
        ("covid-19", &[9]),
        ("garant", &[10]),
        ("\"boleto\"", &[11]),
        ("ata", &[13, 15]),
    ];

    let root = temp_dir("every_form");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    for (number, text) in FILES.iter().enumerate() {
        // The names hold none of the words, so only the full text finds them.
        std::fs::write(
            docs_dir.join(format!("f{number:02}.html")),
            format!("<p>{text}</p><p>zzall</p>"),
        )
        .expect("write html");
    }
    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let number_of = |path: &str| -> usize {
        let name = std::path::Path::new(path)
            .file_stem()
            .expect("a name")
            .to_string_lossy();
        name[1..].parse().expect("a number")
    };
    let mut doc_ids = vec![String::new(); FILES.len()];
    for hit in final_update(&engine, "zzall").response.hits {
        doc_ids[number_of(&hit.path)] = hit.doc_id;
    }
    assert!(doc_ids.iter().all(|id| !id.is_empty()), "{doc_ids:?}");

    for (query, expected) in cases {
        let update = final_update(&engine, query);
        let mut found: Vec<usize> = update
            .response
            .hits
            .iter()
            .map(|hit| number_of(&hit.path))
            .collect();
        found.sort_unstable();
        assert_eq!(found, expected, "{query}");

        // A search for a code stops before the snippets.
        if query != "XT-6578" {
            assert_eq!(update.snippets.len(), expected.len(), "{query}");
        }
        for snippet in &update.snippets {
            let text = &update.response.hits[snippet.hit_index].snippet;
            assert!(!snippet.highlights.is_empty(), "{query}: {text}");
            for highlight in &snippet.highlights {
                let marked =
                    folded_words(&text[highlight.start_utf8 as usize..highlight.end_utf8 as usize]);
                assert!(
                    update.marks.iter().any(|mark| marked == mark.text
                        || (mark.start && marked.starts_with(&mark.text))),
                    "{query}: {marked} is no form of the query"
                );
            }
        }
        for (number, doc_id) in doc_ids.iter().enumerate() {
            let preview = engine
                .preview_html(doc_id, &update.marks, None, None)
                .expect("preview_html")
                .expect("an html preview");
            assert_eq!(
                preview.match_count > 0,
                expected.contains(&number),
                "{query}: {}",
                FILES[number]
            );
        }
    }

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R64, SPEC-0002-R67
#[test]
fn preview_info_classifies_markdown_and_html_documents() {
    let root = temp_dir("md_html_info");
    let (engine, docs_dir) = open_lexical_test_engine(&root);

    std::fs::write(
        docs_dir.join("guide.md"),
        "# Seeky Markdown Guide\n\nUnique token mdalpha991 inside markdown document body for preview testing.\n",
    )
    .expect("write md");
    std::fs::write(
        docs_dir.join("notes.markdown"),
        "# Secondary Markdown\n\nUnique token mdbeta992 inside markdown document body for preview testing.\n",
    )
    .expect("write markdown");
    std::fs::write(
        docs_dir.join("report.html"),
        "<!doctype html><html><head><title>Report</title></head><body><h1>Report</h1><p>Unique token htmlgamma993 inside html document body for preview testing.</p></body></html>",
    )
    .expect("write html");
    std::fs::write(
        docs_dir.join("legacy.htm"),
        "<html><head><title>Legacy</title></head><body><p>Unique token htmldelta994 inside htm document body for preview testing.</p></body></html>",
    )
    .expect("write htm");
    std::fs::write(
        docs_dir.join("plain.txt"),
        "Unique token plainepsilon995 in plain text document body for preview testing.",
    )
    .expect("write txt");

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);
    let status = engine.status().expect("status");

    for (token, filename, expected_kind) in [
        ("mdalpha991", "guide.md", PreviewKind::Markdown),
        ("mdbeta992", "notes.markdown", PreviewKind::Markdown),
        ("htmlgamma993", "report.html", PreviewKind::Html),
        ("htmldelta994", "legacy.htm", PreviewKind::Html),
        ("plainepsilon995", "plain.txt", PreviewKind::Text),
    ] {
        let hits = search_query(&engine, token);
        let hit = hits
            .iter()
            .find(|h| h.path.ends_with(filename))
            .unwrap_or_else(|| {
                panic!(
                    "expected hit for {filename}; status.counts={:?}, hits={:?}",
                    status.counts,
                    hits.iter().map(|h| &h.path).collect::<Vec<_>>()
                )
            });
        let info = engine
            .preview_info(&hit.doc_id)
            .expect("preview_info")
            .unwrap_or_else(|| panic!("preview_info Some for {filename}"));
        assert_eq!(
            info,
            PreviewInfo {
                kind: expected_kind,
                pages: None,
            },
            "wrong PreviewInfo for {filename}"
        );
        // Markdown and HTML are not rasterized via preview_page.
        if matches!(expected_kind, PreviewKind::Markdown | PreviewKind::Html) {
            assert!(
                engine
                    .preview_page(&hit.doc_id, 1, 800)
                    .expect("preview_page")
                    .is_none(),
                "{filename} should not rasterize via preview_page"
            );
        }
    }

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R67, SPEC-0017
#[test]
fn preview_markdown_and_html_never_log_paths_terms_or_content() {
    let root = temp_dir("md_html_privacy");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    let secret_dir = docs_dir.join("secret-md-html-folder");
    std::fs::create_dir_all(&secret_dir).expect("secret dir");

    let md_path = secret_dir.join("confidential_plan_777.md");
    std::fs::write(
        &md_path,
        "# Confidential Plan\n\nULTRA_SECRET_MD_BODY_666 with Orçamento anual.\n",
    )
    .expect("write md");

    let html_path = secret_dir.join("confidential_report_555.html");
    std::fs::write(
        &html_path,
        "<!doctype html><html><head><title>Secret</title></head><body><script>evil()</script><p>ULTRA_SECRET_HTML_BODY_444 and Orçamento revisado.</p></body></html>",
    )
    .expect("write html");

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let _all = common::keep_log_statements_on();
    let _guard = tracing::subscriber::set_default(subscriber);

    let md_hits = search_query(&engine, "ULTRA_SECRET_MD_BODY_666");
    let md_id = &md_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_plan_777.md"))
        .expect("md hit")
        .doc_id;
    let md_source = engine
        .preview_markdown_source(md_id, None)
        .expect("preview_markdown_source")
        .expect("md source Some");
    assert_eq!(md_source.kind, PreviewKind::Markdown);
    assert!(!md_source.truncated);
    assert!(md_source.content.contains("ULTRA_SECRET_MD_BODY_666"));
    // Non-matching kind returns None cleanly.
    assert!(
        engine
            .preview_html(md_id, &[mark("CONFIDENTIAL_TERM_333")], None, None)
            .expect("html on md")
            .is_none()
    );

    let html_hits = search_query(&engine, "ULTRA_SECRET_HTML_BODY_444");
    let html_id = &html_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_report_555.html"))
        .expect("html hit")
        .doc_id;
    let html_preview = engine
        .preview_html(
            html_id,
            &[mark("CONFIDENTIAL_TERM_333"), mark("orcamento")],
            Some("ULTRA_SECRET_HTML_BODY_444 and Orçamento"),
            None,
        )
        .expect("preview_html")
        .expect("html preview Some");
    assert!(!html_preview.truncated);
    assert!(html_preview.has_first_hit);
    assert!(html_preview.has_passage);
    assert_eq!(html_preview.match_count, 1);
    assert!(!html_preview.html.contains("<script"));
    assert!(html_preview.html.contains("id=\"seeky-first-hit\""));
    assert!(
        engine
            .preview_markdown_source(html_id, None)
            .expect("md on html")
            .is_none()
    );

    let logged = capture.0.lock().expect("logs").join("\n");
    for forbidden in [
        "secret-md-html-folder",
        "confidential_plan_777",
        "confidential_report_555",
        "ULTRA_SECRET_MD_BODY_666",
        "ULTRA_SECRET_HTML_BODY_444",
        "CONFIDENTIAL_TERM_333",
    ] {
        assert!(
            !logged.contains(forbidden),
            "preview logs must not contain {forbidden:?}; got:\n{logged}"
        );
    }

    drop(_guard);
    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

fn write_test_docx(path: &std::path::Path, body_text: &str) {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Briefing</w:t></w:r></w:p>
    <w:p><w:r><w:t>{body_text}</w:t></w:r></w:p>
  </w:body>
</w:document>"#
    );
    write_stored_zip(
        path,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("word/document.xml", xml.as_bytes()),
        ],
    );
}

fn write_test_odt(path: &std::path::Path, body_text: &str) {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:text>
    <text:h text:outline-level="1">Relatorio</text:h>
    <text:p>{body_text}</text:p>
  </office:text></office:body>
</office:document-content>"#
    );
    write_stored_zip(
        path,
        &[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", xml.as_bytes()),
        ],
    );
}

fn write_test_xlsx(path: &std::path::Path, sheet_name: &str, cell_text: &str) {
    let sheet1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Detail</t></is></c></row>
  <row r="2"><c r="A2" t="inlineStr"><is><t>Alpha</t></is></c><c r="B2" t="inlineStr"><is><t>{cell_text}</t></is></c></row>
</sheetData></worksheet>"#
    );
    let content_types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let wb_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="{sheet_name}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
    );
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    write_stored_zip(
        path,
        &[
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", wb_xml.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ],
    );
}

fn write_test_pptx(path: &std::path::Path, slide_text: &str) {
    let slide1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
      <p:txBody><a:p><a:r><a:t>Strategy</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr>
      <p:txBody><a:p><a:r><a:t>{slide_text}</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#
    );
    write_stored_zip(
        path,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("ppt/slides/slide1.xml", slide1.as_bytes()),
        ],
    );
}

// SPEC-0002-R64, SPEC-0002-R68
#[test]
fn preview_info_classifies_office_and_odf_documents() {
    let root = temp_dir("office_info");
    let (engine, docs_dir) = open_lexical_test_engine(&root);

    write_test_docx(
        &docs_dir.join("memo.docx"),
        "Unique token officealpha801 inside word document body for preview classification.",
    );
    write_test_odt(
        &docs_dir.join("notes.odt"),
        "Unique token officebeta802 inside opendocument text body for preview classification.",
    );
    write_test_xlsx(
        &docs_dir.join("budget.xlsx"),
        "Planilha",
        "Unique token officegamma803 inside spreadsheet cell for preview classification.",
    );
    write_test_pptx(
        &docs_dir.join("deck.pptx"),
        "Unique token officedelta804 inside presentation slide for preview classification.",
    );

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    for (token, filename, expected_kind) in [
        ("officealpha801", "memo.docx", PreviewKind::Document),
        ("officebeta802", "notes.odt", PreviewKind::Document),
        ("officegamma803", "budget.xlsx", PreviewKind::Spreadsheet),
        ("officedelta804", "deck.pptx", PreviewKind::Presentation),
    ] {
        let hits = search_query(&engine, token);
        let hit = hits
            .iter()
            .find(|h| h.path.ends_with(filename))
            .unwrap_or_else(|| panic!("expected hit for {filename}"));
        assert_eq!(
            engine.preview_info(&hit.doc_id).expect("preview_info"),
            Some(PreviewInfo {
                kind: expected_kind,
                pages: None,
            })
        );
        assert!(
            engine
                .preview_page(&hit.doc_id, 1, 800)
                .expect("preview_page")
                .is_none(),
            "{filename} must not rasterize via preview_page"
        );
    }

    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}

// SPEC-0002-R68, SPEC-0017
#[test]
fn preview_office_never_logs_paths_or_content_and_redacts_debug() {
    let root = temp_dir("office_privacy");
    let (engine, docs_dir) = open_lexical_test_engine(&root);
    let secret_dir = docs_dir.join("secret-office-folder");
    std::fs::create_dir_all(&secret_dir).expect("secret dir");

    write_test_docx(
        &secret_dir.join("confidential_board_111.docx"),
        "ULTRA_SECRET_DOCX_CONTENT_222 prepared for private review.",
    );
    write_test_xlsx(
        &secret_dir.join("confidential_payroll_333.xlsx"),
        "SECRET_SHEET_NAME_444",
        "ULTRA_SECRET_XLSX_CELL_555",
    );
    write_test_pptx(
        &secret_dir.join("confidential_deck_666.pptx"),
        "ULTRA_SECRET_PPTX_SLIDE_777 presented to the private steering committee.",
    );

    engine.index_path(&docs_dir).expect("index docs");
    wait_for_idle(&engine);

    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let _all = common::keep_log_statements_on();
    let _guard = tracing::subscriber::set_default(subscriber);

    let docx_hits = search_query(&engine, "ULTRA_SECRET_DOCX_CONTENT_222");
    let docx_id = &docx_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_board_111.docx"))
        .expect("docx hit")
        .doc_id;
    let docx = engine
        .preview_office(docx_id, None, None, None)
        .expect("preview_office docx")
        .expect("docx Some");
    assert!(matches!(docx, PreviewOffice::Document { .. }));
    let docx_dbg = format!("{docx:?}");
    assert!(!docx_dbg.contains("ULTRA_SECRET_DOCX_CONTENT_222"));

    let xlsx_hits = search_query(&engine, "ULTRA_SECRET_XLSX_CELL_555");
    let xlsx_id = &xlsx_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_payroll_333.xlsx"))
        .expect("xlsx hit")
        .doc_id;
    let xlsx = engine
        .preview_office(xlsx_id, Some(1), Some(2), None)
        .expect("preview_office xlsx")
        .expect("xlsx Some");
    assert!(matches!(xlsx, PreviewOffice::Spreadsheet { .. }));
    let xlsx_dbg = format!("{xlsx:?}");
    assert!(!xlsx_dbg.contains("SECRET_SHEET_NAME_444"));
    assert!(!xlsx_dbg.contains("ULTRA_SECRET_XLSX_CELL_555"));

    let pptx_hits = search_query(&engine, "ULTRA_SECRET_PPTX_SLIDE_777");
    let pptx_id = &pptx_hits
        .iter()
        .find(|h| h.path.ends_with("confidential_deck_666.pptx"))
        .expect("pptx hit")
        .doc_id;
    let pptx = engine
        .preview_office(pptx_id, None, None, Some(1))
        .expect("preview_office pptx")
        .expect("pptx Some");
    assert!(matches!(pptx, PreviewOffice::Presentation { .. }));
    let pptx_dbg = format!("{pptx:?}");
    assert!(!pptx_dbg.contains("ULTRA_SECRET_PPTX_SLIDE_777"));

    let logged = capture.0.lock().expect("logs").join("\n");
    for forbidden in [
        "secret-office-folder",
        "confidential_board_111",
        "confidential_payroll_333",
        "confidential_deck_666",
        "ULTRA_SECRET_DOCX_CONTENT_222",
        "SECRET_SHEET_NAME_444",
        "ULTRA_SECRET_XLSX_CELL_555",
        "ULTRA_SECRET_PPTX_SLIDE_777",
    ] {
        assert!(
            !logged.contains(forbidden),
            "preview_office logs must not contain {forbidden:?}; got:\n{logged}"
        );
    }

    drop(_guard);
    engine.shutdown().expect("shutdown");
    let _ = std::fs::remove_dir_all(&root);
}
