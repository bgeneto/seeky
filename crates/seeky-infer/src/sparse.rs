//! Learned sparse encoder (SPEC-0005-R14).

use crate::Result;
use crate::embedder::apply_activation;
use crate::session::{NamedTensor, SessionRunner};
use crate::tokens::{TokenizerBackend, pad_batch, prompt_for, with_prompt};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ComponentIo, InferError, PromptTemplates, ProviderKind,
    SparseEncoder, SparseVector, TensorRole,
};
use std::sync::{Arc, Mutex};

/// Pruning limits. The v1 manifest schema has no field for either value, so the
/// default keeps every positive term; WP-4.11 tunes them per model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SparseLimits {
    pub min_weight: f32,
    pub top_k: Option<usize>,
}

impl Default for SparseLimits {
    fn default() -> Self {
        Self {
            min_weight: 0.0,
            top_k: None,
        }
    }
}

/// One loaded sparse encoder.
pub(crate) struct OrtSparseEncoder {
    descriptor: ActiveModelDescriptor,
    io: ComponentIo,
    prompts: Option<PromptTemplates>,
    tokenizer: Arc<dyn TokenizerBackend>,
    session: Mutex<Box<dyn SessionRunner>>,
    limits: SparseLimits,
}

fn poisoned(provider: ProviderKind) -> InferError {
    InferError::Runtime { provider, code: -1 }
}

impl OrtSparseEncoder {
    pub(crate) fn new(
        descriptor: ActiveModelDescriptor,
        io: ComponentIo,
        prompts: Option<PromptTemplates>,
        tokenizer: Arc<dyn TokenizerBackend>,
        session: Box<dyn SessionRunner>,
        limits: SparseLimits,
    ) -> Self {
        Self {
            descriptor,
            io,
            prompts,
            tokenizer,
            session: Mutex::new(session),
            limits,
        }
    }

    fn provider(&self) -> ProviderKind {
        self.descriptor.provider
    }

    fn encode(&self, text: &str, query: bool) -> Result<SparseVector> {
        let prompt = prompt_for(self.prompts.as_ref(), query).map(ToString::to_string);
        let encoding = self
            .tokenizer
            .encode_single(&with_prompt(prompt.as_deref(), text))?;
        let padded = pad_batch(
            std::slice::from_ref(&encoding),
            self.tokenizer.pad_id(),
            self.tokenizer.padding_side(),
        );
        let mut inputs = Vec::new();
        for tensor in &self.io.inputs {
            match tensor.role {
                TensorRole::InputIds => inputs.push(NamedTensor::i64(
                    &tensor.name,
                    vec![1, padded.len],
                    padded.ids.clone(),
                )),
                TensorRole::AttentionMask => inputs.push(NamedTensor::i64(
                    &tensor.name,
                    vec![1, padded.len],
                    padded.mask.clone(),
                )),
                _ => {}
            }
        }
        let outputs = {
            let mut session = self.session.lock().map_err(|_| poisoned(self.provider()))?;
            session.run(&inputs, &self.io.outputs)?
        };
        let logits = outputs
            .iter()
            .find(|tensor| {
                self.io
                    .outputs
                    .iter()
                    .any(|spec| spec.name == tensor.name && spec.role == TensorRole::SparseLogits)
            })
            .or_else(|| outputs.first())
            .ok_or(InferError::ShapeMismatch {
                expected: "sparse logits".to_string(),
                got: "none".to_string(),
            })?;
        let data = logits.f32_values()?;
        if logits.shape.len() != 2 || logits.shape[0] != 1 {
            return Err(InferError::ShapeMismatch {
                expected: "[1, vocab]".to_string(),
                got: format!("{:?}", logits.shape),
            });
        }
        build_sparse_vector(data, self.io.output_activation, self.limits)
    }
}

/// Apply activation, prune, keep the top terms, and sort by token id.
pub(crate) fn build_sparse_vector(
    row: &[f32],
    activation: seeky_core::OutputActivation,
    limits: SparseLimits,
) -> Result<SparseVector> {
    let mut entries: Vec<(u32, f32)> = Vec::new();
    for (token_id, raw) in row.iter().enumerate() {
        let value = apply_activation(activation, *raw);
        if !value.is_finite() {
            return Err(InferError::NonFiniteOutput);
        }
        if value > limits.min_weight && value > 0.0 {
            entries.push((token_id as u32, value));
        }
    }
    if let Some(top_k) = limits.top_k {
        entries.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        entries.truncate(top_k);
    }
    entries.sort_by_key(|entry| entry.0);
    Ok(SparseVector { entries })
}

