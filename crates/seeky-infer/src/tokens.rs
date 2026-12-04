//! Tokenizer abstraction and manifest-driven prompt formatting (SPEC-0005-R5).
//!
//! The real backend wraps the `tokenizers` crate; tests use a deterministic
//! whitespace tokenizer so every requirement is proven hardware-free.

use crate::Result;
use seeky_core::{InferError, PaddingSide, PromptTemplates, TokenizerErrorKind, TokenizerSpec};
use std::sync::Arc;

/// One encoded input: unpadded, truncated to `max_tokens`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Encoded {
    pub ids: Vec<u32>,
    pub mask: Vec<u32>,
    pub type_ids: Vec<u32>,
}

impl Encoded {
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }
}

/// A padded batch ready for the graph.
#[derive(Clone, Debug)]
pub(crate) struct PaddedBatch {
    pub ids: Vec<i64>,
    pub mask: Vec<i64>,
    pub type_ids: Vec<i64>,
    pub len: usize,
    pub batch: usize,
}

/// Right/left-pad encodings into a fixed `width`, truncating longer rows and
/// returning how many tokens were cut (SPEC-0005-R18).
pub(crate) fn pad_batch_to(
    encodings: &[Encoded],
    pad_id: u32,
    side: PaddingSide,
    width: usize,
) -> (PaddedBatch, usize) {
    let width = width.max(1);
    let batch = encodings.len();
    let mut ids = Vec::with_capacity(batch * width);
    let mut mask = Vec::with_capacity(batch * width);
    let mut type_ids = Vec::with_capacity(batch * width);
    let mut truncated = 0usize;
    for encoding in encodings {
        let keep = encoding.len().min(width);
        truncated += encoding.len().saturating_sub(width);
        let padding = width.saturating_sub(keep);
        if side == PaddingSide::Right {
            ids.extend(encoding.ids[..keep].iter().map(|value| i64::from(*value)));
            ids.extend(std::iter::repeat_n(i64::from(pad_id), padding));
            mask.extend(encoding.mask[..keep].iter().map(|value| i64::from(*value)));
            mask.extend(std::iter::repeat_n(0, padding));
            type_ids.extend(
                encoding.type_ids[..keep]
                    .iter()
                    .map(|value| i64::from(*value)),
            );
            type_ids.extend(std::iter::repeat_n(0, padding));
        } else {
            ids.extend(std::iter::repeat_n(i64::from(pad_id), padding));
            ids.extend(encoding.ids[..keep].iter().map(|value| i64::from(*value)));
            mask.extend(std::iter::repeat_n(0, padding));
            mask.extend(encoding.mask[..keep].iter().map(|value| i64::from(*value)));
            type_ids.extend(std::iter::repeat_n(0, padding));
            type_ids.extend(
                encoding.type_ids[..keep]
                    .iter()
                    .map(|value| i64::from(*value)),
            );
        }
    }
    (
        PaddedBatch {
            ids,
            mask,
            type_ids,
            len: width,
            batch,
        },
        truncated,
    )
}

/// Append zero-mask filler rows for a static batch bucket.
pub(crate) fn pad_batch_rows(batch: PaddedBatch, padded_rows: usize, pad_id: u32) -> PaddedBatch {
    if padded_rows == 0 {
        return batch;
    }
    let mut ids = Vec::with_capacity((batch.batch + padded_rows) * batch.len);
    let mut mask = Vec::with_capacity((batch.batch + padded_rows) * batch.len);
    let mut type_ids = Vec::with_capacity((batch.batch + padded_rows) * batch.len);
    ids.extend_from_slice(&batch.ids);
    mask.extend_from_slice(&batch.mask);
    type_ids.extend_from_slice(&batch.type_ids);
    ids.extend(std::iter::repeat_n(
        i64::from(pad_id),
        padded_rows * batch.len,
    ));
    mask.extend(std::iter::repeat_n(0, padded_rows * batch.len));
    type_ids.extend(std::iter::repeat_n(0, padded_rows * batch.len));
    PaddedBatch {
        ids,
        mask,
        type_ids,
        len: batch.len,
        batch: batch.batch + padded_rows,
    }
}

