//! The extraction seam's hardening: the per-file wall-clock deadline, the
//! per-extraction memory cap, panic isolation, and the typed error mapping the
//! pipeline records (SPEC-0008-R10, R11, §5.8, §5.9).
//!
//! Extraction is in-process by decision (SPEC-0008 §7 Q2, D-0017), behind the
//! transport-agnostic [`ExtractionService`] seam (R11). Nothing here names a
//! transport: [`GuardedExtraction`] wraps any service, which is what lets the
//! hardening apply to the in-process extractor today and to a same-binary worker
//! later without a caller change.
//!
//! # Where each limit is enforced
//!
//! - **Deadline.** The request runs on a supervised thread and the caller stops
//!   waiting at `ExtractLimits::deadline`; the injected [`Clock`] decides whether
//!   the budget was spent, so a fake clock makes the outcome deterministic. The
//!   thread cannot be killed — no in-process parser can — so a runaway parse
//!   keeps burning its own CPU until it returns. That residual cost is the
//!   evidence SPEC-0008 §7 Q2 asks for and the WP-3.5 report records.
//! - **Memory.** The gauge reports the process's resident bytes; the guard
//!   attributes the growth across one extraction to that extraction and returns
//!   `MemoryLimit` when it crosses `ExtractLimits::max_memory_bytes`. A boolean
//!   `retained` floor is checked on every platform: the accepted document's own
//!   bytes may never exceed the cap, so a parser that returns a giant document is
//!   stopped even where no resident gauge exists.
//! - **Panic.** `catch_unwind` on the supervised thread maps any panic to
//!   `PanicContained`. This is effective while the profile unwinds: the release
//!   profile sets `panic = "abort"` (SPEC-0001-R8), where a panic aborts the
//!   process instead, and that is the second half of the Q2 evidence.
//!
//! # The extraction the pipeline runs
//!
//! The pipeline always runs the structured in-process extractor
//! ([`seeky_extract::InProcessExtraction`], with PDFium when the installer
//! resolves one) behind this seam, whatever `SEEKY_CHUNK_PROFILE` says: that
//! variable selects the benchmark chunking plan only (SPEC-0008-R2, R6, R8).
//! The as-built single-text facade was retired with WP-3.4's engine wiring.

use crate::indexing::{Clock, MemoryGauge};
use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService, FileClass, JobErrorKind, ParseStage,
};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;

