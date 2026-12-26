//! The extraction conformance suite (SPEC-0008-R11).
//!
//! One suite, two transports: the real in-process service and a fake worker
//! transport that hands each request to a service on another thread and reports
//! `WorkerExited` once that thread is gone. The seam promises only the
//! `ExtractionService` contract, so both must satisfy the same suite and produce
//! the same observable result for the same input.
//!
//! The fake worker moves `seeky_core` values across a channel; a real
//! same-binary worker would serialize them. That difference is a transport
//! detail, which is exactly what R11 wants the seam to hide. Whether a real
//! worker is adopted stays SPEC-0008 §7 Q2's decision, taken on the WP-3.5 fuzz
//! evidence and a separate ADR.

#![allow(clippy::unwrap_used)]

use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, ExtractionService, FileClass,
};
use seeky_extract::InProcessExtraction;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("seeky-conformance-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp dir");
        Self { directory }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.directory.join(name);
        std::fs::write(&path, bytes).expect("write fixture");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// One request the fake worker's thread runs.
struct Request {
    path: PathBuf,
    format: DocumentFormat,
    class: FileClass,
    limits: ExtractLimits,
    cancel: CancelToken,
    reply: Sender<Result<ExtractedDocument, ExtractError>>,
}

/// A worker-shaped transport over any `ExtractionService` (R11).
///
/// The service lives on its own thread and is reached only through a channel, so
/// the caller never holds a reference to it. A transport whose inbox is closed is
/// the `WorkerExited` case of SPEC-0008 §4.2.
struct FakeWorker {
    requests: Option<Sender<Request>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeWorker {
    fn start(service: Arc<dyn ExtractionService>) -> Self {
        let (requests, inbox) = mpsc::channel::<Request>();
        let thread = std::thread::spawn(move || {
            for request in inbox {
                let input = ExtractInput {
                    path: &request.path,
                    format: request.format,
                    class: request.class,
                };
                let outcome = service.extract(&input, &request.limits, &request.cancel);
                let _ = request.reply.send(outcome);
            }
        });
        Self {
            requests: Some(requests),
            thread: Some(thread),
        }
    }

    /// A transport whose thread is already gone.
    fn dead() -> Self {
        Self {
            requests: None,
            thread: None,
        }
    }
}

impl Drop for FakeWorker {
    fn drop(&mut self) {
        // Closing the inbox ends the loop; joining keeps the test hermetic.
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl ExtractionService for FakeWorker {
    fn recipe_versions(
        &self,
        _format: seeky_core::DocumentFormat,
        _extension: &str,
    ) -> Option<seeky_core::RecipeVersions> {
        Some(seeky_core::RecipeVersions::same(1))
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let Some(requests) = self.requests.as_ref() else {
            return Err(ExtractError::WorkerExited { code: 1 });
        };
        let (reply, response) = mpsc::channel();
        let request = Request {
            path: input.path.to_path_buf(),
            format: input.format,
            class: input.class,
            limits: *limits,
            cancel: cancel.clone(),
            reply,
        };
        if requests.send(request).is_err() {
            return Err(ExtractError::WorkerExited { code: 1 });
        }
        match response.recv() {
            Ok(outcome) => outcome,
            Err(_) => Err(ExtractError::WorkerExited { code: 1 }),
        }
    }
}

/// The observable result of one extraction, for the interchangeability check.
#[derive(Debug, Eq, PartialEq)]
struct Signature {
    text: String,
    blocks: Vec<(String, u32, u32)>,
}

fn signature(document: &ExtractedDocument) -> Signature {
    Signature {
        text: document.text.clone(),
        blocks: document
            .blocks
            .iter()
            .map(|block| {
                (
                    format!("{:?}", block.kind),
                    block.span.start,
                    block.span.end,
                )
            })
            .collect(),
    }
}

fn extract(
    service: &dyn ExtractionService,
    path: &Path,
    format: DocumentFormat,
    limits: ExtractLimits,
    cancel: &CancelToken,
) -> Result<ExtractedDocument, ExtractError> {
    let input = ExtractInput {
        path,
        format,
        class: FileClass::Document,
    };
    service.extract(&input, &limits, cancel)
}

fn assert_spans(document: &ExtractedDocument) {
    let total = document.char_len();
    let mut previous = 0u32;
    for block in &document.blocks {
        assert!(block.span.is_within(total), "span out of bounds");
        assert!(block.span.start >= previous, "spans overlap");
        assert!(!block.span.is_empty(), "empty block");
        previous = block.span.end;
    }
}

/// The shared suite: every case must hold for any conforming transport.
fn conformance(service: &dyn ExtractionService, scratch: &Scratch, label: &str) -> Signature {
    let text = scratch.write(
        "renewal.txt",
        b"The renewal contract was not signed by the company.\n\
          The deadline is the thirtieth of June.\n",
    );
    let plain = ExtractLimits::for_format(DocumentFormat::PlainText);
    let document = extract(
        service,
        &text,
        DocumentFormat::PlainText,
        plain,
        &CancelToken::new(),
    )
    .unwrap_or_else(|error| panic!("{label}: valid text produced {error:?}"));
    assert!(!document.text.trim().is_empty(), "{label}: empty text");
    assert!(!document.blocks.is_empty(), "{label}: no blocks");
    assert_eq!(
        document.stats.chars,
        document.char_len(),
        "{label}: statistics disagree with the text"
    );
    assert_spans(&document);
    // No path or file name may reach a statistic (R9).
    assert!(
        !format!("{:?}", document.stats).contains("renewal"),
        "{label}: statistics leak a name"
    );

    // Determinism: the transport never changes the result.
    let again = extract(
        service,
        &text,
        DocumentFormat::PlainText,
        plain,
        &CancelToken::new(),
    )
    .expect("deterministic");
    assert_eq!(
        signature(&document),
        signature(&again),
        "{label}: not stable"
    );

    // Empty input is a permanent skip, not a transport failure.
    let empty = scratch.write("empty.txt", b"");
    assert_eq!(
        extract(
            service,
            &empty,
            DocumentFormat::PlainText,
            plain,
            &CancelToken::new()
        )
        .expect_err("empty"),
        ExtractError::Empty,
        "{label}: empty file"
    );

    // Binary content never becomes text (R7).
    let binary = scratch.write("blob.bin", &[0u8, 1, 2, 0, 3, 4, 0, 5]);
    assert_eq!(
        extract(
            service,
            &binary,
            DocumentFormat::PlainText,
            plain,
            &CancelToken::new()
        )
        .expect_err("binary"),
        ExtractError::Binary,
        "{label}: binary file"
    );

    // A container that contradicts its extension is a typed refusal (R3, R4).
    let broken = scratch.write("broken.docx", b"PK\x03\x04 truncated");
    let error = extract(
        service,
        &broken,
        DocumentFormat::Docx,
        ExtractLimits::for_format(DocumentFormat::Docx),
        &CancelToken::new(),
    )
    .expect_err("broken container");
    assert!(
        matches!(error, ExtractError::Malformed { .. }),
        "{label}: broken container gave {error:?}"
    );

    // An input over its cap is refused before it is parsed (R7).
    let oversized = scratch.write("big.txt", &vec![b'a'; 256]);
    let tiny = ExtractLimits {
        max_input_bytes: 16,
        ..plain
    };
    assert_eq!(
        extract(
            service,
            &oversized,
            DocumentFormat::PlainText,
            tiny,
            &CancelToken::new()
        )
        .expect_err("oversized"),
        ExtractError::TooLarge { limit_bytes: 16 },
        "{label}: oversized file"
    );

    // Cancellation is typed and is never a failure (R10, SPEC-0007-R12).
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert_eq!(
        extract(service, &text, DocumentFormat::PlainText, plain, &cancelled)
            .expect_err("cancelled"),
        ExtractError::Cancelled,
        "{label}: cancelled token"
    );

    signature(&document)
}

// SPEC-0008-R11: the same suite passes for the in-process extractor and for a
// fake worker transport, and both agree on the observable result.
#[test]
fn extractor_conformance_passes_for_in_process_and_fake_worker() {
    let scratch = Scratch::new("transport");
    let in_process = InProcessExtraction::new();
    let worker = FakeWorker::start(Arc::new(InProcessExtraction::new()));

    let direct = conformance(&in_process, &scratch, "in-process");
    let transported = conformance(&worker, &scratch, "fake-worker");
    assert_eq!(
        direct, transported,
        "the transports disagree on the same input"
    );
}

// SPEC-0008-R11: a dead transport is the typed `WorkerExited`, never a panic.
#[test]
fn worker_death_is_a_typed_error_not_a_panic() {
    let scratch = Scratch::new("dead-worker");
    let path = scratch.write("renewal.txt", b"the renewal contract is unsigned\n");
    let input = ExtractInput {
        path: &path,
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    };
    let alive = FakeWorker::start(Arc::new(InProcessExtraction::new()));
    assert!(
        alive
            .extract(
                &input,
                &ExtractLimits::for_format(DocumentFormat::PlainText),
                &CancelToken::new()
            )
            .is_ok()
    );
    let dead = FakeWorker::dead();
    assert_eq!(
        dead.extract(
            &input,
            &ExtractLimits::for_format(DocumentFormat::PlainText),
            &CancelToken::new()
        )
        .expect_err("dead transport"),
        ExtractError::WorkerExited { code: 1 }
    );
}

/// The transports must be interchangeable through a `&dyn ExtractionService`
/// only: no caller names the concrete type (R11 inspection).
fn _takes_the_seam(
    service: &dyn ExtractionService,
    path: &Path,
) -> Result<ExtractedDocument, ExtractError> {
    let input = ExtractInput {
        path,
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    };
    service.extract(
        &input,
        &ExtractLimits::for_format(DocumentFormat::PlainText),
        &CancelToken::new(),
    )
}

#[test]
fn block_kinds_are_the_same_across_transports() {
    let scratch = Scratch::new("kinds");
    let path = scratch.write("contract.md", b"# Terms\n\nSigned by the company.\n");
    let in_process = InProcessExtraction::new();
    let worker = FakeWorker::start(Arc::new(InProcessExtraction::new()));
    let limits = ExtractLimits::for_format(DocumentFormat::Markdown);
    let direct = extract(
        &in_process,
        &path,
        DocumentFormat::Markdown,
        limits,
        &CancelToken::new(),
    )
    .expect("direct");
    let transported = extract(
        &worker,
        &path,
        DocumentFormat::Markdown,
        limits,
        &CancelToken::new(),
    )
    .expect("transported");
    assert_eq!(signature(&direct), signature(&transported));
    assert!(
        direct
            .blocks
            .iter()
            .any(|block| matches!(block.kind, BlockKind::Heading { .. }))
    );
}
