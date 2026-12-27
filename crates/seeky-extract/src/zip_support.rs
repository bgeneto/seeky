//! ZIP container access with a decompression budget (SPEC-0008-R4, R7).
//!
//! DOCX, XLSX, PPTX, ODT, and EPUB are ZIP archives of untrusted XML. A
//! "zip bomb" declares a small archive and expands to gigabytes, so every entry
//! is checked against the per-entry and total caps *before* it is decompressed,
//! and a container that fails is a hard, typed error (never a partial document).

use crate::read::{io_error, readable};
use seeky_core::{DocumentFormat, ExtractError, ExtractLimits, ParseStage};
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

/// Largest uncompressed share of the extraction memory cap one archive may
/// claim; the rest is headroom for the parsed text.
const ARCHIVE_SHARE_OF_MEMORY_CAP: u64 = 4;

/// Open a container, checking its entry table against the limits.
pub(crate) fn open(
    path: &Path,
    format: DocumentFormat,
    limits: &ExtractLimits,
) -> Result<ZipArchive<std::fs::File>, ExtractError> {
    let file = std::fs::File::open(path).map_err(|error| io_error(&error))?;
    let broken = malformed(format, ParseStage::Open);
    let mut archive = readable(ZipArchive::new(file))?.ok_or(broken)?;
    let budget = limits
        .max_memory_bytes
        .saturating_div(ARCHIVE_SHARE_OF_MEMORY_CAP);
    let mut total = 0u64;
    for index in 0..archive.len() {
        let entry = readable(archive.by_index_raw(index))?.ok_or(broken)?;
        let declared = entry.size();
        if declared > limits.max_input_bytes {
            return Err(ExtractError::TooLarge {
                limit_bytes: limits.max_input_bytes,
            });
        }
        total = total.saturating_add(declared);
        if total > budget {
            return Err(ExtractError::TooLarge {
                limit_bytes: budget,
            });
        }
    }
    Ok(archive)
}

/// Read one entry as text, honouring the archive's declared size.
pub(crate) fn read_entry(
    archive: &mut ZipArchive<std::fs::File>,
    name: &str,
    format: DocumentFormat,
    limits: &ExtractLimits,
) -> Result<String, ExtractError> {
    let mut entry = readable(archive.by_name(name))?.ok_or(malformed(format, ParseStage::Open))?;
    let declared = entry.size();
    if declared > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    let capacity = usize::try_from(declared).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    let mut entry = entry
        .by_ref()
        .take(limits.max_input_bytes.saturating_add(1));
    readable(entry.read_to_end(&mut bytes))?.ok_or(malformed(format, ParseStage::Parse))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limits.max_input_bytes {
        return Err(ExtractError::TooLarge {
            limit_bytes: limits.max_input_bytes,
        });
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Read one entry that a document can do without. `None` when it is not there, or is
/// broken.
///
/// # Errors
///
/// The file could not be read, so nobody knows what the entry says.
pub(crate) fn read_optional_entry(
    archive: &mut ZipArchive<std::fs::File>,
    name: &str,
    format: DocumentFormat,
    limits: &ExtractLimits,
) -> Result<Option<String>, ExtractError> {
    match read_entry(archive, name, format, limits) {
        Ok(text) => Ok(Some(text)),
        Err(error @ ExtractError::Io { .. }) => Err(error),
        Err(_) => Ok(None),
    }
}

/// Whether an archive contains an entry with exactly this name.
pub(crate) fn has_entry(archive: &mut ZipArchive<std::fs::File>, name: &str) -> bool {
    archive.by_name(name).is_ok()
}

/// Refuse a password-protected OpenDocument container as `Encrypted`.
///
/// ODF encrypts its parts in place and lists an `encryption-data` element for
/// each one in `META-INF/manifest.xml`; the encrypted `content.xml` is binary,
/// so parsing it anyway reported a protected document as `Malformed`
/// (SPEC-0008 §5.9: an encrypted archive is `Encrypted`). A missing or
/// unreadable manifest is not evidence of encryption.
pub(crate) fn refuse_encrypted_odf(
    archive: &mut ZipArchive<std::fs::File>,
    format: DocumentFormat,
    limits: &ExtractLimits,
) -> Result<(), ExtractError> {
    let manifest = read_optional_entry(archive, "META-INF/manifest.xml", format, limits)?;
    let Some(manifest) = manifest else {
        return Ok(());
    };
    let encrypted = crate::xml::Events::new(&manifest).any(|event| {
        matches!(
            event,
            crate::xml::Event::Start { name, .. }
                if crate::xml::local_name(name) == "encryption-data"
        )
    });
    if encrypted {
        return Err(ExtractError::Encrypted { format });
    }
    Ok(())
}

/// Every entry name, sorted, for spine and slide ordering.
pub(crate) fn entry_names(archive: &ZipArchive<std::fs::File>) -> Vec<String> {
    let mut names: Vec<String> = archive
        .file_names()
        .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
        .filter(|name| !name.ends_with('/'))
        .collect();
    names.sort();
    names
}

pub(crate) const fn malformed(format: DocumentFormat, stage: ParseStage) -> ExtractError {
    ExtractError::Malformed { format, stage }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Write;

    // SPEC-0008-R4: a header that nobody could read is not a header that is not there.
    // Only on Windows does a lock keep another reader of the same file out.
    #[test]
    fn a_part_that_cannot_be_read_is_not_a_missing_part() {
        let path = std::env::temp_dir().join(format!("seeky-zip-{}.docx", std::process::id()));
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).expect("create"));
        writer
            .start_file("word/header1.xml", zip::write::SimpleFileOptions::default())
            .expect("entry");
        writer.write_all(b"<w:hdr/>").expect("write");
        writer.finish().expect("finish");
        let limits = ExtractLimits::for_format(DocumentFormat::Docx);
        let mut archive = open(&path, DocumentFormat::Docx, &limits).expect("open");
        let mut read =
            |name| read_optional_entry(&mut archive, name, DocumentFormat::Docx, &limits);

        let other = std::fs::File::open(&path).expect("open");
        other.lock().expect("lock");
        let held = read("word/header1.xml");
        assert!(matches!(held, Err(ExtractError::Io { .. })), "{held:?}");
        other.unlock().expect("unlock");

        assert_eq!(read("word/header1.xml"), Ok(Some("<w:hdr/>".to_string())));
        assert_eq!(read("word/header2.xml"), Ok(None));
        drop(archive);
        std::fs::remove_file(&path).expect("clean up");
    }
}
