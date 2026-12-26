//! One-page PDF rasterization through the PDFium binding `seeky-extract`
//! already owns (SPEC-0009-R16).
//!
//! A document is parsed once and its pages are rendered one at a time
//! (plan S4.3): the OCR lane renders a whole file through one rasterizer, so
//! reopening the PDF per page would re-parse it once per page. The cache is
//! thread-local because a `PdfDocument` holds raw PDFium handles and is
//! therefore neither `Send` nor `Sync`; the rasterizer itself stays shareable.
//!
//! The driver applies the preprocessing recipe, so this renderer does not
//! resize.

use crate::formats::pdf::{open_pdf, pdfium_library};
use crate::ocr::raster::{
    PageImage, PageRasterizer, RasterError, RasterRequest, exceeds_pixel_cap, pixels_for_points,
};
use crate::read::OpenDocument;
use pdfium_render::prelude::{PdfDocument, PdfRenderConfig};
use seeky_core::ExtractError;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Keeps one opened document for the pages of one file (plan S4.3).
///
/// Generic over the document so the rule is testable without PDFium: opening is
/// the caller's job, and the slot only decides whether it may be skipped.
pub(crate) struct DocumentSlot<D> {
    open: Option<(PathBuf, Rc<D>)>,
}

impl<D> DocumentSlot<OpenDocument<D>> {
    /// Use the document for `path`, opened at most once while its file can be
    /// read.
    fn read<T>(
        &mut self,
        path: &Path,
        open: impl FnOnce(&Path) -> Result<OpenDocument<D>, RasterError>,
        read: impl FnOnce(&D) -> Result<T, RasterError>,
    ) -> Result<T, RasterError> {
        self.get_or_open(path, open)?.read(read).map_err(|kind| {
            // The next page opens the file again, which may work then.
            self.evict(path);
            RasterError::Unreadable(kind)
        })?
    }
}

impl<D> DocumentSlot<D> {
    pub(crate) const fn new() -> Self {
        Self { open: None }
    }

    /// The document for `path`, parsed by `open` only when it is not the one
    /// already held.
    pub(crate) fn get_or_open(
        &mut self,
        path: &Path,
        open: impl FnOnce(&Path) -> Result<D, RasterError>,
    ) -> Result<Rc<D>, RasterError> {
        if let Some((cached, document)) = &self.open
            && cached == path
        {
            return Ok(Rc::clone(document));
        }
        let document = Rc::new(open(path)?);
        self.open = Some((path.to_path_buf(), Rc::clone(&document)));
        Ok(document)
    }

    /// Drop the cached document if it is the one for `path`, releasing its OS
    /// file handle and preventing stale reads after the file changes.
    pub(crate) fn evict(&mut self, path: &Path) {
        if self.open.as_ref().is_some_and(|(cached, _)| cached == path) {
            self.open = None;
        }
    }
}

thread_local! {
    /// The document this thread is rendering, so a 100-page PDF is parsed once
    /// instead of once per page (plan S4.3).
    static OPEN_DOCUMENT: RefCell<DocumentSlot<OpenDocument<PdfDocument<'static>>>> =
        const { RefCell::new(DocumentSlot::new()) };
}

/// Rasterizes one PDF page at a time through PDFium.
pub struct PdfiumRasterizer {
    library: PathBuf,
    pdf: PathBuf,
}

impl PdfiumRasterizer {
    /// Bind to the PDFium library the text extractor already uses.
    ///
    /// The first successful bind in the process wins, matching the text path.
    #[must_use]
    pub fn new(library: PathBuf, pdf: PathBuf) -> Self {
        Self { library, pdf }
    }

    /// Run `render` with the document for this file, opened at most once.
    fn with_document<T>(
        &self,
        render: impl FnOnce(&PdfDocument<'_>) -> Result<T, RasterError>,
    ) -> Result<T, RasterError> {
        let pdfium = pdfium_library(&self.library).map_err(|_| RasterError::NoReader)?;
        let open = |path: &Path| {
            open_pdf(pdfium, path).map_err(|error| match error {
                ExtractError::Io { kind } => RasterError::Unreadable(kind),
                _ => RasterError::Render,
            })
        };
        OPEN_DOCUMENT.with(|slot| {
            slot.borrow_mut()
                .read(&self.pdf, open, |document| render(document))
        })
    }

    /// The page count of this file.
    fn page_count_of(&self) -> Result<u32, RasterError> {
        self.with_document(|document| {
            u32::try_from(document.pages().len()).map_err(|_| RasterError::Render)
        })
    }
}

impl Drop for PdfiumRasterizer {
    fn drop(&mut self) {
        let _ = OPEN_DOCUMENT.try_with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                slot.evict(&self.pdf);
            }
        });
    }
}

