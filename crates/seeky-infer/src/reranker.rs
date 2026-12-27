//! Cross-encoder reranker: micro-batched, cancellable, fail-open
//! (SPEC-0005-R13, ADR-0027).

use crate::Result;
use crate::manifest::ParityRecord;
use crate::session::{NamedTensor, SessionRunner};
use crate::tokens::{TokenizerBackend, pad_batch, prompt_for, with_prompt};
use seeky_core::{
    ActiveModelDescriptor, CancelToken, ComponentIo, CrossEncoderReranker, InferError,
    OutputActivation, PromptTemplates, ProviderKind, RerankOptions, TensorRole,
};
use std::sync::{Arc, Mutex};

/// What looking for a reranker pack at a directory found (WP-4.8).
///
/// A deployment that never installed the pack, and a directory that holds
/// some other model, are typed no-ops rather than errors: the search path
/// keeps its previous ordering and reports `Skipped { NoModel }`
/// (SPEC-0010-R48), so a missing or stale pack never fails a search.
pub enum RerankPackLoad {
    /// The directory holds no `model.json` (or does not exist).
    NoManifest,
    /// The manifest declares no cross-encoder component (for example an
    /// embedder pack named by mistake).
    NotAReranker,
    /// A loaded cross-encoder whose parity-on-load check passed.
    Loaded(Arc<dyn CrossEncoderReranker>),
}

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
        encoded.type_ids.truncate(max_tokens);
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

    /// CPU once the session fell back at run time, so diagnostics never report
    /// a WebGPU reranker that is serving on CPU (SPEC-0012-R62).
    fn active_provider(&self) -> ProviderKind {
        if self.descriptor.provider != ProviderKind::Cpu
            && self
                .session
                .lock()
                .is_ok_and(|session| session.serving_cpu_fallback())
        {
            return ProviderKind::Cpu;
        }
        self.descriptor.provider
    }

    fn output_activation(&self) -> OutputActivation {
        self.io.output_activation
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
        // Encode and sort by token length so micro-batches pack similar-length
        // pairs together and avoid padding short pairs to the longest passage.
        let mut indexed: Vec<(usize, crate::tokens::Encoded)> = Vec::with_capacity(limit);
        for (index, passage) in passages[..limit].iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            indexed.push((index, self.encode_pair(query, passage, max_tokens)?));
        }
        indexed.sort_by_key(|(index, encoding)| (encoding.len(), *index));

        let mut scores = vec![0.0f32; limit];
        for chunk in indexed.chunks(micro_batch) {
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let encodings: Vec<crate::tokens::Encoded> =
                chunk.iter().map(|(_, encoding)| encoding.clone()).collect();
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
                        padded.type_ids.clone(),
                    )),
                    _ => {}
                }
            }
            let mut session = self.session.lock().map_err(|_| poisoned(self.provider()))?;
            // Another search can have held the session for a long time
            // (SPEC-0002-R83).
            if cancel.is_cancelled() {
                return Err(InferError::Cancelled);
            }
            let outputs = session.run(&inputs, &self.io.outputs)?;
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
            for ((original_index, _), value) in chunk.iter().zip(values) {
                if !value.is_finite() {
                    return Err(InferError::NonFiniteOutput);
                }
                scores[*original_index] = self.io.output_activation.apply(value);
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

    // SPEC-0010-R91
    #[test]
    fn the_reranker_says_the_activation_of_its_manifest() {
        for activation in [OutputActivation::None, OutputActivation::Sigmoid] {
            let mut io = io();
            io.output_activation = activation;
            let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(64));
            let session = Box::new(FailOnce {
                calls: AtomicUsize::new(0),
            });
            let reranker = OrtCrossEncoderReranker::new(descriptor(), io, None, tokenizer, session);
            assert_eq!(reranker.output_activation(), activation);
        }
    }

    /// Fake whose first call fails, later calls succeed.
    struct FailOnce {
        calls: AtomicUsize,
    }

    impl SessionRunner for FailOnce {
        fn run(
            &mut self,
            inputs: &[NamedTensor],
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

    /// Cancels its token while the batch is padded, which is after the last
    /// look before the wait for the session.
    struct CancelsWhilePadding {
        inner: FakeTokenizer,
        cancel: CancelToken,
    }

    impl TokenizerBackend for CancelsWhilePadding {
        fn encode_single(&self, text: &str) -> Result<crate::tokens::Encoded> {
            self.inner.encode_single(text)
        }

        fn encode_pair(&self, query: &str, passage: &str) -> Result<crate::tokens::Encoded> {
            self.inner.encode_pair(query, passage)
        }

        fn decode(&self, ids: &[u32]) -> Result<String> {
            self.inner.decode(ids)
        }

        fn pad_id(&self) -> u32 {
            self.cancel.cancel();
            self.inner.pad_id()
        }

        fn padding_side(&self) -> seeky_core::PaddingSide {
            self.inner.padding_side()
        }

        fn max_tokens(&self) -> u32 {
            self.inner.max_tokens()
        }
    }

    // SPEC-0002-R83
    #[test]
    fn a_reranker_that_was_cancelled_while_it_waited_makes_no_call() {
        let cancel = CancelToken::new();
        let tokenizer = Arc::new(CancelsWhilePadding {
            inner: FakeTokenizer::new(64),
            cancel: cancel.clone(),
        });
        let fake = FakeRunner::logits(ProviderKind::Cpu, Workload::Query);
        let calls = Arc::clone(&fake.calls);
        let reranker =
            OrtCrossEncoderReranker::new(descriptor(), io(), None, tokenizer, Box::new(fake));
        let options = RerankOptions {
            max_pairs: 1,
            max_pair_tokens: 64,
            micro_batch_size: 1,
        };

        let scored = reranker.score_pairs("query", &["a"], options, &cancel);

        assert!(matches!(scored, Err(InferError::Cancelled)), "{scored:?}");
        assert!(calls.lock().expect("calls").is_empty());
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

    /// Manifest value of a test-only cross-encoder pack, plus the parity line
    /// whose expected logit matches `FakeRunner::scripted`.
    fn rerank_manifest_value(expected_logit: f32) -> (serde_json::Value, String) {
        use sha2::Digest;

        let parity = format!(
            "{}\n",
            serde_json::json!({
                "id": "p0",
                "kind": "pair",
                "query": "hello world",
                "passage": "hello passage",
                "expected_logit": expected_logit,
            })
        );
        let mut value = crate::test_support::base_manifest_value();
        value["id"] = serde_json::json!("rerank/fixture");
        value["role"] = serde_json::json!("rerank");
        value["space_id"] = serde_json::Value::Null;
        value["default_channel"] = serde_json::Value::Null;
        let component = &mut value["components"][0];
        component["name"] = serde_json::json!("cross_encoder");
        component["io"] = serde_json::json!({
            "inputs": [
                {"name": "input_ids", "dtype": "i64", "role": "input_ids"},
                {"name": "attention_mask", "dtype": "i64", "role": "attention_mask"}
            ],
            "outputs": [{"name": "logits", "dtype": "f32", "role": "logits"}],
            "pooling": "none",
            "normalize": false,
            "metric": null,
            "dimension": null,
            "truncatable_to": [],
            "output_activation": "none"
        });
        component["prompts"] = serde_json::Value::Null;
        component["tokenizer"]["max_tokens"] = serde_json::json!(512);
        component["tokenizer"]["pair_format"] = serde_json::json!("tokenizer_pair");
        component["parity"]["metric"] = serde_json::json!("logit_delta");
        component["parity"]["load_check_tolerance"] = serde_json::json!(0.01);
        component["parity"]["thresholds"] = serde_json::json!({
            "min_mean_cosine": null,
            "min_neighbor_recall_at_100": null,
            "max_ndcg10_drop_points": null,
            "min_kendall_tau_b": 0.95,
            "max_cer_delta_points": null,
            "min_cross_modal_recall_at_10": null
        });
        component["parity"]["vectors_file"] = serde_json::json!({
            "path": "parity_text.jsonl",
            "bytes": parity.len(),
            "sha256": format!("{:x}", sha2::Sha256::digest(parity.as_bytes())),
        });
        serde_json::from_value::<seeky_core::ModelManifest>(value.clone())
            .expect("the fixture manifest matches the v1 schema");
        (value, parity)
    }

    /// A registry whose sessions score every pair with `expected_logit`.
    fn rerank_registry(
        root: &crate::test_support::TestDir,
        expected_logit: f32,
    ) -> crate::runtime::ModelRegistry {
        recording_rerank_registry(root, expected_logit).0
    }

    /// The registry, and what it asked for each session.
    fn recording_rerank_registry(
        root: &crate::test_support::TestDir,
        expected_logit: f32,
    ) -> (
        crate::runtime::ModelRegistry,
        Arc<std::sync::Mutex<Vec<crate::session::SessionSpec>>>,
    ) {
        use crate::session::SessionSpec;
        use crate::tokens::TokenizerFactory;

        struct FakeTokenizerFactory(Arc<FakeTokenizer>);

        impl TokenizerFactory for FakeTokenizerFactory {
            fn create(
                &self,
                _spec: &seeky_core::TokenizerSpec,
                _path: &std::path::Path,
            ) -> Result<Arc<dyn TokenizerBackend>> {
                Ok(self.0.clone())
            }
        }

        let tokenizer: Arc<FakeTokenizer> = Arc::new(FakeTokenizer::new(512));
        let factory = crate::fake::FakeFactory::new(move |_spec: &SessionSpec| {
            Ok(Box::new(FakeRunner::scripted(
                ProviderKind::Cpu,
                Workload::Query,
                vec![vec![expected_logit]],
                vec![1, 1],
            )))
        });
        let specs = Arc::clone(&factory.specs);
        let registry = crate::runtime::ModelRegistry::with_factory(
            root.path().join("cache"),
            Arc::new(seeky_core::NoopEventSink),
            Arc::new(factory),
            Arc::new(FakeTokenizerFactory(tokenizer)),
        );
        (registry, specs)
    }

    // SPEC-0010-R48: a deployment without a reranker pack is a typed no-op.
    #[test]
    fn rerank_pack_without_manifest_is_a_typed_no_op() {
        let root = crate::test_support::TestDir::new("rerank-pack-absent");
        let registry = rerank_registry(&root, 0.5);
        let config = seeky_core::SessionConfig::default();

        let empty = root.path().join("empty");
        std::fs::create_dir_all(&empty).expect("empty dir");
        assert!(matches!(
            registry.load_rerank_pack(&empty, &config),
            Ok(RerankPackLoad::NoManifest)
        ));

        let missing = root.path().join("missing");
        assert!(matches!(
            registry.load_rerank_pack(&missing, &config),
            Ok(RerankPackLoad::NoManifest)
        ));
    }

    // SPEC-0010-R48: a stale path to a non-reranker pack is a typed no-op.
    #[test]
    fn rerank_pack_with_an_embedding_manifest_is_not_a_reranker() {
        let root = crate::test_support::TestDir::new("rerank-pack-wrong-role");
        let registry = rerank_registry(&root, 0.5);
        let embed = crate::test_support::write_model_dir(
            &root,
            "embed",
            &crate::test_support::base_manifest_json(),
        );
        assert!(matches!(
            registry.load_rerank_pack(&embed, &seeky_core::SessionConfig::default()),
            Ok(RerankPackLoad::NotAReranker)
        ));
    }

    // SPEC-0007-R77: the reranker serves searches only, so the plan of the
    // indexing never reaches it.
    #[test]
    fn query_threads_are_never_placed() {
        let root = crate::test_support::TestDir::new("rerank-unplaced");
        let (registry, specs) = recording_rerank_registry(&root, 0.5);
        let (value, parity) = rerank_manifest_value(0.5);
        let manifest = serde_json::to_string_pretty(&value).expect("manifest json");
        let dir = crate::test_support::write_model_dir(&root, "rerank", &manifest);
        std::fs::write(dir.join("parity_text.jsonl"), parity).expect("parity");
        let config = seeky_core::SessionConfig {
            indexing_intra_op_threads: 3,
            indexing_placement: seeky_core::ThreadPlacement {
                cores: seeky_core::CoreChoice::Efficient,
                quality: seeky_core::ThreadQuality::Eco,
                cpu_sets: false,
            },
            ..seeky_core::SessionConfig::default()
        };
        assert!(matches!(
            registry.load_rerank_pack(&dir, &config),
            Ok(RerankPackLoad::Loaded(_))
        ));
        let specs = specs.lock().expect("specs");
        assert!(!specs.is_empty());
        for spec in specs.iter() {
            assert_eq!(spec.placement, seeky_core::ThreadPlacement::default());
            assert_eq!(spec.intra_op_threads, config.query_intra_op_threads);
        }
    }

    // SPEC-0005-R13, SPEC-0010-R48: the construction path loads a declared
    // cross-encoder and it scores pairs.
    #[test]
    fn rerank_pack_loads_a_declared_cross_encoder() {
        let root = crate::test_support::TestDir::new("rerank-pack-loads");
        let registry = rerank_registry(&root, 0.5);
        let (value, parity) = rerank_manifest_value(0.5);
        let manifest = serde_json::to_string_pretty(&value).expect("manifest json");
        let dir = crate::test_support::write_model_dir(&root, "rerank", &manifest);
        std::fs::write(dir.join("parity_text.jsonl"), parity).expect("parity");

        let loaded = registry
            .load_rerank_pack(&dir, &seeky_core::SessionConfig::default())
            .expect("pack");
        let RerankPackLoad::Loaded(reranker) = loaded else {
            panic!("the pack declares a cross-encoder");
        };
        assert_eq!(reranker.descriptor().role, ModelRole::Rerank);
        assert_eq!(
            reranker
                .score_pairs(
                    "hello world",
                    &["hello passage"],
                    RerankOptions {
                        max_pairs: 1,
                        max_pair_tokens: 8,
                        micro_batch_size: 1,
                    },
                    &CancelToken::new(),
                )
                .expect("scores"),
            vec![0.5]
        );
    }

    // SPEC-0002-R42: a pack is described without a session as the model that it
    // loads, and a folder without a reranker has no description.
    #[test]
    fn rerank_pack_is_described_as_the_model_it_loads() {
        let root = crate::test_support::TestDir::new("rerank-pack-described");
        let registry = rerank_registry(&root, 0.5);
        let config = seeky_core::SessionConfig::default();
        let describe = |dir: &std::path::Path| {
            crate::describe_rerank_pack(dir, config.provider_policy, &config).expect("readable")
        };
        let (value, parity) = rerank_manifest_value(0.5);
        let manifest = serde_json::to_string_pretty(&value).expect("manifest json");
        let dir = crate::test_support::write_model_dir(&root, "rerank", &manifest);
        std::fs::write(dir.join("parity_text.jsonl"), parity).expect("parity");
        let RerankPackLoad::Loaded(reranker) =
            registry.load_rerank_pack(&dir, &config).expect("pack")
        else {
            panic!("the pack declares a cross-encoder");
        };
        assert_eq!(describe(&dir).as_ref(), Some(reranker.descriptor()));

        let embed = crate::test_support::write_model_dir(
            &root,
            "embed",
            &crate::test_support::base_manifest_json(),
        );
        assert_eq!(describe(&embed), None);
        assert_eq!(describe(&root.path().join("missing")), None);
    }

    // SPEC-0005-R17: a CPU parity failure is a typed error, never a silent
    // wrong-score session.
    #[test]
    fn rerank_pack_parity_failure_is_a_typed_error() {
        let root = crate::test_support::TestDir::new("rerank-pack-parity");
        let registry = rerank_registry(&root, 0.0);
        let (value, parity) = rerank_manifest_value(5.0);
        let manifest = serde_json::to_string_pretty(&value).expect("manifest json");
        let dir = crate::test_support::write_model_dir(&root, "rerank", &manifest);
        std::fs::write(dir.join("parity_text.jsonl"), parity).expect("parity");
        assert!(matches!(
            registry.load_rerank_pack(&dir, &seeky_core::SessionConfig::default()),
            Err(InferError::ParityFailed { .. })
        ));
    }
}