/// Turn unpadded encodings into right/left-padded tensors.
pub(crate) fn pad_batch(encodings: &[Encoded], pad_id: u32, side: PaddingSide) -> PaddedBatch {
    let len = encodings.iter().map(Encoded::len).max().unwrap_or(1).max(1);
    let batch = encodings.len();
    let mut ids = Vec::with_capacity(batch * len);
    let mut mask = Vec::with_capacity(batch * len);
    let mut type_ids = Vec::with_capacity(batch * len);
    for encoding in encodings {
        let padding = len.saturating_sub(encoding.len());
        if side == PaddingSide::Right {
            ids.extend(encoding.ids.iter().map(|value| i64::from(*value)));
            ids.extend(std::iter::repeat_n(i64::from(pad_id), padding));
            mask.extend(encoding.mask.iter().map(|value| i64::from(*value)));
            mask.extend(std::iter::repeat_n(0, padding));
            type_ids.extend(encoding.type_ids.iter().map(|value| i64::from(*value)));
            type_ids.extend(std::iter::repeat_n(0, padding));
        } else {
            ids.extend(std::iter::repeat_n(i64::from(pad_id), padding));
            ids.extend(encoding.ids.iter().map(|value| i64::from(*value)));
            mask.extend(std::iter::repeat_n(0, padding));
            mask.extend(encoding.mask.iter().map(|value| i64::from(*value)));
            type_ids.extend(std::iter::repeat_n(0, padding));
            type_ids.extend(encoding.type_ids.iter().map(|value| i64::from(*value)));
        }
    }
    PaddedBatch {
        ids,
        mask,
        type_ids,
        len,
        batch,
    }
}

/// Tokenizer capability used by the runtime.
pub(crate) trait TokenizerBackend: Send + Sync {
    fn encode_single(&self, text: &str) -> Result<Encoded>;
    fn encode_pair(&self, query: &str, passage: &str) -> Result<Encoded>;
    fn decode(&self, ids: &[u32]) -> Result<String>;
    fn pad_id(&self) -> u32;
    fn padding_side(&self) -> PaddingSide;
    fn max_tokens(&self) -> u32;
}

/// `tokenizers`-backed implementation configured entirely from the manifest.
pub(crate) struct RealTokenizer {
    tokenizer: tokenizers::Tokenizer,
    spec: TokenizerSpec,
}

impl RealTokenizer {
    pub(crate) fn load(path: &std::path::Path, spec: &TokenizerSpec) -> Result<Self> {
        let mut tokenizer =
            tokenizers::Tokenizer::from_file(path).map_err(|_| InferError::Tokenizer {
                kind: TokenizerErrorKind::Unreadable,
            })?;
        // Configure tokenizer truncation to the manifest budget so special
        // boundary tokens (`[SEP]` / `</s>`) are preserved instead of sliced off.
        let _ = tokenizer.with_truncation(Some(tokenizers::TruncationParams {
            max_length: spec.max_tokens as usize,
            ..Default::default()
        }));
        Ok(Self {
            tokenizer,
            spec: spec.clone(),
        })
    }

    fn truncate(&self, mut ids: Vec<u32>, mut mask: Vec<u32>, mut type_ids: Vec<u32>) -> Encoded {
        let limit = self.spec.max_tokens as usize;
        ids.truncate(limit);
        mask.truncate(limit);
        type_ids.truncate(limit);
        Encoded {
            ids,
            mask,
            type_ids,
        }
    }
}

impl TokenizerBackend for RealTokenizer {
    fn encode_single(&self, text: &str) -> Result<Encoded> {
        let encoding = self
            .tokenizer
            .encode(text, self.spec.add_special_tokens)
            .map_err(|_| InferError::Tokenizer {
                kind: TokenizerErrorKind::Encode,
            })?;
        Ok(self.truncate(
            encoding.get_ids().to_vec(),
            encoding.get_attention_mask().to_vec(),
            encoding.get_type_ids().to_vec(),
        ))
    }

    fn encode_pair(&self, query: &str, passage: &str) -> Result<Encoded> {
        let encoding = self
            .tokenizer
            .encode((query, passage), self.spec.add_special_tokens)
            .map_err(|_| InferError::Tokenizer {
                kind: TokenizerErrorKind::Encode,
            })?;
        Ok(self.truncate(
            encoding.get_ids().to_vec(),
            encoding.get_attention_mask().to_vec(),
            encoding.get_type_ids().to_vec(),
        ))
    }

    fn decode(&self, ids: &[u32]) -> Result<String> {
        self.tokenizer
            .decode(ids, true)
            .map_err(|_| InferError::Tokenizer {
                kind: TokenizerErrorKind::Decode,
            })
    }

    fn pad_id(&self) -> u32 {
        self.spec.pad_id
    }

    fn padding_side(&self) -> PaddingSide {
        self.spec.padding_side
    }

    fn max_tokens(&self) -> u32 {
        self.spec.max_tokens
    }
}

/// Loads tokenizer backends. Production reads `tokenizer.json`; tests inject a
/// deterministic fake.
pub(crate) trait TokenizerFactory: Send + Sync {
    fn create(
        &self,
        spec: &TokenizerSpec,
        path: &std::path::Path,
    ) -> Result<Arc<dyn TokenizerBackend>>;
}

/// Production tokenizer factory.
pub(crate) struct RealTokenizerFactory;

