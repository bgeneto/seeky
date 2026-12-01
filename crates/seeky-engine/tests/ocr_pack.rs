//! WP-3.8 slice 4: `ocr.enabled` default-on persistence and text-search safety
//! (ADR-0049 decision 2, SPEC-0009 §4.5).
//!
//! Hardware-free: lexical engine in a per-test temp directory; no OCR weights
//! or network required.

mod common;

use common::{NoopEvents, TestDir, lexical_engine};
use std::error::Error;
use std::sync::Arc;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn ocr_enabled_defaults_on_and_persists_across_reopen() -> TestResult {
    let dir = TestDir::new("ocr-enabled-persist")?;
    {
        let engine = lexical_engine(&dir, Arc::new(NoopEvents))?;
        assert!(
            engine.ocr_enabled(),
            "ADR-0049: ocr.enabled defaults to true"
        );
        assert!(!engine.set_ocr_enabled(false)?);
        assert!(!engine.ocr_enabled());
        engine.shutdown()?;
    }
    {
        let reopened = lexical_engine(&dir, Arc::new(NoopEvents))?;
        assert!(
            !reopened.ocr_enabled(),
            "ocr.enabled = false survives reopen"
        );
        assert!(reopened.set_ocr_enabled(true)?);
        assert!(reopened.ocr_enabled());
        reopened.shutdown()?;
    }
    Ok(())
}
