//! The publisher's view of a pinned manifest, its canonical form, and the
//! target it is written to.
//!
//! The publisher validates the publish contract, not the client schema: the
//! client's strict v2 parser (`seeky-provision`) remains the single source of
//! truth for the manifest shape (SPEC-0013 §4.1). This module reads only the
//! fields the publish contract needs and re-emits the whole input document as
//! canonical JSON, so no field is dropped or renamed.
//!
//! A pinned manifest has no `signing_key_id` (ADR-0042); the publisher refuses
//! one rather than silently dropping it.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::PublishError;
use crate::store::StoreError;

/// Fields the publish contract validates.
#[derive(Debug, Deserialize)]
pub(crate) struct ManifestView {
    pub schema: u16,
    pub channel: String,
    pub manifest_id: String,
    #[serde(default)]
    pub signing_key_id: Option<String>,
    pub assets: Vec<AssetView>,
}

/// One asset of the publish contract.
#[derive(Debug, Deserialize)]
pub(crate) struct AssetView {
    pub id: String,
    pub license: LicenseView,
    pub files: Vec<FileView>,
}

/// Licence metadata an asset must carry before it may be uploaded
/// (SPEC-0013-R5, R25).
#[derive(Debug, Deserialize)]
pub(crate) struct LicenseView {
    pub spdx: String,
    pub status: String,
    pub license_file: String,
    pub notice_file: String,
}

/// One artifact the publisher hashes and uploads.
#[derive(Debug, Deserialize)]
pub(crate) struct FileView {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Parse the manifest bytes into the document and the validated view.
///
/// # Errors
///
/// `PublishError::ManifestInvalid` for malformed JSON, an unsupported schema,
/// an unsafe channel or manifest ID, or a `signing_key_id`.
pub(crate) fn parse(bytes: &[u8]) -> Result<(Value, ManifestView), PublishError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| PublishError::ManifestInvalid {
            reason: "the manifest is not JSON",
        })?;
    let view: ManifestView =
        serde_json::from_slice(bytes).map_err(|_| PublishError::ManifestInvalid {
            reason: "the manifest does not carry the publish-contract fields",
        })?;
    if view.schema != 2 {
        return Err(PublishError::ManifestInvalid {
            reason: "only asset-manifest schema 2 can be published",
        });
    }
    if !is_valid_channel(&view.channel) {
        return Err(PublishError::ManifestInvalid {
            reason: "the channel is not a single safe path segment",
        });
    }
    if !is_valid_channel(&view.manifest_id) {
        return Err(PublishError::ManifestInvalid {
            reason: "the manifest ID is not a single safe release-tag segment",
        });
    }
    if view.signing_key_id.is_some() {
        return Err(PublishError::ManifestInvalid {
            reason: "a pinned manifest must not name a signing key (ADR-0042)",
        });
    }
    Ok((value, view))
}

/// The draft release tag of a manifest: `assets-<manifest_id>`.
#[must_use]
pub fn release_tag(manifest_id: &str) -> String {
    format!("assets-{manifest_id}")
}

/// Whether `channel` is a safe single object-key or tag segment.
pub(crate) fn is_valid_channel(channel: &str) -> bool {
    !channel.is_empty()
        && channel.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
        && channel != "."
        && channel != ".."
}

/// Canonical bytes the publisher writes to the repository.
///
/// Object keys are sorted, values are emitted compactly, and there is no
/// trailing whitespace. The client trusts the exact committed bytes, so the
/// file the maintainer merges is byte-for-byte this output.
#[must_use]
pub fn canonical_bytes(value: &Value) -> Vec<u8> {
    let mut out = String::new();
    write_value(value, &mut out);
    out.into_bytes()
}

fn write_value(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                if let Some(item) = map.get(key) {
                    write_value(item, out);
                }
            }
            out.push('}');
        }
    }
}

/// Minimal JSON string escaping (RFC 8259 §7).
fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if character < '\u{20}' => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out.push('"');
}

/// Where the canonical manifest is written last.
pub trait ManifestWriter {
    /// Write `bytes` for `channel`.
    ///
    /// # Errors
    ///
    /// Any [`StoreError`].
    fn write(&self, channel: &str, bytes: &[u8]) -> Result<(), StoreError>;
}

/// Writes the manifest to the repository path
/// `<root>/crates/seeky-provision/manifests/<channel>.json`.
#[derive(Clone, Debug)]
pub struct RepoManifestWriter {
    root: PathBuf,
}

impl RepoManifestWriter {
    /// Use `root` as the repository root.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The repository-relative path of a channel's manifest.
    #[must_use]
    pub fn relative_path(channel: &str) -> PathBuf {
        Path::new("crates/seeky-provision/manifests").join(format!("{channel}.json"))
    }
}

impl ManifestWriter for RepoManifestWriter {
    fn write(&self, channel: &str, bytes: &[u8]) -> Result<(), StoreError> {
        write_file(&self.root.join(Self::relative_path(channel)), bytes)
    }
}

/// Writes the manifest to one explicit path, for a local run or a test.
#[derive(Clone, Debug)]
pub struct PathManifestWriter {
    path: PathBuf,
}

impl PathManifestWriter {
    /// Write to `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl ManifestWriter for PathManifestWriter {
    fn write(&self, _channel: &str, bytes: &[u8]) -> Result<(), StoreError> {
        write_file(&self.path, bytes)
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    // The caller names the target; only an empty target is refused.
    if path.as_os_str().is_empty() {
        return Err(StoreError::InvalidKey);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| StoreError::Io)?;
    }
    std::fs::write(path, bytes).map_err(|_| StoreError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_output_sorts_keys_and_is_compact() {
        let value: Value = serde_json::from_str(
            r#"{ "schema": 2, "channel": "stable",
                 "assets": [ { "id": "a", "files": [ { "path": "p", "bytes": 1 } ] } ] }"#,
        )
        .expect("json");
        let bytes = canonical_bytes(&value);
        let text = String::from_utf8(bytes.clone()).expect("utf-8");
        assert!(!text.contains('\n'));
        assert!(!text.contains(": "));
        assert_eq!(
            text,
            r#"{"assets":[{"files":[{"bytes":1,"path":"p"}],"id":"a"}],"channel":"stable","schema":2}"#
        );
        // The canonical form parses back to an equal document.
        let parsed: Value = serde_json::from_slice(&bytes).expect("canonical json parses");
        assert_eq!(parsed, value);
    }

    #[test]
    fn canonical_output_escapes_strings() {
        let value = serde_json::json!({"s": "quote\"back\\slash\nline\t\u{1}"});
        let text = String::from_utf8(canonical_bytes(&value)).expect("utf-8");
        assert_eq!(text, r#"{"s":"quote\"back\\slash\nline\t\u0001"}"#);
        assert_eq!(serde_json::from_str::<Value>(&text).expect("parses"), value);
    }

    #[test]
    fn channel_must_be_one_safe_segment() {
        assert!(is_valid_channel("stable"));
        assert!(is_valid_channel("beta-2026.12"));
        assert!(!is_valid_channel(""));
        assert!(!is_valid_channel(".."));
        assert!(!is_valid_channel("a/b"));
        assert!(!is_valid_channel("a\\b"));
    }

    #[test]
    fn release_tag_is_the_manifest_id_prefixed() {
        assert_eq!(release_tag("stable-2026.12.01"), "assets-stable-2026.12.01");
    }
}
