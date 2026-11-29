//! End-to-end tests for the `seeky-notices` generator (SPEC-0013-R26).
//!
//! The tool is exercised through its public API and its file output over a
//! per-test temporary directory: no network, no real workspace metadata, and no
//! user path.

use std::fs;
use std::path::Path;

use seeky_publish::{NoticesPolicy, generate, run_notices};

const MANIFEST: &str = r#"{
  "schema": 2,
  "channel": "stable",
  "manifest_id": "stable-2026.12.01",
  "generated_at": "2026-12-01T00:00:00Z",
  "minimum_app_version": "0.6.0",
  "signing_key_id": "k1",
  "assets": [
    {
      "id": "embed/example-multilingual/2026.12",
      "class": "embedding-model",
      "version": "2026.12",
      "provider": "cpu",
      "platform": {"os": "any", "arch": "any", "isa_min": null},
      "hardware": null,
      "license": {
        "spdx": "Apache-2.0",
        "status": "allowed",
        "license_file": "licenses/embed-example/LICENSE.txt",
        "notice_file": "licenses/embed-example/NOTICE.txt",
        "upstream_url": "https://example.invalid/models/example"
      },
      "files": [
        {"role": "model_json", "path": "models/embedding/example/2026.12/model.json", "bytes": 9124, "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}
      ]
    }
  ]
}"#;

const METADATA: &str = r#"{
  "packages": [
    {
      "id": "seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)",
      "name": "seeky-engine",
      "version": "0.1.0",
      "license": "MIT",
      "manifest_path": "C:\\repo\\crates\\seeky-engine\\Cargo.toml"
    },
    {
      "id": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)",
      "name": "serde",
      "version": "1.0.219",
      "license": "MIT OR Apache-2.0",
      "repository": "https://github.com/serde-rs/serde",
      "manifest_path": "C:\\Users\\someone\\.cargo\\registry\\src\\serde-1.0.219\\Cargo.toml"
    }
  ],
  "workspace_members": ["seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)"],
  "resolve": {
    "nodes": [
      {
        "id": "seeky-engine 0.1.0 (path+file:///repo/crates/seeky-engine)",
        "deps": [
          {"pkg": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)", "dep_kinds": [{"kind": null}]}
        ]
      },
      {"id": "serde 1.0.219 (registry+https://github.com/rust-lang/crates.io-index)", "deps": []}
    ]
  }
}"#;

fn write(directory: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = directory.join(name);
    fs::write(&path, text).expect("write the fixture");
    path
}

// SPEC-0013-R26: the generated document covers assets and crates, and writing
// it twice produces byte-identical files.
#[test]
fn generator_writes_a_deterministic_covering_file() {
    let directory = tempfile::tempdir().expect("temp dir");
    let manifest = write(directory.path(), "manifest.json", MANIFEST);
    let metadata = write(directory.path(), "metadata.json", METADATA);
    let output = directory.path().join("third-party-notices.json");

    let args = vec![
        "--manifest".to_owned(),
        manifest.to_string_lossy().into_owned(),
        "--metadata".to_owned(),
        metadata.to_string_lossy().into_owned(),
        "--output".to_owned(),
        output.to_string_lossy().into_owned(),
        "--format".to_owned(),
        "json".to_owned(),
    ];
    let outcome = run_notices(&args).expect("generate");
    assert!(outcome.wrote_file);
    assert_eq!(outcome.assets, 1);
    assert_eq!(outcome.dependencies, 1);

    let first = fs::read(&output).expect("read the notices file");
    run_notices(&args).expect("generate again");
    let second = fs::read(&output).expect("read the notices file again");
    assert_eq!(first, second, "generation is reproducible");

    let document: serde_json::Value = serde_json::from_slice(&first).expect("the file is JSON");
    assert_eq!(document["format"], serde_json::json!(1));
    assert_eq!(
        document["manifest_id"],
        serde_json::json!("stable-2026.12.01")
    );
    assert_eq!(
        document["assets"][0]["name"],
        serde_json::json!("embed/example-multilingual/2026.12")
    );
    assert_eq!(
        document["dependencies"][0]["name"],
        serde_json::json!("serde")
    );

    // No path or user data from either input reaches the document.
    let text = String::from_utf8(first).expect("utf-8");
    for forbidden in [
        "C:\\",
        "Users",
        ".cargo",
        "registry/src",
        "licenses/embed-example/",
        "models/embedding",
        "Cargo.toml",
    ] {
        assert!(!text.contains(forbidden), "{forbidden} leaked into {text}");
    }
}

// SPEC-0013-R26: the release gate refuses a forbidden or review-required
// licence before a file is written.
#[test]
fn generator_refuses_forbidden_and_review_required_licences() {
    let directory = tempfile::tempdir().expect("temp dir");
    let manifest = write(directory.path(), "manifest.json", MANIFEST);
    let output = directory.path().join("third-party-notices.md");

    let forbidden = write(
        directory.path(),
        "forbidden.json",
        &METADATA.replace("\"MIT OR Apache-2.0\"", "\"AGPL-3.0-only\""),
    );
    let review = write(
        directory.path(),
        "review.json",
        &METADATA.replace("\"MIT OR Apache-2.0\"", "\"OpenRAIL-M\""),
    );

    for metadata in [&forbidden, &review] {
        let failure = run_notices(&[
            "--manifest".to_owned(),
            manifest.to_string_lossy().into_owned(),
            "--metadata".to_owned(),
            metadata.to_string_lossy().into_owned(),
            "--output".to_owned(),
            output.to_string_lossy().into_owned(),
        ])
        .expect_err("a forbidden or unflagged review-required licence is refused");
        assert_eq!(failure.code, 1);
        assert!(!failure.message.contains('\\'));
        assert!(!failure.message.contains('/'));
    }
    assert!(!output.exists(), "nothing is written on a refusal");

    // The flag never permits a forbidden licence.
    assert!(
        run_notices(&[
            "--manifest".to_owned(),
            manifest.to_string_lossy().into_owned(),
            "--metadata".to_owned(),
            forbidden.to_string_lossy().into_owned(),
            "--output".to_owned(),
            output.to_string_lossy().into_owned(),
            "--allow-review-required".to_owned(),
        ])
        .is_err()
    );

    // The explicit flag permits a review-required dependency.
    let outcome = run_notices(&[
        "--manifest".to_owned(),
        manifest.to_string_lossy().into_owned(),
        "--metadata".to_owned(),
        review.to_string_lossy().into_owned(),
        "--output".to_owned(),
        output.to_string_lossy().into_owned(),
        "--format".to_owned(),
        "json".to_owned(),
        "--allow-review-required".to_owned(),
    ])
    .expect("the flag permits a review-required dependency");
    assert!(outcome.wrote_file);
    let document: serde_json::Value =
        serde_json::from_slice(&fs::read(&output).expect("read")).expect("json");
    assert_eq!(
        document["dependencies"][0]["status"],
        serde_json::json!("review_required")
    );

    // And through the public generator directly.
    let document = generate(
        MANIFEST.as_bytes(),
        &fs::read(&review).expect("read review metadata"),
        NoticesPolicy {
            allow_review_required_license: true,
        },
    )
    .expect("the flag permits a review-required dependency");
    assert_eq!(document.dependencies[0].status, "review_required");
    assert!(
        generate(
            MANIFEST.as_bytes(),
            &fs::read(&forbidden).expect("read forbidden metadata"),
            NoticesPolicy {
                allow_review_required_license: true,
            },
        )
        .is_err()
    );
}
