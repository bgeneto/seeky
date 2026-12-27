//! ADR-0032 release gate: a **non-test** binary that proves extraction's
//! panic guard works in the profile the product ships.
//!
//! `cargo test --release` cannot serve: Cargo ignores the `panic` setting for
//! test, bench, build-script, and proc-macro units, so a release test always
//! unwinds. This example installs a deliberately panicking extractor and
//! asserts the typed `PanicContained` outcome; the CI job runs it with
//! `--release`, where `panic = "unwind"` must be in force (SPEC-0001-R8 v0.3).

// This is an operator-facing gate binary, not engine code: its whole job is to
// print the outcome and set the exit status.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::path::Path;
use std::sync::Arc;

use seeky_core::{
    CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits, ExtractedDocument,
    ExtractionService, FileClass,
};
use seeky_engine::extraction::{GuardedExtraction, ProcessMemory};
use seeky_engine::indexing::SystemClock;

/// An extractor that always panics, standing in for a malformed file that
/// trips a parser bug.
struct PanicExtractor;

impl ExtractionService for PanicExtractor {
    fn recipe_versions(
        &self,
        _format: seeky_core::DocumentFormat,
        _extension: &str,
    ) -> Option<seeky_core::RecipeVersions> {
        Some(seeky_core::RecipeVersions::same(1))
    }

    fn extract(
        &self,
        _input: &ExtractInput<'_>,
        _limits: &ExtractLimits,
        _cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        panic!("ADR-0032 release gate: deliberate extractor panic");
    }
}

fn main() {
    let guarded = GuardedExtraction::new(
        Arc::new(PanicExtractor),
        Arc::new(SystemClock),
        Arc::new(ProcessMemory),
    );
    let limits = ExtractLimits::default();
    let cancel = CancelToken::new();
    let input = ExtractInput {
        path: Path::new("adr-0032-gate.txt"),
        format: DocumentFormat::PlainText,
        class: FileClass::Document,
    };

    match guarded.extract(&input, &limits, &cancel) {
        Err(ExtractError::PanicContained) => {
            println!("ADR-0032 gate: deliberate panic was contained");
        }
        other => {
            eprintln!("ADR-0032 gate failed: expected PanicContained, got {other:?}");
            std::process::exit(1);
        }
    }
}
