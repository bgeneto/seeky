//! Gated split-graph OCR transcriber with strictly deterministic greedy
//! decoding (SPEC-0005-R15, ADR-0021).

use crate::Result;
use crate::session::{NamedTensor, SessionRunner};
use crate::tokens::{TokenizerBackend, with_prompt};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ComponentIo, GreedyDecodeSpec, ImageErrorReason,
    ImageInput, InferError, OcrTranscriber, OcrTranscription, ProviderKind, TensorRole,
};
use std::sync::Mutex;

/// One loaded transcription component pair.
pub(crate) struct OrtOcrTranscriber {
    descriptor: ActiveModelDescriptor,
    vision_io: ComponentIo,
    decoder_io: ComponentIo,
    vision: Mutex<Box<dyn SessionRunner>>,
    decoder: Mutex<Box<dyn SessionRunner>>,
    tokenizer: Arc<dyn TokenizerBackend>,
    decode: GreedyDecodeSpec,
    fixed_prompt: Option<String>,
}

use std::sync::Arc;

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

impl OrtOcrTranscriber {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        descriptor: ActiveModelDescriptor,
        vision_io: ComponentIo,
        decoder_io: ComponentIo,
        vision: Box<dyn SessionRunner>,
        decoder: Box<dyn SessionRunner>,
        tokenizer: Arc<dyn TokenizerBackend>,
        decode: GreedyDecodeSpec,
        fixed_prompt: Option<String>,
    ) -> Self {
        Self {
            descriptor,
            vision_io,
            decoder_io,
            vision: Mutex::new(vision),
            decoder: Mutex::new(decoder),
            tokenizer,
            decode,
            fixed_prompt,
        }
    }

    /// Deterministic raw-image tensor. Encoded formats need the `image` crate,
    /// which WP-2.13 adds with manifest-driven preprocessing (SPEC-0005 Q4).
    fn image_tensor(&self, image: ImageInput<'_>) -> Result<NamedTensor> {
        let (width, height, bytes) = match image {
            ImageInput::Rgb8 {
                width,
                height,
                bytes,
            } => (width, height, bytes),
            ImageInput::Encoded { .. } => {
                return Err(InferError::InvalidImage {
                    reason: ImageErrorReason::EncodedUnsupported,
                });
            }
        };
        if width == 0 || height == 0 || bytes.is_empty() {
            return Err(InferError::InvalidImage {
                reason: ImageErrorReason::Empty,
            });
        }
        let expected = width as usize * height as usize * 3;
        if bytes.len() != expected {
            return Err(InferError::InvalidImage {
                reason: ImageErrorReason::DimensionsMismatch,
            });
        }
        let name = self
            .vision_io
            .inputs
            .iter()
            .find(|tensor| tensor.role == TensorRole::PixelValues)
            .map_or("pixel_values", |tensor| tensor.name.as_str());
        let values: Vec<f32> = bytes
            .iter()
            .map(|value| f32::from(*value) / 255.0)
            .collect();
        Ok(NamedTensor::f32(
            name,
            vec![1, height as usize, width as usize, 3],
            values,
        ))
    }

    fn hidden_states(&self, image: ImageInput<'_>) -> Result<NamedTensor> {
        let tensor = self.image_tensor(image)?;
        let outputs = {
            let mut vision = self
                .vision
                .lock()
                .map_err(|_| poisoned(self.descriptor.provider))?;
            vision.run(std::slice::from_ref(&tensor), &self.vision_io.outputs)?
        };
        outputs
            .into_iter()
            .find(|tensor| {
                self.vision_io.outputs.iter().any(|spec| {
                    spec.name == tensor.name
                        && matches!(
                            spec.role,
                            TensorRole::EncoderHiddenStates | TensorRole::LastHiddenState
                        )
                })
            })
            .ok_or(InferError::ShapeMismatch {
                expected: "encoder hidden states".to_string(),
                got: "none".to_string(),
            })
    }

    fn logits_step(
        &self,
        hidden: &NamedTensor,
        ids: &[u32],
        past: &[NamedTensor],
    ) -> Result<(u32, Vec<NamedTensor>)> {
        let mut inputs = Vec::new();
        let mut past_index = 0usize;
        for tensor in &self.decoder_io.inputs {
            match tensor.role {
                TensorRole::InputIds => {
                    let values: Vec<i64> = ids.iter().map(|value| i64::from(*value)).collect();
                    inputs.push(NamedTensor::i64(
                        &tensor.name,
                        vec![1, ids.len().max(1)],
                        values,
                    ));
                }
                TensorRole::AttentionMask => {
                    inputs.push(NamedTensor::i64(
                        &tensor.name,
                        vec![1, ids.len().max(1)],
                        vec![1; ids.len().max(1)],
                    ));
                }
                TensorRole::EncoderHiddenStates => {
                    let mut value = hidden.clone();
                    value.name = tensor.name.clone();
                    inputs.push(value);
                }
                TensorRole::PastKeyValues => {
                    let value = past
                        .get(past_index)
                        .cloned()
                        .ok_or(InferError::ShapeMismatch {
                            expected: format!("past key value {past_index}"),
                            got: "missing".to_string(),
                        })?;
                    past_index += 1;
                    let mut value = value;
                    value.name = tensor.name.clone();
                    inputs.push(value);
                }
                _ => {}
            }
        }
        let mut decoder = self
            .decoder
            .lock()
            .map_err(|_| poisoned(self.descriptor.provider))?;
        let outputs = decoder.run(&inputs, &self.decoder_io.outputs)?;
        let logits = outputs
            .iter()
            .find(|tensor| {
                self.decoder_io.outputs.iter().any(|spec| {
                    spec.name == tensor.name
                        && matches!(
                            spec.role,
                            TensorRole::RecognitionLogits | TensorRole::Logits
                        )
                })
            })
            .or_else(|| outputs.first())
            .ok_or(InferError::ShapeMismatch {
                expected: "recognition logits".to_string(),
                got: "none".to_string(),
            })?;
        let values = logits.f32_values()?;
        if values.iter().any(|value| !value.is_finite()) {
            return Err(InferError::NonFiniteOutput);
        }
        let vocab = *logits.shape.last().ok_or(InferError::ShapeMismatch {
            expected: "logits last dimension".to_string(),
            got: "empty".to_string(),
        })?;
        if vocab == 0 || values.len() < vocab {
            return Err(InferError::ShapeMismatch {
                expected: "non-empty logits".to_string(),
                got: format!("{:?}", logits.shape),
            });
        }
        let row = &values[values.len() - vocab..];
        let mut best = 0usize;
        for (index, value) in row.iter().enumerate() {
            // Strictly greater keeps the lowest id on ties: deterministic argmax.
            if *value > row[best] {
                best = index;
            }
        }
        let mut present = Vec::new();
        for tensor in &outputs {
            let is_present =
                self.decoder_io.outputs.iter().any(|spec| {
                    spec.name == tensor.name && spec.role == TensorRole::PresentKeyValues
                });
            if is_present {
                present.push(tensor.clone());
            }
        }
        Ok((best as u32, present))
    }
}

