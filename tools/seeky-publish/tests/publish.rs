//! Hermetic publish-contract tests against a fake release store and a fake
//! manifest writer (SPEC-0013-R5). No network, no credential, and no real
//! release: the store is an in-memory map that records the operation order.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use seeky_publish::{
    LocalDirStore, ManifestWriter, PublishError, PublishPolicy, PublishRequest, ReleaseStore,
    StoreError, publish,
};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    EnsureDraft,
    Get(String),
    UploadNew(String),
    WriteManifest,
}

#[derive(Default)]
struct FakeStore {
    tag: RefCell<Option<String>>,
    assets: RefCell<BTreeMap<String, Vec<u8>>>,
    ops: Rc<RefCell<Vec<Op>>>,
    corrupt: RefCell<Option<String>>,
}

impl FakeStore {
    fn with_ops(ops: Rc<RefCell<Vec<Op>>>) -> Self {
        Self {
            ops,
            ..Self::default()
        }
    }

    fn ops(&self) -> Vec<Op> {
        self.ops.borrow().clone()
    }

    fn contains(&self, name: &str) -> bool {
        self.assets.borrow().contains_key(name)
    }
}

impl ReleaseStore for FakeStore {
    fn ensure_draft(&self, tag: &str) -> Result<(), StoreError> {
        self.ops.borrow_mut().push(Op::EnsureDraft);
        self.tag.borrow_mut().replace(tag.to_owned());
        Ok(())
    }

    fn get(&self, tag: &str, name: &str) -> Result<Option<Vec<u8>>, StoreError> {
        assert_eq!(self.tag.borrow().as_deref(), Some(tag));
        self.ops.borrow_mut().push(Op::Get(name.to_owned()));
        let value = self.assets.borrow().get(name).cloned();
        match value {
            Some(mut bytes) if self.corrupt.borrow().as_deref() == Some(name) => {
                if let Some(first) = bytes.first_mut() {
                    *first ^= 0xff;
                }
                Ok(Some(bytes))
            }
            other => Ok(other),
        }
    }

    fn upload_new(&self, tag: &str, name: &str, bytes: &[u8]) -> Result<(), StoreError> {
        assert_eq!(self.tag.borrow().as_deref(), Some(tag));
        self.ops.borrow_mut().push(Op::UploadNew(name.to_owned()));
        let mut assets = self.assets.borrow_mut();
        if assets.contains_key(name) {
            return Err(StoreError::KeyExists);
        }
        assets.insert(name.to_owned(), bytes.to_vec());
        Ok(())
    }
}

/// A writer that records into the same operation log as the store.
struct FakeWriter {
    ops: Rc<RefCell<Vec<Op>>>,
    written: RefCell<Option<Vec<u8>>>,
}

impl FakeWriter {
    fn new(ops: Rc<RefCell<Vec<Op>>>) -> Self {
        Self {
            ops,
            written: RefCell::new(None),
        }
    }
}

impl ManifestWriter for FakeWriter {
    fn write(&self, _channel: &str, bytes: &[u8]) -> Result<(), StoreError> {
        self.ops.borrow_mut().push(Op::WriteManifest);
        self.written.borrow_mut().replace(bytes.to_vec());
        Ok(())
    }
}

/// A store and writer sharing one operation log.
fn harness() -> (FakeStore, FakeWriter) {
    let ops = Rc::new(RefCell::new(Vec::new()));
    (FakeStore::with_ops(Rc::clone(&ops)), FakeWriter::new(ops))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Fixture {
    _dir: tempfile::TempDir,
    source_dir: PathBuf,
    manifest_path: PathBuf,
    model_json: Vec<u8>,
    onnx: Vec<u8>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let source_dir = dir.path().join("assets");
    std::fs::create_dir_all(source_dir.join("models/example")).expect("mkdir");
    std::fs::create_dir_all(source_dir.join("licenses/example")).expect("mkdir");
    std::fs::write(source_dir.join("licenses/example/LICENSE.txt"), b"license").expect("license");
    std::fs::write(source_dir.join("licenses/example/NOTICE.txt"), b"notice").expect("notice");

    let model_json = br#"{"schema":1,"name":"example"}"#.to_vec();
    let onnx = (0..4096_u32)
        .map(|value| (value % 251) as u8)
        .collect::<Vec<u8>>();
    std::fs::write(source_dir.join("models/example/model.json"), &model_json).expect("model.json");
    std::fs::write(source_dir.join("models/example/text.onnx"), &onnx).expect("onnx");

    let manifest = serde_json::json!({
        "schema": 2,
        "channel": "stable",
        "manifest_id": "stable-2026.12.01",
        "generated_at": "2026-12-01T00:00:00Z",
        "minimum_app_version": "0.6.0",
        "assets": [
            {
                "id": "embed/example/2026.12",
                "class": "embedding-model",
                "version": "2026.12",
                "provider": "cpu",
                "platform": { "os": "any", "arch": "any", "isa_min": null },
                "hardware": null,
                "license": {
                    "spdx": "Apache-2.0",
                    "status": "allowed",
                    "license_file": "licenses/example/LICENSE.txt",
                    "notice_file": "licenses/example/NOTICE.txt",
                    "upstream_url": "https://example.invalid/model"
                },
                "files": [
                    {
                        "role": "model_json",
                        "path": "models/example/model.json",
                        "bytes": model_json.len(),
                        "sha256": sha256_hex(&model_json)
                    },
                    {
                        "role": "onnx",
                        "path": "models/example/text.onnx",
                        "bytes": onnx.len(),
                        "sha256": sha256_hex(&onnx)
                    }
                ]
            }
        ]
    });
    let manifest_path = dir.path().join("manifest.json");
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).expect("serialize"),
    )
    .expect("manifest");
    Fixture {
        _dir: dir,
        source_dir,
        manifest_path,
        model_json,
        onnx,
    }
}

