//! Windows file-type icons (SPEC-0014-R88, §4.18): `SHGetFileInfoW` with
//! `SHGFI_USEFILEATTRIBUTES` resolves the type from the synthetic name
//! `x.<extension>` alone, so no file is touched; the system image list's
//! extra-large icon is read back as straight-alpha RGBA and encoded as PNG.
//!
//! Audited `unsafe` (R92, SPEC-0001 §5.3). Every handle this module acquires
//! is owned by a guard that releases it on every path: the `HICON`
//! (`DestroyIcon`), the icon's colour and mask bitmaps (`DeleteObject`), and
//! the screen DC (`ReleaseDC`).

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Mutex;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList,
    SHIL_EXTRALARGE,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::PCWSTR;

use super::{FileTypeIconProvider, encode_square_png};

/// The largest source bitmap edge accepted before downscaling (the jumbo
/// image list is 256 px; anything larger is not an icon).
const MAX_SOURCE_EDGE: i32 = 256;

pub(super) struct WindowsIcons;

impl FileTypeIconProvider for WindowsIcons {
    fn icon_png(&self, extension: &str) -> Option<Vec<u8>> {
        ensure_com();
        // The shell's icon cache fails intermittently when two threads make
        // their first lookups at once (`SHGetFileInfoW` returns 0). Lookups
        // are once per type (R89), so serialising them costs nothing.
        let _shell = SHELL_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let icon = type_icon(extension)?;
        let (width, height, rgba) = icon_rgba(icon.0)?;
        encode_square_png(width, height, rgba)
    }
}

/// One shell icon lookup at a time, process-wide.
static SHELL_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

/// The shell's icon APIs need COM on the calling thread (R89). The blocking
/// pool reuses threads, so this runs once per thread and is never undone.
fn ensure_com() {
    COM_READY.with(|ready| {
        if !ready.get() {
            #[allow(unsafe_code)]
            // SAFETY: no reserved pointer is passed. A thread already in a
            // different apartment returns RPC_E_CHANGED_MODE, which is
            // harmless here: the shell calls below work in either apartment.
            let _ =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            ready.set(true);
        }
    });
}

/// Owns an `HICON` and destroys it on drop.
struct IconHandle(HICON);

impl Drop for IconHandle {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: the handle came from `IImageList::GetIcon`, which hands the
        // caller ownership, and it is destroyed exactly once, here.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

/// Owns a GDI bitmap (possibly null) and deletes it on drop.
struct BitmapHandle(HBITMAP);

impl Drop for BitmapHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            #[allow(unsafe_code)]
            // SAFETY: `GetIconInfo` creates the colour and mask bitmaps for
            // the caller, who must delete them; each is deleted once, here.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
        }
    }
}

/// The screen DC, released on drop.
struct ScreenDc(HDC);

