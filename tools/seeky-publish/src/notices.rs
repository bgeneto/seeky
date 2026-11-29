//! Deterministic third-party notices generation (SPEC-0013-R26).
//!
//! This is internal, non-shipping tooling: it reads a published asset manifest
//! and the JSON that `cargo metadata --format-version 1` produces, then writes
//! the notices document (Markdown or JSON) that SPEC-0013-R26 requires: every
//! redistributed asset and every compiled-in dependency, ordered by asset ID
//! and then dependency name, with no timestamp, no filesystem path, and no
//! user data.
//!
//! The tool deliberately does **not** depend on `seeky-core` or
//! `seeky-provision` (the client's dependency graph, and `deny.toml`'s crate
//! boundaries, keep the publisher out of it). It therefore re-states the
//! ADR-0022 classification and the document shape; both are kept in step with
//! `seeky-provision::licensing` and `seeky-core::notice` in the same commits
//! that change them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::Failure;

/// The document format, identical to `seeky_core::THIRD_PARTY_NOTICES_FORMAT`.
pub const FORMAT: u16 = 1;

/// SPDX identifiers ADR-0022 allows (the same set as `deny.toml`).
const ALLOWED_SPDX: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "MPL-2.0",
    "CC0-1.0",
    "CC-BY-4.0",
];

/// Permissive identifiers the maintainer approved as per-crate `deny.toml`
/// exceptions, plus the reviewed LLVM exception form.
const REVIEWED_EXCEPTIONS: &[&str] = &[
    "BSL-1.0",
    "bzip2-1.0.6",
    "Apache-2.0 WITH LLVM-exception",
    "LLVM-exception",
];

/// Families ADR-0022 forbids in a shipped artifact.
const FORBIDDEN_PREFIXES: &[&str] = &[
    "GPL",
    "AGPL",
    "LGPL",
    "CC-BY-NC",
    "CC-BY-ND",
    "CC-BY-SA",
    "SSPL",
    "BUSL",
    "JSON",
    "COMMONS-CLAUSE",
    "RESEARCH-ONLY",
];

/// Families that need the explicit review flag.
const REVIEW_REQUIRED_PREFIXES: &[&str] =
    &["OPENRAIL", "GEMMA", "LLAMA", "PROPRIETARY", "COMMERCIAL"];

/// What ADR-0022 says about one licence expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Verdict {
    Allowed,
    ReviewRequired,
    Forbidden,
}

/// Policy switches for generation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NoticesPolicy {
    /// Let a `review_required` asset or crate pass (never a forbidden one).
    pub allow_review_required_license: bool,
}

/// A generation failure. `Display` never carries a filesystem path.
#[derive(Debug, Error)]
pub enum NoticesError {
    /// The asset manifest is not the JSON this tool reads.
    #[error("the asset manifest is not a schema-2 document with licence metadata")]
    ManifestInvalid,
    /// The cargo metadata document is not the JSON this tool reads.
    #[error("the cargo metadata document is not readable JSON")]
    MetadataInvalid,
    /// The metadata has no shippable workspace member to start from.
    #[error("the cargo metadata names no shipped workspace member")]
    NoShippedRoots,
    /// An asset has no licence or notice metadata.
    #[error("asset `{asset}` lacks licence or notice metadata")]
    AssetMissingLicence {
        /// The offending asset ID.
        asset: String,
    },
    /// An asset's licence is not ADR-0022-allowed.
    #[error("asset `{asset}` licence `{spdx}` is not ADR-0022-allowed")]
    AssetNotAllowed {
        /// The offending asset ID.
        asset: String,
        /// The declared SPDX identifier.
        spdx: String,
    },
    /// An asset's licence is forbidden.
    #[error("asset `{asset}` licence `{spdx}` is forbidden in shipped artifacts by ADR-0022")]
    AssetForbidden {
        /// The offending asset ID.
        asset: String,
        /// The declared SPDX identifier.
        spdx: String,
    },
    /// An asset's review-required licence was refused without the flag.
    #[error("asset `{asset}` needs the explicit review-required licence flag")]
    AssetReviewRequired {
        /// The offending asset ID.
        asset: String,
    },
    /// A dependency records no licence.
    #[error("dependency `{name} {version}` records no licence")]
    DependencyMissingLicence {
        /// The crate name.
        name: String,
        /// The crate version.
        version: String,
    },
    /// A dependency's licence is forbidden.
    #[error("dependency `{name} {version}` licence `{spdx}` is forbidden by ADR-0022")]
    DependencyForbidden {
        /// The crate name.
        name: String,
        /// The crate version.
        version: String,
        /// The licence expression.
        spdx: String,
    },
    /// A dependency's review-required licence was refused without the flag.
    #[error("dependency `{name} {version}` needs the explicit review-required licence flag")]
    DependencyReviewRequired {
        /// The crate name.
        name: String,
        /// The crate version.
        version: String,
    },
    /// The document could not be encoded.
    #[error("the third-party notices document could not be encoded")]
    Encode,
}

