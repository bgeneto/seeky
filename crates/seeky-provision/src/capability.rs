//! Capability states, their transitions, and semantic coverage
//! (SPEC-0013-R17, R18, R19, R21).
//!
//! The provisioner owns the capability *value*: it is derived from the
//! installed set plus the parity result the inference layer reports. Filename
//! and lexical search need no asset and are `Ready` from the first start
//! ([ADR-0018](../../docs/adr/0018-lexical-first-availability.md)); semantic and
//! rerank search need a verified runtime and model *and* a passed parity check
//! (SPEC-0005-R17); OCR and visual search need their pack; the NPU capability
//! belongs to the provider layer (SPEC-0012, WP-5.2).
//!
//! Exactly one `CapabilityChanged` event is emitted per transition, and none
//! when a recomputation produces the same value.

use seeky_core::{
    AssetClass, CapabilityFailure, CapabilityKind, CapabilityState, ProvisionCapabilities,
};

use crate::cache::ProvisionedMetadata;
use crate::events::{ProvisionEvent, ProvisionEventSink};

/// What the inference layer last reported about semantic parity-on-load
/// (SPEC-0005-R17).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum SemanticParity {
    /// Parity has not run yet in this process; semantic search is not usable.
    #[default]
    NotRun,
    /// Parity passed for the installed runtime, model, and provider.
    Passed,
    /// Parity failed; the capability is `Failed` with this reason.
    Failed(CapabilityFailure),
}

/// Derive the capability set from the installed assets and the parity result
/// (SPEC-0013-R17).
#[must_use]
pub fn derive_capabilities(
    metadata: &ProvisionedMetadata,
    parity: &SemanticParity,
) -> ProvisionCapabilities {
    let has = |class: AssetClass| metadata.has_class(class);
    let runtime = has(AssetClass::Runtime);
    let embedder = has(AssetClass::EmbeddingModel);
    let reranker = has(AssetClass::RerankerModel);

    let semantic = if !runtime || !embedder {
        CapabilityState::Unavailable
    } else {
        match parity {
            SemanticParity::NotRun => CapabilityState::Provisioning,
            SemanticParity::Passed => CapabilityState::Ready,
            SemanticParity::Failed(failure) => CapabilityState::Failed(failure.clone()),
        }
    };
    let rerank = if !reranker {
        CapabilityState::Unavailable
    } else {
        match parity {
            SemanticParity::NotRun => CapabilityState::Provisioning,
            SemanticParity::Passed => CapabilityState::Ready,
            SemanticParity::Failed(failure) => CapabilityState::Failed(failure.clone()),
        }
    };

    ProvisionCapabilities::new([
        // Filename and lexical search are available at install, before any
        // asset exists (SPEC-0013-R17, ADR-0018).
        (CapabilityKind::Filename, CapabilityState::Ready),
        (CapabilityKind::Lexical, CapabilityState::Ready),
        (CapabilityKind::Semantic, semantic),
        (CapabilityKind::Rerank, rerank),
        (
            CapabilityKind::Ocr,
            if has(AssetClass::OcrPack) {
                CapabilityState::Ready
            } else {
                CapabilityState::Unavailable
            },
        ),
        (
            CapabilityKind::Visual,
            if has(AssetClass::VisualPack) {
                CapabilityState::Ready
            } else {
                CapabilityState::Unavailable
            },
        ),
        // The NPU capability comes from the provider layer (SPEC-0012).
        (CapabilityKind::Npu, CapabilityState::Unavailable),
    ])
}

/// Every asset class, in the manifest's order, for the coverage snapshot.
const ASSET_CLASSES: [AssetClass; 7] = [
    AssetClass::Runtime,
    AssetClass::ExecutionProvider,
    AssetClass::EmbeddingModel,
    AssetClass::RerankerModel,
    AssetClass::OcrPack,
    AssetClass::VisualPack,
    AssetClass::Notices,
];

/// How many assets of one class are installed (SPEC-0013-R17, R19).
///
/// It carries a class, a count, and a boolean — never a path, an asset file
/// name, or a user identifier — so the engine can report provisioning coverage
/// without leaking anything.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClassCoverage {
    /// The asset class.
    pub class: AssetClass,
    /// Whether at least one asset of this class is installed.
    pub installed: bool,
    /// How many assets of this class are installed.
    pub assets: usize,
}

/// The provisioner's capability value plus its path-free installed coverage,
/// in one snapshot the engine consumes (SPEC-0013-R17-R19, R31).
#[derive(Clone, Debug, PartialEq)]
pub struct ProvisionSnapshot {
    /// The capability set, identical to [`derive_capabilities`].
    pub capabilities: ProvisionCapabilities,
    /// One row per asset class, in manifest order.
    pub coverage: Vec<ClassCoverage>,
}

