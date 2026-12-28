//! Resumable, retried, checksum-verified file download (SPEC-0013-R8, R9).
//!
//! One file is fetched into `tmp/<class>/<asset-id>/<role>.part`. Position is
//! recovered from the partial file itself, so a crash and a cancellation resume
//! the same way:
//!
//! * a recorded offset becomes an inclusive `Range` request, and the response's
//!   `Content-Range` is checked against what was asked for;
//! * a `200` means the source ignored the range, so the partial file is
//!   discarded and the body is written from zero — the restart is detected from
//!   the response, never assumed;
//! * a body that ends early keeps the partial file for the next attempt, and a
//!   body that would exceed the declared size is refused and deleted, so no
//!   file in this cache is ever larger than the manifest says;
//! * at most `provisioning.retry_limit` attempts per file (default three), with
//!   bounded exponential backoff and jitter;
//! * the SHA-256 is checked before the file is usable, and a mismatch deletes it
//!   and spends one of the same attempts.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use seeky_core::{AssetEntry, AssetFile, AssetId, CancelToken};

use crate::ProvisionError;
use crate::cache::{AssetPaths, hash_file, remove_file_quietly};
use crate::events::{ProvisionEvent, ProvisionEventSink};
use crate::transport::{GetRequest, HttpTransport, Jitter, RetryPolicy, Sleeper};

/// How many `206` responses one attempt may chain before it gives up.
///
/// A source may legitimately answer a range with a shorter one; an unbounded
/// loop would let a hostile source stall a worker forever.
const MAX_RANGE_ROUNDS: u32 = 16;

/// One asset's transfer, spanning all of its missing files.
pub(crate) struct AssetDownload<'a> {
    asset: &'a AssetEntry,
    sink: &'a dyn ProvisionEventSink,
    total: u64,
    completed: u64,
}

impl<'a> AssetDownload<'a> {
    pub(crate) fn new(asset: &'a AssetEntry, total: u64, sink: &'a dyn ProvisionEventSink) -> Self {
        sink.send(ProvisionEvent::AssetDownloadStarted {
            id: asset.id.clone(),
            bytes: total,
        });
        Self {
            asset,
            sink,
            total,
            completed: 0,
        }
    }

    pub(crate) fn fetch(
        &mut self,
        context: &DownloadContext<'_>,
        file: &AssetFile,
    ) -> Result<(), ProvisionError> {
        let progress = FileProgress {
            transfer: self,
            last: Mutex::new(None),
        };
        context.fetch(self.asset, file, &progress)?;
        self.completed += file.bytes;
        self.report(&self.asset.id, self.completed);
        Ok(())
    }

    fn report(&self, id: &AssetId, received: u64) {
        self.sink.send(ProvisionEvent::AssetDownloadProgress {
            id: id.clone(),
            received,
            total: self.total,
        });
    }
}

struct FileProgress<'a> {
    transfer: &'a AssetDownload<'a>,
    last: Mutex<Option<(u64, Instant)>>,
}

impl ProvisionEventSink for FileProgress<'_> {
    fn send(&self, event: ProvisionEvent) {
        let ProvisionEvent::AssetDownloadProgress {
            id,
            received,
            total,
        } = event
        else {
            return;
        };
        // Hold the last reported offset during a retry. Publish the end of the
        // file only once verification succeeds in AssetDownload::fetch.
        if received == 0 || received >= total {
            return;
        }
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if last.is_some_and(|(previous, at)| {
            received <= previous || now.duration_since(at) < Duration::from_millis(100)
        }) {
            return;
        }
        *last = Some((received, now));
        self.transfer
            .report(&id, self.transfer.completed + received);
    }
}

/// The reporting result of one verified fetch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct FetchReport {
    /// How many attempts the file took.
    pub attempts: u32,
    /// How many bytes were already present when the first attempt started.
    pub resumed_from: u64,
}

