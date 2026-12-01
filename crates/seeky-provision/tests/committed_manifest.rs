//! The committed asset manifest pins the provisional default text embedder pack
//! (ADR-0043) under the pinned-manifest design (ADR-0042, SPEC-0013 v0.5).
//!
//! These tests read the exact bytes the release build embeds, so a change to the
//! pack's digests, licence, or file set fails here before it can ship. The
//! fixture is the committed file, not a synthetic one: it is the artifact the
//! publisher will upload and the client will install.

use seeky_core::{AssetClass, CpuIsaLevel, FileRole, LicenseStatus, PlatformArch, PlatformOs};
use seeky_provision::{
    DEFAULT_CHANNEL, DEFAULT_SET_LIMIT_BYTES, LicenseGate, ManifestSource, TargetProfile,
    load_trusted_manifest, select_default_set,
};

/// The exact bytes compiled into the build.
const COMMITTED: &[u8] = include_bytes!("../manifests/stable.json");

/// The asset ID ADR-0043 names.
const PACK: &str = "embed/bekko-a8m/c721113d";

/// The deployed graph of the WP-2.6 Stage B parity check (ADR-0043 decision 2).
const DEPLOYED_ONNX: (&str, u64, &str) = (
    "models/embedding/bekko-a8m/c721113d/text_published_mixed.onnx",
    130_099_924,
    "5f9c543bc1ca125809c7f17e7b0a1a8e9cb7905390aeef0f533c04590982a4f8",
);

/// The six files of the pack, in the manifest's role order.
const FILES: [(FileRole, &str, u64, &str); 6] = [
    (
        FileRole::ModelJson,
        "models/embedding/bekko-a8m/c721113d/model.json",
        3_100,
        "371cd292b487bfe047cec9084f485123fac23b887276e4f16f875206b3c20c76",
    ),
    (
        FileRole::Tokenizer,
        "models/embedding/bekko-a8m/c721113d/tokenizer.json",
        34_363_442,
        "8bd47075711f75a143d1b78e01a41cc65c1c591b00d3cfeffc23db07adce1392",
    ),
    (
        FileRole::Onnx,
        DEPLOYED_ONNX.0,
        DEPLOYED_ONNX.1,
        DEPLOYED_ONNX.2,
    ),
    (
        FileRole::Parity,
        "models/embedding/bekko-a8m/c721113d/parity_text.jsonl",
        200_464,
        "4677bfcd5a37792c3a1d6cda78d3f4e723253b2e5581a701279bd5e67e4bc537",
    ),
    (
        FileRole::License,
        "licenses/embed-bekko-a8m/LICENSE.txt",
        1_096,
        "94af252942125f04103b40da569d72443f3addf5f331f1fea9fa95dcbf5ddf67",
    ),
    (
        FileRole::Notice,
        "licenses/embed-bekko-a8m/NOTICE.txt",
        732,
        "11ce12f951143114cef90e0c4674ce221c5831714abe6818549518fc340d5c83",
    ),
];

fn cpu_profile() -> TargetProfile {
    TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2)
}

fn trusted() -> seeky_provision::VerifiedManifest {
    load_trusted_manifest(DEFAULT_CHANNEL, ManifestSource::Embedded, "0.6.0")
        .expect("the committed manifest loads")
}

fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ADR-0043 decision 3 / SPEC-0013-R6: the committed manifest names the pack.
#[test]
fn committed_manifest_pins_the_default_embedder_pack() {
    let verified = trusted();
    let assets = &verified.manifest().assets;
    assert_eq!(
        assets.len(),
        4,
        "the stable channel pins the embedder and three WebGPU packs"
    );
    let asset = assets
        .iter()
        .find(|asset| asset.id.as_str() == PACK)
        .expect("the embedder asset is pinned");
    assert_eq!(asset.id.as_str(), PACK);
    assert_eq!(asset.class, seeky_core::AssetClass::EmbeddingModel);
    assert_eq!(asset.version, "c721113d");
    assert_eq!(asset.provider, "cpu");
    assert_eq!(asset.platform.os, PlatformOs::Any);
    assert_eq!(asset.platform.arch, PlatformArch::Any);
    assert!(asset.platform.isa_min.is_none());
    assert!(asset.hardware.is_none());
    assert!(asset.has_model_json());
    assert_eq!(asset.total_bytes(), Some(164_668_758));

    let files = &asset.files;
    assert_eq!(files.len(), FILES.len());
    for (index, (role, path, bytes, sha256)) in FILES.iter().enumerate() {
        let file = &files[index];
        assert_eq!(file.role, *role);
        assert_eq!(file.path, *path);
        assert_eq!(file.bytes, *bytes);
        assert_eq!(hex(&file.sha256), *sha256);
    }

    // ADR-0042: the pinned manifest names no signing key.
    assert!(verified.signing_key_id().is_none());
    assert!(verified.pins_file(&files[2].sha256));
}

// SPEC-0013-R25 / ADR-0022: the pack's licence metadata clears the gate, and
// the licence files are part of the pack itself.
#[test]
fn committed_pack_licence_is_allowed_and_self_contained() {
    let verified = trusted();
    let asset = verified
        .manifest()
        .assets
        .iter()
        .find(|asset| asset.id.as_str() == PACK)
        .expect("the embedder asset is pinned");
    assert_eq!(asset.license.spdx, "MIT");
    assert_eq!(asset.license.status, LicenseStatus::Allowed);
    assert_eq!(
        LicenseGate::new().check_asset(asset),
        Ok(LicenseStatus::Allowed)
    );
    let upstream = asset.license.upstream_url.as_deref().expect("pinned URL");
    assert!(upstream.contains("c721113d59a1d91b447450324f51c4b3332c924a"));

    let paths: Vec<&str> = asset.files.iter().map(|file| file.path.as_str()).collect();
    assert!(paths.contains(&asset.license.license_file.as_str()));
    assert!(paths.contains(&asset.license.notice_file.as_str()));
}

// SPEC-0013-R6, ADR-0037: the pack is the default embedder and it fits D2 with
// the CPU runtime.
#[test]
fn committed_default_set_is_the_pack_and_fits_d2() {
    let verified = trusted();
    let set = select_default_set(&verified, &cpu_profile());
    assert_eq!(
        set.embedder.as_ref().map(|asset| asset.id.as_str()),
        Some(PACK)
    );
    assert!(set.runtime.is_none(), "no runtime asset is pinned yet");
    assert!(set.reranker.is_none(), "no reranker asset is pinned yet");
    // The default set has no optional pack; the other platforms' WebGPU packs
    // are reported as skipped, never selected.
    assert!(
        set.skipped
            .iter()
            .all(|skipped| skipped.id.as_str().starts_with("ep/webgpu/"))
    );

    // The ONNX Runtime CPU asset the WP-0.6 gate measured (SPEC-0013 4.1).
    let runtime_bytes = 14_877_304_u64;
    let pack_bytes = set.embedder.as_ref().expect("embedder").total_bytes();
    assert_eq!(pack_bytes, Some(164_668_758));
    assert_eq!(DEFAULT_SET_LIMIT_BYTES, 350_000_000);
    assert!(
        pack_bytes.expect("no overflow") + runtime_bytes < DEFAULT_SET_LIMIT_BYTES,
        "pack plus CPU runtime must fit D2"
    );
}

/// The three platform packs SPEC-0013-R40 names.
const WEBGPU: [(&str, &str, &str); 3] = [
    ("ep/webgpu/0.6.0-windows-x64", "windows", "x86_64"),
    ("ep/webgpu/0.6.0-linux-x64", "linux", "x86_64"),
    ("ep/webgpu/0.6.0-macos-arm64", "macos", "aarch64"),
];