/// One covered subject.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NoticeRecord {
    /// `"asset"` or `"dependency"`.
    pub kind: String,
    /// The asset ID or crate name.
    pub name: String,
    /// The asset or crate version.
    pub version: String,
    /// The SPDX expression.
    pub spdx: String,
    /// `"allowed"` or `"review_required"`.
    pub status: String,
    /// The upstream project URL, when recorded.
    pub upstream_url: Option<String>,
}

/// The generated document, identical in shape to
/// `seeky_core::ThirdPartyNotices`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NoticesDocument {
    /// Always [`FORMAT`].
    pub format: u16,
    /// The manifest the assets came from.
    pub manifest_id: String,
    /// Assets, ordered by ID.
    pub assets: Vec<NoticeRecord>,
    /// Compiled-in dependencies, ordered by name then version.
    pub dependencies: Vec<NoticeRecord>,
}

impl NoticesDocument {
    /// Render deterministic Markdown.
    #[must_use]
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        out.push_str("# Third-party notices\n\n");
        out.push_str(
            "Seeky ships under the MIT licence and includes the third-party work below.\n\n",
        );
        out.push_str(&format!("Manifest: {}\n\n", self.manifest_id));
        out.push_str(&format!(
            "## Provisioned assets ({})\n\n",
            self.assets.len()
        ));
        render_entries(&mut out, &self.assets);
        out.push_str(&format!(
            "## Compiled-in dependencies ({})\n\n",
            self.dependencies.len()
        ));
        render_entries(&mut out, &self.dependencies);
        out
    }

    /// Render compact JSON.
    ///
    /// # Errors
    ///
    /// A [`NoticesError`]; the document holds only strings and numbers, so this
    /// is defensive.
    pub fn render_json(&self) -> Result<String, NoticesError> {
        serde_json::to_string(self).map_err(|_| NoticesError::Encode)
    }

    /// Render in the requested format.
    ///
    /// # Errors
    ///
    /// A [`NoticesError`] from [`NoticesDocument::render_json`].
    pub fn render(&self, format: NoticesFormat) -> Result<String, NoticesError> {
        match format {
            NoticesFormat::Markdown => Ok(self.render_markdown()),
            NoticesFormat::Json => self.render_json(),
        }
    }
}

fn render_entries(out: &mut String, entries: &[NoticeRecord]) {
    if entries.is_empty() {
        out.push_str("_None._\n\n");
        return;
    }
    for entry in entries {
        out.push_str(&format!(
            "- {} {} - {} ({})",
            entry.name, entry.version, entry.spdx, entry.status
        ));
        if let Some(url) = entry.upstream_url.as_deref() {
            out.push_str(&format!(" - {url}"));
        }
        out.push('\n');
    }
    out.push('\n');
}

/// Output format.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NoticesFormat {
    /// Human-readable document.
    #[default]
    Markdown,
    /// The shell's data form.
    Json,
}

/// What one generation wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticesOutcome {
    /// The rendered document.
    pub text: String,
    /// How many assets are covered.
    pub assets: usize,
    /// How many dependencies are covered.
    pub dependencies: usize,
    /// Whether `--output` wrote a file.
    pub wrote_file: bool,
}

