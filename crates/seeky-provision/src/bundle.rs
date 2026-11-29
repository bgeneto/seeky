//! Offline bundle reading and writing (SPEC-0013-R13, §4.7).
//!
//! A bundle is a ZIP archive holding `manifest.json`, `manifest.json.sig`, and
//! every file at its manifest `path`:
//!
//! ```text
//! seeky-assets-<channel>-<YYYY-MM-DD>-<os>-<arch>.zip
//!   manifest.json
//!   manifest.json.sig
//!   <every file at its manifest `path`>
//! ```
//!
//! The reader is deliberately small and strict, because it parses an
//! attacker-reachable file: it walks local headers in order, accepts `store`
//! only (no encryption, no data descriptor, no ZIP64), refuses a name that is
//! absolute or escapes the archive root *before* extracting anything, and caps
//! every entry. The manifest's SHA-256 pins remain the security control: an
//! entry is written only after its digest matches.
//!
//! `zip` is a banned direct dependency outside `seeky-extract`
//! ([`deny.toml`](../../deny.toml) implements SPEC-0001 §4.4), and a bundle needs
//! no compression to be useful, so this reader and the small writer beside it
//! use the archive format directly instead of adding a crate.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::Path;

use crate::cache::safe_join;
use crate::{BundleRejection, ProvisionError};

/// The archive's manifest entry.
pub const MANIFEST_NAME: &str = "manifest.json";
/// The archive's detached-signature entry.
pub const SIGNATURE_NAME: &str = "manifest.json.sig";
/// The largest single entry this reader accepts.
pub const MAX_ENTRY_BYTES: u64 = 1 << 30;
/// The largest number of entries this reader accepts.
pub const MAX_ENTRIES: usize = 4_096;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL: u32 = 0x0605_4b50;
const METHOD_STORE: u16 = 0;
const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;

/// One entry of a bundle: a contained relative name and its exact bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BundleEntry {
    /// POSIX-relative name inside the archive.
    pub name: String,
    /// The entry's bytes.
    pub bytes: Vec<u8>,
}

impl BundleEntry {
    /// Build an entry.
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            bytes: bytes.into(),
        }
    }
}

/// Read every entry of a bundle.
///
/// # Errors
///
/// `BundleRejected` for a file that is not a ZIP, a truncated archive, an
/// unsupported entry, an escaping name, a duplicate name, or an entry over the
/// size cap.
pub fn read_bundle(path: &Path) -> Result<Vec<BundleEntry>, ProvisionError> {
    let file = File::open(path)
        .map_err(|error| ProvisionError::io("opening the offline bundle", &error))?;
    read_bundle_from(file)
}

fn read_bundle_from<R: Read>(reader: R) -> Result<Vec<BundleEntry>, ProvisionError> {
    let mut reader = BufReader::new(reader);
    let mut entries: Vec<BundleEntry> = Vec::new();
    loop {
        let mut signature = [0_u8; 4];
        match reader.read_exact(&mut signature) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(reject(BundleRejection::NotAnArchive)),
        }
        let signature = u32::from_le_bytes(signature);
        if signature == CENTRAL_HEADER || signature == END_OF_CENTRAL {
            break;
        }
        if signature != LOCAL_HEADER {
            return Err(reject(BundleRejection::NotAnArchive));
        }

        let mut header = [0_u8; 26];
        reader
            .read_exact(&mut header)
            .map_err(|_| reject(BundleRejection::Truncated))?;
        let flags = u16::from_le_bytes([header[2], header[3]]);
        let method = u16::from_le_bytes([header[4], header[5]]);
        let compressed = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let uncompressed = u32::from_le_bytes([header[18], header[19], header[20], header[21]]);
        let name_length = u16::from_le_bytes([header[22], header[23]]) as usize;
        let extra_length = u16::from_le_bytes([header[24], header[25]]) as usize;

        if flags & FLAG_ENCRYPTED != 0 || flags & FLAG_DATA_DESCRIPTOR != 0 {
            return Err(reject(BundleRejection::UnsupportedEntry { method }));
        }
        if method != METHOD_STORE {
            return Err(reject(BundleRejection::UnsupportedEntry { method }));
        }
        if compressed != uncompressed {
            return Err(reject(BundleRejection::Malformed));
        }
        let size = u64::from(uncompressed);
        if size > MAX_ENTRY_BYTES {
            return Err(reject(BundleRejection::ArchiveTooLarge));
        }
        if entries.len() >= MAX_ENTRIES {
            return Err(reject(BundleRejection::Malformed));
        }

        let mut name = vec![0_u8; name_length];
        reader
            .read_exact(&mut name)
            .map_err(|_| reject(BundleRejection::Truncated))?;
        let mut extra = vec![0_u8; extra_length];
        reader
            .read_exact(&mut extra)
            .map_err(|_| reject(BundleRejection::Truncated))?;
        let name = String::from_utf8(name).map_err(|_| reject(BundleRejection::Malformed))?;

        let mut bytes = vec![0_u8; uncompressed as usize];
        reader
            .read_exact(&mut bytes)
            .map_err(|_| reject(BundleRejection::Truncated))?;

        // A directory entry carries no bytes and ends with a separator.
        if name.ends_with('/') {
            if !bytes.is_empty() {
                return Err(reject(BundleRejection::Malformed));
            }
            let trimmed = name.trim_end_matches('/');
            if safe_join(Path::new("root"), trimmed).is_none() {
                return Err(reject(BundleRejection::EscapesBundleRoot));
            }
            continue;
        }

        // Containment is checked before anything is extracted (R13).
        if safe_join(Path::new("root"), &name).is_none() {
            return Err(reject(BundleRejection::EscapesBundleRoot));
        }
        if entries.iter().any(|entry| entry.name == name) {
            return Err(reject(BundleRejection::Malformed));
        }
        entries.push(BundleEntry { name, bytes });
    }

    if entries.is_empty() {
        return Err(reject(BundleRejection::NotAnArchive));
    }
    Ok(entries)
}

