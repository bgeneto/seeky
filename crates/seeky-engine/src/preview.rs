//! Dedicated single-thread preview worker for PDFium and bounded image previews
//! (SPEC-0002-R64, R65, ADR-0084).

use crate::shutdown::join_within;
use seeky_core::{
    ImageOcrFilterConfig, Mark, PREVIEW_MAX_PIXELS, PreviewPage, PreviewPageHighlights,
};
use seeky_extract::ImageDecodeCaps;
use seeky_extract::preview::image::preview_image_file;
use seeky_extract::preview::pdf::PdfPreviewSession;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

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
    PdfPageHighlights {
        library: PathBuf,
        path: PathBuf,
        page: u32,
        marks: Vec<Mark>,
        reply: mpsc::SyncSender<Option<PreviewPageHighlights>>,
    },
    ImageRender {
        path: PathBuf,
        page: u32,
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

    pub(crate) fn pdf_page_highlights(
        &self,
        library: PathBuf,
        path: PathBuf,
        page: u32,
        marks: Vec<Mark>,
    ) -> Option<PreviewPageHighlights> {
        let tx = self.sender()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(PreviewJob::PdfPageHighlights {
            library,
            path,
            page,
            marks,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    pub(crate) fn render_image(
        &self,
        path: PathBuf,
        page: u32,
        max_width: u32,
        max_pixels: u32,
    ) -> Option<PreviewPage> {
        let tx = self.sender()?;
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        tx.send(PreviewJob::ImageRender {
            path,
            page,
            max_width,
            max_pixels,
            reply: reply_tx,
        })
        .ok()?;
        reply_rx.recv().ok().flatten()
    }

    /// End the worker; one that is busy after `limit` ends on its own.
    pub(crate) fn shutdown(&self, limit: Duration) {
        let worker = self.state.lock().ok().and_then(|mut guard| guard.take());
        if let Some(worker) = worker {
            let _ = worker.tx.send(PreviewJob::Shutdown);
            join_within(worker.handle, limit, || {});
        }
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        self.shutdown(Duration::from_secs(1));
    }
}

fn run_worker(rx: &mpsc::Receiver<PreviewJob>) {
    let mut pdf_session = PdfPreviewSession::new();
    // Every picture that recognition reads has a preview; what is given out
    // keeps its own limit (ADR-0107).
    let image_caps = ImageDecodeCaps {
        max_pixels: ImageOcrFilterConfig::DEFAULT_MAX_DECODED_PIXELS,
        ..ImageDecodeCaps::provisional()
    };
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
            PreviewJob::PdfPageHighlights {
                library,
                path,
                page,
                marks,
                reply,
            } => {
                let highlights = pdf_session.page_highlights(&library, &path, page, &marks);
                let _ = reply.send(highlights);
            }
            PreviewJob::ImageRender {
                path,
                page,
                max_width,
                max_pixels,
                reply,
            } => {
                let capped = max_pixels.min(PREVIEW_MAX_PIXELS);
                let rendered = preview_image_file(&path, page, max_width, capped, &image_caps);
                let _ = reply.send(rendered);
            }
            PreviewJob::Shutdown => break,
        }
    }
    pdf_session.evict();
}