/// Generate the notices document from manifest and cargo-metadata bytes
/// (SPEC-0013-R26).
///
/// # Errors
///
/// A [`NoticesError`] naming the refused asset or crate; a `review_required`
/// entry passes only through [`NoticesPolicy::allow_review_required_license`].
pub fn generate(
    manifest_bytes: &[u8],
    metadata_bytes: &[u8],
    policy: NoticesPolicy,
) -> Result<NoticesDocument, NoticesError> {
    let manifest: ManifestView =
        serde_json::from_slice(manifest_bytes).map_err(|_| NoticesError::ManifestInvalid)?;
    let metadata: MetadataView =
        serde_json::from_slice(metadata_bytes).map_err(|_| NoticesError::MetadataInvalid)?;

    let mut assets = Vec::with_capacity(manifest.assets.len());
    for asset in &manifest.assets {
        assets.push(check_asset(asset, policy)?);
    }

    let dependencies = shipped_dependencies(&metadata, policy)?;
    Ok(NoticesDocument {
        format: FORMAT,
        manifest_id: manifest.manifest_id,
        assets: sorted(assets),
        dependencies: sorted(dependencies),
    })
}

/// A minimal view of the asset manifest (the client schema stays in
/// `seeky-provision`, SPEC-0013 §4.1).
#[derive(Debug, Deserialize)]
struct ManifestView {
    manifest_id: String,
    assets: Vec<AssetView>,
}

#[derive(Debug, Deserialize)]
struct AssetView {
    id: String,
    version: String,
    license: LicenceView,
}

#[derive(Debug, Deserialize)]
struct LicenceView {
    spdx: String,
    status: String,
    license_file: String,
    notice_file: String,
    #[serde(default)]
    upstream_url: Option<String>,
}

fn check_asset(asset: &AssetView, policy: NoticesPolicy) -> Result<NoticeRecord, NoticesError> {
    let licence = &asset.license;
    if licence.spdx.trim().is_empty()
        || licence.license_file.trim().is_empty()
        || licence.notice_file.trim().is_empty()
    {
        return Err(NoticesError::AssetMissingLicence {
            asset: asset.id.clone(),
        });
    }
    let spdx = licence.spdx.trim().to_owned();
    let verdict = classify(&spdx);
    let status = match (verdict, licence.status.trim()) {
        (Verdict::Forbidden, _) => {
            return Err(NoticesError::AssetForbidden {
                asset: asset.id.clone(),
                spdx,
            });
        }
        (Verdict::Allowed, "allowed") => "allowed",
        (Verdict::ReviewRequired, "allowed") => {
            return Err(NoticesError::AssetNotAllowed {
                asset: asset.id.clone(),
                spdx,
            });
        }
        (Verdict::Allowed | Verdict::ReviewRequired, "review_required") => {
            if !policy.allow_review_required_license {
                return Err(NoticesError::AssetReviewRequired {
                    asset: asset.id.clone(),
                });
            }
            "review_required"
        }
        _ => {
            return Err(NoticesError::AssetNotAllowed {
                asset: asset.id.clone(),
                spdx,
            });
        }
    };
    Ok(NoticeRecord {
        kind: "asset".to_owned(),
        name: asset.id.clone(),
        version: asset.version.clone(),
        spdx,
        status: status.to_owned(),
        upstream_url: licence.upstream_url.clone(),
    })
}

/// A minimal view of what `cargo metadata --format-version 1` emits.
#[derive(Debug, Deserialize)]
struct MetadataView {
    packages: Vec<PackageView>,
    workspace_members: Vec<String>,
    #[serde(default)]
    resolve: Option<ResolveView>,
}

#[derive(Debug, Deserialize)]
struct PackageView {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    homepage: Option<String>,
    manifest_path: String,
}

#[derive(Debug, Deserialize)]
struct ResolveView {
    #[serde(default)]
    nodes: Vec<NodeView>,
}

#[derive(Debug, Deserialize)]
struct NodeView {
    id: String,
    #[serde(default)]
    deps: Vec<NodeDepView>,
}

#[derive(Debug, Deserialize)]
struct NodeDepView {
    pkg: String,
    #[serde(default)]
    dep_kinds: Vec<DepKindView>,
}

#[derive(Debug, Deserialize)]
struct DepKindView {
    #[serde(default)]
    kind: Option<String>,
}

