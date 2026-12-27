//! The document of an OCR pass, whose pages PDFium draws in slices, so that a
//! time limit can end one (SPEC-0009-R18, ADR-0128).
//!
//! The safe interface of `pdfium-render` draws a page in one call and keeps its
//! handles to itself, so this module opens the document with the functions of the
//! library. What it draws has the pixels of
//! `render_with_config(&PdfRenderConfig::new().scale_page_by_factor(scale))`.
//! It holds the only `unsafe` of this crate (SPEC-0001-R6 and §5.3).
//!
//! PDFium asks for a pause only between the objects of a page, so an object that
//! takes long is finished first.

use crate::ocr::raster::{PageImage, RasterError, RasterRequest, exceeds_pixel_cap, page_scale};
use crate::read::NotingReader;
use pdfium_render::prelude::{
    FPDF_BITMAP, FPDF_BOOL, FPDF_DOCUMENT, FPDF_DWORD, FPDF_FILEACCESS, FPDF_FORMFILLINFO,
    FPDF_FORMHANDLE, FPDF_PAGE, IFSDK_PAUSE, Pdfium, PdfiumLibraryBindings,
    PdfiumLibraryBindingsAccessor,
};
use std::cell::Cell;
use std::ffi::{c_int, c_uchar, c_ulong, c_void};
use std::fs::File;
use std::io::{ErrorKind, Read as _, Seek as _, SeekFrom};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

/// How long PDFium draws before it pauses.
pub(super) const SLICE: Duration = Duration::from_millis(50);

/// The sleep between two slices. The lock of the library is not a fair one, so
/// without it a thread that waits for PDFium could wait to the end of the page.
const REST: Duration = Duration::from_millis(10);

// The binding does not export these values of the headers of PDFium.
/// `FPDF_ANNOT | FPDF_REVERSE_BYTE_ORDER`: annotations are drawn, and the bytes
/// of a pixel are red, green, blue, and alpha.
const RENDER_FLAGS: c_int = 0x01 | 0x10;
/// `FPDFBitmap_BGRA`, the format that the binding draws into by default.
const BITMAP_BGRA: c_int = 4;
const WHITE: FPDF_DWORD = 0xFFFF_FFFF;
const RENDER_TOBECONTINUED: c_int = 1;
const RENDER_DONE: c_int = 2;
const FORMTYPE_NONE: c_int = 0;
const ERROR_FILE: c_ulong = 2;

/// Rest between two slices of a page.
pub(super) fn rest() {
    std::thread::sleep(REST);
}

/// A value at one place on the heap, for PDFium to keep a pointer to.
struct Held<T>(NonNull<T>);

impl<T> Held<T> {
    fn new(value: T) -> Self {
        Self(NonNull::from(Box::leak(Box::new(value))))
    }