/// The largest accepted document, in bytes, before the memory cap refuses it.
///
/// A document's retained text and per-block metadata are the extraction's own
/// bytes; the resident gauge measures the rest where the platform exposes one.
fn retained_bytes(document: &ExtractedDocument) -> u64 {
    let text = u64::try_from(document.text.len()).unwrap_or(u64::MAX);
    let blocks = u64::try_from(document.blocks.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(64);
    text.saturating_add(blocks)
}

/// A hardened extraction service (SPEC-0008-R10, R11).
pub struct GuardedExtraction {
    inner: Arc<dyn ExtractionService>,
    clock: Arc<dyn Clock>,
    gauge: Arc<dyn MemoryGauge>,
}

impl GuardedExtraction {
    /// Wrap one transport with the deadline, the memory cap, and panic
    /// isolation.
    #[must_use]
    pub fn new(
        inner: Arc<dyn ExtractionService>,
        clock: Arc<dyn Clock>,
        gauge: Arc<dyn MemoryGauge>,
    ) -> Self {
        Self {
            inner,
            clock,
            gauge,
        }
    }

    /// Run one extraction under the limits.
    fn guarded(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        // §5.8: cancellation is checked with the deadline and is never a failure.
        if cancel.is_cancelled() {
            return Err(ExtractError::Cancelled);
        }
        let budget_ms = i64::try_from(limits.deadline.as_millis()).unwrap_or(i64::MAX);
        if budget_ms <= 0 {
            return Err(ExtractError::Timeout {
                stage: ParseStage::Open,
            });
        }
        let started_ms = self.clock.now_ms();
        let baseline_bytes = self.gauge.used_bytes();

        // The request is owned so the parser can run on a supervised thread: a
        // caller that stops waiting at the deadline must not hold a borrow of a
        // request the parser is still reading.
        let path = input.path.to_path_buf();
        let format = input.format;
        let class = input.class;
        let limits = *limits;
        let service = Arc::clone(&self.inner);
        let token = cancel.clone();
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("seeky-extract".to_string())
            .spawn(move || {
                let request = ExtractInput {
                    path: &path,
                    format,
                    class,
                };
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    service.extract(&request, &limits, &token)
                }))
                .unwrap_or(Err(ExtractError::PanicContained));
                // The receiver may be gone: the deadline already fired.
                let _ = sender.send(outcome);
            });
        if let Err(error) = spawned {
            return Err(ExtractError::Io { kind: error.kind() });
        }

        let outcome = match receiver.recv_timeout(limits.deadline) {
            Ok(outcome) => outcome,
            // A panic inside the thread drops the sender before sending.
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ExtractError::PanicContained),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(ExtractError::Timeout {
                stage: ParseStage::Parse,
            }),
        };

        // The injected clock is the authority, so a fake clock can prove the
        // deadline without sleeping. A typed failure is never demoted: only a
        // success whose budget the clock says is spent becomes `Timeout`.
        let elapsed_ms = self.clock.now_ms().saturating_sub(started_ms);
        let outcome = match outcome {
            Ok(_) if elapsed_ms >= budget_ms => Err(ExtractError::Timeout {
                stage: ParseStage::Parse,
            }),
            other => other,
        };

        // The cap is per extraction: the growth across the call, not the whole
        // process, is what the limit names.
        let grown = self.gauge.used_bytes().saturating_sub(baseline_bytes);
        if grown > limits.max_memory_bytes {
            return Err(ExtractError::MemoryLimit {
                limit_bytes: limits.max_memory_bytes,
            });
        }
        let document = outcome?;
        if retained_bytes(&document) > limits.max_memory_bytes {
            return Err(ExtractError::MemoryLimit {
                limit_bytes: limits.max_memory_bytes,
            });
        }
        Ok(document)
    }
}

impl ExtractionService for GuardedExtraction {
    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        self.guarded(input, limits, cancel)
    }
}

/// Map a typed extraction failure to the job outcome the pipeline records
/// (SPEC-0008 §4.2, §5.9; SPEC-0007 §4.1).
#[must_use]
pub fn job_error_kind(error: ExtractError) -> JobErrorKind {
    match error {
        ExtractError::Unsupported { .. } => JobErrorKind::Unsupported,
        ExtractError::Malformed { .. } => JobErrorKind::Corrupt,
        ExtractError::Encrypted { .. } => JobErrorKind::Encrypted,
        ExtractError::TooLarge { .. } | ExtractError::TooManyChars { .. } => JobErrorKind::TooLarge,
        ExtractError::Binary => JobErrorKind::Binary,
        ExtractError::Empty => JobErrorKind::Empty,
        ExtractError::ImageOnly | ExtractError::OcrUnavailable => JobErrorKind::ImageOnly,
        ExtractError::Timeout { .. } => JobErrorKind::Timeout,
        ExtractError::MemoryLimit { .. } => JobErrorKind::MemoryLimit,
        ExtractError::PanicContained => JobErrorKind::Panic,
        // Cancellation is not a failure: the job is retried once the pause or
        // shutdown that cancelled it has finished (SPEC-0007-R12).
        ExtractError::Cancelled => JobErrorKind::Busy,
        ExtractError::WorkerExited { .. } => JobErrorKind::Busy,
        ExtractError::Io { .. } => JobErrorKind::Io,
    }
}

