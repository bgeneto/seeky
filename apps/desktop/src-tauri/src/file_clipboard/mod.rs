//! OS file clipboard support for search result actions.
//!
//! Places a single resolved, existing local file path on the platform clipboard
//! so the user can paste the file into Explorer, Finder, email, or chat.
//! Platform FFI is isolated to `windows.rs` (audited `unsafe`), `macos.rs`, and
//! `linux.rs`; the pure encoding helpers live here and are tested on every
//! platform without touching the OS clipboard.

use std::path::Path;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Size in bytes of the Win32 `DROPFILES` header (`pFiles`, `POINT`, `fNC`, `fWide`).
#[cfg(any(windows, test))]
const DROPFILES_HEADER_BYTES: usize = 20;

/// Copies a single local file reference to the OS clipboard.
#[allow(dead_code)]
pub(crate) fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::copy_file(path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::copy_file(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::copy_file(path)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = path;
        Err("copying files to the clipboard is not supported on this platform".to_string())
    }
}

/// Encodes a Win32 `CF_HDROP` payload (`DROPFILES` header + UTF-16LE path + double NUL).
#[cfg(any(windows, test))]
pub(crate) fn encode_dropfiles_buffer(path: &Path) -> Vec<u8> {
    #[cfg(windows)]
    let wide: Vec<u16> = {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().collect()
    };
    #[cfg(not(windows))]
    let wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();

    let mut buffer = Vec::with_capacity(DROPFILES_HEADER_BYTES + (wide.len() + 2) * 2);
    // DROPFILES { pFiles: u32, pt: POINT { x: i32, y: i32 }, fNC: BOOL(i32), fWide: BOOL(i32) }
    buffer.extend_from_slice(&(DROPFILES_HEADER_BYTES as u32).to_le_bytes());
    buffer.extend_from_slice(&0i32.to_le_bytes());
    buffer.extend_from_slice(&0i32.to_le_bytes());
    buffer.extend_from_slice(&0i32.to_le_bytes());
    buffer.extend_from_slice(&1i32.to_le_bytes());
    for unit in wide {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }
    // Single-file terminator + end-of-list terminator.
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer
}

/// Encodes an absolute local path as an RFC 8089 `file://` URI for `text/uri-list`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn encode_file_uri(path: &Path) -> Result<String, String> {
    #[cfg(unix)]
    let raw_bytes: &[u8] = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes()
    };
    #[cfg(not(unix))]
    let owned = path.to_string_lossy().into_owned();
    #[cfg(not(unix))]
    let raw_bytes: &[u8] = owned.as_bytes();

    if raw_bytes.is_empty() {
        return Err("cannot encode empty file path as URI".to_string());
    }

    let mut uri = String::with_capacity(7 + raw_bytes.len());
    uri.push_str("file://");
    if raw_bytes[0] != b'/' {
        uri.push('/');
    }
    for &byte in raw_bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            uri.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut uri, "%{byte:02X}");
        }
    }
    Ok(uri)
}

#[cfg(test)]
mod tests {
    use super::{DROPFILES_HEADER_BYTES, encode_dropfiles_buffer, encode_file_uri};
    use std::path::Path;

    #[test]
    fn dropfiles_buffer_encodes_utf16_path_with_double_null() {
        let path = Path::new(r"C:\docs\relatório 01.pdf");
        let bytes = encode_dropfiles_buffer(path);

        assert_eq!(
            u32::from_le_bytes(bytes[0..4].try_into().expect("pFiles")),
            DROPFILES_HEADER_BYTES as u32
        );
        // pt.x, pt.y, fNC are all 0; fWide is 1.
        assert_eq!(&bytes[4..16], &[0u8; 12]);
        assert_eq!(
            i32::from_le_bytes(bytes[16..20].try_into().expect("fWide")),
            1
        );

        let payload = &bytes[DROPFILES_HEADER_BYTES..];
        let (pairs, remainder) = payload.as_chunks::<2>();
        assert!(remainder.is_empty());
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        assert!(units.ends_with(&[0, 0]));
        let decoded = String::from_utf16(&units[..units.len() - 2]).expect("valid utf-16");
        assert_eq!(decoded, r"C:\docs\relatório 01.pdf");
    }

    #[test]
    fn file_uri_percent_encodes_spaces_and_non_ascii() {
        let uri = encode_file_uri(Path::new("/home/user/relatório 100% #1.pdf"))
            .expect("uri should encode");
        assert_eq!(uri, "file:///home/user/relat%C3%B3rio%20100%25%20%231.pdf");
    }
}