    fn as_ptr(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T> Drop for Held<T> {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the pointer is from the box that `new` leaked, and only this
        // frees it. The owner closes what PDFium holds of the value before.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

/// An open PDF. It stays on its thread.
pub(super) struct PdfiumDocument {
    bindings: &'static dyn PdfiumLibraryBindings,
    handle: FPDF_DOCUMENT,
    /// Null when the document has no form.
    form: FPDF_FORMHANDLE,
    // PDFium has pointers to these three until the document is closed. They are
    // freed in this order, after `drop` has closed it.
    form_info: Option<Held<FPDF_FORMFILLINFO>>,
    _access: Held<FPDF_FILEACCESS>,
    _reader: Held<NotingReader<File>>,
}

impl PdfiumDocument {
    /// Open the document that PDFium reads from `file`, block by block.
    #[allow(unsafe_code)]
    pub(super) fn load(
        pdfium: &'static Pdfium,
        mut file: NotingReader<File>,
    ) -> Result<Self, RasterError> {
        let bindings = pdfium.bindings();
        // A failed seek is noted by the reader, which tells why.
        let length = file
            .seek(SeekFrom::End(0))
            .map_err(|_| RasterError::Render)?;
        #[allow(clippy::useless_conversion)] // `c_ulong` has 32 bits on Windows only.
        let length = c_ulong::try_from(length).map_err(|_| RasterError::Render)?;
        let reader = Held::new(file);
        let access = Held::new(FPDF_FILEACCESS {
            m_FileLen: length,
            m_GetBlock: Some(read_block),
            m_Param: reader.as_ptr().cast(),
        });
        // SAFETY: `access` and the reader it names stay at their places until the
        // document is closed, and `read_block` takes `m_Param` for that reader.
        let handle = unsafe { bindings.FPDF_LoadCustomDocument(access.as_ptr(), None) };
        if handle.is_null() {
            // SAFETY: the call takes nothing.
            let error = unsafe { bindings.FPDF_GetLastError() };
            return Err(if error == ERROR_FILE {
                RasterError::Unreadable(ErrorKind::NotFound)
            } else {
                RasterError::Render
            });
        }
        let mut document = Self {
            bindings,
            handle,
            form: std::ptr::null_mut(),
            form_info: None,
            _access: access,
            _reader: reader,
        };
        document.open_form();
        Ok(document)
    }

    /// Load the fields of the form, if the document has one.
    #[allow(unsafe_code)]
    fn open_form(&mut self) {
        // SAFETY: the struct has numbers, pointers, and optional functions, and
        // zero is a value of each: no pointer and no function.
        let mut info: FPDF_FORMFILLINFO = unsafe { std::mem::zeroed() };
        info.version = 2;
        let info = Held::new(info);
        // SAFETY: the document is open, and `info` stays at its place until after
        // `close_form` has left the environment.
        let form = unsafe {
            self.bindings
                .FPDFDOC_InitFormFillEnvironment(self.handle, info.as_ptr())
        };
        if form.is_null() {
            return;
        }
        self.form = form;
        self.form_info = Some(info);
        // SAFETY: the document is open.
        if unsafe { self.bindings.FPDF_GetFormType(self.handle) } == FORMTYPE_NONE {
            self.close_form();
        }
    }

    #[allow(unsafe_code)]
    fn close_form(&mut self) {
        if !self.form.is_null() {
            // SAFETY: the environment of this open document, left once: the
            // handle is set to null right after.
            unsafe { self.bindings.FPDFDOC_ExitFormFillEnvironment(self.form) };
            self.form = std::ptr::null_mut();
        }
        self.form_info = None;
    }

    #[allow(unsafe_code)]
    pub(super) fn page_count(&self) -> Result<u32, RasterError> {
        // SAFETY: the document is open.
        let count = unsafe { self.bindings.FPDF_GetPageCount(self.handle) };
        u32::try_from(count).map_err(|_| RasterError::Render)
    }

    /// Draw the page with the one-based number `page` within `request.time`, in
    /// slices of `slice` with `rest` between them. Also how many slices it took.
    #[allow(unsafe_code)]
    pub(super) fn draw(
        &self,
        page: u32,
        request: &RasterRequest<'_>,
        slice: Duration,
        rest: impl FnMut(),
    ) -> Result<(PageImage, u32), RasterError> {
        let started = Instant::now();
        let loaded = Page::load(self, page)?;
        let (width, height) = loaded.pixel_size(request)?;
        let bitmap = Bitmap::white(self.bindings, width, height)?;
        // The size is at most the pixel cap, and each side was a `c_int`.
        let columns = c_int::try_from(width).map_err(|_| RasterError::Render)?;
        let rows = c_int::try_from(height).map_err(|_| RasterError::Render)?;

        let state = PauseState {
            slice,
            since: Cell::new(None),
        };
        let mut pause = IFSDK_PAUSE {
            version: 1,
            NeedToPauseNow: Some(need_to_pause),
            user: std::ptr::from_ref(&state).cast_mut().cast(),
        };
        let pause = &raw mut pause;

        // Closes the drawing that the first slice starts.
        let drawing = Drawing(&loaded);
        let mut begun = false;
        let slices = in_slices(
            request.time,
            || started.elapsed(),
            rest,
            || {
                state.since.set(None);
                if std::mem::replace(&mut begun, true) {
                    // SAFETY: the drawing of this page was started and is not
                    // closed; `pause` and the state behind it are live.
                    unsafe { self.bindings.FPDF_RenderPage_Continue(loaded.handle, pause) }
                } else {
                    // SAFETY: the bitmap and the page are live until the drawing
                    // is closed, and `pause` and the state behind it are too.
                    unsafe {
                        self.bindings.FPDF_RenderPageBitmap_Start(
                            bitmap.handle,
                            loaded.handle,
                            0,
                            0,
                            columns,
                            rows,
                            0,
                            RENDER_FLAGS,
                            pause,
                        )
                    }
                }
            },
        )?;
        drop(drawing);

        if !self.form.is_null() {
            // SAFETY: the form, the bitmap, and the page are live, and no
            // drawing of the page is open.
            unsafe {
                self.bindings.FPDF_FFLDraw(
                    self.form,
                    bitmap.handle,
                    loaded.handle,
                    0,
                    0,
                    columns,
                    rows,
                    0,
                    RENDER_FLAGS,
                );
            }
        }

        let image = PageImage::new(
            page,
            width,
            height,
            bitmap.rgb()?,
            request.dpi,
            request.preprocessing_version,
        )?;
        Ok((image, slices))
    }
}

impl Drop for PdfiumDocument {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        self.close_form();
        // SAFETY: the document is open and closed only here. Each of its pages
        // borrows it, so none is left.
        unsafe { self.bindings.FPDF_CloseDocument(self.handle) };
    }
}

/// A loaded page.
struct Page<'a> {
    document: &'a PdfiumDocument,
    handle: FPDF_PAGE,
}

impl<'a> Page<'a> {
    #[allow(unsafe_code)]
    fn load(document: &'a PdfiumDocument, page: u32) -> Result<Self, RasterError> {
        let index = c_int::try_from(page.saturating_sub(1)).map_err(|_| RasterError::Render)?;
        // SAFETY: the document is open; PDFium gives null for a page that it
        // does not have or cannot load.
        let handle = unsafe { document.bindings.FPDF_LoadPage(document.handle, index) };
        if handle.is_null() {
            return Err(RasterError::Render);
        }
        Ok(Self { document, handle })
    }