impl SparseEncoder for OrtSparseEncoder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.descriptor
    }

    fn encode_query(&self, text: &str) -> Result<SparseVector> {
        self.encode(text, true)
    }

    fn encode_passages(
        &self,
        passages: &[&str],
        cancel: &CancelToken,
    ) -> Result<Vec<SparseVector>> {
        let mut vectors = Vec::with_capacity(passages.len());
        for passage in passages {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            vectors.push(self.encode(passage, false)?);
        }
        Ok(vectors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use crate::tokens::FakeTokenizer;
    use seeky_core::{
        ComponentIo, Metric, Modality, ModelRole, OutputActivation, Precision, TensorDtype,
        TensorSpec, Workload,
    };

    fn io(activation: OutputActivation) -> ComponentIo {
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
                name: "sparse_logits".into(),
                dtype: TensorDtype::F32,
                role: TensorRole::SparseLogits,
            }],
            pooling: seeky_core::PoolingMode::None,
            normalize: false,
            metric: None,
            dimension: None,
            truncatable_to: Vec::new(),
            output_activation: activation,
        }
    }

    fn descriptor() -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: ModelRole::Sparse,
            id: "sparse/fixture".into(),
            revision: "r1".into(),
            component: "sparse".into(),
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

    fn encoder(limits: SparseLimits) -> OrtSparseEncoder {
        let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(64));
        OrtSparseEncoder::new(
            descriptor(),
            io(OutputActivation::Relu),
            None,
            tokenizer,
            Box::new(FakeRunner::sparse(ProviderKind::Cpu, Workload::Query, 32)),
            limits,
        )
    }

    // SPEC-0005-R14
    #[test]
    fn sparse_encoder_applies_activation_prunes_and_sorts() {
        let row = [-1.0, 0.0, 0.5, 2.0, 0.25];
        let vector = build_sparse_vector(
            &row,
            OutputActivation::Relu,
            SparseLimits {
                min_weight: 0.0,
                top_k: None,
            },
        )
        .expect("vector");
        assert_eq!(
            vector.entries,
            vec![(2, 0.5), (3, 2.0), (4, 0.25)],
            "negative and zero weights dropped, sorted by token id"
        );
        let top = build_sparse_vector(
            &row,
            OutputActivation::Relu,
            SparseLimits {
                min_weight: 0.0,
                top_k: Some(2),
            },
        )
        .expect("vector");
        assert_eq!(top.entries, vec![(2, 0.5), (3, 2.0)]);
        let pruned = build_sparse_vector(
            &row,
            OutputActivation::Relu,
            SparseLimits {
                min_weight: 0.4,
                top_k: None,
            },
        )
        .expect("vector");
        assert_eq!(pruned.entries, vec![(2, 0.5), (3, 2.0)]);
        let log1p =
            build_sparse_vector(&[1.0], OutputActivation::Log1pRelu, SparseLimits::default())
                .expect("vector");
        assert!((log1p.entries[0].1 - 2.0f32.ln()).abs() < 1e-6);
        assert!(
            build_sparse_vector(&[f32::NAN], OutputActivation::None, SparseLimits::default())
                .is_err()
        );
    }

    // SPEC-0005-R14
    #[test]
    fn sparse_output_is_sorted_positive_finite() {
        let encoder = encoder(SparseLimits::default());
        let mut state: u64 = 11;
        for _ in 0..32 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let text = format!("term{state} alpha beta gamma");
            let vector = encoder.encode_query(&text).expect("vector");
            assert!(vector.entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
            assert!(
                vector
                    .entries
                    .iter()
                    .all(|(_, weight)| weight.is_finite() && *weight > 0.0)
            );
            let passages = encoder
                .encode_passages(&[text.as_str()], &CancelToken::new())
                .expect("passages");
            assert_eq!(passages.len(), 1);
        }
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(matches!(
            encoder.encode_passages(&["a"], &cancel),
            Err(InferError::Cancelled)
        ));
        let _ = Metric::Cosine;
    }
}
