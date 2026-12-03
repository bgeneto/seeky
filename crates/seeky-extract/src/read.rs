//! Reading and decoding one input file inside its limits (SPEC-0008-R7).
//!
//! The size cap is applied to the file's metadata *before* any read, NUL bytes
//! are counted on the raw bytes, control characters are counted on the decoded
//! text, and a small amount of invalid UTF-8 is decoded lossily with the
//! replacement count recorded. Nothing here logs or stores a path.

use seeky_core::{CancelToken, ExtractError, ExtractLimits};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Share of NUL bytes, or of decoded control characters, above which a file is
/// binary (SPEC-0008 §4.5).
pub(crate) const BINARY_NUL_RATIO_PERCENT: u64 = 2;

/// One decoded text input.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// Decoded text.
    pub text: String,
    /// Bytes read from the file.
    pub bytes_read: u64,
    /// Invalid sequences replaced with U+FFFD.
    pub lossy_replacements: u32,
}

/// Read a file's bytes without reading past its size cap.
pub(crate) fn read_bytes(
    path: &Path,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let file = File::open(path).map_err(|error| io_error(&error))?;
    let declared = file.metadata().map_err(|error| io_error(&error))?.len();
    if declared > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(declared).unwrap_or(0));
    file.take(limits.max_input_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    Ok(bytes)
}

/// Read at most `max_bytes` from the start of one file.
///
/// This is the PDF signature probe (ADR-0058 decision 6): it never buffers the
/// whole file, so a 259 MiB document costs only the prefix it asks for.
pub(crate) fn read_prefix(
    path: &Path,
    max_bytes: u64,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let file = File::open(path).map_err(|error| io_error(&error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(max_bytes).unwrap_or(0));
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    Ok(bytes)
}

/// Read at most `max_bytes` from the end of one file.
///
/// This is the bounded `/Encrypt` trailer hint for PDFs (ADR-0058 decision 6).
/// It is a hint, not the authority: when PDFium is available its typed load
/// error decides.
pub(crate) fn read_tail(
    path: &Path,
    max_bytes: u64,
    cancel: &CancelToken,
) -> Result<Vec<u8>, ExtractError> {
    if cancel.is_cancelled() {
        return Err(ExtractError::Cancelled);
    }
    let mut file = File::open(path).map_err(|error| io_error(&error))?;
    let length = file.metadata().map_err(|error| io_error(&error))?.len();
    let start = length.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| io_error(&error))?;
    let mut bytes = Vec::with_capacity(usize::try_from(length - start).unwrap_or(0));
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error))?;
    Ok(bytes)
}

/// Read, test, and decode one text file.
pub(crate) fn read_text(
    path: &Path,
    limits: &ExtractLimits,
    cancel: &CancelToken,
) -> Result<Decoded, ExtractError> {
    let bytes = read_bytes(path, limits, cancel)?;
    decode(&bytes)
}

/// Test the raw bytes for binary content and decode them to Unicode.
pub(crate) fn decode(bytes: &[u8]) -> Result<Decoded, ExtractError> {
    let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if bytes.is_empty() {
        return Ok(Decoded {
            text: String::new(),
            bytes_read,
            lossy_replacements: 0,
        });
    }
    // A UTF-16 byte-order mark is a text declaration, not binary content, and
    // its zero bytes must not trip the binary test.
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, u16::from_le_bytes, bytes_read);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, u16::from_be_bytes, bytes_read);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX).max(1);
    let nul = u64::try_from(bytes.iter().filter(|byte| **byte == 0).count()).unwrap_or(0);
    if nul.saturating_mul(100) > length.saturating_mul(BINARY_NUL_RATIO_PERCENT) {
        return Err(ExtractError::Binary);
    }

    // Below are the remaining parts of the gate (SPEC-0008-R7): bytes that are
    // not valid UTF-8 are decoded lossily with the replacement count recorded,
    // and the decoded text is then tested for control characters.
    let lossy = String::from_utf8_lossy(bytes);

    // Control characters are counted on the decoded text, never on the raw
    // bytes: 0x80..=0x9F are also the continuation bytes of printable
    // non-ASCII characters, so a raw range test calls Greek, Cyrillic, Arabic,
    // and Hebrew text binary. Decoding first keeps the guard (genuine control
    // characters and the C1 range, U+007F..=U+009F) without the false
    // positives.
    let mut characters = 0u64;
    let mut controls = 0u64;
    for character in lossy.chars() {
        characters = characters.saturating_add(1);
        if is_binary_control(character) {
            controls = controls.saturating_add(1);
        }
    }
    let characters = characters.max(1);
    if controls.saturating_mul(100) > characters.saturating_mul(BINARY_NUL_RATIO_PERCENT) {
        return Err(ExtractError::Binary);
    }

    let replacements = u32::try_from(lossy.matches('\u{FFFD}').count()).unwrap_or(u32::MAX);
    Ok(Decoded {
        text: lossy.into_owned(),
        bytes_read,
        lossy_replacements: replacements,
    })
}

/// A decoded control character that marks binary content; a tab, a newline,
/// and a carriage return are text layout, not binary markers.
fn is_binary_control(character: char) -> bool {
    character.is_control() && !matches!(character, '\t' | '\n' | '\r')
}

