//! The committed asset manifest pins the provisional default text embedder pack
//! (ADR-0043) under the pinned-manifest design (ADR-0042, SPEC-0013 v0.5).
//!
//! These tests read the exact bytes the release build embeds, so a change to the
//! pack's digests, licence, or file set fails here before it can ship. The
//! fixture is the committed file, not a synthetic one: it is the artifact the
//! publisher will upload and the client will install.

use seeky_core::{AssetClass, CpuIsaLevel, FileRole, LicenseStatus, PlatformArch, PlatformOs};
use seeky_provision::{
    DEFAULT_CHANNEL, DEFAULT_SET_LIMIT_BYTES, LicenseGate, ManifestSource, SkipReason,
    TargetProfile, load_trusted_manifest, select_default_set,
};

/// The exact bytes compiled into the build.
const COMMITTED: &[u8] = include_bytes!("../manifests/stable.json");

/// The workspace manifest, for the `ort` binding pin (SPEC-0013-R43).
const WORKSPACE: &str = include_str!("../../../Cargo.toml");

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
    load_trusted_manifest(
        DEFAULT_CHANNEL,
        ManifestSource::Embedded,
        env!("CARGO_PKG_VERSION"),
    )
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
        9,
        "the stable channel pins the ONNX Runtime asset per platform, the \
         embedder, three WebGPU packs, the ADR-0049 CPU OCR pack, and the \
         D-0177 opt-in CPU reranker pack"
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

/// The opt-in CPU reranker asset ID (WP-4.8, D-0177).
const RERANKER_PACK: &str = "rerank/hs-rerank-1/6bc7caf4";

/// The six files of the opt-in hs-rerank-1 published_mixed pack.
const RERANKER_FILES: [(FileRole, &str, u64, &str); 6] = [
    (
        FileRole::ModelJson,
        "models/reranker/hs-rerank-1/6bc7caf4/model.json",
        3_221,
        "66171a43e0718454442e9568e6d56a06462d2eea9ff65b8893b7956e63c4663f",
    ),
    (
        FileRole::Tokenizer,
        "models/reranker/hs-rerank-1/6bc7caf4/tokenizer.json",
        34_363_188,
        "609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f",
    ),
    (
        FileRole::Onnx,
        "models/reranker/hs-rerank-1/6bc7caf4/cross_encoder_published_mixed.onnx",
        160_582_339,
        "c866580692c6bf274b11ca622db4329f4cbfd6f08f96af964badc31d748ef243",
    ),
    (
        FileRole::Parity,
        "models/reranker/hs-rerank-1/6bc7caf4/parity_cross_encoder.jsonl",
        3_089,
        "f0e6756328d1e529c2c71301ed14a8f4c23b109fda0cabbd51063c4abfbc714b",
    ),
    (
        FileRole::License,
        "licenses/rerank-hs-rerank-1/LICENSE.txt",
        1_081,
        "c169fe9682eeb08bad0c76204b1ced38d3eb0bb814ed63aab578fceb71395bf2",
    ),
    (
        FileRole::Notice,
        "licenses/rerank-hs-rerank-1/NOTICE.txt",
        945,
        "b846d22427b1b246e02b8e434a3340cef8c33eb6b001853b98278fc1cb195f13",
    ),
];