/// Every non-workspace package reachable over normal dependency edges from a
/// shipped workspace member, each checked against ADR-0022.
fn shipped_dependencies(
    metadata: &MetadataView,
    policy: NoticesPolicy,
) -> Result<Vec<NoticeRecord>, NoticesError> {
    let packages: BTreeMap<&str, &PackageView> = metadata
        .packages
        .iter()
        .map(|package| (package.id.as_str(), package))
        .collect();
    let nodes: BTreeMap<&str, &NodeView> = metadata
        .resolve
        .as_ref()
        .map(|resolve| {
            resolve
                .nodes
                .iter()
                .map(|node| (node.id.as_str(), node))
                .collect()
        })
        .unwrap_or_default();

    let workspace: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let roots: Vec<&str> = workspace
        .iter()
        .copied()
        .filter(|id| packages.get(id).is_some_and(|package| !is_tooling(package)))
        .collect();
    if roots.is_empty() {
        return Err(NoticesError::NoShippedRoots);
    }

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut stack: Vec<&str> = roots;
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(node) = nodes.get(id) else {
            continue;
        };
        for dep in &node.deps {
            let normal = dep.dep_kinds.is_empty()
                || dep
                    .dep_kinds
                    .iter()
                    .any(|kind| kind.kind.as_deref().is_none());
            if normal && !visited.contains(dep.pkg.as_str()) {
                stack.push(dep.pkg.as_str());
            }
        }
    }

    let mut records = Vec::new();
    for id in visited {
        if workspace.contains(id) {
            continue;
        }
        let Some(package) = packages.get(id) else {
            continue;
        };
        records.push(check_dependency(package, policy)?);
    }
    Ok(records)
}

/// Whether a workspace member is internal tooling and never ships (ADR-0008).
fn is_tooling(package: &PackageView) -> bool {
    let path = package.manifest_path.replace('\\', "/");
    path.contains("/tools/") || package.name.starts_with("seeky-bench")
}

fn check_dependency(
    package: &PackageView,
    policy: NoticesPolicy,
) -> Result<NoticeRecord, NoticesError> {
    let Some(spdx) = package
        .license
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Err(NoticesError::DependencyMissingLicence {
            name: package.name.clone(),
            version: package.version.clone(),
        });
    };
    let verdict = classify(spdx);
    let status = match verdict {
        Verdict::Forbidden => {
            return Err(NoticesError::DependencyForbidden {
                name: package.name.clone(),
                version: package.version.clone(),
                spdx: spdx.to_owned(),
            });
        }
        Verdict::Allowed => "allowed",
        Verdict::ReviewRequired => {
            if !policy.allow_review_required_license {
                return Err(NoticesError::DependencyReviewRequired {
                    name: package.name.clone(),
                    version: package.version.clone(),
                });
            }
            "review_required"
        }
    };
    Ok(NoticeRecord {
        kind: "dependency".to_owned(),
        name: package.name.clone(),
        version: package.version.clone(),
        spdx: spdx.to_owned(),
        status: status.to_owned(),
        upstream_url: package
            .repository
            .clone()
            .or_else(|| package.homepage.clone()),
    })
}

/// Sort by `(name, version)` and drop an exact duplicate subject.
fn sorted(mut records: Vec<NoticeRecord>) -> Vec<NoticeRecord> {
    records.sort_by(|left, right| (&left.name, &left.version).cmp(&(&right.name, &right.version)));
    records.dedup_by(|left, right| (&left.name, &left.version) == (&right.name, &right.version));
    records
}

/// Classify an SPDX expression under ADR-0022, with SPDX operator precedence
/// (`AND` before `OR`), parentheses, cargo's legacy `A/B`, and `WITH`.
fn classify(expression: &str) -> Verdict {
    let tokens = tokenise(expression);
    if tokens.is_empty() {
        return Verdict::Forbidden;
    }
    let mut parser = Parser {
        tokens: &tokens,
        index: 0,
    };
    let verdict = parser.or_expression();
    if parser.index == tokens.len() {
        verdict
    } else {
        Verdict::Forbidden
    }
}

enum Token {
    Name(String),
    Open,
    Close,
}

fn tokenise(expression: &str) -> Vec<Token> {
    expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ")
        .split_whitespace()
        .map(|word| match word {
            "(" => Token::Open,
            ")" => Token::Close,
            other => Token::Name(other.to_owned()),
        })
        .collect()
}