/// The seam between the provisioner and one download (SPEC-0013 §4.3).
pub(crate) struct DownloadContext<'a> {
    pub transport: &'a dyn HttpTransport,
    pub sleeper: &'a dyn Sleeper,
    pub jitter: &'a dyn Jitter,
    pub retry: RetryPolicy,
    /// The compile-time sources (SPEC-0013 §4.8); a file is fetched as
    /// `<source>/<sha256>`.
    pub sources: &'a [String],
    pub paths: &'a AssetPaths,
    /// Called once the whole body is on disk and before the hash check; the
    /// fault-injection tests use it to simulate a crash between download and
    /// verification (SPEC-0013 §6.1).
    pub after_body: Option<&'a dyn Fn()>,
    /// The list of replaced packs, which is no source of a download.
    pub replaced: &'a [AssetEntry],
    /// Ends the download before a request and in the waits between tries
    /// (R50). The transport of such a download ends the reads.
    pub cancel: Option<&'a CancelToken>,
}

impl DownloadContext<'_> {
    /// Fetch, verify, and leave one file in `tmp/` for the caller to install.
    ///
    /// # Errors
    ///
    /// `ChecksumMismatch` when the bytes never match the manifest within the
    /// attempt budget, `Offline`/`ManifestUnavailable` when the source cannot
    /// deliver them, and `Io` for a local write failure.
    pub(crate) fn fetch(
        &self,
        asset: &AssetEntry,
        file: &AssetFile,
        sink: &dyn ProvisionEventSink,
    ) -> Result<FetchReport, ProvisionError> {
        // SPEC-0013-R48: nothing is ever downloaded from the list of replaced
        // packs. Every request passes here, so no caller has to take care.
        if self.replaced.iter().any(|old| old.id == asset.id) {
            return Err(ProvisionError::ManifestUnavailable {
                asset: Some(asset.id.clone()),
                status: None,
            });
        }
        let temporary = self.paths.tmp_file(asset, file.role);
        if let Some(parent) = temporary.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| ProvisionError::io("creating a scratch directory", &error))?;
        }

        let attempts = self.retry.attempts.max(1);
        let mut last_error: Option<ProvisionError> = None;
        let mut resumed_from = 0_u64;

        for attempt in 1..=attempts {
            if attempt > 1 {
                self.pause(self.retry.delay_ms(attempt - 1, self.jitter));
            }
            self.still_wanted()?;
            let url = source_url(self.sources, attempt, file);
            match self.attempt(&url, asset, file, &temporary, sink) {
                Ok(resumed) => {
                    resumed_from = resumed_from.max(resumed);
                    match verify_file(&temporary, asset, file) {
                        Ok(()) => {
                            return Ok(FetchReport {
                                attempts: attempt,
                                resumed_from,
                            });
                        }
                        Err(error) => {
                            // R9: a mismatch discards the bytes and spends an
                            // attempt from the same budget as R8.
                            remove_file_quietly(&temporary);
                            last_error = Some(error);
                        }
                    }
                }
                Err(error) => {
                    // What the token cut off is no fault of the source.
                    self.still_wanted()?;
                    if !error.is_retryable() {
                        return Err(error);
                    }
                    last_error = Some(error);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| ProvisionError::offline(Some(asset.id.clone()))))
    }

    fn still_wanted(&self) -> Result<(), ProvisionError> {
        match self.cancel {
            Some(cancel) if cancel.is_cancelled() => Err(ProvisionError::Cancelled),
            _ => Ok(()),
        }
    }

    /// Wait between two tries, in short pieces when a token can end the wait.
    fn pause(&self, milliseconds: u64) {
        let mut left = Duration::from_millis(milliseconds);
        while !left.is_zero() && self.still_wanted().is_ok() {
            let piece = match self.cancel {
                Some(_) => left.min(Duration::from_millis(100)),
                None => left,
            };
            self.sleeper.sleep(piece);
            left -= piece;
        }
    }

    /// One attempt: resume from the partial file and fill it to the declared
    /// size. Returns the offset the attempt resumed from.
    fn attempt(
        &self,
        url: &str,
        asset: &AssetEntry,
        file: &AssetFile,
        temporary: &Path,
        sink: &dyn ProvisionEventSink,
    ) -> Result<u64, ProvisionError> {
        let mut offset = fs::metadata(temporary).map(|meta| meta.len()).unwrap_or(0);
        if offset > file.bytes {
            // A partial file larger than the manifest allows can only be stale.
            remove_file_quietly(temporary);
            offset = 0;
        }
        let resumed_from = offset;
        if offset == file.bytes {
            return Ok(resumed_from);
        }

        sink.send(ProvisionEvent::AssetDownloadProgress {
            id: asset.id.clone(),
            received: offset,
            total: file.bytes,
        });

        let mut rounds = 0_u32;
        while offset < file.bytes {
            rounds += 1;
            if rounds > MAX_RANGE_ROUNDS {
                return Err(ProvisionError::offline(Some(asset.id.clone())));
            }
            self.still_wanted()?;
            let request = if offset == 0 {
                GetRequest::whole()
            } else {
                GetRequest::from_offset(offset, file.bytes)
            };
            let response = self
                .transport
                .get(url, request)
                .map_err(|error| RetryPolicy::transport_error(error, Some(asset.id.clone())))?;

            match response.status {
                206 => {
                    let Some((first, last)) = response.content_range else {
                        // A partial response without a range cannot be trusted.
                        remove_file_quietly(temporary);
                        return Err(ProvisionError::offline(Some(asset.id.clone())));
                    };
                    if first != offset || last < first || last >= file.bytes {
                        // The source answered a different range than requested:
                        // the partial file would be spliced from the wrong
                        // offset, so discard it and start over.
                        remove_file_quietly(temporary);
                        return Err(ProvisionError::offline(Some(asset.id.clone())));
                    }
                    let mut output = OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(temporary)
                        .map_err(|error| ProvisionError::io("opening a scratch file", &error))?;
                    let outcome = copy_capped(
                        response.body,
                        &mut output,
                        last - first + 1,
                        offset,
                        asset,
                        file,
                        sink,
                    )?;
                    if outcome.overrun {
                        remove_file_quietly(temporary);
                        return Err(mismatch(asset, file));
                    }
                    if outcome.written == 0 {
                        return Err(ProvisionError::offline(Some(asset.id.clone())));
                    }
                }
                200 => {
                    // The source ignored the range: restart from zero.
                    remove_file_quietly(temporary);
                    let mut output = File::create(temporary)
                        .map_err(|error| ProvisionError::io("creating a scratch file", &error))?;
                    let outcome =
                        copy_capped(response.body, &mut output, file.bytes, 0, asset, file, sink)?;
                    if outcome.overrun {
                        remove_file_quietly(temporary);
                        return Err(mismatch(asset, file));
                    }
                    if outcome.written < file.bytes {
                        // A whole-body answer that ends early is a truncated
                        // response; keep the partial file and retry.
                        return Err(ProvisionError::offline(Some(asset.id.clone())));
                    }
                }
                416 => {
                    // The partial file is not acceptable to the source.
                    remove_file_quietly(temporary);
                    return Err(ProvisionError::offline(Some(asset.id.clone())));
                }
                304 => {
                    return Err(ProvisionError::ManifestUnavailable {
                        asset: Some(asset.id.clone()),
                        status: Some(304),
                    });
                }
                status => {
                    return Err(ProvisionError::ManifestUnavailable {
                        asset: Some(asset.id.clone()),
                        status: Some(status),
                    });
                }
            }

            offset = fs::metadata(temporary).map(|meta| meta.len()).unwrap_or(0);
        }

        if let Some(after_body) = self.after_body {
            after_body();
        }
        Ok(resumed_from)
    }
}