fn request(fixture: &Fixture) -> PublishRequest<'_> {
    PublishRequest {
        source_dir: &fixture.source_dir,
        manifest_path: &fixture.manifest_path,
        policy: PublishPolicy::default(),
    }
}

fn rewrite_manifest(fixture: &Fixture, mutate: impl FnOnce(&mut serde_json::Value)) {
    let text = std::fs::read_to_string(&fixture.manifest_path).expect("manifest");
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("json");
    mutate(&mut value);
    std::fs::write(
        &fixture.manifest_path,
        serde_json::to_vec_pretty(&value).expect("serialize"),
    )
    .expect("write manifest");
}

// SPEC-0013-R5: a create-only upload never replaces an existing asset name.
#[test]
fn publish_refuses_asset_replacement() {
    let fixture = fixture();
    let (store, writer) = harness();
    store
        .assets
        .borrow_mut()
        .insert(sha256_hex(&fixture.onnx), b"already-published".to_vec());
    let error = publish(&store, &writer, &request(&fixture)).expect_err("overwrite refused");
    assert!(matches!(
        error,
        PublishError::KeyOverwriteRefused { ref name } if name == &sha256_hex(&fixture.onnx)
    ));
    assert_eq!(
        store.assets.borrow().get(&sha256_hex(&fixture.onnx)),
        Some(&b"already-published".to_vec())
    );
    // Nothing is written when an asset cannot be uploaded.
    assert!(!writer.ops.borrow().contains(&Op::WriteManifest));
}

// SPEC-0013-R5: every upload is verified by re-download before the manifest.
#[test]
fn publish_verifies_by_redownload_before_writing_the_manifest() {
    let fixture = fixture();
    let (store, writer) = harness();
    store
        .corrupt
        .borrow_mut()
        .replace(sha256_hex(&fixture.onnx));
    let error = publish(&store, &writer, &request(&fixture)).expect_err("corrupt read refused");
    assert!(matches!(
        error,
        PublishError::RedownloadMismatch { ref name } if name == &sha256_hex(&fixture.onnx)
    ));
    assert!(writer.written.borrow().is_none(), "no manifest on failure");

    // In the success path the re-download happens before any manifest write.
    let (store, writer) = harness();
    publish(&store, &writer, &request(&fixture)).expect("publish");
    let ops = writer.ops.borrow().clone();
    let verify_get = ops
        .iter()
        .rposition(|op| op == &Op::Get(sha256_hex(&fixture.onnx)))
        .expect("re-download");
    let write = ops
        .iter()
        .position(|op| op == &Op::WriteManifest)
        .expect("manifest write");
    assert!(verify_get < write);
}

// SPEC-0013-R5: an asset without licence or notice metadata is refused.
#[test]
fn publish_rejects_asset_without_notice() {
    let missing_notice = fixture();
    rewrite_manifest(&missing_notice, |value| {
        value["assets"][0]["license"]["notice_file"] = serde_json::json!("");
    });
    let (store, writer) = harness();
    let error =
        publish(&store, &writer, &request(&missing_notice)).expect_err("missing notice refused");
    assert!(
        matches!(error, PublishError::MissingNotice { ref asset } if asset == "embed/example/2026.12")
    );
    assert!(store.ops().is_empty(), "no store access before validation");

    // A missing licence file is refused the same way.
    let missing_license = fixture();
    rewrite_manifest(&missing_license, |value| {
        value["assets"][0]["license"]
            .as_object_mut()
            .expect("license")
            .remove("license_file");
    });
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &request(&missing_license)),
        Err(PublishError::ManifestInvalid { .. })
    ));
    assert!(store.ops().is_empty());
}