impl OcrTranscriber for OrtOcrTranscriber {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn transcribe_page(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrTranscription> {
        let _span = tracing::info_span!(
            "infer.ocr.transcribe",
            model_id = %self.descriptor.id,
            tokens_generated = tracing::field::Empty
        )
        .entered();
        let hidden = self.hidden_states(image)?;
        let prompt = with_prompt(self.fixed_prompt.as_deref(), "");
        let prompt_ids = if prompt.is_empty() {
            Vec::new()
        } else {
            self.tokenizer.encode_single(&prompt)?.ids
        };
        let mut ids = prompt_ids;
        let mut generated: Vec<u32> = Vec::new();
        let mut past: Vec<NamedTensor> = Vec::new();
        let interval = self.decode.cancel_check_interval.max(1);
        let mut stopped_at_limit = true;
        let mut stopped_by_repetition_guard = false;
        for step in 0..self.decode.max_new_tokens {
            if step % interval == 0 && cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let (token, present) = self.logits_step(&hidden, &ids, &past)?;
            past = present;
            if self.decode.eos_token_ids.contains(&token) {
                stopped_at_limit = false;
                break;
            }
            generated.push(token);
            ids.push(token);
            if self.decode.repetition_window > 0 {
                let window = self.decode.repetition_window as usize;
                if generated.len() >= window {
                    let tail = &generated[generated.len() - window..];
                    if tail.windows(2).all(|pair| pair[0] == pair[1]) {
                        stopped_by_repetition_guard = true;
                        stopped_at_limit = false;
                        break;
                    }
                }
            }
        }
        let generated_count = generated.len() as u32;
        let text = if generated.is_empty() {
            String::new()
        } else {
            self.tokenizer.decode(&generated)?.trim().to_string()
        };
        Ok(OcrTranscription {
            text,
            tokens_generated: generated_count,
            stopped_at_limit,
            stopped_by_repetition_guard,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use crate::session::SessionLimits;
    use crate::tokens::FakeTokenizer;
    use seeky_core::{
        ComponentIo, GreedyStrategy, Modality, ModelRole, Precision, TensorDtype, TensorSpec,
        Workload,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    const VOCAB: usize = 8;

    fn vision_io() -> ComponentIo {
        ComponentIo {
            inputs: vec![TensorSpec {
                name: "pixel_values".into(),
                dtype: TensorDtype::F32,
                role: TensorRole::PixelValues,
            }],
            outputs: vec![TensorSpec {
                name: "encoder_hidden_states".into(),
                dtype: TensorDtype::F32,
                role: TensorRole::EncoderHiddenStates,
            }],
            pooling: seeky_core::PoolingMode::None,
            normalize: false,
            metric: None,
            dimension: None,
            truncatable_to: Vec::new(),
            output_activation: seeky_core::OutputActivation::None,
        }
    }

    fn decoder_io() -> ComponentIo {
        ComponentIo {
            inputs: vec![
                TensorSpec {
                    name: "input_ids".into(),
                    dtype: TensorDtype::I64,
                    role: TensorRole::InputIds,
                },
                TensorSpec {
                    name: "encoder_hidden_states".into(),
                    dtype: TensorDtype::F32,
                    role: TensorRole::EncoderHiddenStates,
                },
            ],
            outputs: vec![TensorSpec {
                name: "logits".into(),
                dtype: TensorDtype::F32,
                role: TensorRole::RecognitionLogits,
            }],
            pooling: seeky_core::PoolingMode::None,
            normalize: false,
            metric: None,
            dimension: None,
            truncatable_to: Vec::new(),
            output_activation: seeky_core::OutputActivation::None,
        }
    }

    fn descriptor() -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::OcrTranscribe,
            id: "ocr/fixture".into(),
            revision: "r1".into(),
            component: "decoder".into(),
            modality: Modality::Image,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: Some("pg-v1".into()),
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "rgb8".into(),
            sha256: "a".repeat(64),
        }
    }

    struct ScriptedDecoder {
        script: Vec<u32>,
        calls: Arc<AtomicUsize>,
        cancel_after: Option<(Arc<AtomicUsize>, CancelToken)>,
    }

    impl SessionRunner for ScriptedDecoder {
        fn run(
            &mut self,
            _inputs: &[NamedTensor],
            outputs: &[TensorSpec],
        ) -> Result<Vec<NamedTensor>> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some((trigger, token)) = &self.cancel_after
                && call + 1 == trigger.load(Ordering::SeqCst)
            {
                token.cancel();
            }
            let token = self
                .script
                .get(call)
                .copied()
                .unwrap_or_else(|| *self.script.last().unwrap_or(&0));
            let mut row = vec![0.0f32; VOCAB];
            row[token as usize % VOCAB] = 1.0;
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![1, VOCAB],
                row,
            )])
        }

