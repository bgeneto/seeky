//! Stand-ins for the model and the text recognition, for tests without hardware.

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, GovernorMode, ImageInput, InferError,
    Modality, ModelRole, OcrCapabilityIdentity, OcrEngine, OcrLine, OcrPageText, Precision,
    ProviderKind, TaggedVector, TextEmbedder,
};
use seeky_engine::indexing::{
    FakeClock, OcrLane, OcrMemorySignal, OcrPassHooks, OcrRasterizers, OcrRunConfig,
};
use seeky_extract::{PageImage, PageRasterizer, RasterError, RasterRequest};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const DIMENSION: usize = 8;

/// Counting fake text embedder with deterministic vectors.
pub struct CountingEmbedder {
    descriptor: ActiveModelDescriptor,
    calls: AtomicUsize,
    passages: AtomicUsize,
}

impl CountingEmbedder {
    pub fn new() -> Self {
        Self {
            descriptor: ActiveModelDescriptor {
                role: ModelRole::Embedding,
                id: "fake-ocr-int-embed".into(),
                revision: "test".into(),
                component: "text".into(),
                modality: Modality::Text,
                variant_id: "fake".into(),
                precision: Precision::Fp32,
                provider: ProviderKind::Cpu,
                dimension: Some(u32::try_from(DIMENSION).unwrap()),
                space_id: Some("fake/ocr-int-space".into()),
                parity_group: Some("pg-fake-ocr-int".into()),
                tokenizer_revision: Some("fake-tokenizer".into()),
                preprocessing: "fake".into(),
                sha256: "0".repeat(64),
            },
            calls: AtomicUsize::new(0),
            passages: AtomicUsize::new(0),
        }
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn passages(&self) -> usize {
        self.passages.load(Ordering::SeqCst)
    }
}

fn vector_for(text: &str) -> Vec<f32> {
    let mut values = vec![0.0_f32; DIMENSION];
    for (index, byte) in text.bytes().enumerate() {
        values[index % DIMENSION] += f32::from(byte);
    }
    values[0] += text.len() as f32;
    values
}

impl TextEmbedder for CountingEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn dimension(&self) -> u32 {
        u32::try_from(DIMENSION).unwrap()
    }

    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(TaggedVector {
            space_id: self.descriptor.space_id.clone().unwrap_or_default(),
            parity_group: self.descriptor.parity_group.clone(),
            modality: Modality::Text,
            values: vector_for(text),
        })
    }

    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.passages.fetch_add(passages.len(), Ordering::SeqCst);
        Ok(passages
            .iter()
            .map(|text| TaggedVector {
                space_id: self.descriptor.space_id.clone().unwrap_or_default(),
                parity_group: self.descriptor.parity_group.clone(),
                modality: Modality::Text,
                values: vector_for(text),
            })
            .collect())
    }

    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}

/// Synthetic page rasterizer that returns a 1-pixel deterministic RGB image
/// per page without needing PDFium.
pub struct SyntheticPageRasterizer {
    pages: u32,
}

impl PageRasterizer for SyntheticPageRasterizer {
    fn render(&self, page: u32, request: &RasterRequest<'_>) -> Result<PageImage, RasterError> {
        PageImage::new(
            page,
            1,
            1,
            vec![u8::try_from(page).unwrap_or(1), 17, 42],
            request.dpi,
            request.preprocessing_version,
        )
    }

    fn page_count(&self) -> Result<u32, RasterError> {
        Ok(self.pages)
    }
}

/// Supplies a synthetic rasterizer for every document path so tests prove the
/// lane skips text-layer documents by decision, not for want of a renderer.
pub struct AlwaysSyntheticRasterizers {
    pages: u32,
}

impl OcrRasterizers for AlwaysSyntheticRasterizers {
    fn rasterizer(&self, _path: &Path) -> Result<(Arc<dyn PageRasterizer>, u32), RasterError> {
        Ok((
            Arc::new(SyntheticPageRasterizer { pages: self.pages }),
            self.pages,
        ))
    }
}

pub struct NoPressure(pub AtomicBool);

impl OcrMemorySignal for NoPressure {
    fn under_pressure(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Counting fake `OcrEngine` that returns deterministic verbatim text.
pub struct CountingOcrEngine {
    identity: OcrCapabilityIdentity,
    calls: Mutex<Vec<u32>>,
    text: String,
}

impl CountingOcrEngine {
    pub fn new(text: &str) -> Self {
        Self {
            identity: OcrCapabilityIdentity::Asset {
                asset_id: "fake-ocr-int".into(),
                revision: "rev-1".into(),
            },
            calls: Mutex::new(Vec::new()),
            text: text.into(),
        }
    }

    pub fn calls(&self) -> Vec<u32> {
        self.calls.lock().unwrap().clone()
    }
}

impl OcrEngine for CountingOcrEngine {
    fn identity(&self) -> &OcrCapabilityIdentity {
        &self.identity
    }

    fn supported_languages(&self) -> &[String] {
        &[]
    }

    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        _cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError> {
        let ImageInput::Rgb8 { bytes, .. } = image else {
            return Err(InferError::Cancelled);
        };
        let page = u32::from(*bytes.first().unwrap_or(&0));
        self.calls.lock().unwrap().push(page);
        let text = format!("{} page {page}", self.text);
        Ok(OcrPageText {
            text: text.clone(),
            lines: vec![OcrLine {
                text,
                confidence: Some(0.95),
            }],
            mean_confidence: Some(0.95),
            stage_timings: None,
        })
    }
}

pub fn ocr_lane(run_config: OcrRunConfig) -> Arc<OcrLane> {
    Arc::new(OcrLane::production(
        run_config,
        Arc::new(AlwaysSyntheticRasterizers { pages: 1 }),
        Arc::new(FakeClock::new(1_000)),
        Arc::new(NoPressure(AtomicBool::new(false))),
        Arc::new(|| GovernorMode::Default),
        OcrPassHooks::default(),
    ))
}
