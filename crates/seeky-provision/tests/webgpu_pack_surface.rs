//! The WebGPU pack's provisioner surface (SPEC-0013 §6.1: R39, R45).
//!
//! These read the exact bytes the release build embeds (`manifests/stable.json`)
//! and the notice text the publisher uploads, so a change to the pack's file
//! set, licence, notice, or reported sizes fails here before it can ship. The
//! fixture is the committed artifact, not a synthetic one.
//!
//! Both rows are hardware-free: no download, no install, no GPU.

use seeky_core::{AssetClass, CpuIsaLevel, FileRole, PlatformArch, PlatformOs};
use seeky_provision::{
    ByteReport, DEFAULT_CHANNEL, ManifestSource, TargetProfile, VerifiedManifest,
    default_set_report, load_trusted_manifest,
};
use sha2::{Digest, Sha256};

/// The notice text the publisher ships beside the pack files (R39).
const SHIPPED_NOTICE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/model-export/recipes/webgpu-ep-windows-x64/SEEKY-NOTICE.txt"
));
const WINDOWS_NOTICE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/model-export/recipes/webgpu-ep-windows-x64/ADAPTER-SELECTION-NOTICE.txt"
));
const LINUX_NOTICE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/model-export/recipes/webgpu-ep-linux-x64/ADAPTER-SELECTION-NOTICE.txt"
));

fn trusted() -> VerifiedManifest {
    load_trusted_manifest(
        DEFAULT_CHANNEL,
        ManifestSource::Embedded,
        env!("CARGO_PKG_VERSION"),
    )
    .expect("the committed manifest loads")
}

/// The three shipped platform packs, in ADR-0053 decision 4's order.
fn shipped_profiles() -> [(&'static str, TargetProfile); 3] {
    [
        (
            "windows-x64",
            TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2),
        ),
        (
            "linux-x64",
            TargetProfile::cpu(PlatformOs::Linux, PlatformArch::X86_64, CpuIsaLevel::Avx2),
        ),
        (
            "macos-arm64",
            TargetProfile::cpu(PlatformOs::MacOs, PlatformArch::Aarch64, CpuIsaLevel::Neon),
        ),
    ]
}

fn webgpu_assets() -> Vec<seeky_core::AssetEntry> {
    trusted()
        .manifest()
        .assets
        .iter()
        .filter(|asset| asset.class == AssetClass::ExecutionProvider)
        .cloned()
        .collect()
}

// SPEC-0013-R39 (inspection): the pack's NOTICE names ONNX Runtime, Dawn, DXC,
// and the Agility SDK files it carries, and every platform pack declares that
// notice plus the upstream third-party notice.
#[test]
fn webgpu_pack_notice_names_dawn_dxc() {
    let assets = webgpu_assets();
    assert_eq!(assets.len(), 3, "one pack per shipped platform");

    for asset in &assets {
        assert_eq!(asset.provider, "webgpu");
        assert!(asset.class == AssetClass::ExecutionProvider);
        // The pack is a normal MIT asset with its own notice metadata (R39).
        assert_eq!(asset.license.spdx, "MIT");
        let notice = asset
            .files
            .iter()
            .find(|file| file.role == FileRole::Notice)
            .expect("the pack carries a Seeky notice");
        let notice_file = &asset.license.notice_file;
        assert!(
            !notice_file.is_empty(),
            "the licence metadata names the pack's notice"
        );
        assert_eq!(&notice.path, notice_file);
        assert!(
            asset
                .files
                .iter()
                .any(|file| file.role == FileRole::ThirdPartyNotice),
            "the upstream third-party notices ship with the pack"
        );
        match asset.platform.os {
            PlatformOs::Windows => {
                let expected: [u8; 32] = Sha256::digest(WINDOWS_NOTICE).into();
                assert_eq!(
                    notice.sha256, expected,
                    "the patched Windows pack pins its notice"
                );
                assert!(WINDOWS_NOTICE.starts_with(SHIPPED_NOTICE.as_bytes()));
            }
            PlatformOs::Linux => {
                let expected: [u8; 32] = Sha256::digest(LINUX_NOTICE).into();
                assert_eq!(
                    notice.sha256, expected,
                    "the adapter-aware Linux pack pins its notice"
                );
                let text = String::from_utf8_lossy(LINUX_NOTICE);
                for component in ["ONNX Runtime", "Dawn", "libvulkan.so.1", "not bundled"] {
                    assert!(
                        text.contains(component),
                        "the Linux notice must name `{component}`"
                    );
                }
            }
            PlatformOs::MacOs => {
                let expected: [u8; 32] = Sha256::digest(SHIPPED_NOTICE.as_bytes()).into();
                assert_eq!(
                    notice.sha256, expected,
                    "the stock macOS pack keeps its notice"
                );
            }
            PlatformOs::Any | PlatformOs::Other => {
                unreachable!("the WebGPU assets are the three shipped platforms")
            }
        }
    }

    // The stock notice text names every component the Windows/macOS packs
    // redistribute. The Linux adapter-aware pack has its own notice above.
    for component in [
        "ONNX Runtime",
        "Dawn",
        "DirectX Shader Compiler",
        "dxcompiler.dll",
        "Agility SDK",
        "D3D12Core.dll",
        "d3d12SDKLayers.dll",
    ] {
        assert!(
            SHIPPED_NOTICE.contains(component),
            "the shipped notice must name `{component}`"
        );
    }
    // R40: the system Vulkan loader is a documented prerequisite, not a file.
    assert!(
        SHIPPED_NOTICE.contains("libvulkan.so.1") && SHIPPED_NOTICE.contains("not bundled"),
        "the notice documents the system Vulkan loader as a prerequisite"
    );
    // The licence of every redistributed component is stated, not implied.
    for licence in ["MIT License", "BSD 3-Clause License", "Apache License 2.0"] {
        assert!(
            SHIPPED_NOTICE.contains(licence),
            "the shipped notice must state `{licence}`"
        );
    }
}

