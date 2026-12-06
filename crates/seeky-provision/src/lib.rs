//! Seeky provisioning: asset manifest, verification, selection, resumable
//! download, atomic install, the versioned cache, repair, and offline bundles
//! (SPEC-0013).
//!
//! WP-6.1 covers the manifest v2 schema, the manifest compiled into the build
//! (ADR-0042: no runtime manifest, key, or signature fetch), the
//! compatibility/default-set rules, and the byte budgets. WP-2.12 pins the
//! provisional default text embedder pack (ADR-0043) in the committed manifest.
//! WP-6.2 adds the download, install, cache, repair, and
//! bundle lanes, the capability value the engine exposes, and the provisioning
//! record. WP-6.5 adds the ADR-0022 licence gate for assets and dependencies
//! (SPEC-0013-R25) and the deterministic third-party notices document
//! (R26). WP-9.1 adds the non-shipping release-trust helper in
//! [`release_tool`] (SPEC-0015 §4.9): two additive `pub` items and a dev-only
//! example that let the Python release tool reuse this crate's verifier and
//! compile-time key set. The client never calls them, and they add no
//! dependency (SPEC-0015-R17, R29).
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and
//! 4.4). The crate depends on `seeky-core` and on no other internal crate; it
//! has no write-capable object-storage client and no publish credential
//! (SPEC-0013-R4).
//!
//! Everything that touches the network or the wall clock goes through a trait
//! ([`HttpTransport`], [`Clock`], [`Sleeper`], [`Jitter`], [`FreeSpaceProbe`]),
//! so the whole suite is hermetic. The real client is
//! [`UreqTransport`] behind the off-by-default `http` feature: `ureq` with
//! `native-tls-no-default`, which uses the operating system's trust store
//! (SChannel / Security Framework / OpenSSL) and deliberately omits ureq's own
//! bundled `webpki-root-certs` (CDLA-Permissive-2.0, not allowed by ADR-0022).
//! The default feature set never links a network stack.

mod bundle;
mod cache;
mod capability;
mod download;
mod error;
mod events;
#[cfg(test)]
mod fake;
#[cfg(test)]
mod fixture;
mod licensing;
mod manifest;
mod notices;
mod provision;
/// The non-shipping release-trust helper (SPEC-0015 §4.9). The module name and
/// the file name are both fixed by the spec: §4.9 names the `release_tool`
/// module, §4.7 names `src/trust_report.rs`, and `#[path]` keeps the two in
/// step without a second copy or a doc correction.
#[path = "trust_report.rs"]
pub mod release_tool;
mod resolver;
mod selection;
mod signature;
mod transport;
mod trusted;

pub use bundle::{BundleEntry, bundle_file_name, read_bundle, write_bundle};
pub use cache::{
    AssetPaths, BundleAssetRef, BundleRecord, InstalledAsset, InstalledFile, PreviousSet,
    ProvisionedMetadata,
};
pub use capability::{
    ClassCoverage, ProvisionSnapshot, SemanticParity, capability_for_class, derive_capabilities,
    keeps_lexical_search, snapshot,
};
pub use error::{
    BundleRejection, ManifestError, ManifestRejection, ProvisionError, ProvisionErrorKind,
    SignatureRejection,
};
pub use events::{ProvisionEvent, ProvisionEventSink, ProvisionOperation};
pub use licensing::{
    ALLOWED_SPDX, FORBIDDEN_LICENCE_PREFIXES, LicenseGate, LicenseRefusal, LicenseVerdict,
    REVIEW_REQUIRED_LICENCE_PREFIXES, REVIEWED_LICENCE_EXCEPTIONS, classify_expression,
};
pub use manifest::{
    check_app_compatibility, is_contained_relative, parse_manifest, validate_manifest,
};
pub use notices::{
    NoticesError, NoticesViolation, build_notices, release_gate, render_json, render_markdown,
};
pub use provision::{
    AssetRepair, AssetRetention, BundleId, BundleOutcome, FreeSpaceProbe, Fs4FreeSpaceProbe,
    InstalledSet, NoRetention, ProvisionConfig, ProvisionOutcome, ProvisionPlan, ProvisionTuning,
    Provisioner, ProvisioningRecord, RecordAsset, RecordCapability, RepairOffer, RepairOutcome,
    StageTiming,
};
pub use resolver::{InstalledAssets, onnxruntime_library_name};
pub use selection::{
    AssetSelection, BudgetCheck, ByteReport, DEFAULT_SET_LIMIT_BYTES, DefaultSet, DefaultSetReport,
    INSTALLER_LIMIT_BYTES, OCR_PACK_LIMIT_BYTES, SkipReason, SkippedAsset, TargetProfile,
    WEBGPU_HARDWARE_VENDOR, WEBGPU_PROVIDER, default_set_report, installer_payload, select_assets,
    select_default_set,
};
pub use signature::{TRUSTED_KEYS, TrustedKey, Verifier};
pub use transport::{
    Clock, GetRequest, GetResponse, HttpTransport, Jitter, PRODUCT_TOKEN, RetryPolicy, Sleeper,
    SystemClock, SystemJitter, ThreadSleeper, TransportError, resolve_redirect,
};
pub use trusted::{
    BuildKind, DEFAULT_CHANNEL, DevOverrideRecord, ManifestSource, VerifiedManifest,
    embedded_manifest_bytes, load_trusted_manifest,
};

#[cfg(feature = "http")]
pub use transport::ureq_transport::{UreqOptions, UreqTransport};

#[cfg(debug_assertions)]
pub use signature::DevUnsigned;
