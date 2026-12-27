//! Repository-state inspections (SPEC-0013-R22, R23, R24, R27, R29).
//!
//! These tests read the committed tree and assert what it does *not* contain:
//! executable references to another application's installation, bundled model
//! weights or an OpenVINO IR, a Git LFS rule for a model, a question for an
//! account or a key, and a self-update. They are hardware-free, hermetic (no
//! network, no writes), and run in CI.
//!
//! Prose is deliberately out of scope: `NOTICE.md`, `docs/research/`, and the
//! validation records describe the historical research provenance, and only
//! code and build configuration can resolve a path at runtime.

mod common;

use common::TestDir;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The repository root, two levels above this crate.
fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repository root")
}

/// Directories that are build output, dependencies, or VCS internals.
const SKIPPED_DIRECTORIES: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    "coverage",
    "docs",
    ".cache",
];

/// Source and build-configuration files a runtime path can be resolved from.
const SCANNED_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "json5", "toml", "yml", "yaml", "ps1",
    "sh", "bat", "cmd", "py",
];

/// The corpora that `sdc-generator` writes. Git ignores them, so they are not
/// part of the committed tree.
fn generated_corpora(root: &Path) -> Vec<PathBuf> {
    let corpora = root.join("bench/corpora/sdc");
    std::fs::read_to_string(corpora.join(".gitignore"))
        .expect("the list of generated corpora is committed")
        .lines()
        .filter_map(|line| line.trim().strip_suffix('/'))
        .map(|name| corpora.join(name))
        .collect()
}

fn walk_files(root: &Path, visit: &mut dyn FnMut(&Path)) {
    walk_below(root, &generated_corpora(root), visit);
}

fn walk_below(folder: &Path, generated: &[PathBuf], visit: &mut dyn FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if !SKIPPED_DIRECTORIES.contains(&name.as_str()) && !generated.contains(&path) {
                walk_below(&path, generated, visit);
            }
            continue;
        }
        visit(&path);
    }
}

/// Needles that only a resolved installation path contains.
///
/// Each is assembled from pieces so the scanner's own source cannot match
/// itself (the same technique `seeky-infer`'s inspection uses).
fn forbidden_needles() -> Vec<&'static str> {
    vec![
        // Another application's data directory.
        concat!("ai", ".gety"),
        // The installed application's program directory, joined into a path.
        concat!("join(\"", "Gety", "\")"),
        // A per-application model override that no longer exists.
        concat!("SEEKY_", "GETY_MODEL_DIR"),
        concat!("gety", "_data_dir"),
        concat!("gety", "_model_root"),
        concat!("find_gety", "_model_root"),
        // The removed bundled OpenVINO IR.
        concat!("gety-embed-v0", "/openvino"),
        concat!("resources/models", "/gety-embed-v0"),
        concat!("openvino", "/model.xml"),
        concat!("openvino", "/model.bin"),
    ]
}

// SPEC-0013-R22: no source or configuration path resolves through a Gety
// installation, and the removed IR is not referenced anywhere.
#[test]
fn no_gety_path_references_in_workspace() {
    let root = repository_root();
    let needles = forbidden_needles();
    let mut violations = Vec::new();
    walk_files(&root, &mut |path| {
        let scanned = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SCANNED_EXTENSIONS.contains(&extension));
        if !scanned {
            return;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        for needle in &needles {
            if text.contains(needle) {
                violations.push(format!(
                    "{}: {}",
                    path.strip_prefix(&root).unwrap_or(path).display(),
                    needle
                ));
            }
        }
    });
    assert!(
        violations.is_empty(),
        "Gety install or removed IR references remain:\n{}",
        violations.join("\n")
    );
}

