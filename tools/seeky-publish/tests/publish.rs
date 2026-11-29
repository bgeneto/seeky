//! Hermetic publish-contract tests against a fake object store
//! (SPEC-0013-R5). No network, no credential, and no real bucket: the store is
//! an in-memory map that records the operation order.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ed25519_dalek::{SigningKey, VerifyingKey};
use seeky_publish::{
    LocalDirStore, ObjectStore, PublishError, PublishPolicy, PublishRequest, StoreError, publish,
};
use sha2::{Digest, Sha256};

/// Deterministic, test-only signing seed. The production key set is untouched.
const TEST_ONLY_SEED: [u8; 32] = [0x42; 32];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Get(String),
    PutNew(String),
    Put(String),
}

#[derive(Default)]
struct FakeStore {
    objects: RefCell<BTreeMap<String, Vec<u8>>>,
    ops: RefCell<Vec<Op>>,
    corrupt_key: RefCell<Option<String>>,
}

impl FakeStore {
    fn with_object(key: &str, bytes: &[u8]) -> Self {
        let store = Self::default();
        store
            .objects
            .borrow_mut()
            .insert(key.to_owned(), bytes.to_vec());
        store
    }

    fn ops(&self) -> Vec<Op> {
        self.ops.borrow().clone()
    }

    fn contains(&self, key: &str) -> bool {
        self.objects.borrow().contains_key(key)
    }
}