        fn reconfigure(&mut self, _limits: SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    fn transcriber(
        script: Vec<u32>,
        max_new_tokens: u32,
        repetition_window: u32,
        cancel_after: Option<(Arc<AtomicUsize>, CancelToken)>,
    ) -> OrtOcrTranscriber {
        let calls = Arc::new(AtomicUsize::new(0));
        let vision = FakeRunner::new(
            ProviderKind::Cpu,
            Workload::Query,
            Box::new(|_inputs, outputs| {
                Ok(vec![NamedTensor::f32(
                    &outputs[0].name,
                    vec![1, 4],
                    vec![0.1, 0.2, 0.3, 0.4],
                )])
            }),
        );
        let decoder = ScriptedDecoder {
            script,
            calls: Arc::clone(&calls),
            cancel_after,
        };
        let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(64));
        OrtOcrTranscriber::new(
            descriptor(),
            vision_io(),
            decoder_io(),
            Box::new(vision),
            Box::new(decoder),
            tokenizer,
            GreedyDecodeSpec {
                strategy: GreedyStrategy::Greedy,
                max_new_tokens,
                eos_token_ids: vec![2],
                repetition_window,
                cancel_check_interval: 2,
            },
            None,
        )
    }

    fn image() -> ImageInput<'static> {
        static BYTES: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        ImageInput::Rgb8 {
            width: 2,
            height: 2,
            bytes: &BYTES,
        }
    }

    // SPEC-0005-R15
    #[test]
    fn ocr_transcriber_is_deterministic_greedy() {
        let first = transcriber(vec![4, 5, 6, 2], 16, 32, None)
            .transcribe_page(image(), &CancelToken::new())
            .expect("first");
        let second = transcriber(vec![4, 5, 6, 2], 16, 32, None)
            .transcribe_page(image(), &CancelToken::new())
            .expect("second");
        assert_eq!(first, second);
        assert_eq!(first.text, "4 5 6");
        assert_eq!(first.tokens_generated, 3);
        assert!(!first.stopped_at_limit);
        assert!(!first.stopped_by_repetition_guard);
    }

    // SPEC-0005-R15
    #[test]
    fn ocr_transcriber_stops_at_max_tokens_and_repetition() {
        let limited = transcriber(vec![4, 5, 6, 7], 3, 32, None)
            .transcribe_page(image(), &CancelToken::new())
            .expect("limited");
        assert_eq!(limited.tokens_generated, 3);
        assert!(limited.stopped_at_limit);

        let repeated = transcriber(vec![7, 7, 7, 7, 7, 7], 16, 3, None)
            .transcribe_page(image(), &CancelToken::new())
            .expect("repeated");
        assert!(repeated.stopped_by_repetition_guard);
        assert_eq!(repeated.tokens_generated, 3);
        assert!(!repeated.stopped_at_limit);
    }

    // SPEC-0005-R15
    #[test]
    fn ocr_transcriber_cancels_within_interval() {
        let cancel = CancelToken::new();
        let trigger = Arc::new(AtomicUsize::new(2));
        let cancelling = transcriber(
            vec![4, 5, 6, 7, 8],
            16,
            32,
            Some((Arc::clone(&trigger), cancel.clone())),
        );
        assert!(matches!(
            cancelling.transcribe_page(image(), &cancel),
            Err(InferError::Cancelled)
        ));
        // Cancellation is observed at most `cancel_check_interval` tokens later.
        let pre_cancelled = CancelToken::new();
        pre_cancelled.cancel();
        assert!(matches!(
            transcriber(vec![4, 5], 16, 32, None).transcribe_page(image(), &pre_cancelled),
            Err(InferError::Cancelled)
        ));
    }

    #[test]
    fn malformed_image_is_a_typed_error() {
        let transcriber = transcriber(vec![2], 4, 4, None);
        assert!(matches!(
            transcriber.transcribe_page(
                ImageInput::Rgb8 {
                    width: 2,
                    height: 2,
                    bytes: &[1, 2, 3],
                },
                &CancelToken::new(),
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::DimensionsMismatch
            })
        ));
        assert!(matches!(
            transcriber.transcribe_page(
                ImageInput::Encoded {
                    format: seeky_core::EncodedImageFormat::Png,
                    bytes: &[0x89, 0x50],
                },
                &CancelToken::new(),
            ),
            Err(InferError::InvalidImage {
                reason: ImageErrorReason::EncodedUnsupported
            })
        ));
    }
}