// SPEC-0013-R23: the repository holds no model weights and no OpenVINO IR.
#[test]
fn no_model_weights_or_ir_in_git() {
    let root = repository_root();
    // The removed PoC payload must not come back. The paths are assembled from
    // pieces so this file cannot match its own scan.
    let removed_payload = [
        concat!(
            "apps/desktop/src-tauri/resources/models",
            "/gety-embed-v0",
            "/openvino",
            "/model.xml"
        ),
        concat!(
            "apps/desktop/src-tauri/resources/models",
            "/gety-embed-v0",
            "/openvino",
            "/model.bin"
        ),
    ];
    for removed in removed_payload {
        assert!(
            !root.join(removed).exists(),
            "the removed bundled IR is back: {removed}"
        );
    }
    // No file with a model extension is large enough to be weights. Small
    // synthetic graphs a unit test builds in code stay legal.
    const MAX_ARTIFACT_BYTES: u64 = 1_000_000;
    let model_extensions = ["onnx", "bin", "safetensors", "gguf", "xml"];
    let mut offenders = Vec::new();
    walk_files(&root, &mut |path| {
        let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
            return;
        };
        if !model_extensions.contains(&extension) {
            return;
        }
        if let Ok(metadata) = std::fs::metadata(path)
            && metadata.is_file()
            && metadata.len() > MAX_ARTIFACT_BYTES
        {
            offenders.push(format!(
                "{} ({} bytes)",
                path.strip_prefix(&root).unwrap_or(path).display(),
                metadata.len()
            ));
        }
    });
    assert!(
        offenders.is_empty(),
        "model weights or IR are committed:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_generated_corpus_is_not_part_of_the_tree() {
    let root = TestDir::new("hygiene-tree").expect("folder");
    let corpora = root.0.join("bench/corpora/sdc");
    for corpus in ["made", "committed"] {
        std::fs::create_dir_all(corpora.join(corpus)).expect("corpus");
        std::fs::write(corpora.join(corpus).join("data.xml"), "<a/>").expect("file");
    }
    std::fs::write(corpora.join(".gitignore"), "# note\nmade/\n*.tmp\n").expect("list");

    let mut seen = Vec::new();
    walk_files(&root.0, &mut |path| seen.push(path.to_path_buf()));

    assert_eq!(
        seen,
        [
            corpora.join(".gitignore"),
            corpora.join("committed/data.xml")
        ]
    );
}

// SPEC-0013-R23: no Git LFS rule tracks a model artifact.
#[test]
fn no_model_lfs_rule() {
    let attributes = std::fs::read_to_string(repository_root().join(".gitattributes"))
        .expect(".gitattributes is committed");
    for line in attributes.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || !line.contains("filter=lfs") {
            continue;
        }
        let pattern = line.split_whitespace().next().unwrap_or_default();
        for forbidden in ["*.bin", "*.onnx", "*.safetensors", "*.gguf"] {
            assert_ne!(
                pattern, forbidden,
                "a model LFS rule is back: {line} (SPEC-0013-R23)"
            );
        }
        assert!(
            !pattern.contains("resources/models"),
            "a bundled-model LFS rule is back: {line} (SPEC-0013-R23)"
        );
    }
    // The extraction fuzz corpus was added while a blanket `*.bin` rule existed;
    // its blobs stay LFS-tracked so existing clones keep resolving them.
    assert!(
        attributes.contains("crates/seeky-extract/fuzz/corpus/**/*.bin filter=lfs"),
        "the fuzz-corpus LFS rule keeps existing corpus blobs resolvable"
    );
}

/// A committed file, with the line ends of the repository.
fn read(relative: impl AsRef<Path>) -> String {
    let path = repository_root().join(&relative);
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", relative.as_ref().display()))
        .replace("\r\n", "\n")
}

/// Every file of a folder with one of the extensions, in small letters and without Rust tests.
fn code_in(folder: &str, extensions: &[&str]) -> Vec<(String, String)> {
    let root = repository_root();
    let mut found = Vec::new();
    walk_below(&root.join(folder), &generated_corpora(&root), &mut |path| {
        let extension = path.extension().and_then(|extension| extension.to_str());
        let path = path.strip_prefix(&root).expect("a path of the repository");
        let is_test = path.components().any(|part| part.as_os_str() == "tests")
            || path.file_name().is_some_and(|name| name == "tests.rs");
        if is_test || !extension.is_some_and(|extension| extensions.contains(&extension)) {
            return;
        }
        let text = read(path);
        let code = text.split("#[cfg(test)]\nmod tests").next();
        found.push((
            path.display().to_string(),
            code.unwrap_or_default().to_lowercase(),
        ));
    });
    assert!(!found.is_empty(), "nothing to look at in {folder}");
    found
}

