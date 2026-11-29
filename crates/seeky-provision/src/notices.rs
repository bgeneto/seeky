//! The deterministic third-party notices document (SPEC-0013-R26).
//!
//! The document covers every installed asset and every compiled-in dependency,
//! ordered by asset ID and then dependency name. Nothing in it depends on the
//! wall clock, the machine, or a filesystem path, so the same manifest and
//! dependency list always render byte-identically.
//!
//! The release gate is the same builder: a forbidden dependency licence, a
//! missing dependency licence, or an asset without licence/notice metadata
//! fails before a document is produced.

use seeky_core::{
    AssetEntry, AssetId, DependencyLicense, LicenseStatus, NoticeEntry, NoticeKind,
    THIRD_PARTY_NOTICES_FORMAT, ThirdPartyNotices,
};
use thiserror::Error;

use crate::licensing::{LicenseGate, LicenseRefusal};

/// Why a notices document cannot be produced (SPEC-0013-R26).
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum NoticesViolation {
    /// An installed asset was refused by the licence gate.
    #[error("asset `{asset}` was refused by the licence gate: {refusal}")]
    Asset {
        /// The refused asset ID.
        asset: AssetId,
        /// Why it was refused.
        refusal: LicenseRefusal,
    },
    /// A compiled-in dependency was refused by the licence gate.
    #[error("dependency `{name} {version}` was refused by the licence gate: {refusal}")]
    Dependency {
        /// The refused crate name.
        name: String,
        /// The refused crate version.
        version: String,
        /// Why it was refused.
        refusal: LicenseRefusal,
    },
}

/// Why the engine cannot expose a notices document right now.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum NoticesError {
    /// No verified manifest has been loaded yet.
    #[error("no verified manifest is loaded, so there are no installed assets to cover")]
    NoVerifiedManifest,
    /// An installed asset is not named by the verified manifest.
    #[error("installed asset `{asset}` is not named by the verified manifest")]
    UncataloguedAsset {
        /// The installed asset the manifest does not describe.
        asset: AssetId,
    },
    /// The document would violate ADR-0022 (SPEC-0013-R26).
    #[error(transparent)]
    Violation(#[from] NoticesViolation),
    /// The document could not be encoded.
    #[error("the third-party notices document could not be encoded")]
    Encode,
}

/// Build the notices document from an asset set and a dependency list
/// (SPEC-0013-R26).
///
/// # Errors
///
/// [`NoticesViolation`] when an asset or dependency is refused by the
/// ADR-0022 gate; a `review_required` entry passes only through
/// [`LicenseGate::allow_review_required`].
pub fn build_notices(
    manifest_id: &str,
    assets: &[AssetEntry],
    dependencies: &[DependencyLicense],
    gate: LicenseGate,
) -> Result<ThirdPartyNotices, NoticesViolation> {
    let mut asset_entries = Vec::with_capacity(assets.len());
    for asset in assets {
        let status = gate
            .check_asset(asset)
            .map_err(|refusal| NoticesViolation::Asset {
                asset: asset.id.clone(),
                refusal,
            })?;
        asset_entries.push(NoticeEntry {
            kind: NoticeKind::Asset,
            name: asset.id.to_string(),
            version: asset.version.clone(),
            spdx: asset.license.spdx.trim().to_owned(),
            status,
            upstream_url: asset.license.upstream_url.clone(),
        });
    }

    let mut dependency_entries = Vec::with_capacity(dependencies.len());
    for dependency in dependencies {
        let status = gate
            .check_dependency(dependency.spdx.as_deref())
            .map_err(|refusal| NoticesViolation::Dependency {
                name: dependency.name.clone(),
                version: dependency.version.clone(),
                refusal,
            })?;
        dependency_entries.push(NoticeEntry {
            kind: NoticeKind::Dependency,
            name: dependency.name.clone(),
            version: dependency.version.clone(),
            spdx: dependency
                .spdx
                .clone()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            status,
            upstream_url: dependency.upstream_url.clone(),
        });
    }

    Ok(ThirdPartyNotices {
        format: THIRD_PARTY_NOTICES_FORMAT,
        manifest_id: manifest_id.to_owned(),
        assets: sorted(asset_entries),
        dependencies: sorted(dependency_entries),
    })
}