// SPEC-0013-R5: the manifest is written last, after every asset verifies.
#[test]
fn publish_writes_the_manifest_after_the_assets() {
    let fixture = fixture();
    let (store, writer) = harness();
    let outcome = publish(&store, &writer, &request(&fixture)).expect("publish");
    assert_eq!(outcome.assets, 1);
    assert_eq!(outcome.files, 2);
    assert_eq!(outcome.tag, "assets-stable-2026.12.01");
    assert_eq!(
        outcome.manifest_path,
        "crates/seeky-provision/manifests/stable.json"
    );
    let ops = writer.ops.borrow().clone();
    assert_eq!(ops.last(), Some(&Op::WriteManifest));
    let first_write = ops.iter().position(|op| op == &Op::WriteManifest);
    let last_upload = ops.iter().rposition(|op| matches!(op, Op::UploadNew(_)));
    assert!(last_upload < first_write);
}

// SPEC-0013-R5: release assets are named by lowercase SHA-256.
#[test]
fn publish_names_assets_by_sha256() {
    let fixture = fixture();
    let (store, writer) = harness();
    publish(&store, &writer, &request(&fixture)).expect("publish");
    let names: Vec<String> = store.assets.borrow().keys().cloned().collect();
    assert_eq!(names.len(), 2);
    for name in names {
        assert_eq!(name.len(), 64, "{name}");
        assert!(
            name.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        );
    }
    assert!(store.contains(&sha256_hex(&fixture.onnx)));
    assert!(store.contains(&sha256_hex(&fixture.model_json)));
}

// SPEC-0013-R2, R5: the emitted manifest is canonical and carries no key.
#[test]
fn published_manifest_is_canonical_and_has_no_signing_key() {
    let fixture = fixture();
    let (store, writer) = harness();
    publish(&store, &writer, &request(&fixture)).expect("publish");
    let manifest = writer.written.borrow().clone().expect("manifest written");
    assert!(!manifest.contains(&b'\n'));
    let text = String::from_utf8(manifest.clone()).expect("utf-8");
    assert!(text.starts_with(r#"{"assets":"#));
    assert!(!text.contains("signing_key_id"));
    let parsed: serde_json::Value = serde_json::from_slice(&manifest).expect("parses");
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&fixture.manifest_path).expect("manifest"))
            .expect("parses");
    assert_eq!(parsed, original);
    // Nothing is fetched for a signature: only named assets are read.
    for op in writer.ops.borrow().iter() {
        if let Op::Get(name) | Op::UploadNew(name) = op {
            assert_eq!(name.len(), 64, "{op:?}");
            assert!(!name.contains("manifest"));
            assert!(!name.contains("signature"));
        }
    }
}

// SPEC-0013-R5, R25: a forbidden licence never passes, even with the flag.
#[test]
fn publish_rejects_forbidden_or_review_required_license() {
    let gpl = fixture();
    rewrite_manifest(&gpl, |value| {
        value["assets"][0]["license"]["spdx"] = serde_json::json!("GPL-3.0-only");
    });
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &request(&gpl)),
        Err(PublishError::LicenseNotAllowed { ref spdx, .. }) if spdx == "GPL-3.0-only"
    ));
    assert!(store.ops().is_empty());

    // Review-required needs the explicit flag; the flag never admits a
    // forbidden licence.
    let review = fixture();
    rewrite_manifest(&review, |value| {
        value["assets"][0]["license"]["spdx"] = serde_json::json!("Gemma-Terms");
        value["assets"][0]["license"]["status"] = serde_json::json!("review_required");
    });
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &request(&review)),
        Err(PublishError::ReviewRequiredLicenseRefused { .. })
    ));
    let flagged = PublishRequest {
        policy: PublishPolicy {
            allow_review_required_license: true,
        },
        ..request(&review)
    };
    publish(&store, &writer, &flagged).expect("the explicit review flag admits it");

    let forbidden = fixture();
    rewrite_manifest(&forbidden, |value| {
        value["assets"][0]["license"]["spdx"] = serde_json::json!("AGPL-3.0-only");
        value["assets"][0]["license"]["status"] = serde_json::json!("review_required");
    });
    let flagged = PublishRequest {
        policy: PublishPolicy {
            allow_review_required_license: true,
        },
        ..request(&forbidden)
    };
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &flagged),
        Err(PublishError::LicenseNotAllowed { .. })
    ));
}