struct Parser<'a> {
    tokens: &'a [Token],
    index: usize,
}

impl Parser<'_> {
    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(
            self.tokens.get(self.index),
            Some(Token::Name(name)) if name.eq_ignore_ascii_case(keyword)
        )
    }

    fn or_expression(&mut self) -> Verdict {
        let mut verdict = self.and_expression();
        while self.is_keyword("OR") {
            self.index += 1;
            let right = self.and_expression();
            verdict = verdict.min(right);
        }
        verdict
    }

    fn and_expression(&mut self) -> Verdict {
        let mut verdict = self.primary();
        while self.is_keyword("AND") {
            self.index += 1;
            let right = self.primary();
            verdict = verdict.max(right);
        }
        verdict
    }

    fn primary(&mut self) -> Verdict {
        match self.tokens.get(self.index) {
            Some(Token::Open) => {
                self.index += 1;
                let inner = self.or_expression();
                if matches!(self.tokens.get(self.index), Some(Token::Close)) {
                    self.index += 1;
                    inner
                } else {
                    Verdict::Forbidden
                }
            }
            Some(Token::Name(name)) => {
                let verdict = classify_term(name);
                self.index += 1;
                if self.is_keyword("WITH") {
                    self.index += 1;
                    if matches!(self.tokens.get(self.index), Some(Token::Name(_))) {
                        self.index += 1;
                    } else {
                        return Verdict::Forbidden;
                    }
                }
                verdict
            }
            _ => Verdict::Forbidden,
        }
    }
}

fn classify_term(identifier: &str) -> Verdict {
    let text = identifier.trim();
    if text.is_empty() {
        return Verdict::Forbidden;
    }
    let upper = text.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "NOASSERTION" | "NONE" | "UNKNOWN" | "AND" | "OR" | "WITH"
    ) {
        return Verdict::Forbidden;
    }
    if REVIEWED_EXCEPTIONS
        .iter()
        .chain(ALLOWED_SPDX.iter())
        .any(|candidate| candidate.eq_ignore_ascii_case(text))
    {
        return Verdict::Allowed;
    }
    if FORBIDDEN_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return Verdict::Forbidden;
    }
    if REVIEW_REQUIRED_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return Verdict::ReviewRequired;
    }
    Verdict::ReviewRequired
}

/// Run the `seeky-notices` binary.
///
/// # Errors
///
/// A [`Failure`] with a usage (exit code 2) or generation (exit code 1)
/// message. The message never carries a path.
pub fn run_notices(args: &[String]) -> Result<NoticesOutcome, Failure> {
    let options = NoticesOptions::parse(args)?;
    let manifest = read(&options.manifest, "the asset manifest")?;
    let metadata = read(&options.metadata, "the cargo metadata document")?;
    let document = generate(&manifest, &metadata, options.policy)
        .map_err(|error| Failure::notices(error.to_string()))?;
    let text = document
        .render(options.format)
        .map_err(|error| Failure::notices(error.to_string()))?;
    let wrote_file = if let Some(path) = options.output.as_deref() {
        std::fs::write(path, text.as_bytes())
            .map_err(|_| Failure::notices("the notices output could not be written"))?;
        true
    } else {
        false
    };
    Ok(NoticesOutcome {
        text,
        assets: document.assets.len(),
        dependencies: document.dependencies.len(),
        wrote_file,
    })
}

fn read(path: &Path, what: &str) -> Result<Vec<u8>, Failure> {
    std::fs::read(path).map_err(|_| Failure::notices(format!("{what} could not be read")))
}

struct NoticesOptions {
    manifest: PathBuf,
    metadata: PathBuf,
    output: Option<PathBuf>,
    format: NoticesFormat,
    policy: NoticesPolicy,
}