// WP-4.8 / D-0177: the committed manifest pins hs-rerank-1 as an opt-in CPU
// reranker pack with MIT licence and exact SHA-256s, outside the default set.
#[test]
fn committed_manifest_pins_the_opt_in_reranker_pack() {
    let verified = trusted();
    let asset = verified
        .manifest()
        .assets
        .iter()
        .find(|asset| asset.id.as_str() == RERANKER_PACK)
        .expect("the opt-in reranker asset is pinned");
    assert_eq!(asset.class, AssetClass::RerankerModel);
    assert_eq!(asset.version, "6bc7caf4");
    assert_eq!(asset.provider, "cpu");
    assert_eq!(asset.platform.os, PlatformOs::Any);
    assert_eq!(asset.platform.arch, PlatformArch::Any);
    assert!(asset.platform.isa_min.is_none());
    assert!(asset.hardware.is_none());
    assert!(asset.has_model_json());
    assert_eq!(asset.total_bytes(), Some(194_953_863));
    assert_eq!(asset.license.spdx, "MIT");
    assert_eq!(asset.license.status, LicenseStatus::Allowed);
    assert_eq!(
        LicenseGate::new().check_asset(asset),
        Ok(LicenseStatus::Allowed)
    );

    assert_eq!(asset.files.len(), RERANKER_FILES.len());
    for (index, (role, path, bytes, sha256)) in RERANKER_FILES.iter().enumerate() {
        let file = &asset.files[index];
        assert_eq!(file.role, *role);
        assert_eq!(file.path, *path);
        assert_eq!(file.bytes, *bytes);
        assert_eq!(hex(&file.sha256), *sha256);
    }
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
    // SPEC-0013-R43: the default set now carries the ONNX Runtime asset for
    // this platform, so a release build has a runtime to load.
    assert_eq!(
        set.runtime.as_ref().map(|asset| asset.id.as_str()),
        Some(RUNTIME_WINDOWS)
    );
    assert!(
        set.reranker.is_none(),
        "reranker is opt-in outside the default set (D-0137, D-0177)"
    );
    // The default set has no optional pack; the other platforms' WebGPU packs
    // and runtime assets are reported as skipped, never selected.
    for skipped in &set.skipped {
        assert!(
            skipped.id.as_str().starts_with("ep/webgpu/")
                || skipped.id.as_str().starts_with("runtime/onnxruntime/"),
            "{} is not an optional or off-platform asset",
            skipped.id
        );
        assert_eq!(skipped.reason, SkipReason::PlatformMismatch);
    }

    // The ONNX Runtime 1.32.0 runtime asset this machine installs.
    let runtime_bytes = set
        .runtime
        .as_ref()
        .expect("runtime")
        .total_bytes()
        .expect("no overflow");
    assert_eq!(runtime_bytes, 23_012_181);
    let pack_bytes = set.embedder.as_ref().expect("embedder").total_bytes();
    assert_eq!(pack_bytes, Some(164_668_758));
    assert_eq!(DEFAULT_SET_LIMIT_BYTES, 350_000_000);
    assert!(
        pack_bytes.expect("no overflow") + runtime_bytes < DEFAULT_SET_LIMIT_BYTES,
        "pack plus CPU runtime must fit D2"
    );
}

/// The three platform packs SPEC-0013-R40 names.
const WEBGPU: [(&str, &str, &str, &str); 3] = [
    (
        "ep/webgpu/0.6.0-seeky.2-windows-x64",
        "windows",
        "x86_64",
        "0.6.0-seeky.2",
    ),
    (
        "ep/webgpu/0.6.0-seeky.1-linux-x64",
        "linux",
        "x86_64",
        "0.6.0-seeky.1",
    ),
    ("ep/webgpu/0.6.0-macos-arm64", "macos", "aarch64", "0.6.0"),
];

// SPEC-0013-R39: each pack is a normal MIT execution-provider asset with the
// standard Seeky origin, no vendor terms, and no archive member.
#[test]
fn webgpu_pack_is_a_normal_allowed_asset() {
    let verified = trusted();
    for (id, os, arch, version) in WEBGPU {
        let asset = verified
            .manifest()
            .assets
            .iter()
            .find(|asset| asset.id.as_str() == id)
            .unwrap_or_else(|| panic!("{id} is pinned"));
        assert_eq!(asset.class, AssetClass::ExecutionProvider);
        assert_eq!(asset.provider, "webgpu");
        assert_eq!(asset.version, version);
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
    // The stock Linux recipe, the macOS pack and the source-built packs share
    // the ORT licence and third-party notice bytes; their Seeky notices differ.
    // The stock Linux pack is no longer listed in the manifest.
    assert_eq!(digests.len(), 13);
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

/// The one ONNX Runtime 1.32.0 asset per platform (SPEC-0013-R43).
const RUNTIME: [(&str, &str, &str, &str); 3] = [
    (
        "runtime/onnxruntime/1.32.0-windows-x64",
        "windows",
        "x86_64",
        "onnxruntime.dll",
    ),
    (
        "runtime/onnxruntime/1.32.0-linux-x64",
        "linux",
        "x86_64",
        "libonnxruntime.so",
    ),
    (
        "runtime/onnxruntime/1.32.0-macos-arm64",
        "macos",
        "aarch64",
        "libonnxruntime.dylib",
    ),
];

/// The asset this machine's default set installs.
const RUNTIME_WINDOWS: &str = "runtime/onnxruntime/1.32.0-windows-x64";

fn runtime_asset<'a>(
    verified: &'a seeky_provision::VerifiedManifest,
    id: &str,
) -> &'a seeky_core::AssetEntry {
    verified
        .manifest()
        .assets
        .iter()
        .find(|asset| asset.id.as_str() == id && asset.class == AssetClass::Runtime)
        .unwrap_or_else(|| panic!("{id} is pinned as a runtime asset"))
}

