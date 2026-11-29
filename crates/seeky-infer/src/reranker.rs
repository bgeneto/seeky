//! Cross-encoder reranker: micro-batched, cancellable, fail-open
//! (SPEC-0005-R13, ADR-0027).

use crate::Result;
use crate::embedder::apply_activation;
use crate::manifest::ParityRecord;
use crate::session::{NamedTensor, SessionRunner};
use crate::tokens::{TokenizerBackend, pad_batch, prompt_for, with_prompt};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ComponentIo, CrossEncoderReranker, InferError,
    PromptTemplates, ProviderKind, RerankOptions, TensorRole,
};
use std::sync::{Arc, Mutex};

/// One loaded cross-encoder.
pub(crate) struct OrtCrossEncoderReranker {
    descriptor: ActiveModelDescriptor,
    io: ComponentIo,
    prompts: Option<PromptTemplates>,
    tokenizer: Arc<dyn TokenizerBackend>,
    session: Mutex<Box<dyn SessionRunner>>,
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

impl OrtCrossEncoderReranker {
    pub(crate) fn new(
        descriptor: ActiveModelDescriptor,
        io: ComponentIo,
        prompts: Option<PromptTemplates>,
        tokenizer: Arc<dyn TokenizerBackend>,
        session: Box<dyn SessionRunner>,
    ) -> Self {
        Self {
            descriptor,
            io,
            prompts,
            tokenizer,
            session: Mutex::new(session),
        }
    }

    fn provider(&self) -> ProviderKind {
        self.descriptor.provider
    }

    fn encode_pair(
        &self,
        query: &str,
        passage: &str,
        max_tokens: usize,
    ) -> Result<crate::tokens::Encoded> {
        let query = with_prompt(prompt_for(self.prompts.as_ref(), true), query);
        let passage = with_prompt(prompt_for(self.prompts.as_ref(), false), passage);
        let mut encoded = self.tokenizer.encode_pair(&query, &passage)?;
        encoded.ids.truncate(max_tokens);
        encoded.mask.truncate(max_tokens);
        Ok(encoded)
    }