impl PageRasterizer for PdfiumRasterizer {
    fn page_count(&self) -> Result<u32, RasterError> {
        self.page_count_of()
    }

    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        if page == 0 || request.dpi == 0 {
            return Err(RasterError::Render);
        }
        self.with_document(|document| render_page(document, page, request))
    }
}

/// Render one page of an already-open document.
fn render_page(
    document: &PdfDocument<'_>,
    page: u32,
    request: &RasterRequest<'_>,
) -> Result<PageImage, RasterError> {
    {
        let index = i32::try_from(page.saturating_sub(1)).map_err(|_| RasterError::Render)?;
        let pdf_page = document
            .pages()
            .get(index)
            .map_err(|_| RasterError::Render)?;
        let width =
            pixels_for_points(pdf_page.width().value, request.dpi).ok_or(RasterError::Render)?;
        let height =
            pixels_for_points(pdf_page.height().value, request.dpi).ok_or(RasterError::Render)?;
        if exceeds_pixel_cap(width, height, request.max_pixels) {
            return Err(RasterError::TooLarge);
        }
        let scale = f32::from(request.dpi) / 72.0;
        let rendered = pdf_page
            .render_with_config(&PdfRenderConfig::new().scale_page_by_factor(scale))
            .map_err(|_| RasterError::Render)?;
        let pixel_width = u32::try_from(rendered.width()).map_err(|_| RasterError::Render)?;
        let pixel_height = u32::try_from(rendered.height()).map_err(|_| RasterError::Render)?;
        if pixel_width == 0
            || pixel_height == 0
            || exceeds_pixel_cap(pixel_width, pixel_height, request.max_pixels)
        {
            return Err(if pixel_width == 0 || pixel_height == 0 {
                RasterError::Render
            } else {
                RasterError::TooLarge
            });
        }
        let rgba = rendered.as_rgba_bytes();
        let expected = u64::from(pixel_width)
            .saturating_mul(u64::from(pixel_height))
            .saturating_mul(4);
        if u64::try_from(rgba.len()).unwrap_or(u64::MAX) != expected {
            return Err(RasterError::Render);
        }
        let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
        for pixel in rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&pixel[..3]);
        }
        PageImage::new(
            page,
            pixel_width,
            pixel_height,
            rgb,
            request.dpi,
            request.preprocessing_version,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::NotingReader;
    use std::io::{ErrorKind, Read as _};

    // Plan S4.3: the OCR lane renders every page of one file through one
    // rasterizer, and the document is parsed once for all of them instead of
    // once per page (a 100-page PDF cost 101 parses).
    #[test]
    fn pdfium_rasterizer_opens_document_once_for_multiple_pages() {
        let opens = std::cell::Cell::new(0usize);
        let mut slot: DocumentSlot<&'static str> = DocumentSlot::new();
        for _page in 1..=100 {
            let document = slot
                .get_or_open(Path::new("report.pdf"), |_| {
                    opens.set(opens.get() + 1);
                    Ok("parsed")
                })
                .expect("the document");
            assert_eq!(*document, "parsed");
        }
        assert_eq!(opens.get(), 1, "a hundred pages parse the file once");

        // Another file replaces the cached document exactly once.
        let _ = slot
            .get_or_open(Path::new("other.pdf"), |_| {
                opens.set(opens.get() + 1);
                Ok("other")
            })
            .expect("the document");
        assert_eq!(opens.get(), 2);
        let again = slot
            .get_or_open(Path::new("other.pdf"), |_| {
                opens.set(opens.get() + 1);
                Ok("unexpected")
            })
            .expect("the document");
        assert_eq!(*again, "other");
        assert_eq!(opens.get(), 2, "the new document is reused too");

        // A failure is reported, never cached, and never a panic.
        let error = slot.get_or_open(Path::new("broken.pdf"), |_| Err(RasterError::Render));
        assert!(error.is_err());
        assert_eq!(opens.get(), 2, "a refused open is not a cached document");
    }

    // SPEC-0009 §5.6: a page is only broken when its file can be read. Otherwise
    // nothing is known about it, and the next page opens the file again.
    #[test]
    fn a_page_is_not_broken_while_its_file_cannot_be_read() {
        struct Gone;
        impl std::io::Read for Gone {
            fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
                Err(ErrorKind::NotConnected.into())
            }
        }
        type AnyFile = RefCell<NotingReader<Box<dyn std::io::Read>>>;

        let opens = std::cell::Cell::new(0);
        let mut slot = DocumentSlot::new();
        let mut render = |file: Box<dyn std::io::Read>| {
            slot.read(
                Path::new("scan.pdf"),
                |_| {
                    opens.set(opens.get() + 1);
                    let opened = OpenDocument::load(file, |file| Ok(RefCell::new(file)));
                    opened.map_err(RasterError::Unreadable)?
                },
                // PDFium does not tell why it renders no page.
                |file: &AnyFile| {
                    let _ = file.borrow_mut().read(&mut [0; 4]);
                    Err::<(), _>(RasterError::Render)
                },
            )
        };
        let gone = Err(RasterError::Unreadable(ErrorKind::NotConnected));

        assert_eq!(render(Box::new(Gone)), gone);
        assert_eq!(render(Box::new(Gone)), gone);
        assert_eq!(opens.get(), 2, "opened again");
        for _broken_page in 1..=2 {
            assert_eq!(render(Box::new(std::io::empty())), Err(RasterError::Render));
        }
        assert_eq!(opens.get(), 3, "a broken page keeps the file open");
    }

    #[test]
    fn pdfium_rasterizer_drop_releases_thread_local_document_slot() {
        struct Handle {
            version: u32,
            released: Rc<std::cell::Cell<bool>>,
        }

        impl Drop for Handle {
            fn drop(&mut self) {
                self.released.set(true);
            }
        }

        let opens = std::cell::Cell::new(0u32);
        let mut slot: DocumentSlot<Handle> = DocumentSlot::new();
        let first_released = Rc::new(std::cell::Cell::new(false));
        let path = Path::new("report.pdf");

        let first = slot
            .get_or_open(path, |_| {
                opens.set(opens.get() + 1);
                Ok(Handle {
                    version: opens.get(),
                    released: Rc::clone(&first_released),
                })
            })
            .expect("initial open");
        assert_eq!(first.version, 1);
        let weak = Rc::downgrade(&first);
        drop(first);
        assert_eq!(weak.strong_count(), 1, "slot retains the opened handle");
        assert!(!first_released.get());

        // Evicting a different path leaves the cached document intact.
        slot.evict(Path::new("other.pdf"));
        assert_eq!(weak.strong_count(), 1);
        assert!(!first_released.get());

        // Evicting the matching path drops the cached Rc to 0 and releases the handle.
        slot.evict(path);
        assert_eq!(weak.strong_count(), 0);
        assert!(weak.upgrade().is_none());
        assert!(first_released.get(), "eviction must drop the cached handle");

        // Reopening the same path after eviction parses fresh content instead of a stale handle.
        let second_released = Rc::new(std::cell::Cell::new(false));
        let second = slot
            .get_or_open(path, |_| {
                opens.set(opens.get() + 1);
                Ok(Handle {
                    version: opens.get(),
                    released: Rc::clone(&second_released),
                })
            })
            .expect("reopen after evict");
        assert_eq!(opens.get(), 2);
        assert_eq!(second.version, 2);
        drop(second);

        // Dropping a PdfiumRasterizer never panics on an empty or currently borrowed slot.
        drop(PdfiumRasterizer::new(
            PathBuf::from("pdfium.dll"),
            path.to_path_buf(),
        ));
        OPEN_DOCUMENT.with(|tls_slot| {
            let _borrowed = tls_slot.borrow_mut();
            drop(PdfiumRasterizer::new(
                PathBuf::from("pdfium.dll"),
                path.to_path_buf(),
            ));
        });
    }
}