fn file_with_role(
    asset: &seeky_core::AssetEntry,
    role: FileRole,
) -> Option<&seeky_core::AssetFile> {
    asset.files.iter().find(|file| file.role == role)
}

// SPEC-0013-R43: one ONNX Runtime 1.32.0 asset per platform, MIT, pinned by
// SHA-256, carrying the single core library the `ort` binding loads for both
// the CPU and the opt-in WebGPU provider.
#[test]
fn onnxruntime_asset_is_1_32_for_cpu_and_webgpu() {
    let verified = trusted();
    for (id, os, arch, library) in RUNTIME {
        let asset = runtime_asset(&verified, id);
        assert_eq!(asset.class, AssetClass::Runtime);
        assert_eq!(asset.version, "1.32.0");
        assert_eq!(asset.provider, "cpu");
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
        assert!(!asset.has_model_json(), "a runtime is not a model");

        // Exactly one core library, named as SPEC-0013 §4.9 pins it, and the
        // licence/notice files the asset declares are part of the asset.
        let libraries: Vec<&str> = asset
            .files
            .iter()
            .filter(|file| file.role == FileRole::RuntimeLib)
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(libraries.len(), 1, "{id} pins one core library");
        assert!(
            libraries[0].ends_with(&format!("/{library}")),
            "{} is the pinned library name",
            libraries[0]
        );
        let paths: Vec<&str> = asset.files.iter().map(|file| file.path.as_str()).collect();
        assert!(paths.contains(&asset.license.license_file.as_str()));
        assert!(paths.contains(&asset.license.notice_file.as_str()));
        assert!(
            asset
                .files
                .iter()
                .any(|file| file.role == FileRole::ThirdPartyNotice),
            "{id} ships the upstream third-party notices"
        );
        // The pin is a real digest, not a placeholder.
        let library_file = file_with_role(asset, FileRole::RuntimeLib).expect("core library");
        assert!(library_file.bytes > 1_000_000, "a real shared library");
        assert!(
            verified.pins_file(&library_file.sha256),
            "{id}'s core library is pinned by the embedded manifest"
        );
    }

    // ADR-0053 decision 5: the WebGPU provider never swaps the core runtime, so
    // the CPU default set and a WebGPU-capable profile select the same asset.
    let webgpu_profile = TargetProfile {
        os: PlatformOs::Windows,
        arch: PlatformArch::X86_64,
        isa: CpuIsaLevel::Avx2,
        hardware_vendors: vec!["gpu-webgpu".to_string()],
    };
    let cpu = select_default_set(&verified, &cpu_profile());
    let webgpu = select_default_set(&verified, &webgpu_profile);
    assert_eq!(
        cpu.runtime.as_ref().map(|asset| asset.id.as_str()),
        Some(RUNTIME_WINDOWS)
    );
    assert_eq!(
        webgpu.runtime.as_ref().map(|asset| asset.id.as_str()),
        Some(RUNTIME_WINDOWS),
        "the same shared library serves CPU and the WebGPU provider"
    );

    // The binding this asset version is pinned to (SPEC-0013-R43).
    assert!(
        WORKSPACE.contains("ort = { version = \"=2.0.0-rc.15\""),
        "the workspace pins ort 2.0.0-rc.15"
    );
    assert!(
        WORKSPACE.contains("\"api-31\""),
        "the workspace pins ORT API level 31"
    );
}

