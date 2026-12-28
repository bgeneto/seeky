//! Seeky inference: Model Manifest v1 loading and validation, ONNX Runtime
//! session pools, tokenizers, prompt formatting, pooling/truncation, reranker,
//! sparse encoder, gated OCR transcriber, parity-on-load, and provider fallback.
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4)
//! and SPEC-0005. `ort` and `tokenizers` stay inside this crate; no runtime
//! type appears in a public signature (SPEC-0005-R8, ADR-0019).

mod benchmark;
mod cpu;
mod embedder;
mod manifest;
mod ocr;
mod ocr_detrec;
mod probe_page;
mod provider;
mod reranker;
mod runtime;
mod session;
mod sparse;
mod tokens;
mod vision;
mod webgpu;
mod webgpu_adapter;

#[cfg(test)]
mod fake;
#[cfg(feature = "made-up-sessions")]
pub mod made_up;
#[cfg(test)]
mod test_support;

pub use cpu::{SystemPlacer, cpu_topology};
pub use manifest::{AssetLoader, RealAssets};
pub use manifest::{
    SelectionComponent, SelectionKey, ValidatedManifest, inspect_manifest, select_variant,
    selection_key,
};
pub use ocr_detrec::dev_ocr_dir_override;
#[doc(hidden)]
pub use probe_page::{reads_speed_test_page, speed_test_page};
pub use reranker::RerankPackLoad;
pub use runtime::{ModelRegistry, ORT_LABEL, OrtRuntimeConfig};
pub use runtime::{describe_model, describe_rerank_pack};
pub use webgpu_adapter::WebGpuAdapterChoice;

/// Inference failure type; `seeky-core` owns the variants (SPEC-0005 §4.4).
pub type Error = seeky_core::InferError;
/// Inference result.
pub type Result<T> = std::result::Result<T, Error>;

pub use seeky_core::{
    ActiveModelDescriptor, CancelToken, InferError, InferEvent, InferEventSink, ProviderKind,
    SessionConfig, TaggedVector, TextEmbedder, Workload,
};

/// Read the platform hardware profile without initializing ONNX Runtime.
#[must_use]
pub fn probe_platform_hardware() -> seeky_core::HardwareProfile {
    provider::detect_hardware(
        std::sync::Arc::new(provider::PlatformProbe),
        provider::ProbeBudget::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeFactory, FakeRunner};
    use crate::test_support::TestDir;
    use crate::tokens::{FakeTokenizer, TokenizerBackend};
    use seeky_core::{ProviderKind, SessionConfig};
    use std::io::Write;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    struct FakeTokenizerFactory(Arc<FakeTokenizer>);

    impl crate::tokens::TokenizerFactory for FakeTokenizerFactory {
        fn create(
            &self,
            _spec: &seeky_core::TokenizerSpec,
            _path: &Path,
        ) -> Result<Arc<dyn TokenizerBackend>> {
            Ok(self.0.clone())
        }
    }

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let mut buffer = self.0.lock().expect("buffer");
            buffer.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // SPEC-0005-R9
    #[test]
    fn infer_spans_contain_no_sentinels() {
        let factory = FakeFactory::new(|spec| {
            Ok(Box::new(FakeRunner::embedding(
                ProviderKind::Cpu,
                spec.workload,
                8,
            )))
        });
        let dir = TestDir::new("spans");
        let model_dir = crate::test_support::write_fake_parity_model(&dir, "model");
        let sink: Arc<dyn InferEventSink> = Arc::new(seeky_core::NoopEventSink);
        let tokenizer = Arc::new(FakeTokenizer::new(512));
        let registry = ModelRegistry::with_factory(
            dir.path().join("cache"),
            sink,
            Arc::new(factory),
            Arc::new(FakeTokenizerFactory(Arc::clone(&tokenizer))),
        );
        let manifest = registry
            .inspect_manifest(&model_dir, false)
            .expect("manifest");
        let embedder = registry
            .load_text_embedder(&manifest, &SessionConfig::default())
            .expect("embedder");

        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .without_time()
            .with_ansi(false)
            .with_span_events(tracing_subscriber::fmt::format::FmtSpan::ENTER)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            embedder
                .embed_query("private-document-token")
                .expect("query");
            embedder
                .embed_passages(&["private-document-token passage"], &CancelToken::new())
                .expect("passages");
            let _ = embedder.descriptor();
        });
        let text = String::from_utf8(buffer.0.lock().expect("buffer").clone()).expect("utf8");
        assert!(text.contains("infer.embed.query"), "span captured: {text}");
        assert!(
            text.contains("infer.embed.passages"),
            "span captured: {text}"
        );
        let model_dir_text = model_dir.to_string_lossy().to_string();
        for banned in [
            "private-document-token",
            "query:",
            model_dir_text.as_str(),
            "seeky-infer-spans",
        ] {
            assert!(!text.contains(banned), "span leaked {banned}: {text}");
        }
    }
}