/// One flat document from a text blob, for the hardening tests' scripted
/// extractor.
#[cfg(test)]
fn from_text(format: DocumentFormat, text: String, bytes: u64) -> ExtractedDocument {
    let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let span = seeky_core::TextSpan {
        start: 0,
        end: chars,
    };
    let mut document = ExtractedDocument::empty(format);
    document.blocks = vec![seeky_core::Block {
        kind: seeky_core::BlockKind::Paragraph,
        span,
        locator: None,
        language: None,
    }];
    document.stats = seeky_core::ExtractionStats {
        bytes_read: bytes,
        chars,
        blocks: 1,
        ..seeky_core::ExtractionStats::default()
    };
    document.text = text;
    document
}

/// The process's resident bytes where an audited or safe source exists.
///
/// Linux reads `VmRSS` from `/proc/self/status`; Windows reads the working set
/// from `K32GetProcessMemoryInfo` (audited in SPEC-0001 §5.3). Every other
/// platform reports `0` ("unknown"), matching [`crate::indexing::UnknownMemory`].
/// The guard's retained-bytes floor is the platform-independent half of the cap.
#[derive(Debug, Default)]
pub struct ProcessMemory;

impl MemoryGauge for ProcessMemory {
    fn used_bytes(&self) -> u64 {
        #[cfg(target_os = "linux")]
        {
            resident_bytes().unwrap_or(0)
        }
        #[cfg(windows)]
        {
            windows_rss::resident_bytes().unwrap_or(0)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            0
        }
    }
}

/// `/proc/self/status`'s `VmRSS` line, in bytes.
#[cfg(target_os = "linux")]
fn resident_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find(|line| line.starts_with("VmRSS:"))
        .map(|line| line.trim_start_matches("VmRSS:").trim().to_string())?;
    let kilobytes: u64 = line
        .split_once(' ')
        .map(|(value, _unit)| value)
        .unwrap_or(&line)
        .parse()
        .ok()?;
    kilobytes.checked_mul(1024)
}

#[cfg(windows)]
mod windows_rss {
    use std::ffi::c_void;

    /// `PROCESS_MEMORY_COUNTERS` from psapi.h: documented field order and
    /// widths; `cb` must hold the structure's size before the call.
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    // SAFETY: declarations match `HANDLE GetCurrentProcess()` (processthreadsapi.h)
    // and `BOOL K32GetProcessMemoryInfo(HANDLE, PPROCESS_MEMORY_COUNTERS, DWORD)`
    // (psapi.h) in kernel32 under the `system` calling convention. Audited in
    // SPEC-0001 §5.3.
    #[allow(unsafe_code)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    /// Current process working set in bytes, or `None` if the call fails.
    #[allow(unsafe_code)]
    pub(super) fn resident_bytes() -> Option<u64> {
        let size = u32::try_from(std::mem::size_of::<ProcessMemoryCounters>()).ok()?;
        let mut counters = ProcessMemoryCounters {
            cb: size,
            ..ProcessMemoryCounters::default()
        };
        // SAFETY: `GetCurrentProcess` returns an always-valid pseudo-handle
        // that needs no closing. `K32GetProcessMemoryInfo` writes only into
        // the caller-owned `ProcessMemoryCounters` whose byte size is passed
        // in both `cb` and the third argument; `counters` is a live,
        // zero-initialised local and nothing retains the pointer afterwards.
        // Audited in SPEC-0001 §5.3.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, size) };
        (ok != 0)
            .then(|| u64::try_from(counters.working_set_size).ok())
            .flatten()
    }
}

/// The canonical extension of a format, for tests and diagnostics.
#[must_use]
pub fn extension_of(format: DocumentFormat) -> &'static str {
    seeky_core::SUPPORTED_EXTENSIONS
        .iter()
        .find(|entry| entry.format == format)
        .map(|entry| entry.extension)
        .unwrap_or("txt")
}

