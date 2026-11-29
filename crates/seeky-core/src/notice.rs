//! Third-party notice and licence metadata (SPEC-0013-R25, R26).
//!
//! The engine exposes one deterministic document that covers every installed
//! asset and every compiled-in dependency, ordered by asset ID then dependency
//! name, with no timestamp, no filesystem path, and no user identifier
//! ([ADR-0022](../../docs/adr/0022-permissive-license-gate.md)).
//!
//! This module holds only data and its serde shape: the licence gate and the
//! builder live in `seeky-provision`, because they need the manifest types and
//! the typed provisioning errors. The shell renders the document; the notices
//! *view* is SPEC-0014 / WP-7.6's screen.
//!
//! Requirement IDs refer to
//! `docs/specs/SPEC-0013-provisioning-and-distribution.md`.

use serde::{Deserialize, Serialize};

use crate::LicenseStatus;

/// Current third-party notices document format.
pub const THIRD_PARTY_NOTICES_FORMAT: u16 = 1;

/// What one notice entry describes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// A redistributed asset named by the signed manifest.
    Asset,
    /// A dependency compiled into the application.
    Dependency,
}

impl NoticeKind {
    /// Stable label used by the document and the shell.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Dependency => "dependency",
        }
    }
}

/// One covered subject: an installed asset or a compiled-in dependency.
///
/// The entry carries identity, version, licence classification, and the
/// declared upstream URL only. It never carries a filesystem path, a licence
/// file path, document content, or a user identifier (SPEC-0013-R26).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeEntry {
    /// Whether the entry is a provisioned asset or a compiled-in dependency.
    pub kind: NoticeKind,
    /// The asset ID for an asset, the crate name for a dependency.
    pub name: String,
    /// The asset or crate version.
    pub version: String,
    /// The declared SPDX licence expression.
    pub spdx: String,
    /// ADR-0022 classification the entry passed with.
    pub status: LicenseStatus,
    /// The declared upstream project URL, when one is recorded.
    pub upstream_url: Option<String>,
}

impl NoticeEntry {
    /// The stable `(name, version)` key the document is ordered by.
    #[must_use]
    pub fn sort_key(&self) -> (&str, &str) {
        (&self.name, &self.version)
    }
}

/// One compiled-in dependency and the licence metadata recorded for it.
///
/// The shell or engine supplies these (for example from `cargo metadata`); the
/// generator in `tools/` produces the same list offline for a release. A crate
/// whose licence is unknown is represented by `spdx: None`, which the notices
/// gate refuses (never silently) per ADR-0022.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyLicense {
    /// The crate name.
    pub name: String,
    /// The crate version.
    pub version: String,
    /// The declared SPDX licence expression, or `None` when none is recorded.
    pub spdx: Option<String>,
    /// The upstream project URL, when one is recorded.
    pub upstream_url: Option<String>,
}

/// The deterministic third-party notices document (SPEC-0013-R26).///
/// `assets` is ordered by asset ID; `dependencies` is ordered by crate name and
/// then version. The document has no timestamp and no path, so the same inputs
/// always produce byte-identical output.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThirdPartyNotices {
    /// The document format; always [`THIRD_PARTY_NOTICES_FORMAT`].
    pub format: u16,
    /// The manifest the installed assets came from.
    pub manifest_id: String,
    /// Installed assets, ordered by asset ID.
    pub assets: Vec<NoticeEntry>,
    /// Compiled-in dependencies, ordered by name then version.
    pub dependencies: Vec<NoticeEntry>,
}

impl ThirdPartyNotices {
    /// Every entry, assets first, in document order.
    pub fn entries(&self) -> impl Iterator<Item = &NoticeEntry> {
        self.assets.iter().chain(self.dependencies.iter())
    }

    /// Total number of covered subjects.
    #[must_use]
    pub fn len(&self) -> usize {
        self.assets.len() + self.dependencies.len()
    }

    /// Whether the document covers nothing (an empty installation).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty() && self.dependencies.is_empty()
    }

    /// Whether both halves of the document are present, which a release build
    /// requires: every installed asset and every compiled-in dependency
    /// (SPEC-0013-R26).
    #[must_use]
    pub fn is_complete(&self) -> bool {
        !self.assets.is_empty() && !self.dependencies.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: NoticeKind, name: &str, version: &str) -> NoticeEntry {
        NoticeEntry {
            kind,
            name: name.to_owned(),
            version: version.to_owned(),
            spdx: "MIT".to_owned(),
            status: LicenseStatus::Allowed,
            upstream_url: None,
        }
    }

    #[test]
    fn document_counts_and_orders_assets_before_dependencies() {
        let notices = ThirdPartyNotices {
            format: THIRD_PARTY_NOTICES_FORMAT,
            manifest_id: "stable-2026.12.01".to_owned(),
            assets: vec![entry(
                NoticeKind::Asset,
                "runtime/onnxruntime/1.22.0",
                "1.22.0",
            )],
            dependencies: vec![
                entry(NoticeKind::Dependency, "serde", "1.0.219"),
                entry(NoticeKind::Dependency, "sha2", "0.10.9"),
            ],
        };
        assert_eq!(notices.len(), 3);
        assert!(!notices.is_empty());
        assert!(notices.is_complete());
        assert_eq!(
            notices
                .entries()
                .map(|entry| entry.kind.as_str())
                .collect::<Vec<_>>(),
            vec!["asset", "dependency", "dependency"]
        );
        assert_eq!(
            notices.assets[0].sort_key(),
            ("runtime/onnxruntime/1.22.0", "1.22.0")
        );
    }

    #[test]
    fn a_document_missing_one_half_is_incomplete() {
        let empty = ThirdPartyNotices {
            format: THIRD_PARTY_NOTICES_FORMAT,
            manifest_id: "stable-2026.12.01".to_owned(),
            assets: Vec::new(),
            dependencies: Vec::new(),
        };
        assert!(empty.is_empty());
        assert!(!empty.is_complete());

        let assets_only = ThirdPartyNotices {
            assets: vec![entry(NoticeKind::Asset, "a", "1")],
            ..empty
        };
        assert!(!assets_only.is_complete());
    }
}