impl ObjectStore for FakeStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.ops.borrow_mut().push(Op::Get(key.to_owned()));
        let value = self.objects.borrow().get(key).cloned();
        match value {
            Some(mut bytes) if self.corrupt_key.borrow().as_deref() == Some(key) => {
                if let Some(first) = bytes.first_mut() {
                    *first ^= 0xff;
                }
                Ok(Some(bytes))
            }
            other => Ok(other),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError> {
        self.ops.borrow_mut().push(Op::Put(key.to_owned()));
        self.objects
            .borrow_mut()
            .insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }

    fn put_new(&self, key: &str, bytes: &[u8]) -> Result<(), StoreError> {
        self.ops.borrow_mut().push(Op::PutNew(key.to_owned()));
        let mut objects = self.objects.borrow_mut();
        if objects.contains_key(key) {
            return Err(StoreError::KeyExists);
        }
        objects.insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }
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
        "signing_key_id": "k1",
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

fn signing_key() -> SigningKey {
    SigningKey::from_bytes(&TEST_ONLY_SEED)
}

fn request<'a>(fixture: &'a Fixture, key: &'a SigningKey) -> PublishRequest<'a> {
    PublishRequest {
        source_dir: &fixture.source_dir,
        manifest_path: &fixture.manifest_path,
        signing_key_id: "k1",
        signing_key: key,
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

// SPEC-0013-R5
#[test]
fn publish_refuses_key_overwrite() {
    let fixture = fixture();
    let key = signing_key();
    let store = FakeStore::with_object("models/example/text.onnx", b"already-published");
    let error = publish(&store, &request(&fixture, &key)).expect_err("overwrite refused");
    assert!(matches!(
        error,
        PublishError::KeyOverwriteRefused { ref key }
            if key == "models/example/text.onnx"
    ));
    assert_eq!(
        store.objects.borrow().get("models/example/text.onnx"),
        Some(&b"already-published".to_vec())
    );
    // Nothing is signed or published when an asset cannot be uploaded.
    assert!(!store.contains("manifests/stable/manifest.json"));
    assert!(!store.contains("manifests/stable/manifest.json.sig"));
}

// SPEC-0013-R5
#[test]
fn publish_verifies_by_redownload_before_signing() {
    let fixture = fixture();
    let key = signing_key();
    let store = FakeStore::default();
    store
        .corrupt_key
        .borrow_mut()
        .replace("models/example/text.onnx".to_owned());
    let error = publish(&store, &request(&fixture, &key)).expect_err("corrupt read refused");
    assert!(matches!(
        error,
        PublishError::RedownloadMismatch { ref key } if key == "models/example/text.onnx"
    ));
    assert!(!store.contains("manifests/stable/manifest.json"));
    assert!(!store.contains("manifests/stable/manifest.json.sig"));

    // In the success path the re-download happens before any signature write.
    let store = FakeStore::default();
    publish(&store, &request(&fixture, &key)).expect("publish");
    let ops = store.ops();
    let verify_get = ops
        .iter()
        .rposition(|op| op == &Op::Get("models/example/text.onnx".to_owned()))
        .expect("re-download");
    let signature_put = ops
        .iter()
        .position(|op| op == &Op::Put("manifests/stable/manifest.json.sig".to_owned()))
        .expect("signature write");
    assert!(verify_get < signature_put);
}

// SPEC-0013-R5
#[test]
fn publish_rejects_asset_without_notice() {
    let missing_notice = fixture();
    rewrite_manifest(&missing_notice, |value| {
        value["assets"][0]["license"]["notice_file"] = serde_json::json!("");
    });
    let store = FakeStore::default();
    let error = publish(&store, &request(&missing_notice, &signing_key()))
        .expect_err("missing notice refused");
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
    let store = FakeStore::default();
    assert!(matches!(
        publish(&store, &request(&missing_license, &signing_key())),
        Err(PublishError::ManifestInvalid { .. })
    ));
    assert!(store.ops().is_empty());
}

// SPEC-0013-R5
#[test]
fn publish_orders_manifest_after_assets() {
    let fixture = fixture();
    let store = FakeStore::default();
    let outcome = publish(&store, &request(&fixture, &signing_key())).expect("publish");
    assert_eq!(outcome.assets, 1);
    assert_eq!(outcome.files, 2);
    assert_eq!(outcome.signature_key, "manifests/stable/manifest.json.sig");
    assert_eq!(outcome.manifest_key, "manifests/stable/manifest.json");

    let ops = store.ops();
    let last_asset_put = ops
        .iter()
        .rposition(|op| matches!(op, Op::PutNew(_)))
        .expect("asset uploads");
    let signature_put = ops
        .iter()
        .position(|op| op == &Op::Put("manifests/stable/manifest.json.sig".to_owned()))
        .expect("signature");
    let manifest_put = ops
        .iter()
        .position(|op| op == &Op::Put("manifests/stable/manifest.json".to_owned()))
        .expect("manifest");
    assert!(last_asset_put < signature_put);
    assert!(signature_put < manifest_put);
    assert_eq!(
        ops.last(),
        Some(&Op::Put("manifests/stable/manifest.json".to_owned())),
        "the manifest is published last"
    );
}

// SPEC-0013-R5, R2: what the publisher emitted is what the client verifies.
#[test]
fn published_signature_verifies_over_the_published_bytes() {
    let fixture = fixture();
    let store = FakeStore::default();
    let outcome = publish(&store, &request(&fixture, &signing_key())).expect("publish");

    let manifest = store
        .objects
        .borrow()
        .get(&outcome.manifest_key)
        .cloned()
        .expect("manifest published");
    let signature_text = store
        .objects
        .borrow()
        .get(&outcome.signature_key)
        .cloned()
        .expect("signature published");
    let signature_text = String::from_utf8(signature_text).expect("hex");
    assert_eq!(signature_text.len(), 128);
    assert!(
        signature_text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    );

    let mut signature_bytes = [0_u8; 64];
    for (index, pair) in signature_text
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
    {
        let high = (pair[0] as char).to_digit(16).expect("hex");
        let low = (pair[1] as char).to_digit(16).expect("hex");
        signature_bytes[index] = ((high as u8) << 4) | low as u8;
    }
    let verifying_key =
        VerifyingKey::from_bytes(&signing_key().verifying_key().to_bytes()).expect("public key");
    verifying_key
        .verify_strict(
            &manifest,
            &ed25519_dalek::Signature::from_bytes(&signature_bytes),
        )
        .expect("the published signature verifies over the published bytes");

    // Canonical: compact, keys sorted, and it round-trips to the same document.
    assert!(!manifest.contains(&b'\n'));
    let text = String::from_utf8(manifest.clone()).expect("utf-8");
    assert!(text.starts_with(r#"{"assets":"#));
    let parsed: serde_json::Value = serde_json::from_slice(&manifest).expect("parses");
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&fixture.manifest_path).expect("manifest"))
            .expect("parses");
    assert_eq!(parsed, original);
    // The canonical form keeps every file path and digest the client parses.
    assert!(text.contains(&sha256_hex(&fixture.onnx)));
    assert!(text.contains(&sha256_hex(&fixture.model_json)));
    let expected: [u8; 32] = Sha256::digest(&manifest).into();
    assert_eq!(outcome.manifest_sha256, expected);
}

// SPEC-0013-R5, R25: a forbidden licence never passes, even with the flag.
#[test]
fn publish_rejects_forbidden_or_review_required_license() {
    let gpl = fixture();
    rewrite_manifest(&gpl, |value| {
        value["assets"][0]["license"]["spdx"] = serde_json::json!("GPL-3.0-only");
    });
    let store = FakeStore::default();
    assert!(matches!(
        publish(&store, &request(&gpl, &signing_key())),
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
    let store = FakeStore::default();
    assert!(matches!(
        publish(&store, &request(&review, &signing_key())),
        Err(PublishError::ReviewRequiredLicenseRefused { .. })
    ));
    let review_key = signing_key();
    let flagged = PublishRequest {
        policy: PublishPolicy {
            allow_review_required_license: true,
        },
        ..request(&review, &review_key)
    };
    publish(&store, &flagged).expect("the explicit review flag admits it");

    let forbidden = fixture();
    rewrite_manifest(&forbidden, |value| {
        value["assets"][0]["license"]["spdx"] = serde_json::json!("AGPL-3.0-only");
        value["assets"][0]["license"]["status"] = serde_json::json!("review_required");
    });
    let key = signing_key();
    let flagged = PublishRequest {
        policy: PublishPolicy {
            allow_review_required_license: true,
        },
        ..request(&forbidden, &key)
    };
    assert!(matches!(
        publish(&FakeStore::default(), &flagged),
        Err(PublishError::LicenseNotAllowed { .. })
    ));
}

// SPEC-0013-R5: re-publishing identical bytes reuses the immutable keys.
#[test]
fn publish_is_idempotent_for_identical_bytes() {
    let fixture = fixture();
    let key = signing_key();
    let store = FakeStore::default();
    let first = publish(&store, &request(&fixture, &key)).expect("first publish");
    assert!(first.reused_keys.is_empty());
    let second = publish(&store, &request(&fixture, &key)).expect("second publish");
    assert_eq!(second.reused_keys.len(), 2);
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
    let store = FakeStore::default();
    assert!(matches!(
        publish(&store, &request(&fixture, &signing_key())),
        Err(PublishError::ArtifactMismatch { ref path, .. })
            if path == "models/example/text.onnx"
    ));
    assert!(store.ops().is_empty());
}

// SPEC-0013-R5: the local directory store is the binary's only backend and
// refuses keys that escape its root.
#[test]
fn local_dir_store_contains_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = LocalDirStore::new(dir.path().join("bucket"));
    store.put_new("a/b.bin", b"one").expect("put");
    assert_eq!(store.get("a/b.bin").expect("get"), Some(b"one".to_vec()));
    assert_eq!(store.get("a/missing.bin").expect("get"), None);
    assert!(matches!(
        store.put_new("a/b.bin", b"two"),
        Err(StoreError::KeyExists)
    ));
    assert_eq!(store.get("a/b.bin").expect("get"), Some(b"one".to_vec()));
    for key in ["../escape", "/absolute", "a\\b", "a//b", ""] {
        assert!(
            matches!(store.get(key), Err(StoreError::InvalidKey)),
            "key {key:?} must be refused"
        );
    }
}

// SPEC-0013-R32: no key is generated anywhere in the tool; the CLI refuses a
// missing or malformed key file rather than creating one.
#[test]
fn run_never_generates_a_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixture = fixture();
    let key_path = dir.path().join("signing.key");
    let failure = seeky_publish::run(&[
        "--manifest".to_owned(),
        fixture.manifest_path.display().to_string(),
        "--source-dir".to_owned(),
        fixture.source_dir.display().to_string(),
        "--store-dir".to_owned(),
        dir.path().join("bucket").display().to_string(),
        "--key-id".to_owned(),
        "k1".to_owned(),
        "--key-file".to_owned(),
        key_path.display().to_string(),
    ])
    .expect_err("a missing key file is a usage failure");
    assert_eq!(failure.code, 2);
    assert!(failure.message.contains("could not be read"));
    assert!(!key_path.exists(), "the tool must not create a key file");

    // A malformed key file is refused, not replaced.
    std::fs::write(&key_path, b"not a key").expect("write");
    let failure = seeky_publish::run(&[
        "--manifest".to_owned(),
        fixture.manifest_path.display().to_string(),
        "--source-dir".to_owned(),
        fixture.source_dir.display().to_string(),
        "--store-dir".to_owned(),
        dir.path().join("bucket").display().to_string(),
        "--key-id".to_owned(),
        "k1".to_owned(),
        "--key-file".to_owned(),
        key_path.display().to_string(),
    ])
    .expect_err("a malformed key file is a usage failure");
    assert_eq!(failure.code, 2);
    assert_eq!(
        std::fs::read(&key_path).expect("read"),
        b"not a key".to_vec()
    );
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