/// The formats the guard accepts from a path (Appendix A), for callers that
/// route a job before extracting it.
#[must_use]
pub fn class_of(path: &Path) -> Option<(DocumentFormat, FileClass)> {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .and_then(|extension| seeky_core::classify_extension(&extension))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexing::FakeClock;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A gauge a test can move, standing in for the process's resident bytes.
    #[derive(Debug, Default)]
    struct FakeGauge {
        bytes: AtomicU64,
    }

    impl FakeGauge {
        fn set(&self, bytes: u64) {
            self.bytes.store(bytes, Ordering::SeqCst);
        }
    }

    impl MemoryGauge for FakeGauge {
        fn used_bytes(&self) -> u64 {
            self.bytes.load(Ordering::SeqCst)
        }
    }

    /// A scripted extractor: what it "allocates", whether it panics, and how much
    /// wall time it claims to spend.
    struct Scripted {
        clock: Option<Arc<FakeClock>>,
        gauge: Option<Arc<FakeGauge>>,
        advance_ms: i64,
        allocate_bytes: u64,
        text: &'static str,
        panic: bool,
    }

    impl Scripted {
        fn new(text: &'static str) -> Self {
            Self {
                clock: None,
                gauge: None,
                advance_ms: 0,
                allocate_bytes: 0,
                text,
                panic: false,
            }
        }
    }

    impl ExtractionService for Scripted {
        fn extract(
            &self,
            input: &ExtractInput<'_>,
            _limits: &ExtractLimits,
            _cancel: &CancelToken,
        ) -> Result<ExtractedDocument, ExtractError> {
            if let Some(clock) = &self.clock {
                clock.advance(self.advance_ms);
            }
            if let Some(gauge) = &self.gauge {
                gauge.set(gauge.used_bytes().saturating_add(self.allocate_bytes));
            }
            if self.panic {
                panic!("a hostile parser panicked");
            }
            Ok(from_text(input.format, self.text.to_string(), 128))
        }
    }

    struct Scratch {
        directory: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("seeky-guard-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&directory).expect("temp dir");
            Self { directory }
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.directory.join(name);
            std::fs::write(&path, text).expect("write");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn limits(deadline_ms: u64, memory_bytes: u64) -> ExtractLimits {
        ExtractLimits {
            deadline: std::time::Duration::from_millis(deadline_ms),
            max_memory_bytes: memory_bytes,
            ..ExtractLimits::for_format(DocumentFormat::PlainText)
        }
    }

    fn extract(
        service: &dyn ExtractionService,
        path: &Path,
        limits: ExtractLimits,
    ) -> Result<ExtractedDocument, ExtractError> {
        let input = ExtractInput {
            path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        service.extract(&input, &limits, &CancelToken::new())
    }

    // SPEC-0008-R10: a spent deadline is `Timeout`, and the previous version of
    // the document stays where it was.
    #[test]
    fn extractor_deadline_yields_timeout_and_keeps_the_previous_version() {
        let scratch = Scratch::new("deadline");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let clock = Arc::new(FakeClock::new(0));
        let mut scripted = Scripted::new("the renewal contract is signed");
        scripted.clock = Some(clock.clone());
        scripted.advance_ms = 30_000;
        let service = GuardedExtraction::new(
            Arc::new(scripted),
            clock.clone(),
            Arc::new(FakeGauge::default()),
        );

        // The committed version the pipeline holds for this file.
        let previous = from_text(DocumentFormat::PlainText, "first version".to_string(), 13);
        let mut committed = Some(previous.clone());

        let outcome = extract(&service, &path, limits(20_000, u64::MAX));
        assert_eq!(
            outcome.as_ref().expect_err("past the deadline"),
            &ExtractError::Timeout {
                stage: ParseStage::Parse
            }
        );
        // The pipeline replaces a document only on success, so the error leaves
        // the committed version untouched.
        if let Ok(document) = &outcome {
            committed = Some(document.clone());
        }
        assert_eq!(
            committed.map(|document| document.text),
            Some(previous.text),
            "a timed-out extraction overwrote the previous version"
        );

        // §4.2/§5.9: the outcome is a permanent skip, and a reindex is the escape.
        let kind = job_error_kind(ExtractError::Timeout {
            stage: ParseStage::Parse,
        });
        assert_eq!(kind, JobErrorKind::Timeout);
        assert!(!kind.is_transient(), "timeouts must not retry");

        // A deadline that the fake clock has not spent is not a timeout.
        clock.set(0);
        let clock = Arc::new(FakeClock::new(0));
        let mut prompt = Scripted::new("the renewal contract is signed");
        prompt.clock = Some(clock.clone());
        prompt.advance_ms = 19_000;
        let service =
            GuardedExtraction::new(Arc::new(prompt), clock, Arc::new(FakeGauge::default()));
        assert!(extract(&service, &path, limits(20_000, u64::MAX)).is_ok());
    }

    // SPEC-0008-R10: an extraction that crosses the memory cap is `MemoryLimit`.
    #[test]
    fn extractor_memory_cap_stops_extraction() {
        let scratch = Scratch::new("memory");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let gauge = Arc::new(FakeGauge::default());
        let mut hungry = Scripted::new("the renewal contract is signed");
        hungry.gauge = Some(gauge.clone());
        hungry.allocate_bytes = 8 * 1024 * 1024;
        let service =
            GuardedExtraction::new(Arc::new(hungry), Arc::new(FakeClock::new(0)), gauge.clone());

        assert_eq!(
            extract(&service, &path, limits(20_000, 1024 * 1024)).expect_err("past the memory cap"),
            ExtractError::MemoryLimit {
                limit_bytes: 1024 * 1024
            }
        );
        assert_eq!(
            job_error_kind(ExtractError::MemoryLimit {
                limit_bytes: 1024 * 1024
            }),
            JobErrorKind::MemoryLimit
        );

        // The same extraction fits under a cap above what it used.
        gauge.set(0);
        assert!(
            extract(&service, &path, limits(20_000, 16 * 1024 * 1024)).is_ok(),
            "a fitting extraction must succeed"
        );
    }

    // SPEC-0008-R10: the retained document is capped even with no resident gauge.
    #[test]
    fn extractor_retained_bytes_are_capped_without_a_gauge() {
        let scratch = Scratch::new("retained");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let big = "renewal ".repeat(4096);
        let text: &'static str = Box::leak(big.into_boxed_str());
        let service = GuardedExtraction::new(
            Arc::new(Scripted::new(text)),
            Arc::new(FakeClock::new(0)),
            Arc::new(crate::indexing::UnknownMemory),
        );
        assert_eq!(
            extract(&service, &path, limits(20_000, 4096))
                .expect_err("retained bytes over the cap"),
            ExtractError::MemoryLimit { limit_bytes: 4096 }
        );
    }

    // SPEC-0008-R10: a panic inside the transport is `PanicContained`.
    #[test]
    fn extractor_panic_is_contained_and_typed() {
        let scratch = Scratch::new("panic");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let mut hostile = Scripted::new("unused");
        hostile.panic = true;
        let service = GuardedExtraction::new(
            Arc::new(hostile),
            Arc::new(FakeClock::new(0)),
            Arc::new(FakeGauge::default()),
        );
        assert_eq!(
            extract(&service, &path, limits(20_000, u64::MAX)).expect_err("panic"),
            ExtractError::PanicContained
        );
        assert_eq!(
            job_error_kind(ExtractError::PanicContained),
            JobErrorKind::Panic
        );
        // The process is still usable: the next extraction succeeds.
        let service = GuardedExtraction::new(
            Arc::new(Scripted::new("the renewal contract is signed")),
            Arc::new(FakeClock::new(0)),
            Arc::new(FakeGauge::default()),
        );
        assert!(extract(&service, &path, limits(20_000, u64::MAX)).is_ok());
    }

    // SPEC-0008-R10 + §5.9: every typed failure maps to one job kind, and the
    // permanent ones stay permanent.
    #[test]
    fn every_extraction_error_maps_to_a_job_kind() {
        let pairs = [
            (
                ExtractError::Unsupported {
                    format: DocumentFormat::Pdf,
                },
                JobErrorKind::Unsupported,
            ),
            (
                ExtractError::Malformed {
                    format: DocumentFormat::Docx,
                    stage: ParseStage::Parse,
                },
                JobErrorKind::Corrupt,
            ),
            (
                ExtractError::Encrypted {
                    format: DocumentFormat::Pdf,
                },
                JobErrorKind::Encrypted,
            ),
            (
                ExtractError::TooLarge { limit_bytes: 1 },
                JobErrorKind::TooLarge,
            ),
            (
                ExtractError::TooManyChars {
                    limit_chars: 1,
                    observed_chars: 2,
                },
                JobErrorKind::TooLarge,
            ),
            (ExtractError::Binary, JobErrorKind::Binary),
            (ExtractError::Empty, JobErrorKind::Empty),
            (ExtractError::ImageOnly, JobErrorKind::ImageOnly),
            (
                ExtractError::Timeout {
                    stage: ParseStage::Parse,
                },
                JobErrorKind::Timeout,
            ),
            (
                ExtractError::MemoryLimit { limit_bytes: 1 },
                JobErrorKind::MemoryLimit,
            ),
            (ExtractError::PanicContained, JobErrorKind::Panic),
            (
                ExtractError::Io {
                    kind: std::io::ErrorKind::PermissionDenied,
                },
                JobErrorKind::Io,
            ),
        ];
        for (error, expected) in pairs {
            assert_eq!(job_error_kind(error), expected, "{error:?}");
        }
        // Timeout and MemoryLimit are permanent (§4.2, §7 Q14); I/O is not.
        assert!(!JobErrorKind::Timeout.is_transient());
        assert!(!JobErrorKind::MemoryLimit.is_transient());
        assert!(!JobErrorKind::Panic.is_transient());
        assert!(JobErrorKind::Io.is_transient());
        assert!(job_error_kind(ExtractError::Cancelled).is_transient());
    }

    // SPEC-0008-R10 + SPEC-0007-R12: cancellation is typed and is not a failure.
    #[test]
    fn cancellation_is_typed_and_not_a_failure() {
        let scratch = Scratch::new("cancel");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let service = GuardedExtraction::new(
            Arc::new(Scripted::new("the renewal contract is signed")),
            Arc::new(FakeClock::new(0)),
            Arc::new(FakeGauge::default()),
        );
        let input = ExtractInput {
            path: &path,
            format: DocumentFormat::PlainText,
            class: FileClass::Document,
        };
        let cancel = CancelToken::new();
        cancel.cancel();
        assert_eq!(
            service
                .extract(&input, &limits(20_000, u64::MAX), &cancel)
                .expect_err("cancelled"),
            ExtractError::Cancelled
        );
    }

    // SPEC-0008-R10 + R7: the seam refuses an oversized file before the parser
    // opens it, and a cancelled job never reaches the parser.
    #[test]
    fn in_process_extraction_is_capped_and_typed() {
        let scratch = Scratch::new("facade");
        let path = scratch.write("renewal.txt", "the renewal contract is unsigned\n");
        let service = seeky_extract::InProcessExtraction::new();
        let tight = ExtractLimits {
            max_input_bytes: 4,
            ..ExtractLimits::for_format(DocumentFormat::PlainText)
        };
        assert_eq!(
            extract(&service, &path, tight).expect_err("too large"),
            ExtractError::TooLarge { limit_bytes: 4 }
        );
        assert!(extract(&service, &path, limits(20_000, u64::MAX)).is_ok());
        // Appendix A routing is the core table's, not a second list.
        assert_eq!(extension_of(DocumentFormat::PlainText), "txt");
        assert_eq!(
            class_of(Path::new("a.PDF")),
            Some((DocumentFormat::Pdf, FileClass::Document))
        );
    }

    // SPEC-0017-R10 / SPEC-0007-R31: ProcessMemory reports a non-zero resident
    // set size on supported platforms (Windows and Linux) so `index.summary`
    // does not log `rss_mb=0`.
    #[test]
    fn process_memory_reads_nonzero_on_supported_platforms() {
        if cfg!(any(windows, target_os = "linux")) {
            assert!(
                ProcessMemory.used_bytes() > 0,
                "resident bytes should be positive on Windows/Linux"
            );
        }
    }
}