// SPEC-0013-R23: in the status line and in the index.
#[test]
fn adr_0007_is_marked_deprecated() {
    let record = read("docs/adr/0007-temporary-lfs-model-asset.md");
    let status = record
        .lines()
        .find(|line| line.starts_with("- **Status:**"));
    let status = status.expect("a status line");
    assert!(status.starts_with("- **Status:** Deprecated"), "{status}");
    let index = read("docs/adr/README.md");
    let row = index.lines().find(|line| line.starts_with("| [0007]"));
    let row = row.expect("a row in the index");
    let status = row.trim_end_matches([' ', '|']).rsplit('|').next();
    assert!(
        status.is_some_and(|status| status.trim().starts_with("Deprecated")),
        "{row}"
    );
}

// SPEC-0013-R27: neither a text, nor a field, nor a download asks who the user is.
#[test]
fn no_account_or_key_prompt_in_provisioning() {
    // Three texts say that there is no account; one is about a file that has a password; the
    // others are about the login of the computer.
    let allowed = [
        "settings.privacy.body",
        "settings.about.description",
        "search.tour.welcome.local.body",
        "search.noText.password",
        "settings.autostart.",
    ];
    let words = [
        "account", "accounts", "login", "password", "conta", "contas", "senha",
    ];
    let phrases = [
        "sign in",
        "sign up",
        "log in",
        "license key",
        "licence key",
        "product key",
        "activation",
        "email address",
        "your email",
        "chave de licença",
        "chave do produto",
        "ativação",
        "endereço de e-mail",
        "seu e-mail",
    ];
    for language in ["en", "pt"] {
        let catalog = read(format!("apps/desktop/src/i18n/locales/{language}.json"));
        // Some texts have a form for one and another for many.
        let texts: BTreeMap<String, serde_json::Value> =
            serde_json::from_str(&catalog).expect("a catalog");
        assert!(texts.keys().any(|key| key.starts_with("provisioning.")));
        for (key, text) in texts {
            let text = text.to_string().to_lowercase();
            let mut parts = text.split(|part: char| !part.is_alphabetic());
            let asks = parts.any(|part| words.contains(&part))
                || phrases.iter().any(|phrase| text.contains(phrase));
            assert!(
                !asks || allowed.iter().any(|start| key.starts_with(start)),
                "{language} {key}: {text}"
            );
        }
    }

    let mut fields = 0;
    for (path, code) in code_in("apps/desktop/src", &["tsx"]) {
        fields += code.matches("<input").count();
        for kind in [
            "\"password\"",
            "\"email\"",
            "\"username\"",
            "\"one-time-code\"",
        ] {
            assert!(!code.contains(kind), "{path}: {kind}");
        }
    }
    assert!(fields > 0, "the screens have fields");

    for (path, code) in code_in("crates/seeky-provision/src", &["rs"]) {
        for header in [
            "authorization",
            "bearer",
            "basic_auth",
            "set-cookie",
            "api_key",
            "api-key",
        ] {
            assert!(!code.contains(header), "{path}: {header}");
        }
    }
}

// SPEC-0013-R29: only the installer replaces the program.
#[test]
fn no_self_update_of_app_binary() {
    let packages = [
        ("Cargo.lock", "\nname = \"tauri\"\n"),
        (
            "apps/desktop/package-lock.json",
            "\"node_modules/@tauri-apps/api\"",
        ),
    ];
    for (lock, expected) in packages {
        let lock_file = read(lock);
        assert!(
            lock_file.contains(expected),
            "{lock} names the packages of the app"
        );
        for package in [
            "updater",
            "self_update",
            "self-update",
            "self-replace",
            "velopack",
        ] {
            assert!(!lock_file.contains(package), "{lock}: {package}");
        }
    }
    for (path, settings) in code_in("apps/desktop/src-tauri", &["json"]) {
        assert!(!settings.contains("updater"), "{path}");
    }
    for folder in [
        "crates/seeky-provision/src",
        "crates/seeky-engine/src",
        "apps/desktop/src-tauri/src",
    ] {
        for (path, code) in code_in(folder, &["rs"]) {
            for step in ["current_exe", "msiexec", "self_replace", "updater"] {
                assert!(!code.contains(step), "{path}: {step}");
            }
        }
    }
}