impl NoticesOptions {
    fn parse(args: &[String]) -> Result<Self, Failure> {
        let mut manifest = None;
        let mut metadata = None;
        let mut output = None;
        let mut format = NoticesFormat::default();
        let mut policy = NoticesPolicy::default();
        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            match flag {
                "--allow-review-required" => {
                    policy.allow_review_required_license = true;
                    index += 1;
                    continue;
                }
                "--manifest" | "--metadata" | "--output" | "--format" => {}
                other => {
                    return Err(Failure::usage(format!(
                        "unknown argument `{other}`; expected --manifest, --metadata, \
                         [--output], [--format md|json], [--allow-review-required]"
                    )));
                }
            }
            let value = args
                .get(index + 1)
                .ok_or_else(|| Failure::usage(format!("`{flag}` needs a value")))?;
            match flag {
                "--manifest" => manifest = Some(PathBuf::from(value)),
                "--metadata" => metadata = Some(PathBuf::from(value)),
                "--output" => output = Some(PathBuf::from(value)),
                "--format" => {
                    format = match value.as_str() {
                        "md" | "markdown" => NoticesFormat::Markdown,
                        "json" => NoticesFormat::Json,
                        other => {
                            return Err(Failure::usage(format!(
                                "unknown format `{other}`; expected `md` or `json`"
                            )));
                        }
                    };
                }
                _ => {}
            }
            index += 2;
        }
        let missing = |name: &str| Failure::usage(format!("missing required `{name}`"));
        Ok(Self {
            manifest: manifest.ok_or_else(|| missing("--manifest"))?,
            metadata: metadata.ok_or_else(|| missing("--metadata"))?,
            output,
            format,
            policy,
        })
    }
}

