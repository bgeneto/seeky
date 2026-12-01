//! SPEC-0012-R45 inspection: the 1.0 workspace has no CUDA surface.
//!
//! This is deliberately a source inspection, not a behavior test: the
//! behavioral rules are covered by the provider and UI tests. It scans the
//! production source trees only; historical ADRs, specs, the decision log, and
//! research notes may still name CUDA for traceability.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if matches!(name, "target" | "node_modules" | "dist" | ".git" | "tests") {
                continue;
            }
            collect(&path, out);
            continue;
        }
        if matches!(
            path.extension().and_then(|value| value.to_str()),
            Some("rs" | "toml" | "json" | "ts" | "tsx")
        ) {
            out.push(path);
        }
    }
}

fn assert_no_removed_cuda_surface() {
    let root = workspace_root();
    let mut files = Vec::new();
    for tree in [
        "crates",
        "apps/desktop/src",
        "apps/desktop/src-tauri/src",
        "tools",
    ] {
        collect(&root.join(tree), &mut files);
    }
    assert!(files.len() > 100, "the production tree is inspected");
    let forbidden = [
        "ProviderKind::Cuda",
        "Backend::Cuda",
        "CudaFrozen",
        "cuda-poc",
        "install_cuda_pack",
        "dismiss_cuda_pack_offer",
        "NVIDIA_REDIST_ORIGIN",
        "vendor_user_accepted",
    ];
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read source");
        for needle in forbidden {
            assert!(
                !text.contains(needle),
                "{} still contains the removed CUDA surface `{needle}`",
                file.display()
            );
        }
    }
}

#[test]
fn no_cuda_implementation_or_1_0_surface() {
    assert_no_removed_cuda_surface();
}

// SPEC-0013-R44 / SPEC-0012-R45.
#[test]
fn no_cuda_or_vendor_runtime_asset_in_1_0() {
    assert_no_removed_cuda_surface();
}
