//! Boundary inspections for the provider layer (SPEC-0012-R1, R11).
//!
//! Source and lockfile inspections, not behavior tests: they read only files
//! committed in the workspace and never touch the network or a model.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn collect(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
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
            if matches!(name, "target" | "node_modules" | "dist" | ".git") {
                continue;
            }
            collect(&path, extension, out);
        } else if name.ends_with(extension) {
            out.push(path);
        }
    }
}

/// Whether `text` uses the `ort` crate path (`ort::`), not a word that merely
/// ends in "ort" (`sort::`, `report::`).
fn uses_ort_path(text: &str) -> bool {
    text.match_indices("ort::").any(|(index, _)| {
        index == 0
            || !text[..index]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn declares_ort_dependency(manifest: &str) -> bool {
    manifest.lines().any(|line| {
        let line = line.trim_start();
        line.strip_prefix("ort")
            .is_some_and(|rest| rest.trim_start().starts_with(['=', '.']))
    })
}

// SPEC-0012-R1 (inspection): no type outside `seeky-infer` exposes an ONNX
// Runtime type. Only `seeky-infer` depends on `ort`, no other crate names an
// `ort::` path, and `seeky-infer` itself exports no `ort` item.
#[test]
fn no_ort_type_crosses_seeky_infer() {
    let root = workspace_root();
    let infer = root.join("crates").join("seeky-infer");
    let mut manifests = Vec::new();
    let mut sources = Vec::new();
    for tree in ["crates", "apps", "tools"] {
        collect(&root.join(tree), "Cargo.toml", &mut manifests);
        collect(&root.join(tree), ".rs", &mut sources);
    }
    assert!(sources.len() > 100, "the workspace sources are inspected");

    let mut offenders = Vec::new();
    for manifest in &manifests {
        if manifest.starts_with(&infer) {
            continue;
        }
        let text = std::fs::read_to_string(manifest).unwrap_or_default();
        if declares_ort_dependency(&text) {
            offenders.push(manifest.strip_prefix(&root).unwrap_or(manifest).to_owned());
        }
    }
    for source in &sources {
        if source.starts_with(&infer) {
            continue;
        }
        let text = std::fs::read_to_string(source).unwrap_or_default();
        if uses_ort_path(&text) {
            offenders.push(source.strip_prefix(&root).unwrap_or(source).to_owned());
        }
    }
    assert!(
        offenders.is_empty(),
        "only seeky-infer may depend on or name ort: {offenders:?}"
    );

    let mut infer_sources = Vec::new();
    collect(&infer.join("src"), ".rs", &mut infer_sources);
    let mut exported = Vec::new();
    for source in &infer_sources {
        let text = std::fs::read_to_string(source).unwrap_or_default();
        for line in text.lines() {
            let line = line.trim_start();
            if line.starts_with("pub ") && uses_ort_path(line) {
                exported.push(line.to_owned());
            }
        }
    }
    assert!(
        exported.is_empty(),
        "seeky-infer exports no ort item: {exported:?}"
    );
}

/// `Cargo.lock` as `name -> dependency names` (every version merged, so the
/// closure is a superset of any one build's).
fn lock_graph(lock: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut name = None;
        let mut deps = BTreeSet::new();
        let mut in_deps = false;
        for line in block.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("name = ") {
                name = Some(value.trim_matches('"').to_owned());
            } else if line.starts_with("dependencies = [") {
                in_deps = true;
            } else if in_deps && line.starts_with(']') {
                in_deps = false;
            } else if in_deps {
                let entry = line.trim_end_matches(',').trim_matches('"');
                if let Some(dep) = entry.split_whitespace().next() {
                    deps.insert(dep.to_owned());
                }
            }
        }
        if let Some(name) = name {
            graph.entry(name).or_default().extend(deps);
        }
    }
    graph
}

// SPEC-0012-R11 (inspection): the provider layer contains no network client.
// The locked dependency closure of `seeky-infer` holds no HTTP, TLS, or socket
// crate.
#[test]
fn seeky_infer_has_no_network_dependency() {
    let lock = std::fs::read_to_string(workspace_root().join("Cargo.lock")).expect("Cargo.lock");
    let graph = lock_graph(&lock);
    assert!(graph.contains_key("seeky-infer"), "seeky-infer is locked");
    assert!(
        graph
            .get("seeky-provision")
            .is_some_and(|deps| deps.contains("ureq")),
        "the parser sees a known network edge elsewhere in the lock"
    );

    let mut closure = BTreeSet::new();
    let mut stack = vec!["seeky-infer".to_owned()];
    while let Some(name) = stack.pop() {
        if !closure.insert(name.clone()) {
            continue;
        }
        if let Some(deps) = graph.get(&name) {
            stack.extend(deps.iter().cloned());
        }
    }
    let network = [
        "reqwest",
        "hyper",
        "ureq",
        "curl",
        "isahc",
        "attohttpc",
        "h2",
        "rustls",
        "native-tls",
        "openssl",
        "tungstenite",
        "socket2",
    ];
    let found: Vec<&str> = network
        .iter()
        .copied()
        .filter(|name| closure.contains(*name))
        .collect();
    assert!(
        found.is_empty(),
        "seeky-infer reaches a network crate: {found:?}"
    );
}
