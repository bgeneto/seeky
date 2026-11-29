//! Seeky provisioning: asset manifest, verification, selection, and asset
//! cache (SPEC-0013).
//!
//! WP-6.1 covers the manifest v2 schema, Ed25519 signature verification with a
//! compile-time trusted key set, the compatibility/default-set rules, and the
//! byte budgets. WP-6.2 adds the resumable download, atomic install, versioned
//! cache, repair, and offline-bundle lanes on top of these types.
//!
//! Responsibilities and allowed dependencies:
//! `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md` (sections 4.2 and 4.4).
//! The crate depends on `seeky-core` and on no other internal crate; it has no
//! network client and no object-storage or publish credential (SPEC-0013-R4).

mod error;
#[cfg(test)]
mod fixture;
mod manifest;
mod selection;
mod signature;

pub use error::{ManifestError, ProvisionError, SignatureRejection};
pub use manifest::{is_contained_relative, parse_manifest, validate_manifest};
pub use selection::{
    AssetSelection, BudgetCheck, ByteReport, DEFAULT_SET_LIMIT_BYTES, DefaultSet, DefaultSetReport,
    INSTALLER_LIMIT_BYTES, OCR_PACK_LIMIT_BYTES, SkipReason, SkippedAsset, TargetProfile,
    default_set_report, installer_payload, select_assets, select_default_set,
};
pub use signature::{
    DevOverrideRecord, TRUSTED_KEYS, TrustedKey, VerifiedManifest, Verifier,
    check_app_compatibility,
};

#[cfg(debug_assertions)]
pub use signature::DevUnsigned;