/// The release gate: build the document and discard it (SPEC-0013-R26).
///
/// A release build calls this before shipping; a violation fails the build.
///
/// # Errors
///
/// The same [`NoticesViolation`] as [`build_notices`].
pub fn release_gate(
    manifest_id: &str,
    assets: &[AssetEntry],
    dependencies: &[DependencyLicense],
    gate: LicenseGate,
) -> Result<(), NoticesViolation> {
    build_notices(manifest_id, assets, dependencies, gate).map(|_| ())
}

/// Render the document as deterministic Markdown.
///
/// Assets come first, then dependencies, each group in document order; there is
/// no timestamp, host name, or path.
#[must_use]
pub fn render_markdown(notices: &ThirdPartyNotices) -> String {
    let mut out = String::new();
    out.push_str("# Third-party notices\n\n");
    out.push_str("Seeky ships under the MIT licence and includes the third-party work below.\n\n");
    out.push_str(&format!("Manifest: {}\n\n", notices.manifest_id));
    out.push_str(&format!(
        "## Provisioned assets ({})\n\n",
        notices.assets.len()
    ));
    render_entries(&mut out, &notices.assets);
    out.push_str(&format!(
        "## Compiled-in dependencies ({})\n\n",
        notices.dependencies.len()
    ));
    render_entries(&mut out, &notices.dependencies);
    out
}

/// Render the document as compact, deterministic JSON (the shell's data form).
///
/// # Errors
///
/// [`NoticesError::Encode`] when the document cannot be serialized; the type
/// only holds strings and a format number, so this is a defensive result, not
/// an expected failure.
pub fn render_json(notices: &ThirdPartyNotices) -> Result<String, NoticesError> {
    serde_json::to_string(notices).map_err(|_| NoticesError::Encode)
}

fn render_entries(out: &mut String, entries: &[NoticeEntry]) {
    if entries.is_empty() {
        out.push_str("_None._\n\n");
        return;
    }
    for entry in entries {
        out.push_str(&format!("- {}\n", describe(entry)));
    }
    out.push('\n');
}

fn describe(entry: &NoticeEntry) -> String {
    let mut line = format!(
        "{} {} - {} ({})",
        entry.name,
        entry.version,
        entry.spdx,
        status_label(entry.status)
    );
    if let Some(url) = entry.upstream_url.as_deref() {
        line.push_str(&format!(" - {url}"));
    }
    line
}

/// The label a notice entry uses for its ADR-0022 classification.
fn status_label(status: LicenseStatus) -> &'static str {
    match status {
        LicenseStatus::Allowed => "allowed",
        LicenseStatus::ReviewRequired => "review required",
    }
}