    /// Parity-on-load for a reranker (mean absolute logit delta).
    pub(crate) fn parity(&self, records: &[ParityRecord], tolerance: f64) -> Result<f64> {
        let mut total = 0.0;
        let mut count = 0.0;
        for record in records {
            let ParityRecord::Pair {
                query,
                passage,
                expected_logit,
                ..
            } = record
            else {
                continue;
            };
            let scores = self.score_pairs(
                query,
                &[passage.as_str()],
                RerankOptions {
                    max_pairs: 1,
                    max_pair_tokens: 512,
                    micro_batch_size: 1,
                },
                &CancelToken::new(),
            )?;
            let score = scores.first().copied().ok_or(InferError::ParityFailed {
                provider: self.provider(),
                measured: 0.0,
                required: tolerance,
            })?;
            total += f64::from((score - expected_logit).abs());
            count += 1.0;
        }
        if count == 0.0 {
            return Err(InferError::ManifestInvalid {
                reason: seeky_core::ManifestViolation::ParityInvariant,
                field: "parity",
            });
        }
        let mean = total / count;
        if mean > tolerance {
            return Err(InferError::ParityFailed {
                provider: self.provider(),
                measured: mean,
                required: tolerance,
            });
        }
        Ok(mean)
    }
}

impl CrossEncoderReranker for OrtCrossEncoderReranker {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn score_pairs(
        &self,
        query: &str,
        passages: &[&str],
        options: RerankOptions,
        cancel: &CancelToken,
    ) -> Result<Vec<f32>> {
        let _span = tracing::info_span!(
            "infer.rerank",
            model_id = %self.descriptor.id,
            batch_size = passages.len()
        )
        .entered();
        let limit = passages.len().min(options.max_pairs);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let max_tokens = options
            .max_pair_tokens
            .min(self.tokenizer.max_tokens() as usize)
            .max(1);
        let micro_batch = options.micro_batch_size.max(1);
        let mut scores = Vec::with_capacity(limit);
        for chunk in passages[..limit].chunks(micro_batch) {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let mut encodings = Vec::with_capacity(chunk.len());
            for passage in chunk {
                encodings.push(self.encode_pair(query, passage, max_tokens)?);
            }
            let padded = pad_batch(
                &encodings,
                self.tokenizer.pad_id(),
                self.tokenizer.padding_side(),
            );
            let mut inputs = Vec::new();
            for tensor in &self.io.inputs {
                match tensor.role {
                    TensorRole::InputIds => inputs.push(NamedTensor::i64(
                        &tensor.name,
                        vec![padded.batch, padded.len],
                        padded.ids.clone(),
                    )),
                    TensorRole::AttentionMask => inputs.push(NamedTensor::i64(
                        &tensor.name,
                        vec![padded.batch, padded.len],
                        padded.mask.clone(),
                    )),
                    TensorRole::TokenTypeIds => inputs.push(NamedTensor::i64(
                        &tensor.name,
                        vec![padded.batch, padded.len],
                        vec![0; padded.batch * padded.len],
                    )),
                    _ => {}
                }
            }
            let mut session = self.session.lock().map_err(|_| poisoned(self.provider()))?;
            let outputs = session.run(inputs, &self.io.outputs)?;
            let logits = outputs
                .iter()
                .find(|tensor| {
                    self.io
                        .outputs
                        .iter()
                        .any(|spec| spec.name == tensor.name && spec.role == TensorRole::Logits)
                })
                .or_else(|| outputs.first())
                .ok_or(InferError::ShapeMismatch {
                    expected: "logits".to_string(),
                    got: "none".to_string(),
                })?;
            let data = logits.f32_values()?;
            let expected = chunk.len();
            let values: Vec<f32> = match logits.shape.as_slice() {
                [batch] if *batch == expected => data.to_vec(),
                [batch, 1] if *batch == expected => data.to_vec(),
                shape => {
                    return Err(InferError::ShapeMismatch {
                        expected: format!("[{expected}]"),
                        got: format!("{shape:?}"),
                    });
                }
            };
            for value in values {
                if !value.is_finite() {
                    return Err(InferError::NonFiniteOutput);
                }
                scores.push(apply_activation(self.io.output_activation, value));
            }
        }
        // Pooling metadata is unused for logits.
        Ok(scores)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use crate::tokens::FakeTokenizer;
    use seeky_core::{
        ComponentIo, Metric, Modality, ModelRole, OutputActivation, PoolingMode, Precision,
        TensorDtype, TensorSpec, Workload,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn io() -> ComponentIo {
        ComponentIo {
            inputs: vec![
                TensorSpec {
                    name: "input_ids".into(),
                    dtype: TensorDtype::I64,
                    role: TensorRole::InputIds,
                },
                TensorSpec {
                    name: "attention_mask".into(),
                    dtype: TensorDtype::I64,
                    role: TensorRole::AttentionMask,
                },
            ],
            outputs: vec![TensorSpec {
                name: "logits".into(),
                dtype: TensorDtype::F32,
                role: TensorRole::Logits,
            }],
            pooling: PoolingMode::None,
            normalize: false,
            metric: None,
            dimension: None,
            truncatable_to: Vec::new(),
            output_activation: OutputActivation::None,
        }
    }

    fn descriptor() -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Rerank,
            id: "rerank/fixture".into(),
            revision: "r1".into(),
            component: "cross_encoder".into(),
            modality: Modality::Text,
            variant_id: "fp32-cpu".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: None,
            space_id: None,
            parity_group: Some("pg-v1".into()),
            tokenizer_revision: Some("tok-v1".into()),
            preprocessing: "tok-v1".into(),
            sha256: "a".repeat(64),
        }
    }

    fn reranker(session: Box<dyn SessionRunner>, max_tokens: u32) -> OrtCrossEncoderReranker {
        let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(max_tokens));
        OrtCrossEncoderReranker::new(descriptor(), io(), None, tokenizer, session)
    }

    /// Fake whose first call fails, later calls succeed.
    struct FailOnce {
        calls: AtomicUsize,
    }