    /// The size of the picture of this page, within the pixel cap.
    #[allow(unsafe_code)]
    fn pixel_size(&self, request: &RasterRequest<'_>) -> Result<(u32, u32), RasterError> {
        let bindings = self.document.bindings;
        // SAFETY: the page is loaded.
        let (width, height) = unsafe {
            (
                bindings.FPDF_GetPageWidthF(self.handle),
                bindings.FPDF_GetPageHeightF(self.handle),
            )
        };
        let scale = page_scale(width, height, request.dpi, request.max_pixels)
            .ok_or(RasterError::Render)?;
        // Rounded as the binding does it.
        let pixels = |points: f32| {
            u32::try_from((points * scale).round() as c_int)
                .ok()
                .filter(|pixels| *pixels > 0)
                .ok_or(RasterError::Render)
        };
        let (width, height) = (pixels(width)?, pixels(height)?);
        if exceeds_pixel_cap(width, height, request.max_pixels) {
            return Err(RasterError::TooLarge);
        }
        Ok((width, height))
    }
}

impl Drop for Page<'_> {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the page was loaded and is closed only here, while its
        // document, which it borrows, is open.
        unsafe { self.document.bindings.FPDF_ClosePage(self.handle) };
    }
}

/// A picture that PDFium draws into.
struct Bitmap {
    bindings: &'static dyn PdfiumLibraryBindings,
    handle: FPDF_BITMAP,
    width: u32,
    height: u32,
}

impl Bitmap {
    #[allow(unsafe_code)]
    fn white(
        bindings: &'static dyn PdfiumLibraryBindings,
        width: u32,
        height: u32,
    ) -> Result<Self, RasterError> {
        let columns = c_int::try_from(width).map_err(|_| RasterError::Render)?;
        let rows = c_int::try_from(height).map_err(|_| RasterError::Render)?;
        // SAFETY: with no buffer of ours PDFium makes its own, or gives null.
        let handle = unsafe {
            bindings.FPDFBitmap_CreateEx(columns, rows, BITMAP_BGRA, std::ptr::null_mut(), 0)
        };
        if handle.is_null() {
            return Err(RasterError::Render);
        }
        let bitmap = Self {
            bindings,
            handle,
            width,
            height,
        };
        // SAFETY: the bitmap is live and has this size.
        unsafe { bindings.FPDFBitmap_FillRect(handle, 0, 0, columns, rows, WHITE) };
        Ok(bitmap)
    }