impl ScreenDc {
    fn get() -> Option<Self> {
        #[allow(unsafe_code)]
        // SAFETY: `GetDC(None)` returns the screen DC or null; no pointer in.
        let dc = unsafe { GetDC(None) };
        (!dc.is_invalid()).then_some(Self(dc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: the DC came from `GetDC(None)` and is released once.
        let _ = unsafe { ReleaseDC(None, self.0) };
    }
}

/// The extra-large system icon for `x.<extension>`, owned by the caller.
fn type_icon(extension: &str) -> Option<IconHandle> {
    let name: Vec<u16> = format!("x.{extension}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHFILEINFOW::default();
    #[allow(unsafe_code)]
    // SAFETY: `name` is NUL-terminated UTF-16 that outlives the call, and
    // `info` is a live local whose size is passed. `SHGFI_USEFILEATTRIBUTES`
    // makes the shell use the name and attributes only; nothing is opened.
    // `SHGFI_SYSICONINDEX` fills `iIcon` and returns no handle to free.
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX,
        )
    };
    if found == 0 {
        return None;
    }
    #[allow(unsafe_code)]
    // SAFETY: `SHIL_EXTRALARGE` is a documented list index; the returned COM
    // pointer is wrapped in `IImageList`, which releases it on drop.
    let list: IImageList = unsafe { SHGetImageList(SHIL_EXTRALARGE as i32) }.ok()?;
    #[allow(unsafe_code)]
    // SAFETY: `iIcon` is the index the shell just returned for this list
    // family; `GetIcon` returns a new HICON that the guard destroys.
    let icon = unsafe { list.GetIcon(info.iIcon, ILD_TRANSPARENT.0) }.ok()?;
    (!icon.is_invalid()).then_some(IconHandle(icon))
}

/// Reads a bitmap as top-down 32-bit BGRA, `width × height` pixels.
fn bitmap_bgra(dc: &ScreenDc, bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    #[allow(unsafe_code)]
    // SAFETY: `pixels` holds exactly `height` rows of `width` 32-bit pixels,
    // the layout `info` requests (top-down, no palette), and outlives the
    // call; `bitmap` is a live bitmap not selected into any DC.
    let lines = unsafe {
        GetDIBits(
            dc.0,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast::<c_void>()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    (lines == height).then_some(pixels)
}

/// The icon as straight-alpha RGBA. An icon whose colour bitmap carries no
/// alpha takes its opacity from the AND mask (D-0190 note 4).
fn icon_rgba(icon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    let mut info = ICONINFO::default();
    #[allow(unsafe_code)]
    // SAFETY: `info` is a live local; on success the two bitmaps it returns
    // belong to the caller and are owned by guards immediately below.
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let color = BitmapHandle(info.hbmColor);
    let mask = BitmapHandle(info.hbmMask);
    if color.0.is_invalid() {
        // A monochrome icon: the generic glyph is a better fallback.
        return None;
    }

    let mut header = BITMAP::default();
    #[allow(unsafe_code)]
    // SAFETY: `header` is a live `BITMAP` whose size is passed.
    let written = unsafe {
        GetObjectW(
            HGDIOBJ(color.0.0),
            size_of::<BITMAP>() as i32,
            Some((&mut header as *mut BITMAP).cast::<c_void>()),
        )
    };
    let (width, height) = (header.bmWidth, header.bmHeight);
    if written == 0
        || !(1..=MAX_SOURCE_EDGE).contains(&width)
        || !(1..=MAX_SOURCE_EDGE).contains(&height)
    {
        return None;
    }

    let dc = ScreenDc::get()?;
    let mut pixels = bitmap_bgra(&dc, color.0, width, height)?;
    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0);
    if !has_alpha {
        let mask_pixels = if mask.0.is_invalid() {
            None
        } else {
            bitmap_bgra(&dc, mask.0, width, height)
        };
        for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            // AND mask: black (0) keeps the pixel, white hides it.
            let opaque = mask_pixels.as_ref().is_none_or(|mask| mask[index * 4] == 0);
            pixel[3] = if opaque { 255 } else { 0 };
        }
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // BGRA -> RGBA
    }
    Some((width as u32, height as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };

    /// SPEC-0014-R88: a common type yields a square PNG of at most 64 px.
    #[test]
    fn windows_icon_for_txt_is_a_square_png_of_at_most_64_px() {
        let png = WindowsIcons.icon_png("txt");
        let image = png.and_then(|png| image::load_from_memory(&png).ok());
        let size = image.map(|image| (image.width(), image.height()));
        assert!(size.is_some(), "the shell has an icon for .txt");
        let (width, height) = size.unwrap_or_default();
        assert_eq!(width, height);
        assert!((1..=super::super::MAX_ICON_EDGE).contains(&width));
    }

    fn gui_objects() -> (u32, u32) {
        #[allow(unsafe_code)]
        // SAFETY: the current-process pseudo-handle is always valid.
        unsafe {
            let process = GetCurrentProcess();
            (
                GetGuiResources(process, GR_GDIOBJECTS),
                GetGuiResources(process, GR_USEROBJECTS),
            )
        }
    }

    /// SPEC-0014-R92: repeated uncached lookups release every GDI and USER
    /// object they create (D-0190 note 7).
    #[test]
    fn windows_icon_lookup_releases_its_handles() {
        let types = ["txt", "pdf", "html", "zip", "png", "seekytesttype"];
        // Warm up: the image list and shell caches allocate once per process.
        for extension in types {
            let _ = WindowsIcons.icon_png(extension);
        }
        let before = gui_objects();
        for _ in 0..10 {
            for extension in types {
                let _ = WindowsIcons.icon_png(extension);
            }
        }
        let after = gui_objects();
        // 60 lookups that each leaked one object would add 60; the slack only
        // absorbs objects another test thread holds at this instant.
        const SLACK: u32 = 8;
        assert!(
            after.0 <= before.0 + SLACK,
            "GDI objects leaked: {before:?} -> {after:?}"
        );
        assert!(
            after.1 <= before.1 + SLACK,
            "USER objects leaked: {before:?} -> {after:?}"
        );
    }
}