/// Write a bundle whose entries are stored (`store`), never compressed.
///
/// The result is a plain ZIP with a central directory, so ordinary tools can
/// open it, and this crate's reader accepts it back.
///
/// # Errors
///
/// `Io` when the file cannot be written; `BundleRejected` when an entry name is
/// not contained or an entry is too large.
pub fn write_bundle(path: &Path, entries: &[BundleEntry]) -> Result<(), ProvisionError> {
    if entries.len() > MAX_ENTRIES {
        return Err(reject(BundleRejection::Malformed));
    }
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|error| ProvisionError::io("creating the offline bundle", &error))?;

    let mut central = Vec::with_capacity(entries.len() * 46);
    let mut offset = 0_u32;
    for entry in entries {
        let name_bytes = entry.name.as_bytes();
        if safe_join(Path::new("root"), &entry.name).is_none() {
            return Err(reject(BundleRejection::EscapesBundleRoot));
        }
        if entry.bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err(reject(BundleRejection::ArchiveTooLarge));
        }
        let size = entry.bytes.len() as u32;
        let crc = crc32(&entry.bytes);
        let name_length =
            u16::try_from(name_bytes.len()).map_err(|_| reject(BundleRejection::Malformed))?;

        let mut header = Vec::with_capacity(30 + name_bytes.len());
        header.extend_from_slice(&LOCAL_HEADER.to_le_bytes());
        header.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        header.extend_from_slice(&0_u16.to_le_bytes()); // flags
        header.extend_from_slice(&METHOD_STORE.to_le_bytes());
        header.extend_from_slice(&0_u16.to_le_bytes()); // time
        header.extend_from_slice(&0_u16.to_le_bytes()); // date
        header.extend_from_slice(&crc.to_le_bytes());
        header.extend_from_slice(&size.to_le_bytes());
        header.extend_from_slice(&size.to_le_bytes());
        header.extend_from_slice(&name_length.to_le_bytes());
        header.extend_from_slice(&0_u16.to_le_bytes()); // extra length
        header.extend_from_slice(name_bytes);
        file.write_all(&header)
            .map_err(|error| ProvisionError::io("writing the offline bundle", &error))?;
        file.write_all(&entry.bytes)
            .map_err(|error| ProvisionError::io("writing the offline bundle", &error))?;

        central.extend_from_slice(&CENTRAL_HEADER.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0_u16.to_le_bytes()); // flags
        central.extend_from_slice(&METHOD_STORE.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes()); // time
        central.extend_from_slice(&0_u16.to_le_bytes()); // date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_length.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes()); // extra
        central.extend_from_slice(&0_u16.to_le_bytes()); // comment
        central.extend_from_slice(&0_u16.to_le_bytes()); // disk
        central.extend_from_slice(&0_u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0_u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);

        offset = offset
            .saturating_add(header.len() as u32)
            .saturating_add(size);
    }

    let central_offset = offset;
    file.write_all(&central)
        .map_err(|error| ProvisionError::io("writing the offline bundle", &error))?;
    let count = u16::try_from(entries.len()).map_err(|_| reject(BundleRejection::Malformed))?;
    let mut end = Vec::with_capacity(22);
    end.extend_from_slice(&END_OF_CENTRAL.to_le_bytes());
    end.extend_from_slice(&0_u16.to_le_bytes()); // this disk
    end.extend_from_slice(&0_u16.to_le_bytes()); // central directory disk
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&(central.len() as u32).to_le_bytes());
    end.extend_from_slice(&central_offset.to_le_bytes());
    end.extend_from_slice(&0_u16.to_le_bytes()); // comment length
    file.write_all(&end)
        .map_err(|error| ProvisionError::io("writing the offline bundle", &error))?;
    file.sync_all()
        .map_err(|error| ProvisionError::io("flushing the offline bundle", &error))
}