    /// The red, green, and blue bytes of the pixels, row after row.
    #[allow(unsafe_code)]
    fn rgb(&self) -> Result<Vec<u8>, RasterError> {
        // SAFETY: the bitmap is live.
        let (buffer, stride) = unsafe {
            (
                self.bindings.FPDFBitmap_GetBuffer(self.handle),
                self.bindings.FPDFBitmap_GetStride(self.handle),
            )
        };
        let buffer = buffer.cast::<u8>().cast_const();
        let width = usize::try_from(self.width).map_err(|_| RasterError::Render)?;
        let height = usize::try_from(self.height).map_err(|_| RasterError::Render)?;
        let stride = usize::try_from(stride).map_err(|_| RasterError::Render)?;
        let row = width.checked_mul(4).ok_or(RasterError::Render)?;
        let length = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(3))
            .ok_or(RasterError::Render)?;
        if buffer.is_null() || stride < row {
            return Err(RasterError::Render);
        }
        let mut rgb = Vec::with_capacity(length);
        for line in 0..height {
            // SAFETY: the buffer has `height` rows of `stride` bytes and lives as
            // long as the bitmap. The first `row` bytes of each are its pixels,
            // which the white fill has written.
            let line = unsafe { std::slice::from_raw_parts(buffer.add(line * stride), row) };
            for pixel in line.as_chunks::<4>().0 {
                rgb.extend_from_slice(&pixel[..3]);
            }
        }
        Ok(rgb)
    }
}

impl Drop for Bitmap {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the bitmap was made and is destroyed only here.
        unsafe { self.bindings.FPDFBitmap_Destroy(self.handle) };
    }
}

/// The drawing of a page, which PDFium keeps until it is closed, whether it was
/// finished or given up.
struct Drawing<'a>(&'a Page<'a>);

impl Drop for Drawing<'_> {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        let page = self.0;
        // SAFETY: the page is loaded, because this borrows it, and its drawing
        // is closed only here.
        unsafe {
            page.document.bindings.FPDF_RenderPage_Close(page.handle);
        }
    }
}

/// Draw a page in slices until it is finished or `limit` is over. `slice` draws
/// one and gives the status of PDFium. A page that is finished in its last slice
/// is finished, also when it is over the limit by then. Gives how many slices
/// were drawn.
///
/// A slice counts for at most half of the limit. So one long wait does not end a
/// page that has little left to draw: the computer slept, or a preview had the
/// library.
fn in_slices(
    limit: Duration,
    elapsed: impl Fn() -> Duration,
    mut rest: impl FnMut(),
    mut slice: impl FnMut() -> c_int,
) -> Result<u32, RasterError> {
    let mut slices = 1_u32;
    let (mut counted, mut before) = (Duration::ZERO, Duration::ZERO);
    loop {
        match slice() {
            RENDER_DONE => return Ok(slices),
            RENDER_TOBECONTINUED => {}
            _ => return Err(RasterError::Render),
        }
        rest();
        let now = elapsed();
        counted += now.saturating_sub(before).min(limit / 2);
        before = now;
        if counted >= limit {
            return Err(RasterError::Timeout);
        }
        slices = slices.saturating_add(1);
    }
}

/// When the current slice is over.
struct PauseState {
    slice: Duration,
    /// Set by the first question of a slice. So a slice draws for its time, also
    /// when it first had to wait for the lock of the library.
    since: Cell<Option<Instant>>,
}

// The two functions below are called by PDFium. A panic in them would end the
// process, so they have no code that can panic.

/// Whether PDFium has to pause now.
#[allow(unsafe_code)]
unsafe extern "C" fn need_to_pause(pause: *mut IFSDK_PAUSE) -> FPDF_BOOL {
    // SAFETY: PDFium passes on the struct that `draw` gave it, whose `user` is
    // null or points to the state of that drawing, which outlives each call.
    let state = unsafe {
        pause
            .as_ref()
            .and_then(|pause| pause.user.cast::<PauseState>().as_ref())
    };
    let Some(state) = state else {
        return 1;
    };
    let since = state.since.get().unwrap_or_else(|| {
        let now = Instant::now();
        state.since.set(Some(now));
        now
    });
    FPDF_BOOL::from(since.elapsed() >= state.slice)
}

