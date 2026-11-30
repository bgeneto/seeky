//! Engine-side capability wiring (SPEC-0013-R17, R18, R20, R21).
//!
//! The provisioner owns the capability value: it derives the states from the
//! installed set and the parity result, and emits exactly one
//! `CapabilityChanged` per transition through the sink it was opened with
//! (WP-6.2). The engine reads that value, tells the provisioner what
//! parity-on-load found, and hands it the forwarding sink the shell
//! implements. No v1 `Engine` method, `EngineStatus` field, or `EngineEvents`
//! method changes: the provisioner-owned sink is the only path for provisioning
//! events, and the public engine-level `Capabilities` surface is API v2
//! (SPEC-0013-R31).
//!
//! Filename and lexical search need no asset and are ready from the first
//! start ([ADR-0018](../../../docs/adr/0018-lexical-first-availability.md)),
//! so the engine reports them ready even when no provisioner is attached.

use std::sync::{Arc, RwLock};

use seeky_core::{
    ActiveModelDescriptor, CapabilityKind, CapabilityState, ProvisionCapabilities, SpaceRecipe,
};
use seeky_provision::{
    ProvisionEvent, ProvisionEventSink, ProvisionSnapshot, Provisioner, SemanticParity,
};
use seeky_store::GenerationSnapshot;

/// What an installation can do before any asset exists (SPEC-0013-R17).
///
/// Everything else is `Unavailable` until the provisioner derives it from a
/// verified installed set; semantic and rerank additionally need a passed
/// parity-on-load (SPEC-0005-R17).
#[must_use]
pub fn lexical_first_capabilities() -> ProvisionCapabilities {
    ProvisionCapabilities::new([
        (CapabilityKind::Filename, CapabilityState::Ready),
        (CapabilityKind::Lexical, CapabilityState::Ready),
    ])
}

/// What the engine needs from provisioning (SPEC-0013-R17, R18).
///
/// Implemented by [`seeky_provision::Provisioner`] and by test fakes. The
/// engine never invents a capability state: it reads this value and reports
/// the parity result back, so the provisioner stays the single source of truth
/// and of the transition events.
pub trait ProvisionStatusSource: Send + Sync + 'static {
    /// The current capability value (R18).
    fn capabilities(&self) -> ProvisionCapabilities;
    /// Report parity-on-load for the installed semantic assets
    /// (SPEC-0005-R17, SPEC-0013-R17).
    fn set_semantic_parity(&self, parity: SemanticParity);
    /// The capability value plus path-free installed coverage (R17-R19).
    ///
    /// The default keeps the capability value and reports no coverage, so a
    /// test double that only knows capabilities stays valid; the real
    /// [`Provisioner`] overrides it with its installed set.
    fn snapshot(&self) -> ProvisionSnapshot {
        ProvisionSnapshot {
            capabilities: self.capabilities(),
            coverage: Vec::new(),
        }
    }
}

impl ProvisionStatusSource for Provisioner {
    fn capabilities(&self) -> ProvisionCapabilities {
        Provisioner::capabilities(self)
    }

    fn set_semantic_parity(&self, parity: SemanticParity) {
        Provisioner::set_semantic_parity(self, parity);
    }

    fn snapshot(&self) -> ProvisionSnapshot {
        Provisioner::snapshot(self)
    }
}

/// The link between the engine, the provisioner, and the shell's sink
/// (SPEC-0013-R17, R18).
///
/// The shell creates one, hands [`ProvisioningLink::sink`] to
/// `Provisioner::with_sink`, attaches the open provisioner, and attaches the
/// link to the engine. Every provisioning event the provisioner emits is then
/// forwarded to the shell unchanged, exactly once, and the engine reads the
/// same capability value the shell sees.
pub struct ProvisioningLink {
    sink: Arc<dyn ProvisionEventSink>,
    source: RwLock<Option<Arc<dyn ProvisionStatusSource>>>,
}

impl ProvisioningLink {
    /// A link that forwards to `sink`.
    #[must_use]
    pub fn new(sink: Arc<dyn ProvisionEventSink>) -> Self {
        Self {
            sink,
            source: RwLock::new(None),
        }
    }

