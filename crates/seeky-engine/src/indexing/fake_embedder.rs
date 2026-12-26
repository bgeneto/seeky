//! A stand-in text embedder for the tests of the engine and of `seeky-bench`:
//! text recognition runs in the semantic lane, which needs a text model.

use seeky_core::{
    ActiveModelDescriptor, CancelToken, GovernorHint, InferError, Modality, ModelRole, Precision,
    ProviderKind, TaggedVector, TextEmbedder,
};
use std::sync::Arc;

const DIMENSION: usize = 8;

/// Vectors that depend on the text, so that the dense channel has an order.
pub struct ByteEmbedder(ActiveModelDescriptor);

impl ByteEmbedder {
    /// The embedder, ready to install.
    #[must_use]
    pub fn new_shared() -> Arc<Self> {
        Self::of_space("fake/measurement")
    }

    /// The same with another space of vectors: another model for an index.
    #[must_use]
    pub fn of_space(space: &str) -> Arc<Self> {
        Arc::new(Self(ActiveModelDescriptor {
            role: ModelRole::Embedding,
            id: "fake-measurement".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: Modality::Text,
            variant_id: "fake".into(),
            precision: Precision::Fp32,
            provider: ProviderKind::Cpu,
            dimension: Some(8),
            space_id: Some(space.into()),
            parity_group: Some("pg-fake-measurement".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        }))
    }

    fn vector(&self, text: &str) -> TaggedVector {
        let mut values = vec![0.0_f32; DIMENSION];
        for (index, byte) in text.bytes().enumerate() {
            values[index % DIMENSION] += f32::from(byte % 32);
        }
        let norm = values.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        values.iter_mut().for_each(|x| *x /= norm);
        TaggedVector {
            space_id: self.0.space_id.clone().unwrap_or_default(),
            parity_group: self.0.parity_group.clone(),
            modality: Modality::Text,
            values,
        }
    }
}

impl TextEmbedder for ByteEmbedder {
    fn descriptor(&self) -> &ActiveModelDescriptor {
        &self.0
    }
    fn dimension(&self) -> u32 {
        8
    }
    fn embed_query(&self, text: &str) -> Result<TaggedVector, InferError> {
        Ok(self.vector(text))
    }
    fn embed_passages(
        &self,
        passages: &[&str],
        _cancel: &CancelToken,
    ) -> Result<Vec<TaggedVector>, InferError> {
        Ok(passages.iter().map(|text| self.vector(text)).collect())
    }
    fn apply_governor_hint(&self, _hint: GovernorHint) -> Result<(), InferError> {
        Ok(())
    }
}