/// Give PDFium `size` bytes of the file from `position`. Zero says that it
/// cannot.
#[allow(unsafe_code)]
#[allow(clippy::useless_conversion)] // `c_ulong` has 32 bits on Windows only.
unsafe extern "C" fn read_block(
    reader: *mut c_void,
    position: c_ulong,
    buffer: *mut c_uchar,
    size: c_ulong,
) -> c_int {
    let Ok(length) = isize::try_from(size) else {
        return 0;
    };
    let length = length.unsigned_abs();
    if reader.is_null() || buffer.is_null() || length == 0 {
        return 0;
    }
    // SAFETY: `m_Param` is the reader of the open document, which lives as long
    // as PDFium can call. Only this call uses it: PDFium calls from inside one
    // of its functions, those run one at a time under the lock of the binding,
    // and nothing here calls PDFium.
    let reader = unsafe { &mut *reader.cast::<NotingReader<File>>() };
    // SAFETY: PDFium gives a buffer of `size` bytes for this call, at most
    // `isize::MAX`. It is zeroed first, so that each byte has a value.
    let block = unsafe {
        buffer.write_bytes(0, length);
        std::slice::from_raw_parts_mut(buffer, length)
    };
    let read = reader
        .seek(SeekFrom::Start(u64::from(position)))
        .and_then(|_| reader.read_exact(block));
    c_int::from(read.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::pdfium::open_document;
    use crate::ocr::raster::USUAL_PAGE_TIME;
    use crate::read::OpenDocument;
    use pdfium_render::prelude::PdfRenderConfig;
    use std::fmt::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{OnceLock, mpsc};

    const SLICE_TAKES: Duration = Duration::from_millis(50);
    const REST_TAKES: Duration = Duration::from_millis(10);

    /// What the loop does with a page of `slices` slices, on a clock of the test.
    /// Also how many slices were drawn.
    fn drawn(slices: usize, limit: Duration) -> (Result<u32, RasterError>, usize) {
        drawn_in(&vec![SLICE_TAKES; slices], limit)
    }

    /// The same for slices that take these times.
    fn drawn_in(slices: &[Duration], limit: Duration) -> (Result<u32, RasterError>, usize) {
        let now = Cell::new(Duration::ZERO);
        let done = Cell::new(0);
        let found = in_slices(
            limit,
            || now.get(),
            || now.set(now.get() + REST_TAKES),
            || {
                now.set(now.get() + slices[done.get()]);
                done.set(done.get() + 1);
                if done.get() == slices.len() {
                    RENDER_DONE
                } else {
                    RENDER_TOBECONTINUED
                }
            },
        );
        (found, done.get())
    }

    // SPEC-0009-R18
    #[test]
    fn a_page_is_given_up_when_its_time_is_over() {
        // Each slice and the rest after it take 60 ms.
        let limit = Duration::from_millis(200);
        assert_eq!(drawn(100, limit), (Err(RasterError::Timeout), 4));
        assert_eq!(drawn(5, limit), (Err(RasterError::Timeout), 4));
    }

    // SPEC-0009-R18
    #[test]
    fn a_page_in_time_is_drawn_to_its_end() {
        let limit = Duration::from_millis(200);
        assert_eq!(drawn(1, limit), (Ok(1), 1));
        // The last slice ends at 230 ms: the page is finished all the same.
        assert_eq!(drawn(4, limit), (Ok(4), 4));
        assert_eq!(drawn(1, Duration::ZERO), (Ok(1), 1));

        let failed = in_slices(limit, || Duration::ZERO, || (), || 3);
        assert_eq!(failed, Err(RasterError::Render));
    }

    // SPEC-0009-R18: the computer slept, or a preview had the library.
    #[test]
    fn one_long_wait_does_not_use_up_the_time_of_a_page() {
        let limit = Duration::from_secs(1);
        let night = Duration::from_secs(8 * 60 * 60);
        assert_eq!(
            drawn_in(&[SLICE_TAKES, night, SLICE_TAKES], limit),
            (Ok(3), 3)
        );
        assert_eq!(
            drawn_in(&[night, SLICE_TAKES, night, SLICE_TAKES], limit),
            (Err(RasterError::Timeout), 3)
        );
    }

    /// The library that `SEEKY_PDFIUM_DLL` names (SPEC-0013-R22, R24). Not from
    /// `pdfium_library`: a test of this binary that names a missing library has
    /// it remember that there is none.
    fn pdfium() -> &'static Pdfium {
        static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
        PDFIUM.get_or_init(|| {
            let library = std::env::var_os("SEEKY_PDFIUM_DLL")
                .expect("SEEKY_PDFIUM_DLL must name the PDFium library for hw-tests");
            // Another test may have loaded it.
            Pdfium::bind_to_library(library).map_or_else(|_| Pdfium::default(), Pdfium::new)
        })
    }

    /// Page `page` of an open document, drawn as the rasterizer draws it.
    fn draw(
        document: &OpenDocument<PdfiumDocument>,
        page: u32,
        request: &RasterRequest<'_>,
    ) -> Result<PageImage, RasterError> {
        let found = document.read(|document| document.draw(page, request, SLICE, rest));
        found.expect("readable").map(|(image, _)| image)
    }

    /// A folder of one test, removed with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("seeky-draw-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).expect("temporary folder");
            Self(path)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).expect("write");
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A PDF of generated objects. Object 1 is the catalog, 2 the page tree, and
    /// 3 the font `F`.
    struct Generated {
        objects: Vec<String>,
        pages: Vec<usize>,
    }

    impl Generated {
        fn new() -> Self {
            Self {
                objects: vec![
                    String::new(),
                    String::new(),
                    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
                ],
                pages: Vec::new(),
            }
        }

        /// The number of the new object.
        fn object(&mut self, body: String) -> usize {
            self.objects.push(body);
            self.objects.len()
        }

        fn stream(&mut self, entries: &str, data: &str) -> usize {
            let length = data.len();
            self.object(format!(
                "<< {entries} /Length {length} >>\nstream\n{data}\nendstream"
            ))
        }

        fn page(&mut self, entries: &str, content: &str) {
            let content = self.stream("", content);
            let page = self.object(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                 /Resources << /Font << /F 3 0 R >> >> /Contents {content} 0 R {entries} >>"
            ));
            self.pages.push(page);
        }

        fn bytes(mut self, catalog_entries: &str) -> Vec<u8> {
            let kids: String = self
                .pages
                .iter()
                .map(|page| format!("{page} 0 R "))
                .collect();
            let count = self.pages.len();
            self.objects[0] = format!("<< /Type /Catalog /Pages 2 0 R {catalog_entries} >>");
            self.objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>");

            let mut pdf = String::from("%PDF-1.7\n");
            let mut offsets = Vec::with_capacity(self.objects.len());
            for (index, body) in self.objects.iter().enumerate() {
                offsets.push(pdf.len());
                let _ = write!(pdf, "{} 0 obj\n{body}\nendobj\n", index + 1);
            }
            let table = pdf.len();
            let size = self.objects.len() + 1;
            let _ = write!(pdf, "xref\n0 {size}\n0000000000 65535 f \n");
            for offset in offsets {
                let _ = writeln!(pdf, "{offset:010} 00000 n ");
            }
            let _ = write!(
                pdf,
                "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"
            );
            pdf.into_bytes()
        }
    }

    /// So many long curves that PDFium needs seconds for them.
    fn curves(count: u32) -> String {
        let mut seed = 1_u32;
        let mut next = move |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) % below
        };
        let mut content = String::new();
        for _ in 0..count {
            let _ = writeln!(
                content,
                "{} {} m {} {} {} {} {} {} c S",
                next(612),
                next(792),
                next(612),
                next(792),
                next(612),
                next(792),
                next(612),
                next(792),
            );
        }
        content
    }

    fn many_objects() -> String {
        let mut content = String::new();
        for index in 0..600_u32 {
            let (x, y) = (20 + (index % 25) * 22, 30 + (index / 25) * 30);
            let red = f64::from(index % 7) / 7.0;
            let blue = f64::from(index % 11) / 11.0;
            let _ = writeln!(content, "{red} 0.4 {blue} rg {x} {y} 18.5 24.5 re f");
            if index % 5 == 0 {
                let _ = writeln!(content, "0 g BT /F 9 Tf {x} {y} Td (w{index}) Tj ET");
            }
        }
        content
    }

    /// One page with a text field that has a value, with or without a picture of
    /// it in the file. The page shows nothing else.
    fn filled_form(with_appearance: bool) -> Vec<u8> {
        let mut pdf = Generated::new();
        let appearance = if with_appearance {
            let picture = pdf.stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 300 30] \
                 /Resources << /Font << /F 3 0 R >> >>",
                "BT /F 14 Tf 0 g 4 8 Td (Filled value) Tj ET",
            );
            format!("/AP << /N {picture} 0 R >>")
        } else {
            String::new()
        };
        let field = pdf.object(format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Filled value) \
             /Rect [100 600 400 630] /F 4 /DA (/F 14 Tf 0 g) {appearance} >>"
        ));
        pdf.page(&format!("/Annots [{field} 0 R]"), "");
        pdf.bytes(&format!(
            "/AcroForm << /Fields [{field} 0 R] /DR << /Font << /F 3 0 R >> >> \
             /DA (/F 14 Tf 0 g) >>"
        ))
    }

    fn page_with(entries: &str, content: &str) -> Vec<u8> {
        let mut pdf = Generated::new();
        pdf.page(entries, content);
        pdf.bytes("")
    }

    fn annotated() -> Vec<u8> {
        let mut pdf = Generated::new();
        let square = pdf.object(
            "<< /Type /Annot /Subtype /Square /Rect [100 500 300 600] /C [1 0 0] \
             /IC [0 0 1] /F 4 >>"
                .to_owned(),
        );
        pdf.page(&format!("/Annots [{square} 0 R]"), "");
        pdf.bytes("")
    }

    fn request<'a>(dpi: u16, time: Duration) -> RasterRequest<'a> {
        RasterRequest {
            dpi,
            max_pixels: 16_777_216,
            preprocessing_version: 1,
            recipe: None,
            time,
        }
    }

    /// The pages from index `from` on as the safe interface of the binding draws
    /// them, in one call each.
    fn drawn_at_once(path: &Path, dpi: u16, from: usize) -> Vec<(u32, u32, Vec<u8>)> {
        let document = pdfium().load_pdf_from_file(path, None).expect("open");
        document
            .pages()
            .iter()
            .skip(from)
            .map(|page| {
                let scale = page_scale(page.width().value, page.height().value, dpi, 16_777_216)
                    .expect("a size");
                let bitmap = page
                    .render_with_config(&PdfRenderConfig::new().scale_page_by_factor(scale))
                    .expect("drawn");
                let rgb = bitmap
                    .as_rgba_bytes()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
                    .collect();
                (
                    u32::try_from(bitmap.width()).expect("width"),
                    u32::try_from(bitmap.height()).expect("height"),
                    rgb,
                )
            })
            .collect()
    }

    // SPEC-0009-R18
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn a_heavy_page_stops_at_its_limit() {
        let folder = Folder::new("heavy");
        let path = folder.write("heavy.pdf", &page_with("", &curves(100_000)));
        let document = open_document(pdfium(), &path).expect("open");
        let limit = Duration::from_millis(300);

        let started = Instant::now();
        let found = draw(&document, 1, &request(200, limit));
        let taken = started.elapsed();

        assert_eq!(found.map(|image| image.page), Err(RasterError::Timeout));
        assert!(taken >= limit, "{taken:?}");
        assert!(taken < Duration::from_secs(4), "{taken:?}");
    }

    // SPEC-0009-R18: a page that is finished is kept, with its form.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn a_finished_page_over_its_time_keeps_its_form() {
        let folder = Folder::new("late-form");
        let path = folder.write("form.pdf", &filled_form(true));
        let document = open_document(pdfium(), &path).expect("open");
        let expected = draw(&document, 1, &request(100, USUAL_PAGE_TIME)).expect("in time");
        let late = draw(&document, 1, &request(100, Duration::ZERO)).expect("finished");
        assert_eq!(late.rgb, expected.rgb);
    }

    // SPEC-0009-R18: a page that was given up leaves the document usable.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn a_page_after_a_given_up_page_is_drawn() {
        let folder = Folder::new("after");
        let mut pdf = Generated::new();
        pdf.page("", &curves(100_000));
        pdf.page("", &many_objects());
        let path = folder.write("two.pdf", &pdf.bytes(""));
        let expected = drawn_at_once(&path, 100, 1);
        let document = open_document(pdfium(), &path).expect("open");
        let short = request(100, Duration::from_millis(100));
        let usual = request(100, USUAL_PAGE_TIME);

        for _ in 0..3 {
            let heavy = draw(&document, 1, &short).map(|image| image.page);
            assert_eq!(heavy, Err(RasterError::Timeout));
            let next = draw(&document, 2, &usual).expect("the next page");
            assert!(next.rgb == expected[0].2, "the next page has its pixels");
        }
    }

    // SPEC-0009-R18: the slices change no pixel.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn pages_drawn_in_slices_have_the_same_pixels() {
        let folder = Folder::new("pixels");
        let generated = [
            ("field.pdf", filled_form(true)),
            ("field-without-appearance.pdf", filled_form(false)),
            ("annotation.pdf", annotated()),
            (
                "rotated.pdf",
                page_with("/Rotate 90", "0 0 1 rg 60 600 200 90 re f"),
            ),
            (
                "cropped.pdf",
                page_with("/CropBox [50.5 300 450.25 760]", &many_objects()),
            ),
            ("many.pdf", page_with("", &many_objects())),
        ];
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files: Vec<PathBuf> = [
            "crates/seeky-extract/tests/fixtures/multi_page.pdf",
            "crates/seeky-extract/tests/fixtures/renewal.pdf",
            "crates/seeky-engine/tests/fixtures/formats/sample.pdf",
            "apps/desktop/demo/renewal.pdf",
        ]
        .iter()
        .map(|file| repository.join(file))
        .collect();
        files.extend(
            generated
                .iter()
                .map(|(name, bytes)| folder.write(name, bytes)),
        );

        let mut most_slices = 0;
        for path in &files {
            let name = path.file_name().expect("a name").to_string_lossy();
            for dpi in [72, 200] {
                let expected = drawn_at_once(path, dpi, 0);
                let document = open_document(pdfium(), path).expect("open");
                let count = document.read(PdfiumDocument::page_count).expect("readable");
                assert_eq!(
                    count,
                    u32::try_from(expected.len()).map_err(|_| RasterError::Render)
                );
                for (number, (width, height, rgb)) in (1..).zip(&expected) {
                    // A slice of no time: PDFium pauses whenever it asks.
                    let request = request(dpi, Duration::from_secs(60));
                    let (image, slices) = document
                        .read(|document| document.draw(number, &request, Duration::ZERO, || ()))
                        .expect("readable")
                        .expect("drawn");
                    most_slices = most_slices.max(slices);
                    assert_eq!((image.width, image.height), (*width, *height), "{name}");
                    assert!(image.rgb == *rgb, "{name}, page {number}, {dpi} dpi");
                    assert!(
                        image.rgb.iter().any(|&value| value != 255),
                        "{name} is not blank"
                    );
                }
            }
        }
        assert!(most_slices > 1, "no page had a pause");
    }

    // SPEC-0009-R18: between two slices other threads get the library.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn another_document_is_read_while_a_page_is_drawn() {
        let folder = Folder::new("meanwhile");
        let heavy = folder.write("heavy.pdf", &page_with("", &curves(100_000)));
        let small = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/multi_page.pdf");
        let library = pdfium();
        let done = &AtomicBool::new(false);

        std::thread::scope(|scope| {
            let (under_way, wait) = mpsc::channel();
            let reader = scope.spawn(move || {
                // Ends without a text when the page had no second slice.
                wait.recv().ok()?;
                let document = library.load_pdf_from_file(&small, None).expect("open");
                let text: String = document
                    .pages()
                    .iter()
                    .map(|page| page.text().expect("text").all())
                    .collect();
                done.store(true, Ordering::SeqCst);
                Some(text)
            });

            let document = open_document(library, &heavy).expect("open");
            let request = request(200, Duration::from_secs(3));
            let mut under_way = Some(under_way);
            let found = document
                .read(|document| {
                    document.draw(1, &request, SLICE, move || {
                        if let Some(under_way) = under_way.take() {
                            under_way.send(()).expect("the reader waits");
                        }
                        rest();
                    })
                })
                .expect("readable");
            let read_before_the_end = done.load(Ordering::SeqCst);

            assert_eq!(found.map(|_| ()), Err(RasterError::Timeout));
            assert!(read_before_the_end, "the small PDF had to wait");
            let text = reader.join().expect("reader").expect("a text");
            assert!(text.contains("General context"), "{text}");
        });
    }

    // SPEC-0009 §5.6: a file that PDFium cannot open is not drawn.
    #[test]
    #[cfg_attr(
        not(feature = "hw-tests"),
        ignore = "needs a local PDFium library; run with --features hw-tests"
    )]
    fn a_damaged_or_encrypted_document_is_a_render_error() {
        let folder = Folder::new("damaged");
        let files: [&[u8]; 3] = [
            b"",
            b"%PDF-1.7\nnothing that PDFium can read",
            b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n\
              trailer << /Encrypt << /Filter /Standard >> >>\n%%EOF",
        ];
        for bytes in files {
            let path = folder.write("broken.pdf", bytes);
            let error = open_document(pdfium(), &path).err();
            assert_eq!(error, Some(RasterError::Render));
        }
        let missing = open_document(pdfium(), &folder.0.join("missing.pdf")).err();
        assert_eq!(missing, Some(RasterError::Unreadable(ErrorKind::NotFound)));
    }
}