// SPEC-0013-R5: re-publishing identical bytes reuses the immutable assets.
#[test]
fn publish_is_idempotent_for_identical_bytes() {
    let fixture = fixture();
    let (store, writer) = harness();
    let first = publish(&store, &writer, &request(&fixture)).expect("first publish");
    assert!(first.reused_names.is_empty());
    let second = publish(&store, &writer, &request(&fixture)).expect("second publish");
    assert_eq!(second.reused_names.len(), 2);
    assert_eq!(first.manifest_sha256, second.manifest_sha256);
}

// SPEC-0013-R5: an artifact that does not match its declared hash is refused
// before any upload.
#[test]
fn publish_rejects_a_source_that_does_not_match_the_manifest() {
    let fixture = fixture();
    std::fs::write(
        fixture.source_dir.join("models/example/text.onnx"),
        b"tampered",
    )
    .expect("write");
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &request(&fixture)),
        Err(PublishError::ArtifactMismatch { ref path, .. })
            if path == "models/example/text.onnx"
    ));
    assert!(store.ops().is_empty());
}

// SPEC-0013-R5: a pinned manifest must not name a key (ADR-0042).
#[test]
fn publish_rejects_a_manifest_that_names_a_signing_key() {
    let fixture = fixture();
    rewrite_manifest(&fixture, |value| {
        value["signing_key_id"] = serde_json::json!("k1");
    });
    let (store, writer) = harness();
    assert!(matches!(
        publish(&store, &writer, &request(&fixture)),
        Err(PublishError::ManifestInvalid { .. })
    ));
    assert!(store.ops().is_empty());
}

// SPEC-0013-R5: the local directory store is the binary's local backend and
// refuses names that escape a release.
#[test]
fn local_dir_store_contains_assets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = LocalDirStore::new(dir.path().join("releases"));
    let tag = "assets-stable-2026.12.01";
    store.ensure_draft(tag).expect("draft");
    store.upload_new(tag, "abc", b"one").expect("put");
    assert_eq!(store.get(tag, "abc").expect("get"), Some(b"one".to_vec()));
    assert_eq!(store.get(tag, "missing").expect("get"), None);
    assert!(matches!(
        store.upload_new(tag, "abc", b"two"),
        Err(StoreError::KeyExists)
    ));
    assert_eq!(store.get(tag, "abc").expect("get"), Some(b"one".to_vec()));
    for name in ["../escape", "/absolute", "a\\b", "a//b", ""] {
        assert!(
            matches!(store.get(tag, name), Err(StoreError::InvalidKey)),
            "name {name:?} must be refused"
        );
    }
}

// SPEC-0013-R4, R32: the workflow has one maintainer trigger, uses only the
// job token, and scopes write access to the publish job.
#[test]
fn publish_job_uses_only_the_job_token() {
    let workflow = include_str!("../../../.github/workflows/publish-assets.yml");
    assert!(workflow.contains("workflow_dispatch:"));
    assert!(!workflow.contains("push:"));
    assert!(!workflow.contains("pull_request:"));
    assert!(!workflow.contains("schedule:"));
    assert!(workflow.contains("contents: write"));
    // The only credential is the job's own token; no stored secret is named.
    assert!(workflow.contains("secrets.GITHUB_TOKEN") || workflow.contains("github.token"));
    for forbidden in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "SEEKY_SIGNING_KEY",
        "PRIVATE_KEY",
        "CLOUDFLARE",
        "R2_SECRET",
    ] {
        assert!(!workflow.contains(forbidden), "{forbidden} in the workflow");
    }
}

// SPEC-0013-R32: only a maintainer trigger exists, and it creates a draft.
#[test]
fn publish_job_has_a_maintainer_trigger_only() {
    let workflow = include_str!("../../../.github/workflows/publish-assets.yml");
    assert!(workflow.contains("workflow_dispatch:"));
    assert!(!workflow.contains("push:"));
    assert!(!workflow.contains("pull_request:"));
    assert!(!workflow.contains("merge_group:"));
}

// SPEC-0013-R32, D-0156: the job runs the publisher binary by name (the package
// has two binaries) and stages the files from the committed pack recipes,
// because a hosted runner's checkout holds no model weights.
#[test]
fn publish_job_names_the_publisher_binary_and_stages_from_recipes() {
    let workflow = include_str!("../../../.github/workflows/publish-assets.yml");
    assert!(workflow.contains("-p seeky-publish --bin seeky-publish"));
    assert!(workflow.contains("seeky_model_export.stage_pack"));
    assert!(workflow.contains("--recipes tools/model-export/recipes"));
    assert!(
        !workflow.contains("source_dir:"),
        "no caller-supplied source"
    );
    // Inputs reach the shell through the environment, never by interpolation.
    assert!(!workflow.contains("--manifest \"${{"));
}