/// The bundle file name for a channel, date, OS, and architecture (§4.7).
#[must_use]
pub fn bundle_file_name(channel: &str, date: &str, os: &str, arch: &str) -> String {
    format!("seeky-assets-{channel}-{date}-{os}-{arch}.zip")
}

/// CRC-32 (IEEE 802.3), used only so ordinary unzip tools accept the archive.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0_u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Build a bundle rejection error.
fn reject(reason: BundleRejection) -> ProvisionError {
    ProvisionError::BundleRejected { reason }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample_entries() -> Vec<BundleEntry> {
        vec![
            BundleEntry::new(MANIFEST_NAME, br#"{"schema":2}"#.to_vec()),
            BundleEntry::new(SIGNATURE_NAME, b"ab".repeat(64)),
            BundleEntry::new(
                "models/embedding/example/2026.12/model.json",
                b"{}".to_vec(),
            ),
        ]
    }

    // SPEC-0013-R13: this writer's output is a bundle this reader accepts.
    #[test]
    fn bundle_roundtrips_through_the_archive() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("bundle.zip");
        let entries = sample_entries();
        write_bundle(&path, &entries).expect("write");
        let read = read_bundle(&path).expect("read");
        assert_eq!(read, entries);
        assert_eq!(read[0].name, MANIFEST_NAME);
    }

    // SPEC-0013-R13: extraction is refused before anything is written.
    #[test]
    fn bundle_zip_slip_is_rejected() {
        let directory = tempfile::tempdir().expect("temp dir");
        for name in [
            "../escape.txt",
            "models/../../escape.txt",
            "/absolute.txt",
            "C:/absolute.txt",
            "models\\escape.txt",
        ] {
            let path = directory.path().join("evil.zip");
            let error = write_bundle(&path, &[BundleEntry::new(name, b"x".to_vec())])
                .expect_err("the writer refuses to make one");
            assert!(matches!(
                error,
                ProvisionError::BundleRejected {
                    reason: BundleRejection::EscapesBundleRoot
                }
            ));

            // A hand-built archive with the same name is refused by the reader.
            let bytes = raw_store_archive(name, b"x");
            let error = read_bundle_from(Cursor::new(bytes)).expect_err("the reader refuses");
            assert!(
                matches!(
                    error,
                    ProvisionError::BundleRejected {
                        reason: BundleRejection::EscapesBundleRoot
                    }
                ),
                "{name} must be rejected, got {error}"
            );
        }
    }

    // SPEC-0013-R13: a truncated or non-ZIP file is a typed failure, not a panic.
    #[test]
    fn bundle_parser_never_panics() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("bundle.zip");
        write_bundle(&path, &sample_entries()).expect("write");
        let valid = std::fs::read(&path).expect("read bundle");

        let mut inputs: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"PK".to_vec(),
            b"not a zip at all".to_vec(),
            vec![0x50, 0x4b, 0x03, 0x04],
            b"PK\x05\x06".to_vec(),
        ];
        for length in (0..valid.len()).step_by(11) {
            inputs.push(valid[..length].to_vec());
        }
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..512 {
            let mut mutated = valid.clone();
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let index = (state as usize) % mutated.len();
            mutated[index] ^= (state >> 32) as u8;
            inputs.push(mutated);
        }
        for input in inputs {
            let outcome = read_bundle_from(Cursor::new(input));
            assert!(
                outcome.is_ok() || outcome.is_err(),
                "must return, never panic"
            );
        }
    }

    // SPEC-0013-R13: a deflated entry is refused with a typed error.
    #[test]
    fn deflated_entry_is_refused() {
        let bytes = raw_store_archive("model.json", b"{}");
        let mut modified = bytes;
        // Method sits at byte 8 of the local header.
        modified[8] = 8;
        modified[9] = 0;
        let error = read_bundle_from(Cursor::new(modified)).expect_err("deflate is unsupported");
        assert!(matches!(
            error,
            ProvisionError::BundleRejected {
                reason: BundleRejection::UnsupportedEntry { method: 8 }
            }
        ));
    }

    #[test]
    fn bundle_file_names_follow_the_format() {
        assert_eq!(
            bundle_file_name("stable", "2026-12-01", "windows", "x86_64"),
            "seeky-assets-stable-2026-12-01-windows-x86_64.zip"
        );
    }

    #[test]
    fn crc32_matches_the_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    /// A minimal one-entry stored archive, for hostile-input tests.
    fn raw_store_archive(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&LOCAL_HEADER.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&METHOD_STORE.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&crc32(bytes).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        out
    }
}
