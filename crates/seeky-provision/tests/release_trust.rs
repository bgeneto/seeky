//! The release-trust helper through the crate's public surface (SPEC-0015 §4.9,
//! R17, R29).
//!
//! `cargo test -p seeky-provision --test release_trust` is the command
//! SPEC-0015 §6.1 names. The compile-time key set is a placeholder with no
//! private half (SPEC-0013-R3), so an *accepted* verdict can only be proved
//! with the crate's throwaway test key, in the module's unit tests; here the
//! production entry point proves the key source and every refusal path the
//! Python tool maps to `E_MANIFEST_REJECTED` or `E_KEY_MISMATCH`.

use std::path::{Path, PathBuf};

use seeky_provision::TRUSTED_KEYS;
use seeky_provision::release_tool::{trusted_keys_json, verify_manifest};

/// The example compiled as a module, so the test drives the same dispatch
/// `cargo run --example release_trust` runs. `cargo test` builds an example but
/// never executes its `main`, and what only `main` uses is dead in this build.
#[allow(dead_code)]
#[path = "../examples/release_trust.rs"]
mod example;

/// A throwaway directory for one test's input files.
fn scratch(prefix: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("a temporary directory")
}

/// Write `bytes` to `name` inside `directory` and return the path.
fn write(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, bytes).expect("the input file is written");
    path
}

fn argument(value: &str) -> String {
    value.to_owned()
}

fn arguments(values: &[&str]) -> std::vec::IntoIter<String> {
    values
        .iter()
        .map(|value| argument(value))
        .collect::<Vec<_>>()
        .into_iter()
}

// SPEC-0015-R17: the report is the compile-time set the client uses — key IDs
// sorted, base64 public keys only, schema 1, deterministic bytes — and the
// example's `keys` mode emits exactly that file.
#[test]
fn release_trust_reports_the_compile_time_keys() {
    let first = trusted_keys_json();
    let second = trusted_keys_json();
    assert_eq!(first, second, "two runs emit identical bytes");
    assert!(first.ends_with("}\n"), "one trailing LF: {first:?}");
    assert!(!first.contains('\r'), "LF line endings only");

    let parsed: serde_json::Value = serde_json::from_str(&first).expect("the report is JSON");
    let object = parsed.as_object().expect("a JSON object");
    let mut fields: Vec<&str> = object.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["keys", "schema"],
        "no field beyond §4.9's document"
    );
    assert_eq!(parsed["schema"], serde_json::json!(1));

    let keys = parsed["keys"].as_object().expect("a key map");
    assert_eq!(
        keys.len(),
        TRUSTED_KEYS.len(),
        "every trusted key is listed"
    );
    let mut reported: Vec<&str> = keys.keys().map(String::as_str).collect();
    let mut expected: Vec<&str> = TRUSTED_KEYS.iter().map(|key| key.id).collect();
    reported.sort_unstable();
    expected.sort_unstable();
    assert_eq!(reported, expected);

    for (id, value) in keys {
        let text = value.as_str().expect("a base64 string");
        assert_eq!(
            text.len(),
            44,
            "`{id}` is a 32-byte public key, so 44 base64 characters"
        );
        assert!(text.ends_with('='), "standard padded base64 for `{id}`");
        assert!(
            text[..text.len() - 1]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/'),
            "`{id}` uses the standard base64 alphabet"
        );
        // No hex key and no 64-byte seed of any encoding.
        assert!(!text.contains(char::is_whitespace));
    }
    assert!(!first.contains("seed"), "no private material is emitted");
    assert!(!first.contains("private"), "no private material is emitted");

    // The example's `keys` mode writes exactly this document and exits 0.
    let outcome = example::dispatch(arguments(&["keys"])).expect("keys runs without input");
    assert_eq!(outcome.text(), first);
    assert_eq!(outcome.code(), 0);

    // Extra arguments are a usage error, not a silently different document.
    assert_eq!(
        example::dispatch(arguments(&["keys", "extra"])),
        Err(example::CliError::Usage)
    );
    assert_eq!(
        example::dispatch(arguments(&[])),
        Err(example::CliError::Usage)
    );
}