    impl SessionRunner for FailOnce {
        fn run(
            &mut self,
            inputs: Vec<NamedTensor>,
            outputs: &[TensorSpec],
        ) -> Result<Vec<NamedTensor>> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                return Err(InferError::Runtime {
                    provider: ProviderKind::Cpu,
                    code: 7,
                });
            }
            let batch = inputs.first().map_or(1, |input| input.shape[0]);
            Ok(vec![NamedTensor::f32(
                &outputs[0].name,
                vec![batch, 1],
                vec![0.5; batch],
            )])
        }

        fn reconfigure(&mut self, _limits: crate::session::SessionLimits) -> Result<()> {
            Ok(())
        }
    }

    // SPEC-0005-R13
    #[test]
    fn reranker_scores_pairs_in_micro_batches() {
        let fake = FakeRunner::logits(ProviderKind::Cpu, Workload::Query);
        let calls = Arc::clone(&fake.calls);
        let reranker = reranker(Box::new(fake), 512);
        let scores = reranker
            .score_pairs(
                "query",
                &["a", "b", "c", "d", "e"],
                RerankOptions {
                    max_pairs: 5,
                    max_pair_tokens: 512,
                    micro_batch_size: 2,
                },
                &CancelToken::new(),
            )
            .expect("scores");
        assert_eq!(scores.len(), 5);
        let batches: Vec<usize> = calls
            .lock()
            .expect("calls")
            .iter()
            .map(|call| call[0].shape[0])
            .collect();
        assert_eq!(batches, vec![2, 2, 1]);
        assert!(scores.iter().all(|score| score.is_finite() && *score > 0.0));
    }

    // SPEC-0005-R13
    #[test]
    fn reranker_cancels_between_micro_batches() {
        let cancel = CancelToken::new();
        let cancel_in_hook = cancel.clone();
        let fake = FakeRunner::new(
            ProviderKind::Cpu,
            Workload::Query,
            Box::new(move |_inputs, outputs| {
                cancel_in_hook.cancel();
                Ok(vec![NamedTensor::f32(
                    &outputs[0].name,
                    vec![1, 1],
                    vec![0.25],
                )])
            }),
        );
        let reranker = reranker(Box::new(fake), 512);
        assert!(matches!(
            reranker.score_pairs(
                "query",
                &["a", "b", "c"],
                RerankOptions {
                    max_pairs: 3,
                    max_pair_tokens: 512,
                    micro_batch_size: 1,
                },
                &cancel,
            ),
            Err(InferError::Cancelled)
        ));
    }

    // SPEC-0005-R13
    #[test]
    fn reranker_respects_max_pairs_and_token_budget() {
        let fake = FakeRunner::logits(ProviderKind::Cpu, Workload::Query);
        let calls = Arc::clone(&fake.calls);
        let reranker = reranker(Box::new(fake), 512);
        let scores = reranker
            .score_pairs(
                "query",
                &["a", "b", "c", "d", "e"],
                RerankOptions {
                    max_pairs: 3,
                    max_pair_tokens: 4,
                    micro_batch_size: 3,
                },
                &CancelToken::new(),
            )
            .expect("scores");
        assert_eq!(scores.len(), 3);
        let call = calls.lock().expect("calls").first().cloned().expect("call");
        assert_eq!(
            call[0].shape,
            vec![3, 4],
            "pairs truncated to max_pair_tokens"
        );
    }

    // SPEC-0005-R13
    #[test]
    fn reranker_error_leaves_session_reusable() {
        let reranker = reranker(
            Box::new(FailOnce {
                calls: AtomicUsize::new(0),
            }),
            512,
        );
        let options = RerankOptions {
            max_pairs: 1,
            max_pair_tokens: 512,
            micro_batch_size: 1,
        };
        assert!(matches!(
            reranker.score_pairs("query", &["a"], options, &CancelToken::new()),
            Err(InferError::Runtime { .. })
        ));
        let scores = reranker
            .score_pairs("query", &["a"], options, &CancelToken::new())
            .expect("reusable");
        assert_eq!(scores, vec![0.5]);
    }

    #[test]
    fn zero_pairs_returns_empty() {
        let reranker = reranker(
            Box::new(FakeRunner::logits(ProviderKind::Cpu, Workload::Query)),
            512,
        );
        assert!(
            reranker
                .score_pairs(
                    "q",
                    &[],
                    RerankOptions {
                        max_pairs: 0,
                        max_pair_tokens: 8,
                        micro_batch_size: 4,
                    },
                    &CancelToken::new(),
                )
                .expect("empty")
                .is_empty()
        );
        let _ = Metric::Cosine;
    }
}