fn decode_utf16(
    bytes: &[u8],
    decode: fn([u8; 2]) -> u16,
    bytes_read: u64,
) -> Result<Decoded, ExtractError> {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        units.push(decode(*pair));
    }
    let mut replacements = 0u32;
    let mut text = String::with_capacity(units.len());
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok(character) => text.push(character),
            Err(_) => {
                replacements = replacements.saturating_add(1);
                text.push('\u{FFFD}');
            }
        }
    }
    Ok(Decoded {
        text,
        bytes_read,
        lossy_replacements: replacements,
    })
}

/// Map an I/O error to the typed variant without its message or path.
pub(crate) fn io_error(error: &std::io::Error) -> ExtractError {
    ExtractError::Io { kind: error.kind() }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R7: a file over the cap is refused before it is read.
    #[test]
    fn oversized_file_is_skipped_before_reading_past_the_cap() {
        let directory = std::env::temp_dir().join(format!("seeky-cap-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("big.txt");
        std::fs::write(&path, "0123456789").expect("write");
        let limits = ExtractLimits {
            max_input_bytes: 4,
            ..ExtractLimits::default()
        };
        let error = read_bytes(&path, &limits, &CancelToken::new()).expect_err("too large");
        assert_eq!(error, ExtractError::TooLarge { limit_bytes: 4 });
        let _ = std::fs::remove_dir_all(&directory);
    }

    // SPEC-0008-R7: NUL-heavy content never becomes text.
    #[test]
    fn binary_content_is_rejected_not_lossily_decoded() {
        let bytes = [0u8, 1, 2, 3, 0, 4, 5, 6, 0, 7];
        assert_eq!(decode(&bytes).err(), Some(ExtractError::Binary));
    }

    // SPEC-0008-R7: a few bad bytes still decode, with the count recorded.
    #[test]
    fn mostly_text_with_few_bad_bytes_is_decoded_and_counted() {
        let mut bytes = vec![b'a'; 100];
        bytes.extend_from_slice(&[0xFF, 0xFE, 0xFF]);
        let decoded = decode(&bytes).expect("text");
        assert!(decoded.text.starts_with("aaa"));
        assert_eq!(
            decoded.lossy_replacements, 3,
            "one per replacement character"
        );
    }

    // SPEC-0008-R7: control characters are decided on the decoded characters,
    // so a non-Latin script's continuation bytes never make it binary.
    #[test]
    fn non_latin_utf8_is_text_not_binary() {
        let samples = [
            "Το γράψιμο είναι μια μικρή δοκιμή για την αναζήτηση κειμένου.",
            "Это короткий проверочный текст на русском языке.",
            "هَذِهِ فِقْرَةٌ قَصِيرَةٌ مَكْتُوبَةٌ بِلُغَةِ الْعَرَبِيَّةِ، وَهِيَ مَخْصُوصَةٌ لِلِاخْتِبَارِ فَقَطْ.",
        ];
        for sample in samples {
            let decoded = decode(sample.as_bytes())
                .unwrap_or_else(|error| panic!("{sample:?} must decode as text, got {error:?}"));
            assert_eq!(decoded.text, sample);
            assert_eq!(decoded.lossy_replacements, 0);
        }
    }

    // SPEC-0008-R7: NULs and raw control bytes still mark a file binary, with
    // or without invalid UTF-8 beside them.
    #[test]
    fn nul_and_control_bytes_still_mark_binary() {
        assert_eq!(decode(&[0x00; 32]).err(), Some(ExtractError::Binary));
        let mut bytes = vec![b'a'; 64];
        bytes.extend_from_slice(&[0x01, 0x02, 0x03, 0x0B]);
        bytes.extend_from_slice(&[0xFF, 0xFE, 0x80, 0x9F].repeat(8));
        assert_eq!(decode(&bytes).err(), Some(ExtractError::Binary));
    }

    #[test]
    fn utf8_bom_is_stripped() {
        let decoded = decode(&[0xEF, 0xBB, 0xBF, b'h', b'i']).expect("text");
        assert_eq!(decoded.text, "hi");
    }

    #[test]
    fn utf16_bom_is_decoded() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "hi".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded = decode(&bytes).expect("text");
        assert_eq!(decoded.text, "hi");
    }

    // SPEC-0008-R27: the PDF probe reads a bounded prefix and tail, never the
    // whole file.
    #[test]
    fn pdf_probe_reads_only_a_bounded_prefix_and_tail() {
        let directory = std::env::temp_dir().join(format!("seeky-probe-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        let path = directory.join("large.pdf");
        let mut file = std::fs::File::create(&path).expect("create");
        file.set_len(16 * 1024 * 1024).expect("sparse length");
        use std::io::{Seek, SeekFrom, Write};
        file.seek(SeekFrom::Start(0)).expect("start");
        file.write_all(b"%PDF-1.7\n").expect("header");
        file.seek(SeekFrom::End(-32)).expect("tail");
        file.write_all(b"trailer << /Encrypt >> %%EOF\n")
            .expect("tail marker");
        drop(file);

        let cancel = CancelToken::new();
        let header = read_prefix(&path, 8, &cancel).expect("prefix");
        assert_eq!(header, b"%PDF-1.7");
        let tail = read_tail(&path, 64, &cancel).expect("tail");
        assert!(tail.windows(b"/Encrypt".len()).any(|w| w == b"/Encrypt"));
        assert_eq!(tail.len(), 64);

        let _ = std::fs::remove_dir_all(&directory);
    }
}