// SPEC-0013-R43 inspection: never two ONNX Runtime runtime assets for one
// platform, and never a per-provider core runtime.
#[test]
fn no_second_ort_runtime_asset() {
    let verified = trusted();
    let profiles = [
        TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2),
        TargetProfile::cpu(PlatformOs::Linux, PlatformArch::X86_64, CpuIsaLevel::Avx2),
        TargetProfile::cpu(PlatformOs::MacOs, PlatformArch::Aarch64, CpuIsaLevel::Neon),
    ];
    for profile in &profiles {
        let matching: Vec<&str> = verified
            .manifest()
            .assets
            .iter()
            .filter(|asset| asset.class == AssetClass::Runtime)
            .filter(|asset| profile.rejection(asset).is_none())
            .map(|asset| asset.id.as_str())
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "{profile:?} must match exactly one runtime asset, found {matching:?}"
        );
    }

    // Every runtime asset is the CPU core runtime of ONNX Runtime: no
    // per-provider core runtime, no second inference engine, and one library.
    let names = [
        "onnxruntime.dll",
        "libonnxruntime.so",
        "libonnxruntime.dylib",
    ];
    for asset in verified
        .manifest()
        .assets
        .iter()
        .filter(|asset| asset.class == AssetClass::Runtime)
    {
        assert!(
            asset.id.as_str().starts_with("runtime/onnxruntime/1.32.0"),
            "{} is an ONNX Runtime 1.32.0 asset",
            asset.id
        );
        assert_eq!(asset.provider, "cpu", "no per-provider core runtime");
        let library = file_with_role(asset, FileRole::RuntimeLib).expect("core library");
        let name = library.path.rsplit('/').next().unwrap_or_default();
        assert!(names.contains(&name), "{name} is an ORT core library name");
        assert!(
            !asset
                .files
                .iter()
                .any(|file| file.role == FileRole::RuntimeData),
            "{} carries no second runtime component",
            asset.id
        );
    }
}

/// The CPU OCR pack of ADR-0130.
const OCR_PACK: &str = "ocr/sumoocr-tiny/09471fb1-fp32";

/// The seven files of the pack: the two graphs that `dequantize_published`
/// makes of the published INT8 files, and the files of the recipe.
const OCR_FILES: [(FileRole, &str, u64, &str); 7] = [
    (
        FileRole::ModelJson,
        "ocr/sumoocr-tiny/model.json",
        5_701,
        "03b1b4a5928010b918ec7e6f650c1ce2bed00c93dc55a17dac2102ce2fe3345e",
    ),
    (
        FileRole::Onnx,
        "ocr/sumoocr-tiny/det.onnx",
        1_787_145,
        "ae50405091b864e77c702fe1586e5d3f8fb128edd1f042a7d661dd9a9a794863",
    ),
    (
        FileRole::Other,
        "ocr/sumoocr-tiny/rec.onnx",
        2_461_710,
        "a85f22a4c79ba05ebd8bdc8aca797812765f64d6eafeac547ac7db10faeefada",
    ),
    (
        FileRole::Tokenizer,
        "ocr/sumoocr-tiny/rec_dict.txt",
        2_407,
        "8a66ae6053f3dbe469f3fee3c4d4df445332da0a16902a3690181f590c2a8d12",
    ),
    (
        FileRole::Parity,
        "ocr/sumoocr-tiny/parity.jsonl",
        188,
        "fa47faa14b9a91b525fd4e4267c06f76a66cf8fccf7f2c531c2d8d91daf9a038",
    ),
    (
        FileRole::License,
        "ocr/sumoocr-tiny/LICENSE",
        11_338,
        "a0364a138c8080394709350b6f229282cfd39c96c51a50b642dfe62983a0cf25",
    ),
    (
        FileRole::Notice,
        "ocr/sumoocr-tiny/NOTICE",
        1_194,
        "bee267dfa017eee73cc131673a5a95912fcd7f6bafac1bb4cec2d07115b611da",
    ),
];

