//! SPEC-0013-R44: the 1.0 manifest has no vendor acceptance status or
//! vendor-origin field. This lives in `tests/` because the workspace
//! inspection in `seeky-infer/tests/no_cuda_surface.rs` scans production
//! sources for the removed vocabulary.

use seeky_core::{AssetEntry, LicenseStatus};

// SPEC-0013-R44: the licence vocabulary has no vendor acceptance status.
#[test]
fn license_status_has_no_vendor_user_accepted() {
    assert_eq!(
        serde_json::from_str::<LicenseStatus>("\"allowed\"").expect("allowed"),
        LicenseStatus::Allowed
    );
    assert_eq!(
        serde_json::from_str::<LicenseStatus>("\"review_required\"").expect("review_required"),
        LicenseStatus::ReviewRequired
    );
    assert!(serde_json::from_str::<LicenseStatus>("\"vendor_user_accepted\"").is_err());
}

// SPEC-0013-R44: an asset may not carry a vendor-origin field at all.
#[test]
fn manifest_rejects_nvidia_origin() {
    let valid = r#"{
        "id": "ep/webgpu/0.6.0",
        "class": "execution-provider",
        "version": "0.6.0",
        "provider": "webgpu",
        "platform": { "os": "windows", "arch": "x86_64", "isa_min": null },
        "license": {
            "spdx": "MIT",
            "status": "allowed",
            "license_file": "licenses/webgpu/LICENSE.txt",
            "notice_file": "licenses/webgpu/NOTICE.txt",
            "upstream_url": null
        },
        "files": []
    }"#;
    let asset: AssetEntry = serde_json::from_str(valid).expect("the standard fields parse");
    assert_eq!(asset.id.as_str(), "ep/webgpu/0.6.0");

    let with_origin = valid.replacen(
        "\"files\": []",
        "\"files\": [], \"nvidia_origin\": \"https://developer.nvidia.com/cuda\"",
        1,
    );
    assert!(
        serde_json::from_str::<AssetEntry>(&with_origin).is_err(),
        "a vendor origin is an unknown field, not an accepted origin"
    );
}