/// Snapshot the capability value and the installed coverage of every class.
#[must_use]
pub fn snapshot(metadata: &ProvisionedMetadata, parity: &SemanticParity) -> ProvisionSnapshot {
    let coverage = ASSET_CLASSES
        .into_iter()
        .map(|class| {
            let assets = metadata
                .assets
                .iter()
                .filter(|asset| asset.class == class)
                .count();
            ClassCoverage {
                class,
                installed: assets > 0,
                assets,
            }
        })
        .collect();
    ProvisionSnapshot {
        capabilities: derive_capabilities(metadata, parity),
        coverage,
    }
}

/// The capability a failed or missing asset class would block, if any.
#[must_use]
pub fn capability_for_class(class: AssetClass) -> Option<CapabilityKind> {
    match class {
        AssetClass::Runtime | AssetClass::EmbeddingModel => Some(CapabilityKind::Semantic),
        AssetClass::RerankerModel => Some(CapabilityKind::Rerank),
        AssetClass::OcrPack => Some(CapabilityKind::Ocr),
        AssetClass::VisualPack => Some(CapabilityKind::Visual),
        AssetClass::ExecutionProvider | AssetClass::Notices => None,
    }
}

/// Emit one `CapabilityChanged` per transition and return the new value
/// (SPEC-0013-R18).
pub(crate) fn publish_transitions(
    previous: &ProvisionCapabilities,
    next: ProvisionCapabilities,
    sink: &dyn ProvisionEventSink,
) -> ProvisionCapabilities {
    for (kind, state) in &next.states {
        if previous.state(*kind) == state {
            continue;
        }
        sink.send(ProvisionEvent::CapabilityChanged {
            kind: *kind,
            state: state.clone(),
        });
    }
    next
}

