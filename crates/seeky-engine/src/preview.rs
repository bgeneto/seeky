//! Dedicated single-thread preview worker for PDFium and bounded image previews
//! (SPEC-0002-R64, R65, ADR-0084).

use seeky_core::{PREVIEW_MAX_PIXELS, PreviewPage};
use seeky_extract::ImageDecodeCaps;
use seeky_extract::preview::image::preview_image_file;
use seeky_extract::preview::pdf::PdfPreviewSession;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;

enum PreviewJob {
    PdfPageCount {
        library: PathBuf,
        path: PathBuf,
        reply: mpsc::SyncSender<Option<u32>>,
    },
    PdfRenderPage {
        library: PathBuf,
        path: PathBuf,
        page: u32,
        max_width: u32,
        max_pixels: u32,
        reply: mpsc::SyncSender<Option<PreviewPage>>,
    },
    ImageRender {
        path: PathBuf,
        max_width: u32,
        max_pixels: u32,
        reply: mpsc::SyncSender<Option<PreviewPage>>,
    },
    Shutdown,
}

struct WorkerHandle {
    tx: mpsc::Sender<PreviewJob>,
    handle: JoinHandle<()>,
}

/// Dedicated single-thread preview worker holding at most one open PDFium
/// document handle (ADR-0084). Lazily spawned on first preview request.
#[derive(Default)]
pub(crate) struct PreviewWorker {
    state: Mutex<Option<WorkerHandle>>,
}

impl PreviewWorker {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    fn sender(&self) -> Option<mpsc::Sender<PreviewJob>> {
        let mut guard = self.state.lock().ok()?;
        if let Some(worker) = guard.as_ref() {
            return Some(worker.tx.clone());
        }
        let (tx, rx) = mpsc::channel::<PreviewJob>();
        let handle = std::thread::Builder::new()
            .name("seeky-preview".into())
            .spawn(move || run_worker(&rx))
            .ok()?;
        let cloned = tx.clone();
        *guard = Some(WorkerHandle { tx, handle });
        Some(cloned)
    }

    pub(crate) fn pdf_page_count(&self, library: PathBuf, path: PathBuf) -> Option<u32> {
        let tx = self.sender()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(PreviewJob::PdfPageCount {
            library,
            path,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub(crate) fn render_pdf_page(
        &self,
        library: PathBuf,
        path: PathBuf,
        page: u32,
        max_width: u32,
        max_pixels: u32,
    ) -> Option<PreviewPage> {
        let tx = self.sender()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(PreviewJob::PdfRenderPage {
            library,
            path,
            page,
            max_width,
            max_pixels,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub(crate) fn render_image(
        &self,
        path: PathBuf,
        max_width: u32,
        max_pixels: u32,
    ) -> Option<PreviewPage> {
        let tx = self.sender()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(PreviewJob::ImageRender {
            path,
            max_width,
            max_pixels,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub(crate) fn shutdown(&self) {
        let worker = self.state.lock().ok().and_then(|mut guard| guard.take());
        if let Some(worker) = worker {
            let _ = worker.tx.send(PreviewJob::Shutdown);
            drop(worker.tx);
            let _ = worker.handle.join();
        }
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(rx: &mpsc::Receiver<PreviewJob>) {
    let mut pdf_session = PdfPreviewSession::new();
    let image_caps = ImageDecodeCaps::provisional();
    while let Ok(job) = rx.recv() {
        match job {
            PreviewJob::PdfPageCount {
                library,
                path,
                reply,
            } => {
                let count = pdf_session.page_count(&library, &path);
                let _ = reply.send(count);
            }
            PreviewJob::PdfRenderPage {
                library,
                path,
                page,
                max_width,
                max_pixels,
                reply,
            } => {
                let capped = max_pixels.min(PREVIEW_MAX_PIXELS);
                let rendered = pdf_session.render_page(&library, &path, page, max_width, capped);
                let _ = reply.send(rendered);
            }
            PreviewJob::ImageRender {
                path,
                max_width,
                max_pixels,
                reply,
            } => {
                let capped = max_pixels.min(PREVIEW_MAX_PIXELS);
                let rendered = preview_image_file(&path, max_width, capped, &image_caps);
                let _ = reply.send(rendered);
            }
            PreviewJob::Shutdown => break,
        }
    }
    pdf_session.evict();
}

#[cfg(test)]
mod tests {
    use crate::indexing::{
        DocumentRasterizers, NoMemoryPressure, OcrLane, OcrPassHooks, OcrRunConfig, SystemClock,
    };
    use crate::{
        Engine, EngineConfig, EngineEvents, IndexHealth, IndexProgress, PreviewInfo, PreviewKind,
        SearchRequest,
    };
    use seeky_core::{
        ActiveModelDescriptor, CancelToken, GovernorMode, ImageInput, InferError, Modality,
        ModelRole, OcrCapabilityIdentity, OcrEngine, OcrPageText, Precision, ProviderKind,
        TaggedVector, TextEmbedder,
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

    fn search_query(engine: &Engine, query: &str) -> Vec<seeky_core::SearchHit> {
        engine
            .search(&SearchRequest {
                query: query.to_string(),
                limit: Some(10),
            })
            .expect("search")
            .hits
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
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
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

        engine.index_path(&docs_dir).expect("index docs");
        wait_for_idle(&engine);

        let capture = LogCapture::default();
        let subscriber = tracing_subscriber::registry().with(capture.clone());
        let _guard = tracing::subscriber::set_default(subscriber);

        let img_hits = search_query(&engine, "blueprint");
        let img_id = &img_hits
            .iter()
            .find(|h| h.path.ends_with("confidential_diagram_xyz.bmp"))
            .expect("img hit")
            .doc_id;
        let _ = engine.preview_info(img_id);
        let _ = engine.preview_page(img_id, 1, 800);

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

        let logged = capture.0.lock().expect("logs").join("\n");
        for forbidden in [
            "secret-client-folder",
            "confidential_diagram_xyz",
            "secret_notes",
            "ULTRA_SECRET_BODY_CONTENT_999",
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
}