    /// The provisioner-owned sink to hand to `Provisioner::with_sink`.
    #[must_use]
    pub fn sink(self: &Arc<Self>) -> Arc<dyn ProvisionEventSink> {
        Arc::clone(self) as Arc<dyn ProvisionEventSink>
    }

    /// Attach the open provisioner.
    pub fn attach(&self, source: Arc<dyn ProvisionStatusSource>) {
        if let Ok(mut slot) = self.source.write() {
            *slot = Some(source);
        }
    }

    /// The current capability value, or the lexical-first default when no
    /// provisioner is attached yet.
    #[must_use]
    pub fn capabilities(&self) -> ProvisionCapabilities {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.capabilities()))
            .unwrap_or_else(lexical_first_capabilities)
    }

    /// The capability value plus path-free installed coverage, or the
    /// lexical-first default with no coverage when no provisioner is attached
    /// (SPEC-0013-R17-R19).
    #[must_use]
    pub fn snapshot(&self) -> ProvisionSnapshot {
        self.source
            .read()
            .ok()
            .and_then(|source| source.as_ref().map(|source| source.snapshot()))
            .unwrap_or_else(|| ProvisionSnapshot {
                capabilities: lexical_first_capabilities(),
                coverage: Vec::new(),
            })
    }

    /// Report parity-on-load to the attached provisioner. A link with no
    /// provisioner has nothing to tell.
    pub fn report_semantic_parity(&self, parity: SemanticParity) {
        if let Ok(source) = self.source.read()
            && let Some(source) = source.as_ref()
        {
            source.set_semantic_parity(parity);
        }
    }
}

impl ProvisionEventSink for ProvisioningLink {
    fn send(&self, event: ProvisionEvent) {
        self.sink.send(event);
    }
}

/// Canonical key of the model's text embedding space, when it declares one
/// (SPEC-0013-R20).
#[must_use]
pub fn model_space_key(descriptor: &ActiveModelDescriptor) -> Option<String> {
    let space: SpaceRecipe = descriptor.space_recipe(seeky_store::TEXT_INPUT_RECIPE_VERSION)?;
    seeky_store::space_key(&space).ok()
}