/// The absolute URL of one file: `<source>/<sha256>` (SPEC-0013-R15, ADR-0042).
///
/// The only document-derived part is the digest the trusted manifest pins; the
/// source comes from configuration and never from a document.
#[must_use]
pub(crate) fn asset_url(source: &str, sha256: &[u8; 32]) -> String {
    let source = source.trim_end_matches('/');
    format!("{source}/{}", seeky_core::sha256_hex(sha256))
}

/// The source a given attempt uses, cycling through the mirrors so a failing
/// primary does not exhaust the whole retry budget (SPEC-0013 §4.8).
fn source_url(sources: &[String], attempt: u32, file: &AssetFile) -> String {
    let source = sources
        .get(usize::try_from(attempt.saturating_sub(1)).unwrap_or(0) % sources.len().max(1))
        .map_or("", String::as_str);
    asset_url(source, &file.sha256)
}

/// The result of one body copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CopyOutcome {
    written: u64,
    overrun: bool,
}

/// Copy at most `limit` bytes, reporting a longer body rather than writing it.
fn copy_capped(
    mut reader: Box<dyn Read + Send>,
    writer: &mut dyn Write,
    limit: u64,
    start: u64,
    asset: &AssetEntry,
    file: &AssetFile,
    sink: &dyn ProvisionEventSink,
) -> Result<CopyOutcome, ProvisionError> {
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut written = 0_u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| ProvisionError::offline(Some(asset.id.clone())))?;
        if read == 0 {
            return Ok(CopyOutcome {
                written,
                overrun: false,
            });
        }
        let remaining = limit.saturating_sub(written);
        if remaining == 0 {
            // The source sent more than the manifest declares; the caller
            // refuses the file so a cache file is never larger than declared
            // (SPEC-0013-R8).
            return Ok(CopyOutcome {
                written,
                overrun: true,
            });
        }
        let take = u64::try_from(read).unwrap_or(0).min(remaining) as usize;
        writer
            .write_all(&buffer[..take])
            .map_err(|error| ProvisionError::io("writing an asset file", &error))?;
        written += take as u64;
        sink.send(ProvisionEvent::AssetDownloadProgress {
            id: asset.id.clone(),
            received: (start + written).min(file.bytes),
            total: file.bytes,
        });
        if take < read {
            return Ok(CopyOutcome {
                written,
                overrun: true,
            });
        }
    }
}

