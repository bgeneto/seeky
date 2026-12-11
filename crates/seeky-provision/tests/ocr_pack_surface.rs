//! The CPU OCR pack's provisioner surface (SPEC-0009-R6, SPEC-0013-R25/R26,
//! ADR-0049).
//!
//! Hardware-free: validates the ADR-0049 PP-OCRv6 tiny pack contract against
//! `parse_manifest`, `default_set_report`, and the O3 (≤ 150 MB) budget, and
//! inspects the committed channel manifest so no forbidden or uncleared
//! candidate can ship.

use seeky_core::{
    AssetClass, AssetEntry, AssetFile, AssetId, AssetLicense, CpuIsaLevel, FileRole, LicenseStatus,
    PlatformArch, PlatformOs, PlatformReq,
};
use seeky_provision::{
    DEFAULT_CHANNEL, ManifestSource, OCR_PACK_LIMIT_BYTES, TargetProfile, default_set_report,
    embedded_manifest_bytes, load_trusted_manifest, parse_manifest,
};

/// Candidates that ADR-0022 / SPEC-0009-R6 forbid or keep uncleared from any
/// published OCR manifest.
const FORBIDDEN_OR_UNCLEARED: &[&str] = &["ocria", "oxr-1.0", "gety-ocr-v0", "dots.ocr"];

/// An ADR-0049 PP-OCRv6 tiny CPU OCR pack entry carrying every SPEC-0009-R6
/// licence and notice field.
fn ppocrv6_tiny_asset() -> AssetEntry {
    AssetEntry {
        id: AssetId("ocr/ppocrv6-tiny/0.6.0".to_string()),
        class: AssetClass::OcrPack,
        version: "0.6.0".to_string(),
        provider: "cpu".to_string(),
        platform: PlatformReq {
            os: PlatformOs::Any,
            arch: PlatformArch::Any,
            isa_min: None,
        },
        hardware: None,
        license: AssetLicense {
            spdx: "Apache-2.0".to_string(),
            status: LicenseStatus::Allowed,
            license_file: "ocr/ppocrv6-tiny/LICENSE".to_string(),
            notice_file: "ocr/ppocrv6-tiny/NOTICE".to_string(),
            upstream_url: Some(
                "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx/tree/2ba1506"
                    .to_string(),
            ),
        },
        files: vec![
            AssetFile {
                role: FileRole::ModelJson,
                path: "ocr/ppocrv6-tiny/model.json".to_string(),
                bytes: 2_048,
                sha256: [0x10; 32],
            },
            AssetFile {
                role: FileRole::Onnx,
                path: "ocr/ppocrv6-tiny/det.onnx".to_string(),
                bytes: 2_600_000,
                sha256: [0x11; 32],
            },
            AssetFile {
                role: FileRole::Other,
                path: "ocr/ppocrv6-tiny/rec.onnx".to_string(),
                bytes: 3_500_000,
                sha256: [0x22; 32],
            },
            AssetFile {
                role: FileRole::Tokenizer,
                path: "ocr/ppocrv6-tiny/dict.txt".to_string(),
                bytes: 100_000,
                sha256: [0x33; 32],
            },
            AssetFile {
                role: FileRole::License,
                path: "ocr/ppocrv6-tiny/LICENSE".to_string(),
                bytes: 11_357,
                sha256: [0x44; 32],
            },
            AssetFile {
                role: FileRole::Notice,
                path: "ocr/ppocrv6-tiny/NOTICE".to_string(),
                bytes: 1_024,
                sha256: [0x55; 32],
            },
        ],
    }
}

// SPEC-0009-R6 (unit): every redistributed OCR asset entry carries SPDX,
// ADR-0022 status, licence file, notice file, and upstream URL, fits O3
// (<= 150 MB), and is reported separately from D2.
#[test]
fn ocr_asset_entry_carries_licence_and_notice_metadata() {
    let mut manifest =
        parse_manifest(embedded_manifest_bytes(DEFAULT_CHANNEL).expect("embedded manifest"))
            .expect("parse embedded manifest");
    let ocr = ppocrv6_tiny_asset();
    assert_eq!(ocr.class, AssetClass::OcrPack);
    assert_eq!(ocr.license.spdx, "Apache-2.0");
    assert_eq!(ocr.license.status, LicenseStatus::Allowed);
    assert!(!ocr.license.license_file.is_empty());
    assert!(!ocr.license.notice_file.is_empty());
    assert!(
        ocr.license
            .upstream_url
            .as_deref()
            .is_some_and(|url| url.starts_with("https://"))
    );

    let ocr_bytes = ocr.total_bytes().expect("ocr total bytes");
    assert!(
        ocr_bytes <= OCR_PACK_LIMIT_BYTES,
        "PP-OCRv6 tiny fits O3 (<= 150 MB)"
    );

    // Round-trip through manifest parsing and verify O3 vs D2 separation.
    manifest.assets.push(ocr);
    let encoded = serde_json::to_vec(&manifest).expect("serialize manifest");
    let parsed = parse_manifest(&encoded).expect("valid OCR entry parses");
    assert!(
        parsed
            .assets
            .iter()
            .any(|asset| asset.class == AssetClass::OcrPack),
        "parsed manifest retains the OcrPack entry"
    );

    // Omitting licence or notice metadata is refused fail-closed (SPEC-0013-R25).
    let mut missing_notice = manifest.clone();
    if let Some(entry) = missing_notice
        .assets
        .iter_mut()
        .find(|asset| asset.class == AssetClass::OcrPack)
    {
        entry.license.notice_file.clear();
    }
    let bad_bytes = serde_json::to_vec(&missing_notice).expect("serialize invalid");
    assert!(
        parse_manifest(&bad_bytes).is_err(),
        "an OCR pack without notice_file is rejected"
    );
}

// SPEC-0009-R6 (inspection): no forbidden or uncleared candidate appears in
// the committed channel manifest, and any OCR pack entry present is allowed
// and within O3.
#[test]
fn no_forbidden_or_uncleared_candidate_appears_in_a_published_ocr_manifest() {
    let raw = embedded_manifest_bytes(DEFAULT_CHANNEL).expect("embedded manifest");
    let text = std::str::from_utf8(raw)
        .expect("manifest is UTF-8")
        .to_ascii_lowercase();
    for forbidden in FORBIDDEN_OR_UNCLEARED {
        assert!(
            !text.contains(forbidden),
            "forbidden/uncleared OCR candidate `{forbidden}` must not appear in the manifest"
        );
    }

    let trusted = load_trusted_manifest(
        DEFAULT_CHANNEL,
        ManifestSource::Embedded,
        env!("CARGO_PKG_VERSION"),
    )
    .expect("embedded manifest loads");
    let profile = TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2);
    let report = default_set_report(&trusted, &profile);
    assert!(
        report.o3.fits(),
        "any committed CPU OCR pack must fit O3 (<= 150 MB)"
    );
    assert!(
        report
            .default_set_bytes
            .per_class
            .iter()
            .all(|(class, _)| *class != AssetClass::OcrPack),
        "OcrPack is reported against O3, never counted into D2 (ADR-0049)"
    );
    for asset in trusted
        .manifest()
        .assets
        .iter()
        .filter(|asset| asset.class == AssetClass::OcrPack)
    {
        assert_eq!(asset.license.status, LicenseStatus::Allowed);
        assert!(!asset.license.spdx.is_empty());
        assert!(!asset.license.license_file.is_empty());
        assert!(!asset.license.notice_file.is_empty());
    }
}