// SPEC-0013-R45 (unit): the provisioner reports the WebGPU pack's exact
// download and installed bytes per shipped platform, separately from the
// default-set budget D2.
#[test]
fn webgpu_pack_sizes_are_reported_per_platform() {
    let trusted = trusted();
    let mut per_platform: Vec<(&str, u64)> = Vec::new();
    for (name, profile) in shipped_profiles() {
        // `select_pack`'s rule: the compatible execution-provider asset of the
        // host's platform.
        let mut compatible = trusted
            .manifest()
            .assets
            .iter()
            .filter(|asset| {
                asset.class == AssetClass::ExecutionProvider
                    && asset.provider.eq_ignore_ascii_case("webgpu")
                    && profile.rejection(asset).is_none()
            })
            .collect::<Vec<_>>();
        compatible.sort_by(|left, right| left.id.cmp(&right.id));
        assert_eq!(
            compatible.len(),
            1,
            "{name} selects exactly one WebGPU pack"
        );
        let pack = compatible[0];
        assert_eq!(
            pack.version,
            match name {
                "windows-x64" => "0.6.0-seeky.2",
                "linux-x64" => "0.6.0-seeky.1",
                _ => "0.6.0",
            }
        );
        let download = pack.total_bytes().expect("every file declares its bytes");
        assert!(download > 0, "{name} reports a non-zero download size");
        // R39 ships the files as they are: no archive, no member extraction, so
        // the installed set is the downloaded set.
        let installed: u64 = pack.files.iter().map(|file| file.bytes).sum();
        assert_eq!(
            installed, download,
            "{name} installs exactly what it downloads"
        );
        // The report is exact, not a rounded estimate: the total is the sum of
        // the declared per-file byte counts.
        let summed: u64 = pack.files.iter().map(|file| file.bytes).sum();
        assert_eq!(download, summed);
        per_platform.push((name, download));
    }

    // The three figures are reported separately, not collapsed into one.
    assert_eq!(per_platform.len(), 3);
    for (name, bytes) in &per_platform {
        assert!(*bytes > 0, "{name} reports its own size");
    }

    // The class report carries the pack under its own class and totals the
    // platform figures, so the R28 document can state it apart from D2.
    let assets = webgpu_assets();
    let report = ByteReport::of(&assets);
    assert_eq!(
        report.per_class.len(),
        1,
        "the pack is the only execution-provider class"
    );
    assert_eq!(report.per_class[0].0, AssetClass::ExecutionProvider);
    assert_eq!(
        report.total,
        per_platform.iter().map(|(_, bytes)| *bytes).sum::<u64>(),
        "the class total is the sum of the per-platform figures"
    );

    // D2 stays the default set's budget: the opt-in pack is never counted in
    // it (ADR-0053 decision 3, SPEC-0013-R45).
    let host = TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2);
    let default_set = default_set_report(&trusted, &host);
    assert!(
        default_set
            .default_set_bytes
            .per_class
            .iter()
            .all(|(class, _)| *class != AssetClass::ExecutionProvider),
        "the WebGPU pack is reported outside the default set"
    );
    assert!(
        default_set.default_set_bytes.total > 0,
        "the default set is measured on its own"
    );
}