/// Parse helper used by the tests: `Value` at a dotted key, or `null`.
#[cfg(test)]
fn at<'a>(value: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    value.get(key).unwrap_or(&serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn manifest() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "schema": 2,
            "channel": "stable",
            "manifest_id": "stable-2026.12.01",
            "generated_at": "2026-12-01T00:00:00Z",
            "minimum_app_version": "0.6.0",
            "signing_key_id": "k1",
            "assets": [
                {
                    "id": "runtime/onnxruntime/1.22.0",
                    "class": "runtime",
                    "version": "1.22.0",
                    "provider": "cpu",
                    "platform": {"os": "windows", "arch": "x86_64", "isa_min": "avx2"},
                    "hardware": null,
                    "license": {
                        "spdx": "MIT",
                        "status": "allowed",
                        "license_file": "licenses/runtime/LICENSE.txt",
                        "notice_file": "licenses/runtime/NOTICE.txt",
                        "upstream_url": "https://example.invalid/onnxruntime"
                    },
                    "files": [
                        {"role": "runtime_lib", "path": "runtimes/onnxruntime/1.22.0/windows-x64/onnxruntime.dll", "bytes": 10, "sha256": "00"}
                    ]
                }
            ]
        }))
        .expect("fixture manifest")
    }

    fn metadata() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "packages": [
                {
                    "id": "seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)",
                    "name": "seeky-engine",
                    "version": "0.1.0",
                    "license": "MIT",
                    "manifest_path": "C:\\repo\\crates\\seeky-engine\\Cargo.toml"
                },
                {
                    "id": "seeky-bench 0.1.0 (path+file:///repo/tools/seeky-bench)",
                    "name": "seeky-bench",
                    "version": "0.1.0",
                    "license": "MIT",
                    "manifest_path": "C:\\repo\\tools\\seeky-bench\\Cargo.toml"
                },
                {
                    "id": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)",
                    "name": "serde",
                    "version": "1.0.219",
                    "license": "MIT OR Apache-2.0",
                    "repository": "https://github.com/serde-rs/serde",
                    "manifest_path": "C:\\Users\\someone\\.cargo\\registry\\src\\serde-1.0.219\\Cargo.toml"
                },
                {
                    "id": "old-crate 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)",
                    "name": "old-crate",
                    "version": "0.1.0",
                    "license": "BSD-3-Clause",
                    "repository": "https://example.invalid/old-crate",
                    "manifest_path": "C:\\Users\\someone\\.cargo\\registry\\src\\old-crate-0.1.0\\Cargo.toml"
                },
                {
                    "id": "dev-only 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)",
                    "name": "dev-only",
                    "version": "0.1.0",
                    "license": "GPL-3.0-only",
                    "manifest_path": "C:\\Users\\someone\\.cargo\\registry\\src\\dev-only-0.1.0\\Cargo.toml"
                }
            ],
            "workspace_members": [
                "seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)",
                "seeky-bench 0.1.0 (path+file:///repo/tools/seeky-bench)"
            ],
            "resolve": {
                "nodes": [
                    {
                        "id": "seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)",
                        "deps": [
                            {"pkg": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)", "dep_kinds": [{"kind": null}]},
                            {"pkg": "old-crate 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)", "dep_kinds": [{"kind": null}]},
                            {"pkg": "dev-only 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)", "dep_kinds": [{"kind": "dev"}]}
                        ]
                    },
                    {
                        "id": "seeky-bench 0.1.0 (path+file:///repo/tools/seeky-bench)",
                        "deps": []
                    },
                    {"id": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)", "deps": []},
                    {"id": "old-crate 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)", "deps": []},
                    {"id": "dev-only 0.1.0 (registry+https://github.com/rust-lang/crates.io-index)", "deps": []}
                ]
            }
        }))
        .expect("fixture metadata")
    }

    #[test]
    fn classification_matches_the_client_gate() {
        for spdx in ALLOWED_SPDX {
            assert_eq!(classify(spdx), Verdict::Allowed, "{spdx}");
        }
        assert_eq!(classify("MIT OR Apache-2.0"), Verdict::Allowed);
        assert_eq!(classify("MIT/Apache-2.0"), Verdict::Allowed);
        assert_eq!(classify("MIT AND GPL-3.0-only"), Verdict::Forbidden);
        assert_eq!(classify("GPL-3.0-only"), Verdict::Forbidden);
        assert_eq!(classify("OpenRAIL-M"), Verdict::ReviewRequired);
        assert_eq!(classify(""), Verdict::Forbidden);
        assert_eq!(classify("NOASSERTION"), Verdict::Forbidden);
        assert_eq!(classify("Apache-2.0 WITH LLVM-exception"), Verdict::Allowed);
        // Grouping, as `encoding_rs` and similar crates report it.
        assert_eq!(
            classify("(Apache-2.0 OR MIT) AND BSD-3-Clause"),
            Verdict::Allowed
        );
        assert_eq!(classify("(MIT OR Apache-2.0"), Verdict::Forbidden);
        assert_eq!(classify("MIT Apache-2.0"), Verdict::Forbidden);
        assert_eq!(classify("MIT AND"), Verdict::Forbidden);
        assert_eq!(classify("MIT WITH"), Verdict::Forbidden);
    }

    #[test]
    fn generates_a_deterministic_covering_document() {
        let first = generate(&manifest(), &metadata(), NoticesPolicy::default()).expect("generate");
        let second =
            generate(&manifest(), &metadata(), NoticesPolicy::default()).expect("generate");
        assert_eq!(first, second);
        assert_eq!(first.assets.len(), 1);
        assert_eq!(first.dependencies.len(), 2);
        assert_eq!(first.format, FORMAT);
        assert_eq!(first.manifest_id, "stable-2026.12.01");
        assert_eq!(
            first
                .dependencies
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            vec!["old-crate", "serde"],
            "dependencies are ordered by name"
        );
        // A dev-only edge is not part of the shipped graph.
        assert!(
            first
                .dependencies
                .iter()
                .all(|record| record.name != "dev-only")
        );
        // A tooling member is never a root.
        assert!(
            first
                .dependencies
                .iter()
                .all(|record| record.name != "seeky-bench")
        );

        let markdown = first.render_markdown();
        assert!(markdown.contains("runtime/onnxruntime/1.22.0"));
        assert!(markdown.contains("serde 1.0.219"));
        assert!(markdown.contains("old-crate 0.1.0"));
        assert!(!markdown.contains("dev-only"));
        assert!(!markdown.contains("generated_at"));

        let json = first.render_json().expect("json");
        let value: Value = serde_json::from_str(&json).expect("json parses");
        assert_eq!(at(&value, "format"), &Value::from(FORMAT));
        assert_eq!(
            value
                .as_object()
                .expect("object")
                .keys()
                .collect::<Vec<_>>(),
            vec!["assets", "dependencies", "format", "manifest_id"]
        );
    }

    #[test]
    fn output_never_carries_a_path_or_user_data() {
        let document = generate(&manifest(), &metadata(), NoticesPolicy::default())
            .expect("generate the document");
        let texts = [
            document.render_markdown(),
            document.render_json().expect("json"),
        ];
        for text in texts {
            assert!(!text.contains("C:\\"), "{text}");
            assert!(!text.contains("/repo/"), "{text}");
            assert!(!text.contains("registry/src"), "{text}");
            assert!(!text.contains("\\registry\\"), "{text}");
            assert!(!text.contains("Users"), "{text}");
            assert!(!text.contains(".cargo"), "{text}");
            assert!(!text.contains("Cargo.toml"), "{text}");
            assert!(!text.contains("licenses/"), "{text}");
        }
    }

    #[test]
    fn refuses_missing_unknown_and_forbidden_licences() {
        let missing = metadata_replacing_licence("serde", &Value::Null);
        assert!(matches!(
            generate(&manifest(), &missing, NoticesPolicy::default()),
            Err(NoticesError::DependencyMissingLicence { .. })
        ));

        let review = metadata_replacing_licence("serde", &Value::String("OpenRAIL-M".to_owned()));
        assert!(matches!(
            generate(&manifest(), &review, NoticesPolicy::default()),
            Err(NoticesError::DependencyReviewRequired { .. })
        ));
        generate(
            &manifest(),
            &review,
            NoticesPolicy {
                allow_review_required_license: true,
            },
        )
        .expect("the explicit flag permits a review-required dependency");

        let forbidden =
            metadata_replacing_licence("serde", &Value::String("AGPL-3.0-only".to_owned()));
        assert!(matches!(
            generate(
                &manifest(),
                &forbidden,
                NoticesPolicy {
                    allow_review_required_license: true
                }
            ),
            Err(NoticesError::DependencyForbidden { .. })
        ));
    }

    #[test]
    fn refuses_an_asset_without_notice_or_with_a_forbidden_licence() {
        let mut value: Value = serde_json::from_slice(&manifest()).expect("manifest");
        value["assets"][0]["license"]["notice_file"] = Value::String(String::new());
        assert!(matches!(
            generate(
                &serde_json::to_vec(&value).expect("serialize"),
                &metadata(),
                NoticesPolicy::default()
            ),
            Err(NoticesError::AssetMissingLicence { .. })
        ));

        let mut value: Value = serde_json::from_slice(&manifest()).expect("manifest");
        value["assets"][0]["license"]["spdx"] = Value::String("GPL-3.0-only".to_owned());
        assert!(matches!(
            generate(
                &serde_json::to_vec(&value).expect("serialize"),
                &metadata(),
                NoticesPolicy {
                    allow_review_required_license: true
                }
            ),
            Err(NoticesError::AssetForbidden { .. })
        ));

        let mut value: Value = serde_json::from_slice(&manifest()).expect("manifest");
        value["assets"][0]["license"]["status"] = Value::String("review_required".to_owned());
        assert!(matches!(
            generate(
                &serde_json::to_vec(&value).expect("serialize"),
                &metadata(),
                NoticesPolicy::default()
            ),
            Err(NoticesError::AssetReviewRequired { .. })
        ));
        generate(
            &serde_json::to_vec(&value).expect("serialize"),
            &metadata(),
            NoticesPolicy {
                allow_review_required_license: true,
            },
        )
        .expect("the explicit flag permits a review-required asset");
    }

    #[test]
    fn usage_errors_are_typed_and_path_free() {
        assert!(run_notices(&[]).is_err());
        assert!(run_notices(&["--bogus".to_owned()]).is_err());
        let failure = run_notices(&["--manifest".to_owned()]).expect_err("usage");
        assert_eq!(failure.code, 2);
        assert!(!failure.message.contains('\\'));
        assert!(!failure.message.contains('/'));
    }

    fn metadata_replacing_licence(name: &str, licence: &Value) -> Vec<u8> {
        let mut value: Value = serde_json::from_slice(&metadata()).expect("metadata");
        for package in value["packages"]
            .as_array_mut()
            .expect("packages is a list")
        {
            if package["name"] == Value::String(name.to_owned()) {
                package["license"] = licence.clone();
            }
        }
        serde_json::to_vec(&value).expect("serialize")
    }
}
