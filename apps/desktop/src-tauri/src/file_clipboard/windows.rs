//! Windows file clipboard (`CF_HDROP` via `OpenClipboard` / `SetClipboardData`).
//!
//! Audited `unsafe` (SPEC-0001 §5.3). Every resource acquired here has a guard:
//! - `ClipboardGuard` calls `CloseClipboard` on drop.
//! - `GlobalMemGuard` calls `GlobalFree` on drop unless ownership is
//!   transferred to Windows via a successful `SetClipboardData`.
//! - `GlobalLockGuard` calls `GlobalUnlock` on drop.

use std::path::Path;
use std::ptr::copy_nonoverlapping;
use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};

use super::encode_dropfiles_buffer;

/// Standard Win32 clipboard format constant for a list of dropped files.
const CF_HDROP: u32 = 15;
const OPEN_ATTEMPTS: usize = 5;
const RETRY_DELAY: Duration = Duration::from_millis(15);

pub(super) fn copy_file(path: &Path) -> Result<(), String> {
    let payload = encode_dropfiles_buffer(path);
    let _clipboard = ClipboardGuard::open()?;
    let mem = GlobalMemGuard::alloc(payload.len())?;
    mem.write_bytes(&payload)?;

    #[allow(unsafe_code)]
    // SAFETY: `_clipboard` holds the open clipboard for the current thread.
    unsafe { EmptyClipboard() }.map_err(|err| format!("failed to clear clipboard: {err}"))?;

    #[allow(unsafe_code)]
    // SAFETY: `mem.0` is an unlocked `GMEM_MOVEABLE` allocation containing a
    // valid `DROPFILES` + double-NUL UTF-16LE buffer for `CF_HDROP`. On
    // success Windows owns the handle, so we disarm `mem`; on failure `mem`'s
    // `Drop` frees it.
    unsafe { SetClipboardData(CF_HDROP, Some(HANDLE(mem.0.0))) }
        .map_err(|err| format!("failed to set clipboard file data: {err}"))?;
    mem.into_raw();

    Ok(())
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        let mut last_error = String::new();
        for attempt in 0..OPEN_ATTEMPTS {
            #[allow(unsafe_code)]
            // SAFETY: passing `None` associates the clipboard with the current
            // task; paired with `CloseClipboard` in `Drop`.
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(Self),
                Err(err) => {
                    last_error = err.to_string();
                    if attempt + 1 < OPEN_ATTEMPTS {
                        sleep(RETRY_DELAY);
                    }
                }
            }
        }
        Err(format!("failed to open clipboard: {last_error}"))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: `ClipboardGuard` is only constructed after a successful
        // `OpenClipboard`, and `CloseClipboard` is called exactly once here.
        let _ = unsafe { CloseClipboard() };
    }
}

struct GlobalMemGuard(HGLOBAL);

impl GlobalMemGuard {
    fn alloc(size: usize) -> Result<Self, String> {
        #[allow(unsafe_code)]
        // SAFETY: `GMEM_MOVEABLE | GMEM_ZEROINIT` is the documented flag set
        // for clipboard allocations; the returned handle is freed on drop
        // unless transferred to `SetClipboardData`.
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size) }
            .map_err(|err| format!("failed to allocate clipboard memory: {err}"))?;
        if handle.is_invalid() {
            return Err("failed to allocate clipboard memory".to_string());
        }
        Ok(Self(handle))
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        let lock = GlobalLockGuard::lock(self.0)?;
        #[allow(unsafe_code)]
        // SAFETY: `lock.ptr` points to a locked writable allocation of at
        // least `bytes.len()` bytes that does not overlap `bytes`.
        unsafe {
            copy_nonoverlapping(bytes.as_ptr(), lock.ptr.cast::<u8>(), bytes.len());
        }
        Ok(())
    }

    fn into_raw(self) -> HGLOBAL {
        let handle = self.0;
        std::mem::forget(self);
        handle
    }
}

impl Drop for GlobalMemGuard {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: `self.0` was allocated by `GlobalAlloc` and not transferred
        // to Windows via `SetClipboardData`.
        let _ = unsafe { GlobalFree(Some(self.0)) };
    }
}

struct GlobalLockGuard {
    handle: HGLOBAL,
    ptr: *mut std::ffi::c_void,
}

impl GlobalLockGuard {
    fn lock(handle: HGLOBAL) -> Result<Self, String> {
        #[allow(unsafe_code)]
        // SAFETY: `handle` is a live `GMEM_MOVEABLE` allocation; unlocked in `Drop`.
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return Err("failed to lock clipboard memory".to_string());
        }
        Ok(Self { handle, ptr })
    }
}

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        // SAFETY: `self.handle` was locked by `GlobalLock` in `lock`.
        let _ = unsafe { GlobalUnlock(self.handle) };
    }
}