impl TokenizerFactory for RealTokenizerFactory {
    fn create(
        &self,
        spec: &TokenizerSpec,
        path: &std::path::Path,
    ) -> Result<Arc<dyn TokenizerBackend>> {
        Ok(Arc::new(RealTokenizer::load(path, spec)?))
    }
}

/// Append the workload prompt to a text (SPEC-0005-R5: query prompts only in
/// `embed_query`, passage prompts only in `embed_passages`).
pub(crate) fn with_prompt(prompt: Option<&str>, text: &str) -> String {
    match prompt {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}{text}"),
        _ => text.to_string(),
    }
}

/// Workload-specific prompt from a component's templates.
pub(crate) fn prompt_for(prompts: Option<&PromptTemplates>, query: bool) -> Option<&str> {
    let prompts = prompts?;
    if query {
        prompts.query.as_deref()
    } else {
        prompts.passage.as_deref()
    }
}

/// Deterministic whitespace tokenizer for hardware-free tests.
#[cfg(test)]
pub(crate) struct FakeTokenizer {
    pub(crate) pad_id: u32,
    pub(crate) side: PaddingSide,
    pub(crate) max_tokens: u32,
    pub(crate) bos_id: Option<u32>,
    pub(crate) eos_id: Option<u32>,
    pub(crate) pair_separator: u32,
    seen: std::sync::Mutex<Vec<String>>,
}

#[cfg(test)]
impl FakeTokenizer {
    pub(crate) fn new(max_tokens: u32) -> Self {
        Self {
            pad_id: 1,
            side: PaddingSide::Right,
            max_tokens,
            bos_id: Some(0),
            eos_id: Some(2),
            pair_separator: 3,
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn ids_for(&self, text: &str) -> Vec<u32> {
        let mut ids = Vec::new();
        if let Some(bos) = self.bos_id {
            ids.push(bos);
        }
        for word in text.split_whitespace() {
            let sum: u32 = word.bytes().map(u32::from).sum();
            ids.push(10 + (sum + word.len() as u32) % 4000);
        }
        if let Some(eos) = self.eos_id {
            ids.push(eos);
        }
        ids
    }

    fn remember(&self, text: &str) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.push(text.to_string());
        }
    }

    /// Texts passed to this tokenizer since construction.
    pub(crate) fn recorded(&self) -> Vec<String> {
        self.seen
            .lock()
            .map(|seen| seen.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
impl TokenizerBackend for FakeTokenizer {
    fn encode_single(&self, text: &str) -> Result<Encoded> {
        self.remember(text);
        let mut ids = self.ids_for(text);
        ids.truncate(self.max_tokens as usize);
        let len = ids.len();
        Ok(Encoded {
            ids,
            mask: vec![1; len],
            type_ids: vec![0; len],
        })
    }

    fn encode_pair(&self, query: &str, passage: &str) -> Result<Encoded> {
        self.remember(&format!("{query}\u{1f}{passage}"));
        let mut ids = self.ids_for(query);
        ids.push(self.pair_separator);
        let query_len = ids.len();
        let mut passage_ids = self.ids_for(passage);
        ids.append(&mut passage_ids);
        ids.truncate(self.max_tokens as usize);
        let len = ids.len();
        let mut type_ids = Vec::with_capacity(len);
        for index in 0..len {
            type_ids.push(if index < query_len { 0 } else { 1 });
        }
        Ok(Encoded {
            ids,
            mask: vec![1; len],
            type_ids,
        })
    }

    fn decode(&self, ids: &[u32]) -> Result<String> {
        Ok(ids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" "))
    }

    fn pad_id(&self) -> u32 {
        self.pad_id
    }

    fn padding_side(&self) -> PaddingSide {
        self.side
    }

    fn max_tokens(&self) -> u32 {
        self.max_tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_respects_side_and_length() {
        let encodings = vec![
            Encoded {
                ids: vec![5],
                mask: vec![1],
                type_ids: vec![0],
            },
            Encoded {
                ids: vec![6, 7, 8],
                mask: vec![1, 1, 1],
                type_ids: vec![0, 0, 1],
            },
        ];
        let right = pad_batch(&encodings, 1, PaddingSide::Right);
        assert_eq!(right.len, 3);
        assert_eq!(right.ids, vec![5, 1, 1, 6, 7, 8]);
        assert_eq!(right.mask, vec![1, 0, 0, 1, 1, 1]);
        let left = pad_batch(&encodings, 9, PaddingSide::Left);
        assert_eq!(left.ids, vec![9, 9, 5, 6, 7, 8]);
        assert_eq!(left.mask, vec![0, 0, 1, 1, 1, 1]);
    }

    #[test]
    fn prompts_only_concatenate_when_declared() {
        assert_eq!(with_prompt(Some("query: "), "x"), "query: x");
        assert_eq!(with_prompt(None, "x"), "x");
        assert_eq!(with_prompt(Some(""), "x"), "x");
    }
}