// SPEC-0013-R39: each pack is a normal MIT execution-provider asset with the
// standard Seeky origin, no vendor terms, and no archive member.
#[test]
fn webgpu_pack_is_a_normal_allowed_asset() {
    let verified = trusted();
    for (id, os, arch) in WEBGPU {
        let asset = verified
            .manifest()
            .assets
            .iter()
            .find(|asset| asset.id.as_str() == id)
            .unwrap_or_else(|| panic!("{id} is pinned"));
        assert_eq!(asset.class, AssetClass::ExecutionProvider);
        assert_eq!(asset.provider, "webgpu");
        assert_eq!(asset.version, "0.6.0");
        assert_eq!(asset.platform.os.as_str(), os);
        assert_eq!(asset.platform.arch.as_str(), arch);
        assert!(asset.platform.isa_min.is_none());
        assert!(asset.hardware.is_none());
        assert_eq!(asset.license.spdx, "MIT");
        assert_eq!(asset.license.status, LicenseStatus::Allowed);
        assert_eq!(
            LicenseGate::new().check_asset(asset),
            Ok(LicenseStatus::Allowed)
        );
        let paths: Vec<&str> = asset.files.iter().map(|file| file.path.as_str()).collect();
        assert!(paths.contains(&asset.license.license_file.as_str()));
        assert!(paths.contains(&asset.license.notice_file.as_str()));
        assert!(
            asset
                .files
                .iter()
                .any(|file| file.role == FileRole::RuntimeLib)
        );
        assert!(!asset.has_model_json(), "a pack is not a model");
    }
}

// SPEC-0013-R39: every pack file is fetched as `<source>/<sha256>`; the
// manifest never names a vendor archive, a second origin, or terms.
#[test]
fn webgpu_pack_files_are_content_addressed() {
    let verified = trusted();
    let mut digests = std::collections::HashSet::new();
    for asset in verified
        .manifest()
        .assets
        .iter()
        .filter(|asset| asset.class == AssetClass::ExecutionProvider)
    {
        for file in &asset.files {
            assert!(
                !file.path.ends_with(".zip")
                    && !file.path.ends_with(".tar")
                    && !file.path.ends_with(".whl")
                    && !file.path.ends_with(".7z"),
                "{} must be a plain file, not an archive",
                file.path
            );
            assert!(
                !file.path.contains("http"),
                "{} must be a POSIX-relative path",
                file.path
            );
            let digest = hex(&file.sha256);
            assert_eq!(digest.len(), 64);
            assert!(
                digest
                    .chars()
                    .all(|character| character.is_ascii_hexdigit()
                        && !character.is_ascii_uppercase()),
                "the release name is lowercase SHA-256"
            );
            digests.insert(digest);
        }
    }
    // 15 pack files collapse to 11 content-addressed release names: the Seeky
    // notice is shared by all three platforms, and the Linux/macOS licence and
    // upstream notice are each shared by two.
    assert_eq!(digests.len(), 11);
}

// SPEC-0013-R39: the committed pack has no vendor origin, vendor terms, or
// vendor acceptance field.
#[test]
fn webgpu_pack_has_no_vendor_origin_or_terms() {
    let text = std::str::from_utf8(COMMITTED)
        .expect("utf-8")
        .to_ascii_lowercase();
    for forbidden in [
        "nvidia",
        "cuda",
        "vendor_user_accepted",
        "vendor-accept",
        "redist_origin",
        "acceptance.json",
        "developer.nvidia.com",
    ] {
        assert!(
            !text.contains(forbidden),
            "the committed manifest must not name `{forbidden}`"
        );
    }
}

// The publisher re-emits the manifest as canonical JSON (sorted keys, compact,
// no trailing whitespace); the committed file must already be that form, so a
// publish rewrites no bytes the client trusts (ADR-0042 decision 1).
#[test]
fn committed_manifest_is_in_canonical_form() {
    let value: serde_json::Value = serde_json::from_slice(COMMITTED).expect("the manifest is JSON");
    let canonical = serde_json::to_vec(&value).expect("serialize");
    assert_eq!(
        canonical, COMMITTED,
        "the committed manifest must be canonical (sorted keys, compact)"
    );
}