/// Whether the loaded model may answer a dense query for the active generation
/// (SPEC-0013-R20).
///
/// The generation's recipe names one embedding space; a model that declares no
/// space, or a different one, never contributes a dense query vector. Search
/// then returns filename and lexical results instead of comparing vectors from
/// two spaces (ADR-0019, ADR-0023).
#[must_use]
pub fn model_matches_generation(
    descriptor: &ActiveModelDescriptor,
    generation: Option<&GenerationSnapshot>,
) -> bool {
    let Some(generation) = generation else {
        return false;
    };
    match (model_space_key(descriptor), generation.space_key.as_deref()) {
        (Some(model), Some(active)) => model == active,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A sink that keeps the events, for tests.
    #[derive(Default)]
    struct RecordingSink(Mutex<Vec<ProvisionEvent>>);

    impl RecordingSink {
        fn events(&self) -> Vec<ProvisionEvent> {
            self.0.lock().expect("sink lock").clone()
        }
    }

    impl ProvisionEventSink for RecordingSink {
        fn send(&self, event: ProvisionEvent) {
            self.0.lock().expect("sink lock").push(event);
        }
    }

    fn descriptor(space_id: Option<&str>) -> ActiveModelDescriptor {
        ActiveModelDescriptor {
            role: seeky_core::ModelRole::Embedding,
            id: "fake-embedder".into(),
            revision: "test".into(),
            component: "text".into(),
            modality: seeky_core::Modality::Text,
            variant_id: "fake".into(),
            precision: seeky_core::Precision::Fp32,
            provider: seeky_core::ProviderKind::Cpu,
            dimension: Some(4),
            space_id: space_id.map(str::to_string),
            parity_group: Some("pg-fake".into()),
            tokenizer_revision: Some("fake-tokenizer".into()),
            preprocessing: "fake".into(),
            sha256: "0".repeat(64),
        }
    }

    fn generation(space_key: Option<&str>) -> GenerationSnapshot {
        GenerationSnapshot {
            generation: seeky_core::GenerationId(1),
            channel: seeky_core::ChannelId::text(),
            lexical: seeky_store::Retriever::Absent,
            filename: seeky_store::Retriever::Absent,
            vectors: Vec::new(),
            space_key: space_key.map(str::to_string),
            recipe_key: "rk".into(),
        }
    }

    // SPEC-0013-R17: filename and lexical are ready before any asset.
    #[test]
    fn lexical_first_capabilities_are_ready_without_assets() {
        let capabilities = lexical_first_capabilities();
        assert!(capabilities.is_ready(CapabilityKind::Filename));
        assert!(capabilities.is_ready(CapabilityKind::Lexical));
        assert_eq!(
            capabilities.state(CapabilityKind::Semantic),
            &CapabilityState::Unavailable
        );
        assert!(!capabilities.is_ready(CapabilityKind::Npu));
    }

    // SPEC-0013-R18: an unattached link reports lexical-first and drops no
    // event silently.
    #[test]
    fn unattached_link_reports_lexical_first_and_forwards_events() {
        let sink = Arc::new(RecordingSink::default());
        let link = Arc::new(ProvisioningLink::new(sink.clone()));
        assert!(link.capabilities().is_ready(CapabilityKind::Lexical));
        link.report_semantic_parity(SemanticParity::Passed);
        assert!(
            sink.events().is_empty(),
            "no provisioner, nothing to report"
        );

        let event = ProvisionEvent::CapabilityChanged {
            kind: CapabilityKind::Semantic,
            state: CapabilityState::Ready,
        };
        link.send(event.clone());
        assert_eq!(sink.events(), vec![event]);
    }

    /// A source that records the parity it was told.
    struct ParitySource {
        capabilities: ProvisionCapabilities,
        parity: Mutex<Option<SemanticParity>>,
    }

    impl ProvisionStatusSource for ParitySource {
        fn capabilities(&self) -> ProvisionCapabilities {
            self.capabilities.clone()
        }

        fn set_semantic_parity(&self, parity: SemanticParity) {
            *self.parity.lock().expect("parity lock") = Some(parity);
        }
    }

    // SPEC-0013-R18: the link reads the attached source and reports parity to
    // it, so the provisioner stays the single owner of the value.
    #[test]
    fn attached_link_reads_the_source_and_reports_parity() {
        let sink = Arc::new(RecordingSink::default());
        let link = Arc::new(ProvisioningLink::new(sink));
        let capabilities = ProvisionCapabilities::new([
            (CapabilityKind::Filename, CapabilityState::Ready),
            (CapabilityKind::Lexical, CapabilityState::Ready),
            (CapabilityKind::Semantic, CapabilityState::Provisioning),
        ]);
        let source = Arc::new(ParitySource {
            capabilities: capabilities.clone(),
            parity: Mutex::new(None),
        });
        link.attach(source.clone());
        assert_eq!(link.capabilities(), capabilities);
        link.report_semantic_parity(SemanticParity::Passed);
        assert_eq!(
            *source.parity.lock().expect("parity lock"),
            Some(SemanticParity::Passed)
        );
    }

    // SPEC-0013-R20: a model whose space differs from the recipe's never
    // serves a dense query.
    #[test]
    fn model_matches_only_the_recipe_it_names() {
        let active = generation(Some(
            model_space_key(&descriptor(Some("fake/test")))
                .as_deref()
                .expect("key"),
        ));
        assert!(model_matches_generation(
            &descriptor(Some("fake/test")),
            Some(&active)
        ));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/other")),
            Some(&active)
        ));
        assert!(!model_matches_generation(&descriptor(None), Some(&active)));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/test")),
            Some(&generation(None))
        ));
        assert!(!model_matches_generation(
            &descriptor(Some("fake/test")),
            None
        ));
    }
}