/// Whether the given failure demotes only its own capability, leaving lexical
/// search available (SPEC-0013-R21).
#[must_use]
pub fn keeps_lexical_search(failure: &CapabilityFailure) -> bool {
    matches!(
        failure,
        CapabilityFailure::AssetMissing(_)
            | CapabilityFailure::AssetCorrupt(_)
            | CapabilityFailure::ParityRejected { .. }
            | CapabilityFailure::RepairRequired(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{InstalledAsset, ProvisionedMetadata};
    use crate::events::RecordingSink;
    use seeky_core::{AssetId, FileRole};

    fn asset(id: &str, class: AssetClass) -> InstalledAsset {
        InstalledAsset {
            id: AssetId(id.to_owned()),
            class,
            version: "1.0".to_owned(),
            files: vec![],
            installed_at_unix_s: 0,
        }
    }

    fn metadata(assets: Vec<InstalledAsset>) -> ProvisionedMetadata {
        ProvisionedMetadata {
            format: crate::cache::ASSET_CACHE_FORMAT,
            channel: "stable".to_owned(),
            manifest_id: "stable-1".to_owned(),
            manifest_sha256: [0x11; 32],
            assets,
            previous: None,
        }
    }

    // SPEC-0013-R17: filename and lexical search work before any asset.
    #[test]
    fn lexical_is_ready_before_any_asset() {
        let capabilities = derive_capabilities(&metadata(Vec::new()), &SemanticParity::NotRun);
        assert!(capabilities.is_ready(CapabilityKind::Filename));
        assert!(capabilities.is_ready(CapabilityKind::Lexical));
        assert_eq!(
            capabilities.state(CapabilityKind::Semantic),
            &CapabilityState::Unavailable
        );
        assert_eq!(
            capabilities.state(CapabilityKind::Ocr),
            &CapabilityState::Unavailable
        );
        assert!(!capabilities.is_ready(CapabilityKind::Npu));
    }

    // SPEC-0013-R17, R19: the snapshot carries the same capability value and
    // path-free per-class coverage.
    #[test]
    fn snapshot_reports_capabilities_and_path_free_coverage() {
        let installed = metadata(vec![
            asset("runtime/onnxruntime/1.22.0", AssetClass::Runtime),
            asset("embed/example/2026.12", AssetClass::EmbeddingModel),
        ]);
        let snap = snapshot(&installed, &SemanticParity::Passed);
        assert_eq!(
            snap.capabilities,
            derive_capabilities(&installed, &SemanticParity::Passed)
        );
        let embedding = snap
            .coverage
            .iter()
            .find(|row| row.class == AssetClass::EmbeddingModel)
            .expect("embedding coverage");
        assert!(embedding.installed);
        assert_eq!(embedding.assets, 1);
        let ocr = snap
            .coverage
            .iter()
            .find(|row| row.class == AssetClass::OcrPack)
            .expect("ocr coverage");
        assert!(!ocr.installed);
        assert_eq!(ocr.assets, 0);
        let text = format!("{snap:?}");
        assert!(!text.contains('\\'), "no path separator: {text}");
    }

    // SPEC-0013-R17: semantic needs verified assets and a passed parity check.
    #[test]
    fn semantic_requires_verified_assets_and_parity() {
        let installed = metadata(vec![
            asset("runtime/onnxruntime/1.22.0", AssetClass::Runtime),
            asset("embed/example/2026.12", AssetClass::EmbeddingModel),
        ]);
        assert_eq!(
            derive_capabilities(&installed, &SemanticParity::NotRun)
                .state(CapabilityKind::Semantic),
            &CapabilityState::Provisioning,
            "installed assets alone are not enough"
        );
        assert_eq!(
            derive_capabilities(&installed, &SemanticParity::Passed)
                .state(CapabilityKind::Semantic),
            &CapabilityState::Ready
        );
        let failed = derive_capabilities(
            &installed,
            &SemanticParity::Failed(CapabilityFailure::ParityRejected {
                provider: seeky_core::ProviderId::cpu(),
            }),
        );
        assert!(matches!(
            failed.state(CapabilityKind::Semantic),
            CapabilityState::Failed(CapabilityFailure::ParityRejected { .. })
        ));

        // A missing embedder is Unavailable even after a passed parity check.
        let runtime_only = metadata(vec![asset(
            "runtime/onnxruntime/1.22.0",
            AssetClass::Runtime,
        )]);
        assert_eq!(
            derive_capabilities(&runtime_only, &SemanticParity::Passed)
                .state(CapabilityKind::Semantic),
            &CapabilityState::Unavailable
        );
    }

    // SPEC-0013-R21: a failed asset demotes its capability, not lexical search.
    #[test]
    fn failed_asset_demotes_capability_and_keeps_lexical() {
        let sink = RecordingSink::default();
        let previous = derive_capabilities(
            &metadata(vec![
                asset("runtime/onnxruntime/1.22.0", AssetClass::Runtime),
                asset("embed/example/2026.12", AssetClass::EmbeddingModel),
            ]),
            &SemanticParity::Passed,
        );
        let mut next = previous.clone();
        let failure = CapabilityFailure::AssetCorrupt(AssetId("embed/example/2026.12".to_owned()));
        next.states
            .retain(|(kind, _)| *kind != CapabilityKind::Semantic);
        next.states.push((
            CapabilityKind::Semantic,
            CapabilityState::Failed(failure.clone()),
        ));

        let published = publish_transitions(&previous, next, &sink);
        assert!(published.is_ready(CapabilityKind::Lexical));
        assert!(published.is_ready(CapabilityKind::Filename));
        assert_eq!(sink.named("capability_changed").len(), 1);
        assert!(keeps_lexical_search(&failure));
        assert_eq!(
            capability_for_class(AssetClass::EmbeddingModel),
            Some(CapabilityKind::Semantic)
        );
        assert_eq!(capability_for_class(AssetClass::Notices), None);
    }

    // SPEC-0013-R18: one event per transition, and none for an unchanged set.
    #[test]
    fn capability_change_emits_one_event_per_transition() {
        let sink = RecordingSink::default();
        let installed = metadata(vec![
            asset("runtime/onnxruntime/1.22.0", AssetClass::Runtime),
            asset("embed/example/2026.12", AssetClass::EmbeddingModel),
        ]);
        let before = derive_capabilities(&installed, &SemanticParity::NotRun);
        let after = derive_capabilities(&installed, &SemanticParity::Passed);

        let _ = publish_transitions(&before, after.clone(), &sink);
        let events = sink.named("capability_changed");
        assert_eq!(events.len(), 1, "only semantic moved");
        match &events[0] {
            ProvisionEvent::CapabilityChanged { kind, state } => {
                assert_eq!(*kind, CapabilityKind::Semantic);
                assert!(state.is_ready());
                let text = format!("{kind:?} {state:?}");
                assert!(!text.contains("\\\\"));
                assert!(!text.contains('/'));
            }
            other => panic!("unexpected event {other:?}"),
        }
        sink.clear();
        let _ = publish_transitions(&after, after.clone(), &sink);
        assert!(sink.events().is_empty(), "an unchanged set emits nothing");
    }

    // SPEC-0013-R21: the repair offer names an asset ID, never a path.
    #[test]
    fn repair_offer_carries_the_asset_id_not_a_path() {
        let offer = crate::RepairOffer {
            asset: AssetId("embed/example/2026.12".to_owned()),
            failure: CapabilityFailure::RepairRequired(AssetId("embed/example/2026.12".to_owned())),
        };
        let text = format!("{} {}", offer.asset, offer.failure.as_str());
        assert!(text.contains("embed/example/2026.12"));
        assert!(!text.contains("assets/"));
        assert!(!text.contains('\\'));
        let _ = FileRole::Onnx;
    }
}