// SPEC-0015-R29: the helper runs SPEC-0013's manifest verification over the
// compile-time key set, prints the documented verdict, and exits non-zero on a
// refusal. Nothing else from the untrusted document is read first.
#[test]
fn manifest_signature_is_verified_by_the_release_trust_helper() {
    let signature = vec![b'0'; 128];

    // A key ID outside the build's set is refused before the signature is
    // parsed: the `E_KEY_MISMATCH` case.
    let unknown = br#"{"signing_key_id":"k9"}"#;
    let verdict = verify_manifest(unknown, &signature);
    assert!(!verdict.accepted());
    assert_eq!(verdict.reason(), "unknown_signing_key");
    assert_eq!(
        verdict.to_json(),
        "{\"verdict\":\"rejected\",\"reason\":\"unknown_signing_key\"}\n"
    );

    // The placeholder trusted key has no private half (SPEC-0013-R3), so no
    // signature can verify against it: the safe direction, and the proof that
    // the production entry point reads the compiled constant.
    let trusted_id = br#"{"signing_key_id":"k1"}"#;
    let verdict = verify_manifest(trusted_id, &signature);
    assert!(!verdict.accepted());
    assert_eq!(verdict.reason(), "key_does_not_verify");

    // Malformed input is a typed refusal, never a panic (SPEC-0015-R32).
    assert_eq!(
        verify_manifest(trusted_id, b"").reason(),
        "missing_signature"
    );
    assert_eq!(
        verify_manifest(trusted_id, b"not hex").reason(),
        "malformed_signature"
    );
    assert_eq!(
        verify_manifest(b"not json", &signature).reason(),
        "malformed_key_hint"
    );

    // The example's `verify` mode reads the pair from files, prints the same
    // verdict, and exits 1 on a refusal.
    let directory = scratch("seeky-release-trust");
    let manifest = write(directory.path(), "manifest.json", trusted_id);
    let signature_file = write(directory.path(), "manifest.json.sig", &signature);
    let outcome = example::dispatch(arguments(&[
        "verify",
        manifest.to_str().expect("the path is UTF-8"),
        signature_file.to_str().expect("the path is UTF-8"),
    ]))
    .expect("verify runs over the files");
    assert_eq!(outcome.text(), verdict.to_json());
    assert_eq!(outcome.code(), 1, "a rejection exits non-zero");

    // An unreadable input is a usage-level failure (exit 2), not a verdict.
    let missing = directory.path().join("absent.json.sig");
    assert_eq!(
        example::dispatch(arguments(&[
            "verify",
            manifest.to_str().expect("the path is UTF-8"),
            missing.to_str().expect("the path is UTF-8"),
        ])),
        Err(example::CliError::UnreadableSignature)
    );
    assert_eq!(
        example::dispatch(arguments(&["verify", "only-one-path"])),
        Err(example::CliError::Usage)
    );
}

// SPEC-0015-R17/R29: the helper contains no second Ed25519 implementation and
// no key generation — it delegates to the crate's verifier and key constant.
//
// Inspection of the committed sources is the cheapest layer that proves a
// negative: a unit test cannot show the absence of code it never calls.
#[test]
fn release_tool_contains_no_signature_implementation_or_key_generation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sources = [
        root.join("src/trust_report.rs"),
        root.join("examples/release_trust.rs"),
    ];
    for path in sources {
        let text = std::fs::read_to_string(&path).expect("the source is committed");
        for forbidden in [
            "ed25519_dalek",
            "SigningKey::",
            "Keypair",
            "OsRng",
            "rand::",
            "pkcs8",
        ] {
            assert!(
                !text.contains(forbidden),
                "`{forbidden}` must not appear in {}, which reuses the crate's verifier",
                path.display()
            );
        }
    }

    let module =
        std::fs::read_to_string(root.join("src/trust_report.rs")).expect("the source is committed");
    assert!(module.contains("Verifier::production"));
    assert!(module.contains("TRUSTED_KEYS"));

    let helper = std::fs::read_to_string(root.join("examples/release_trust.rs"))
        .expect("the source is committed");
    assert!(helper.contains("trusted_keys_json"));
    assert!(helper.contains("verify_manifest"));
}