// ADR-0130 / SPEC-0009-R6: the stable channel pins the SumoOCR tiny CPU OCR
// pack, Apache-2.0, provider-neutral, inside O3, with every file under one
// directory so the installed pack keeps `model.json`'s bare file names.
#[test]
fn committed_manifest_pins_the_cpu_ocr_pack() {
    let verified = trusted();
    let ocr: Vec<_> = verified
        .manifest()
        .assets
        .iter()
        .filter(|asset| asset.class == AssetClass::OcrPack)
        .collect();
    assert_eq!(ocr.len(), 1, "exactly one CPU OCR pack");
    let pack = ocr[0];
    assert_eq!(pack.id.as_str(), OCR_PACK);
    assert_eq!(pack.version, "09471fb1-fp32");
    assert_eq!(pack.provider, "cpu");
    assert_eq!(pack.platform.os, PlatformOs::Any);
    assert_eq!(pack.platform.arch, PlatformArch::Any);
    assert_eq!(pack.license.spdx, "Apache-2.0");
    assert_eq!(
        LicenseGate::new().check_asset(pack),
        Ok(LicenseStatus::Allowed)
    );
    assert_eq!(
        pack.license.upstream_url.as_deref(),
        Some(
            "https://huggingface.co/docsumo/sumoOCR-tiny/tree/\
             09471fb1612668491f9904a14e0407e76d7aaae8"
        )
    );
    assert_eq!(pack.license.license_file, "ocr/sumoocr-tiny/LICENSE");
    assert_eq!(pack.license.notice_file, "ocr/sumoocr-tiny/NOTICE");
    assert!(pack.has_model_json());
    let total = pack.total_bytes().expect("sized");
    assert!(total <= 150_000_000, "O3: {total} bytes");
    let files: Vec<_> = pack
        .files
        .iter()
        .map(|file| (file.role, file.path.as_str(), file.bytes, hex(&file.sha256)))
        .collect();
    let pinned: Vec<_> = OCR_FILES
        .iter()
        .map(|(role, path, bytes, sha256)| (*role, *path, *bytes, (*sha256).to_owned()))
        .collect();
    assert_eq!(files, pinned);
    assert!(
        pack.files
            .iter()
            .all(|file| file.path.starts_with("ocr/sumoocr-tiny/")
                && file.path.matches('/').count() == 2),
        "every OCR file sits directly in ocr/sumoocr-tiny/"
    );
}

// SPEC-0013-R48: the pack that SumoOCR replaced is in the list of replaced
// packs with the hashes that installations have, and no id is in both lists.
#[test]
fn the_replaced_list_names_the_old_ocr_pack_with_its_hashes() {
    const REPLACED: &[u8] = include_bytes!("../manifests/replaced.json");
    let list: serde_json::Value = serde_json::from_slice(REPLACED).expect("the list is JSON");
    // A hash is read from borrowed text, so the entries are read from text.
    let entries = list["assets"].to_string();
    let replaced: Vec<seeky_core::AssetEntry> =
        serde_json::from_str(&entries).expect("entries of a manifest");
    assert_eq!(replaced.len(), 1);
    let old = &replaced[0];
    assert_eq!(old.id.as_str(), "ocr/ppocrv6-tiny/2ba1506c-2612ab37");
    assert_eq!(old.class, AssetClass::OcrPack);
    assert_eq!(old.version, "2ba1506c-2612ab37");
    assert_eq!(old.provider, "cpu");
    let files: Vec<_> = old
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.bytes, hex(&file.sha256)))
        .collect();
    let pinned: Vec<_> = [
        (
            "model.json",
            5_691,
            "5709c9437d7c87b996b1e5ed6490f3900feb3671e20f89d500fe3ccb6836dc58",
        ),
        (
            "det.onnx",
            1_780_590,
            "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8",
        ),
        (
            "rec.onnx",
            4_462_639,
            "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6",
        ),
        (
            "rec_dict.txt",
            27_156,
            "c5cbe34ef40c29c4df07ed012bf96569cb69a2d2a01a07027e9f13cb832bd9cd",
        ),
        (
            "parity.jsonl",
            188,
            "fa47faa14b9a91b525fd4e4267c06f76a66cf8fccf7f2c531c2d8d91daf9a038",
        ),
        (
            "LICENSE",
            11_358,
            "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
        ),
        (
            "NOTICE",
            498,
            "dc7dadba6dbeac011b240f2cda47f89662f079b58ac9103c9b2fea18f6a43b4b",
        ),
    ]
    .iter()
    .map(|(name, bytes, sha256)| {
        (
            format!("ocr/ppocrv6-tiny/{name}"),
            *bytes,
            (*sha256).to_owned(),
        )
    })
    .collect();
    let pinned: Vec<_> = pinned
        .iter()
        .map(|(path, bytes, sha256)| (path.as_str(), *bytes, sha256.clone()))
        .collect();
    assert_eq!(files, pinned);
    assert!(
        trusted()
            .manifest()
            .assets
            .iter()
            .all(|asset| asset.id != old.id),
        "{} is in both lists",
        old.id
    );
}
