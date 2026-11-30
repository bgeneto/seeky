//! Shared in-memory manifest fixtures for unit tests.
//!
//! The values are synthetic: the digests are constant byte patterns, the sizes
//! are realistic only in order of magnitude, and no file is read from disk.

use seeky_core::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetClass, AssetEntry, AssetFile, AssetId, AssetLicense,
    AssetManifest, CpuIsaLevel, FileRole, LicenseStatus, PlatformArch, PlatformOs, PlatformReq,
};
use sha2::{Digest, Sha256};

use crate::trusted::VerifiedManifest;

/// Wrap a fixture manifest the way the trusted loader wraps the embedded
/// bytes, without a signature: tests run in debug builds and never touch the
/// dormant verifier.
pub(crate) fn trusted(manifest: &AssetManifest) -> VerifiedManifest {
    let bytes = serde_json::to_vec(manifest).expect("fixture serializes");
    VerifiedManifest::from_bytes(&bytes, None).expect("the fixture manifest parses")
}

/// A deterministic 32-byte digest (every byte equal to `byte`).
pub(crate) fn sha(byte: u8) -> [u8; 32] {
    [byte; 32]
}

/// The SHA-256 of a payload, as the manifest records it.
pub(crate) fn digest_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Deterministic payload bytes, seeded so two calls with one seed are equal.
pub(crate) fn payload(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|index| (index as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

/// An asset whose files carry real content, plus that content keyed by the
/// manifest path, so a test can serve it through the scripted transport.
pub(crate) fn content_asset(
    id: &str,
    class: AssetClass,
    prefix: &str,
    payloads: &[(FileRole, &str, &[u8])],
) -> (AssetEntry, Vec<(String, Vec<u8>)>) {
    let mut files = Vec::with_capacity(payloads.len());
    let mut contents = Vec::with_capacity(payloads.len());
    for (role, name, bytes) in payloads {
        let path = format!("{prefix}/{name}");
        files.push(AssetFile {
            role: *role,
            path: path.clone(),
            bytes: bytes.len() as u64,
            sha256: digest_bytes(bytes),
        });
        contents.push((path, (*bytes).to_vec()));
    }
    let entry = asset(
        id,
        class,
        "cpu",
        PlatformOs::Any,
        PlatformArch::Any,
        None,
        files,
    );
    (entry, contents)
}

/// One file entry with a synthetic digest.
pub(crate) fn file(role: FileRole, path: &str, bytes: u64, digest: u8) -> AssetFile {
    AssetFile {
        role,
        path: path.to_owned(),
        bytes,
        sha256: sha(digest),
    }
}

/// Allowed licence metadata with synthetic file references.
pub(crate) fn license(spdx: &str) -> AssetLicense {
    AssetLicense {
        spdx: spdx.to_owned(),
        status: LicenseStatus::Allowed,
        license_file: "licenses/example/LICENSE.txt".to_owned(),
        notice_file: "licenses/example/NOTICE.txt".to_owned(),
        upstream_url: Some("https://example.invalid/upstream".to_owned()),
    }
}

/// One asset entry with the given platform requirement.
pub(crate) fn asset(
    id: &str,
    class: AssetClass,
    provider: &str,
    os: PlatformOs,
    arch: PlatformArch,
    isa_min: Option<CpuIsaLevel>,
    files: Vec<AssetFile>,
) -> AssetEntry {
    AssetEntry {
        id: AssetId(id.to_owned()),
        class,
        version: "2026.12".to_owned(),
        provider: provider.to_owned(),
        platform: PlatformReq { os, arch, isa_min },
        hardware: None,
        license: license("Apache-2.0"),
        files,
    }
}

/// The model files a model asset needs to satisfy the `model_json` pin.
pub(crate) fn model_files(prefix: &str, onnx_bytes: u64, digest: u8) -> Vec<AssetFile> {
    // Every file has its own digest: the same digest with different sizes is
    // contradictory and the parser refuses it (SPEC-0013-R1).
    vec![
        file(
            FileRole::ModelJson,
            &format!("{prefix}/model.json"),
            9_124,
            digest,
        ),
        file(
            FileRole::Tokenizer,
            &format!("{prefix}/tokenizer.json"),
            4_201_920,
            digest.wrapping_add(1),
        ),
        file(
            FileRole::Onnx,
            &format!("{prefix}/text_int8.onnx"),
            onnx_bytes,
            digest.wrapping_add(2),
        ),
        file(
            FileRole::Parity,
            &format!("{prefix}/parity_text.jsonl"),
            18_432,
            digest.wrapping_add(3),
        ),
    ]
}

/// A small but complete v2 manifest: runtime, embedder, reranker, and OCR pack.
pub(crate) fn sample_manifest() -> AssetManifest {
    let runtime = asset(
        "runtime/onnxruntime/1.22.0",
        AssetClass::Runtime,
        "cpu",
        PlatformOs::Windows,
        PlatformArch::X86_64,
        Some(CpuIsaLevel::Avx2),
        vec![file(
            FileRole::RuntimeLib,
            "runtimes/onnxruntime/1.22.0/windows-x64/onnxruntime.dll",
            14_877_304,
            0x11,
        )],
    );
    let embedder = asset(
        "embed/example-multilingual/2026.12",
        AssetClass::EmbeddingModel,
        "cpu",
        PlatformOs::Any,
        PlatformArch::Any,
        None,
        model_files("models/embedding/example/2026.12", 130_099_079, 0x22),
    );
    let reranker = asset(
        "rerank/example-rerank/2026.12",
        AssetClass::RerankerModel,
        "cpu",
        PlatformOs::Any,
        PlatformArch::Any,
        None,
        model_files("models/reranker/example/2026.12", 160_582_339, 0x33),
    );
    let ocr = asset(
        "ocr/example-ocr/2026.12",
        AssetClass::OcrPack,
        "cpu",
        PlatformOs::Any,
        PlatformArch::Any,
        None,
        model_files("models/ocr/example/2026.12", 40_000_000, 0x44),
    );

    AssetManifest {
        schema: ASSET_MANIFEST_SCHEMA_VERSION,
        channel: "stable".to_owned(),
        manifest_id: "stable-2026.12.01".to_owned(),
        generated_at: "2026-12-01T00:00:00Z".to_owned(),
        minimum_app_version: "0.6.0".to_owned(),
        // The dormant verifier's tests sign this fixture; a pinned manifest
        // clears the field (ADR-0042).
        signing_key_id: Some("k1".to_owned()),
        assets: vec![runtime, embedder, reranker, ocr],
    }
}
