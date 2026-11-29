//! SPEC-0012-R24 inspection: the remaining CUDA code is behind a non-default
//! developer feature that is absent from release builds and from the default
//! feature set.
//!
//! This is deliberately an inspection of the shipped sources, not a unit test
//! of behavior: the behavioral freeze (never selected, never offered, never
//! provisioned, refused before a session) is proven by the R23 unit tests in
//! `seeky-core` and `seeky-infer`. The file asserts the *default* build only;
//! with `--features cuda-poc` it compiles to nothing.
#![cfg(not(feature = "cuda-poc"))]

use std::path::{Path, PathBuf};

const FEATURE: &str = "cuda-poc";

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Sources that carry production code. Test-only files and modules are skipped:
/// they may name the frozen provider to prove the refusal.
fn production_sources(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).expect("read source directory") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            production_sources(&path, out);
            continue;
        }
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if matches!(name, "tests.rs" | "fake.rs" | "test_support.rs") || name == "cuda_poc.rs" {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("read source");
        let text = match source.find("\n#[cfg(test)]\nmod tests") {
            Some(index) => &source[..index],
            None => source.as_str(),
        };
        out.push((path, text.to_string()));
    }
}

// SPEC-0012-R24
#[test]
fn cuda_code_is_feature_gated_and_not_default() {
    let manifest =
        std::fs::read_to_string(crate_root().join("Cargo.toml")).expect("crate manifest");
    let declarations: Vec<String> = manifest
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && line.contains(FEATURE))
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        declarations,
        vec![format!("{FEATURE} = []")],
        "the feature is declared exactly once and pulls in nothing: {declarations:?}"
    );
    let default = manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("default"))
        .expect("an explicit default feature set");
    assert_eq!(default, "default = []", "the default set stays empty");

    // The PoC module exists, is declared only under the feature, and the build
    // refuses it in a release profile.
    assert!(crate_root().join("src").join("cuda_poc.rs").is_file());
    let lib = std::fs::read_to_string(crate_root().join("src").join("lib.rs")).expect("lib.rs");
    assert!(
        lib.contains("#[cfg(feature = \"cuda-poc\")]\nmod cuda_poc;"),
        "the only CUDA module is feature-gated"
    );
    assert!(
        lib.contains("not(debug_assertions)") && lib.contains("compile_error!"),
        "the feature is absent from release builds"
    );

    // No other production source names the frozen provider kind: selection,
    // registration, provisioning, and loading are provider-agnostic.
    let mut sources = Vec::new();
    production_sources(&crate_root().join("src"), &mut sources);
    assert!(sources.len() >= 5, "production sources inspected");
    for (path, text) in sources {
        assert!(
            !text.contains("ProviderKind::Cuda"),
            "{} names the frozen provider outside the feature gate",
            path.display()
        );
    }
}