// SPEC-0013-R32: no key-generation code exists in the tool.
#[test]
fn no_key_generation_code_in_the_workspace() {
    let sources = [
        include_str!("../src/lib.rs"),
        include_str!("../src/publish.rs"),
        include_str!("../src/store.rs"),
        include_str!("../src/local.rs"),
        include_str!("../src/manifest.rs"),
    ];
    for source in sources {
        for forbidden in [
            "SigningKey",
            "Signer::",
            "generate_key",
            "private_key",
            "ed25519",
            "signing.key",
        ] {
            assert!(!source.contains(forbidden), "{forbidden} in the publisher");
        }
    }
}

// SPEC-0013-R42: the WebGPU plugin uploads like any MIT asset, under its
// content-addressed name, with no vendor acceptance path.
#[test]
fn publish_uploads_webgpu_plugin_as_allowed_asset() {
    let fixture = fixture();
    let plugin = b"synthetic-webgpu-provider".to_vec();
    let plugin_path = "ep/webgpu/plugin.dll";
    std::fs::create_dir_all(fixture.source_dir.join("ep/webgpu")).expect("mkdir");
    std::fs::write(fixture.source_dir.join(plugin_path), &plugin).expect("plugin");
    rewrite_manifest(&fixture, |manifest| {
        manifest["assets"]
            .as_array_mut()
            .expect("assets")
            .push(serde_json::json!({
                "id": "ep/webgpu/0.6.0",
                "class": "execution-provider",
                "version": "0.6.0",
                "provider": "webgpu",
                "platform": { "os": "windows", "arch": "x86_64", "isa_min": null },
                "hardware": null,
                "license": {
                    "spdx": "MIT",
                    "status": "allowed",
                    "license_file": "licenses/example/LICENSE.txt",
                    "notice_file": "licenses/example/NOTICE.txt",
                    "upstream_url": null
                },
                "files": [{
                    "role": "runtime_lib",
                    "path": plugin_path,
                    "bytes": plugin.len(),
                    "sha256": sha256_hex(&plugin)
                }]
            }));
    });

    let (store, writer) = harness();
    let outcome = publish(&store, &writer, &request(&fixture)).expect("publish");
    let name = sha256_hex(&plugin);
    assert!(store.contains(&name), "the plugin is a release asset");
    assert_eq!(outcome.assets, 2);

    let written = writer.written.borrow();
    let text = std::str::from_utf8(written.as_deref().expect("manifest")).expect("utf-8");
    let manifest: serde_json::Value =
        serde_json::from_slice(written.as_deref().unwrap()).expect("json");
    let asset = manifest["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .find(|asset| asset["id"] == "ep/webgpu/0.6.0")
        .expect("the pack is pinned");
    assert_eq!(asset["class"], "execution-provider");
    assert_eq!(asset["license"]["status"], "allowed");
    assert_eq!(asset["files"][0]["role"], "runtime_lib");
    for forbidden in ["vendor_user_accepted", "nvidia", "cuda"] {
        assert!(!text.contains(forbidden), "{forbidden} in the manifest");
    }
}

// SPEC-0013-R42: the publisher has no vendor-acceptance upload path.
#[test]
fn no_vendor_user_accepted_publish_path() {
    for source in [
        include_str!("../src/lib.rs"),
        include_str!("../src/publish.rs"),
        include_str!("../src/manifest.rs"),
        include_str!("../src/main.rs"),
    ] {
        for forbidden in [
            "vendor_user_accepted",
            "vendor-accepted",
            "acceptance.json",
            "NVIDIA_REDIST_ORIGIN",
        ] {
            assert!(!source.contains(forbidden), "{forbidden} in the publisher");
        }
    }
}

// Keep the fixture helper honest about what it writes.
#[test]
fn fixture_files_match_the_manifest() {
    let fixture = fixture();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&fixture.manifest_path).expect("manifest"))
            .expect("json");
    for file in manifest["assets"][0]["files"].as_array().expect("files") {
        let path = Path::new(file["path"].as_str().expect("path"));
        let bytes = std::fs::read(fixture.source_dir.join(path)).expect("read");
        assert_eq!(bytes.len() as u64, file["bytes"].as_u64().expect("bytes"));
        assert_eq!(sha256_hex(&bytes), file["sha256"].as_str().expect("sha256"));
    }
    let _ = &fixture.onnx;
}