/// The typed failure for bytes that cannot match the manifest.
fn mismatch(asset: &AssetEntry, file: &AssetFile) -> ProvisionError {
    ProvisionError::ChecksumMismatch {
        asset: asset.id.clone(),
        role: file.role,
    }
}

/// Verify size and SHA-256, then flush the file before it can be renamed.
fn verify_file(path: &Path, asset: &AssetEntry, file: &AssetFile) -> Result<(), ProvisionError> {
    let metadata =
        fs::metadata(path).map_err(|error| ProvisionError::io("checking an asset file", &error))?;
    if metadata.len() != file.bytes {
        return Err(ProvisionError::ChecksumMismatch {
            asset: asset.id.clone(),
            role: file.role,
        });
    }
    let digest = hash_file(path)?;
    if digest != file.sha256 {
        return Err(ProvisionError::ChecksumMismatch {
            asset: asset.id.clone(),
            role: file.role,
        });
    }
    // Flush before the file can be renamed. Windows needs write access for
    // `FlushFileBuffers`, so the handle is opened writable rather than read-only.
    let handle = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|error| ProvisionError::io("flushing an asset file", &error))?;
    handle
        .sync_all()
        .map_err(|error| ProvisionError::io("flushing an asset file", &error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{AssetPaths, file_matches};
    use crate::events::RecordingSink;
    use crate::fake::{FixedJitter, RecordingSleeper, ScriptedTransport, TransportScript};
    use crate::fixture::content_asset;
    use crate::transport::TransportError;
    use seeky_core::{AssetClass, FileRole};

    const BASE: &str = "https://assets.example.invalid/stable";
    static SOURCES: std::sync::LazyLock<Vec<String>> =
        std::sync::LazyLock::new(|| vec![BASE.to_owned()]);

    fn context<'a>(
        transport: &'a ScriptedTransport,
        sleeper: &'a RecordingSleeper,
        jitter: &'a FixedJitter,
        paths: &'a AssetPaths,
        retry: RetryPolicy,
    ) -> DownloadContext<'a> {
        DownloadContext {
            transport,
            sleeper,
            jitter,
            retry,
            sources: SOURCES.as_slice(),
            paths,
            after_body: None,
            replaced: &[],
            cancel: None,
        }
    }

    fn payload() -> (AssetEntry, AssetFile, Vec<u8>) {
        let content = (0..2_000_u32)
            .map(|value| (value % 251) as u8)
            .collect::<Vec<_>>();
        let (asset, _contents) = content_asset(
            "embed/example/2026.12",
            AssetClass::EmbeddingModel,
            "models/embedding/example/2026.12",
            &[
                (FileRole::ModelJson, "model.json", b"{}".as_slice()),
                (FileRole::Onnx, "text_int8.onnx", content.as_slice()),
            ],
        );
        let file = asset
            .files
            .iter()
            .find(|file| file.role == FileRole::Onnx)
            .expect("onnx file")
            .clone();
        (asset, file, content)
    }

    fn transport_with(_asset: &AssetEntry, file: &AssetFile, content: &[u8]) -> ScriptedTransport {
        let transport = ScriptedTransport::new();
        transport.insert(asset_url(BASE, &file.sha256), content);
        transport
    }

    // SPEC-0013-R8: a truncated body is resumed from the recorded offset.
    #[test]
    fn interrupted_download_resumes_from_offset() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        transport.truncate_next(700);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let report = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect("the second attempt resumes");

        assert_eq!(report.attempts, 2);
        assert_eq!(report.resumed_from, 700);

        let requests = transport.requests();
        assert_eq!(requests.len(), 2);
        assert!(
            requests[0].range.is_none(),
            "the first attempt is whole-body"
        );
        assert_eq!(requests[1].range, Some((700, file.bytes - 1)));
        // Both requests carry the pinned digest and nothing else.
        assert!(
            requests[1]
                .url
                .ends_with(&seeky_core::sha256_hex(&file.sha256))
        );
        assert!(requests[1].if_none_match.is_none());

        let temporary = paths.tmp_file(&asset, file.role);
        assert!(file_matches(&temporary, file.bytes, &file.sha256));
        assert_eq!(
            sleeper.delays().len(),
            1,
            "one backoff between the two attempts"
        );
    }

    // SPEC-0013-R8: a source that ignores the range restarts cleanly.
    #[test]
    fn server_ignoring_range_restarts_cleanly() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        transport.truncate_next(300);
        transport.ignore_range_once();
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let report = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect("the restart lands on the whole file");

        assert_eq!(report.attempts, 2);
        let requests = transport.requests();
        assert_eq!(requests[1].range, Some((300, file.bytes - 1)));
        let temporary = paths.tmp_file(&asset, file.role);
        assert!(file_matches(&temporary, file.bytes, &file.sha256));
    }

    // SPEC-0013-R8: a longer body is refused before it can exceed the size.
    #[test]
    fn download_never_exceeds_declared_size() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let mut oversized = content.clone();
        oversized.extend_from_slice(b"extra bytes past the declared size");
        let transport = ScriptedTransport::new();
        transport.insert(asset_url(BASE, &file.sha256), &oversized);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("an oversized body is refused");
        assert!(matches!(
            error,
            ProvisionError::ChecksumMismatch {
                role: FileRole::Onnx,
                ..
            }
        ));
        let temporary = paths.tmp_file(&asset, file.role);
        assert!(
            fs::metadata(&temporary).map(|meta| meta.len()).unwrap_or(0) <= file.bytes,
            "no scratch file is larger than the manifest declares"
        );
        // The attempts stopped at the first refusal: an oversized body is not
        // transient.
        assert_eq!(transport.requests().len(), 1);
    }

    // SPEC-0013-R8: retries stop at the configured attempt limit.
    #[test]
    fn retry_stops_at_the_configured_attempt_limit() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        transport.fail_next(TransportScript::Status(500), 10);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("a persistent server error fails");
        assert!(matches!(
            error,
            ProvisionError::ManifestUnavailable {
                status: Some(500),
                ..
            }
        ));
        assert_eq!(transport.requests().len(), 3, "three attempts, then stop");
        assert_eq!(sleeper.delays().len(), 2, "two backoffs");
        for delay in sleeper.delays() {
            assert!(delay <= 30_000);
        }

        // A smaller budget stops earlier.
        transport.reset_requests();
        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::new(1, 250, 30_000),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("one attempt means no retry");
        assert!(matches!(error, ProvisionError::ManifestUnavailable { .. }));
        assert_eq!(transport.requests().len(), 1);
    }

    // SPEC-0013-R8/R9: a wrong hash spends the same attempt budget.
    #[test]
    fn checksum_mismatch_retries_then_fails_at_the_attempt_limit() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, _content) = payload();
        let transport = ScriptedTransport::new();
        // The right length, the wrong bytes: only the hash can reject it.
        transport.insert(
            asset_url(BASE, &file.sha256),
            &vec![0x5a_u8; file.bytes as usize],
        );
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("wrong bytes never verify");
        assert!(matches!(
            error,
            ProvisionError::ChecksumMismatch {
                role: FileRole::Onnx,
                ..
            }
        ));
        assert_eq!(transport.requests().len(), 3);
        assert!(
            !paths.tmp_file(&asset, file.role).exists(),
            "a mismatching scratch file is deleted"
        );
        assert!(!sink.named("asset_download_progress").is_empty());
    }

    // SPEC-0013-R9/R16: the mismatch names the role, never a path.
    #[test]
    fn checksum_error_names_role_not_path() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, _content) = payload();
        let transport = ScriptedTransport::new();
        transport.insert(
            asset_url(BASE, &file.sha256),
            &vec![0_u8; file.bytes as usize],
        );
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();
        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::new(1, 0, 0),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("zeros do not match the digest");
        let text = error.to_string();
        assert!(text.contains("onnx"), "{text}");
        assert!(!text.contains(&directory.path().to_string_lossy().to_string()));
        assert!(!text.contains("models/embedding"));
        assert!(!text.contains(".part"));
    }

    // SPEC-0013-R9: a verified file is what gets installed.
    #[test]
    fn verified_file_is_installed() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();
        context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect("the payload verifies");

        let temporary = paths.tmp_file(&asset, file.role);
        let destination = paths
            .asset_dir(asset.class, &asset.id, &asset.version)
            .join("text_int8.onnx");
        crate::cache::install_file(&temporary, &destination).expect("install");
        assert!(!temporary.exists());
        assert!(file_matches(&destination, file.bytes, &file.sha256));
    }

    // SPEC-0013-R15: a forbidden response is not retried.
    #[test]
    fn forbidden_response_is_not_retried() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, _content) = payload();
        let transport = ScriptedTransport::new();
        transport.fail_next(TransportScript::Status(403), 10);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &())
        .expect_err("403 is terminal");
        assert!(matches!(
            error,
            ProvisionError::ManifestUnavailable {
                status: Some(403),
                ..
            }
        ));
        assert_eq!(transport.requests().len(), 1);
    }

    // SPEC-0013-R8/R9: a transient transport failure is retried.
    #[test]
    fn timeout_is_retried_and_reported_as_offline() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        transport.fail_next(TransportScript::Error(TransportError::Timeout), 1);
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let sink = RecordingSink::default();

        let report = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &sink)
        .expect("the retry succeeds");
        assert_eq!(report.attempts, 2);
        assert_eq!(transport.requests().len(), 2);

        // With no attempt left, the failure is the typed offline error.
        std::fs::remove_file(paths.tmp_file(&asset, file.role)).expect("clear the partial");
        transport.fail_next(TransportScript::Error(TransportError::Offline), 3);
        let error = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::new(1, 0, 0),
        )
        .fetch(&asset, &file, &sink)
        .expect_err("offline is typed");
        assert!(matches!(error, ProvisionError::Offline { .. }));
    }

    // SPEC-0013-R8: a wrong Content-Range is not spliced into the file.
    #[test]
    fn wrong_content_range_restarts_from_zero() {
        let directory = tempfile::tempdir().expect("temp dir");
        let paths = AssetPaths::new(directory.path());
        paths.ensure_layout().expect("layout");
        let (asset, file, content) = payload();
        let transport = transport_with(&asset, &file, &content);
        transport.truncate_next(500);
        transport.wrong_range_next();
        let sleeper = RecordingSleeper::default();
        let jitter = FixedJitter::new(0);
        let report = context(
            &transport,
            &sleeper,
            &jitter,
            &paths,
            RetryPolicy::default(),
        )
        .fetch(&asset, &file, &())
        .expect("the third attempt re-downloads from zero");
        assert_eq!(report.attempts, 3);
        let requests = transport.requests();
        assert_eq!(requests[1].range, Some((500, file.bytes - 1)));
        assert!(
            requests[2].range.is_none(),
            "the discarded partial restarts whole-body"
        );
        assert!(file_matches(
            &paths.tmp_file(&asset, file.role),
            file.bytes,
            &file.sha256
        ));
    }

    // SPEC-0013-R15: the request URL is exactly the source plus the digest.
    #[test]
    fn request_url_is_source_plus_sha256() {
        let digest = [0xab_u8; 32];
        let hex = "ab".repeat(32);
        assert_eq!(
            asset_url("https://example.invalid/base/", &digest),
            format!("https://example.invalid/base/{hex}")
        );
        assert_eq!(
            asset_url("https://example.invalid/base", &digest),
            format!("https://example.invalid/base/{hex}")
        );
        // No file path, name, or query ever appears in the URL.
        let url = asset_url(BASE, &digest);
        assert!(!url.contains("models/"));
        assert!(!url.contains('?'));
        assert!(!url.contains('@'));
    }
}