/// Sort by `(name, version)` and drop an exact duplicate subject.
fn sorted(mut entries: Vec<NoticeEntry>) -> Vec<NoticeEntry> {
    entries.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    entries.dedup_by(|left, right| left.sort_key() == right.sort_key());
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{asset, license, model_files, sample_manifest};
    use crate::licensing::LicenseGate;
    use seeky_core::{AssetClass, PlatformArch, PlatformOs};

    fn dependency(name: &str, version: &str, spdx: Option<&str>) -> DependencyLicense {
        DependencyLicense {
            name: name.to_owned(),
            version: version.to_owned(),
            spdx: spdx.map(str::to_owned),
            upstream_url: Some(format!("https://example.invalid/{name}")),
        }
    }

    fn dependencies() -> Vec<DependencyLicense> {
        vec![
            dependency("serde", "1.0.219", Some("MIT OR Apache-2.0")),
            dependency("sha2", "0.10.9", Some("MIT OR Apache-2.0")),
            dependency("ed25519-dalek", "3.0.0", Some("BSD-3-Clause")),
        ]
    }

    fn embedder() -> AssetEntry {
        asset(
            "embed/example-multilingual/2026.12",
            AssetClass::EmbeddingModel,
            "cpu",
            PlatformOs::Any,
            PlatformArch::Any,
            None,
            model_files("models/embedding/example/2026.12", 10, 0x01),
        )
    }

    // SPEC-0013-R26
    #[test]
    fn notices_include_every_installed_asset_and_dependency() {
        let manifest = sample_manifest();
        let notices = build_notices(
            &manifest.manifest_id,
            &manifest.assets,
            &dependencies(),
            LicenseGate::new(),
        )
        .expect("every licence is allowed");

        assert_eq!(notices.assets.len(), manifest.assets.len());
        assert_eq!(notices.dependencies.len(), 3);
        assert!(notices.is_complete());
        assert_eq!(notices.format, THIRD_PARTY_NOTICES_FORMAT);
        assert_eq!(notices.manifest_id, manifest.manifest_id);

        for asset in &manifest.assets {
            assert!(
                notices
                    .assets
                    .iter()
                    .any(|entry| entry.name == asset.id.as_str()),
                "{} must be covered",
                asset.id
            );
        }
        for name in ["ed25519-dalek", "serde", "sha2"] {
            assert!(
                notices
                    .dependencies
                    .iter()
                    .any(|entry| entry.name == name && entry.kind == NoticeKind::Dependency),
                "{name} must be covered"
            );
        }
        // Assets come before dependencies in document order.
        let kinds: Vec<NoticeKind> = notices.entries().map(|entry| entry.kind).collect();
        assert_eq!(kinds.first(), Some(&NoticeKind::Asset));
        assert_eq!(kinds.last(), Some(&NoticeKind::Dependency));
    }

    // SPEC-0013-R26
    #[test]
    fn notices_are_deterministic_and_stably_ordered() {
        let mut manifest = sample_manifest();
        let dependencies = dependencies();

        let first = build_notices(
            &manifest.manifest_id,
            &manifest.assets,
            &dependencies,
            LicenseGate::new(),
        )
        .expect("build");
        let second = build_notices(
            &manifest.manifest_id,
            &manifest.assets,
            &dependencies,
            LicenseGate::new(),
        )
        .expect("build again");
        assert_eq!(first, second, "the same inputs produce the same document");
        assert_eq!(render_markdown(&first), render_markdown(&second));
        assert_eq!(
            render_json(&first).expect("json"),
            render_json(&second).expect("json")
        );

        // Input order does not matter.
        manifest.assets.reverse();
        let mut reversed_dependencies = dependencies.clone();
        reversed_dependencies.reverse();
        let reordered = build_notices(
            &manifest.manifest_id,
            &manifest.assets,
            &reversed_dependencies,
            LicenseGate::new(),
        )
        .expect("build");
        assert_eq!(first, reordered);

        // Stable ordering: asset IDs ascending, dependencies by name and version.
        let asset_ids: Vec<&str> = first
            .assets
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        let mut expected = asset_ids.clone();
        expected.sort_unstable();
        assert_eq!(asset_ids, expected);
        let keys: Vec<(&str, &str)> = first
            .dependencies
            .iter()
            .map(NoticeEntry::sort_key)
            .collect();
        let mut expected = keys.clone();
        expected.sort_unstable();
        assert_eq!(keys, expected);

        // No timestamp, no path, no user data anywhere in either rendering.
        for text in [render_markdown(&first), render_json(&first).expect("json")] {
            assert!(!text.contains("C:\\"), "no drive path: {text}");
            assert!(!text.contains("Users"), "no user directory: {text}");
            assert!(!text.contains("licenses/"), "no manifest file path: {text}");
            assert!(!text.contains("models/"), "no manifest file path: {text}");
            assert!(!text.contains("generated_at"), "no timestamp field: {text}");
            for asset in &first.assets {
                let manifest_asset = sample_manifest()
                    .assets
                    .into_iter()
                    .find(|candidate| candidate.id.as_str() == asset.name);
                if let Some(manifest_asset) = manifest_asset {
                    for file in &manifest_asset.files {
                        assert!(!text.contains(&file.path), "no asset file path: {text}");
                    }
                }
            }
        }

        // The JSON carries exactly the documented keys.
        let value: serde_json::Value =
            serde_json::from_str(&render_json(&first).expect("json")).expect("parse");
        let object = value.as_object().expect("object");
        assert_eq!(
            object.keys().collect::<Vec<_>>(),
            vec!["assets", "dependencies", "format", "manifest_id"]
        );
    }

    // SPEC-0013-R26
    #[test]
    fn release_gate_allows_review_required_only_with_the_flag() {
        let manifest = sample_manifest();
        let review = vec![dependency("reviewed-model", "1", Some("OpenRAIL-M"))];

        let refused = release_gate(
            &manifest.manifest_id,
            &manifest.assets,
            &review,
            LicenseGate::new(),
        )
        .expect_err("review required needs the flag");
        assert!(matches!(
            refused,
            NoticesViolation::Dependency {
                refusal: LicenseRefusal::ReviewRequired { .. },
                ..
            }
        ));

        release_gate(
            &manifest.manifest_id,
            &manifest.assets,
            &review,
            LicenseGate::allowing_review_required(),
        )
        .expect("the explicit flag permits it");

        let notices = build_notices(
            &manifest.manifest_id,
            &manifest.assets,
            &review,
            LicenseGate::allowing_review_required(),
        )
        .expect("build");
        assert_eq!(
            notices
                .dependencies
                .iter()
                .find(|entry| entry.name == "reviewed-model")
                .map(|entry| entry.status),
            Some(LicenseStatus::ReviewRequired)
        );
    }

    // SPEC-0013-R26
    #[test]
    fn release_gate_fails_on_forbidden_spdx_or_missing_notice() {
        let manifest = sample_manifest();

        let forbidden = vec![dependency("copyleft", "2", Some("GPL-3.0-only"))];
        let refused = release_gate(
            &manifest.manifest_id,
            &manifest.assets,
            &forbidden,
            LicenseGate::allowing_review_required(),
        )
        .expect_err("GPL is forbidden");
        assert!(matches!(
            refused,
            NoticesViolation::Dependency {
                refusal: LicenseRefusal::ForbiddenSpdx { .. },
                ..
            }
        ));

        let unrecorded = vec![dependency("mystery", "0.1", None)];
        assert!(matches!(
            release_gate(
                &manifest.manifest_id,
                &manifest.assets,
                &unrecorded,
                LicenseGate::new()
            ),
            Err(NoticesViolation::Dependency {
                refusal: LicenseRefusal::MissingMetadata,
                ..
            })
        ));

        let mut without_notice = embedder();
        without_notice.license.notice_file.clear();
        assert!(matches!(
            release_gate(
                &manifest.manifest_id,
                &[without_notice],
                &dependencies(),
                LicenseGate::new()
            ),
            Err(NoticesViolation::Asset {
                refusal: LicenseRefusal::MissingMetadata,
                ..
            })
        ));
    }

    #[test]
    fn empty_halves_render_a_stable_placeholder() {
        let mut entry = embedder();
        entry.license = license("MIT");
        let notices =
            build_notices("stable-test", &[entry], &[], LicenseGate::new()).expect("build");
        let text = render_markdown(&notices);
        assert!(text.contains("## Provisioned assets (1)"));
        assert!(text.contains("## Compiled-in dependencies (0)"));
        assert!(text.contains("_None._"));
        assert!(!notices.is_complete());
    }

    #[test]
    fn duplicate_subjects_are_collapsed() {
        let entry = embedder();
        let notices = build_notices(
            "stable-test",
            &[entry.clone(), entry],
            &[
                dependency("serde", "1.0.219", Some("MIT")),
                dependency("serde", "1.0.219", Some("MIT")),
            ],
            LicenseGate::new(),
        )
        .expect("build");
        assert_eq!(notices.assets.len(), 1);
        assert_eq!(notices.dependencies.len(), 1);
    }
}
