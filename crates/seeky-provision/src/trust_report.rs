//! The non-shipping release-trust helper (SPEC-0015 §4.9, R17, R29).
//!
//! The stdlib-Python release tool (`tools/seeky-release`, WP-9.1) cannot call a
//! Rust verifier or read a compile-time constant, so the build job and the
//! release checklist share these two entry points instead of carrying a second
//! Ed25519 implementation:
//!
//! - [`trusted_keys_json`] renders the build-emitted `trusted-keys.json`
//!   (`{"schema":1,"keys":{...}}`) from [`TRUSTED_KEYS`], the constant the
//!   client itself verifies with (SPEC-0013-R3);
//! - [`verify_manifest`] runs the same [`Verifier::production`] path the client
//!   uses over a manifest/signature pair and returns the verdict of the
//!   helper's `verify` mode.
//!
//! Both are **additive**: no existing type, dependency, behavior, or client
//! code path changes, and the application never calls either function. The
//! example that drives them
//! (`crates/seeky-provision/examples/release_trust.rs`) is built by
//! `cargo test`, installed by no bundler, and is internal tooling in the
//! ADR-0008 sense. There is no key generation, no runtime key fetch, and no
//! second signature implementation here: verification is `ed25519-dalek`
//! through [`crate::Verifier`], and the only keys are the public ones in
//! [`TRUSTED_KEYS`].
//!
//! Both strings are deterministic — key IDs sorted, fixed field order, one
//! trailing LF — so two runs on the same build emit identical bytes and the
//! release record can carry the file's digest (SPEC-0015-R7, R17, R22, R31).

use std::collections::BTreeMap;

use crate::error::{ProvisionError, SignatureRejection};
use crate::signature::{TRUSTED_KEYS, TrustedKey, Verifier};

/// The schema version of `trusted-keys.json` (SPEC-0015 §4.9, R7, R17).
const TRUSTED_KEYS_SCHEMA: u16 = 1;

/// The reason code an accepted manifest carries.
const REASON_ACCEPTED: &str = "verified";

/// The 64 characters of standard padded base64 (RFC 4648 §4).
const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Render `trusted-keys.json` from the compile-time key set (SPEC-0015-R17).
///
/// The document is `{"schema":1,"keys":{"<key id>":"<base64 public key>"}}`
/// with the key IDs sorted, public keys only, and exactly one trailing LF — so
/// `release_trust keys > releases/<version>/trusted-keys.json` writes the
/// canonical file byte for byte, and the record's `trusted_keys` map is this
/// file's `keys` object copied verbatim (§4.2). Nothing is read from a file,
/// the environment, or the network: the bytes come from [`TRUSTED_KEYS`], the
/// same constant the client verifies with (SPEC-0013-R3).
#[must_use]
pub fn trusted_keys_json() -> String {
    render_keys(TRUSTED_KEYS)
}

/// Verify a manifest and its detached signature with the compile-time key set
/// (SPEC-0015-R29; SPEC-0013-R2/R3).
///
/// This is the client's own verification order — `signing_key_id` selection,
/// the signature over the exact manifest bytes, then schema validation — and
/// nothing else from the untrusted document is read before the signature
/// verifies. The key set is [`TRUSTED_KEYS`], never a file or the network.
///
/// The helper never panics on malformed input: every refusal is a
/// [`Verdict`] with a stable reason code.
#[must_use]
pub fn verify_manifest(manifest_bytes: &[u8], signature_bytes: &[u8]) -> Verdict {
    verify_with(&Verifier::production(), manifest_bytes, signature_bytes)
}

/// The helper's verdict on one manifest/signature pair (SPEC-0015 §4.9).
///
/// [`Verdict::to_json`] is the exact text the `verify` mode prints, so the
/// Python tool can map a refusal to `E_MANIFEST_REJECTED` with its reason
/// without parsing free text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Verdict {
    accepted: bool,
    reason: &'static str,
}

impl Verdict {
    /// Whether the signature verified over the exact manifest bytes and the
    /// document is a valid asset manifest.
    #[must_use]
    pub fn accepted(self) -> bool {
        self.accepted
    }

    /// The stable reason code: `verified` when accepted, otherwise the
    /// rejection (`missing_signature`, `malformed_signature`,
    /// `malformed_key_hint`, `unknown_signing_key`, `key_does_not_verify`,
    /// `manifest_invalid`).
    #[must_use]
    pub fn reason(self) -> &'static str {
        self.reason
    }

    /// The canonical verdict JSON, ending with one LF:
    /// `{"verdict":"accepted"|"rejected","reason":"<code>"}`.
    #[must_use]
    pub fn to_json(self) -> String {
        let verdict = if self.accepted {
            "accepted"
        } else {
            "rejected"
        };
        format!(
            "{{\"verdict\":\"{verdict}\",\"reason\":\"{}\"}}\n",
            self.reason
        )
    }
}

/// Verify with an explicit verifier, so the crate's tests can prove the
/// accepted path with their throwaway key set.
fn verify_with(verifier: &Verifier, manifest_bytes: &[u8], signature_bytes: &[u8]) -> Verdict {
    match verifier.verify_manifest(manifest_bytes, signature_bytes) {
        Ok(_) => Verdict {
            accepted: true,
            reason: REASON_ACCEPTED,
        },
        Err(error) => Verdict {
            accepted: false,
            reason: rejection_reason(&error),
        },
    }
}

/// The stable reason code of a refusal.
///
/// [`Verifier::verify_manifest`] returns only `SignatureRejected` and
/// `ManifestInvalid`; the wildcard keeps a future variant from panicking here.
fn rejection_reason(error: &ProvisionError) -> &'static str {
    match error {
        ProvisionError::SignatureRejected { reason } => match reason {
            SignatureRejection::MissingSignature => "missing_signature",
            SignatureRejection::MalformedSignature => "malformed_signature",
            SignatureRejection::MalformedKeyHint => "malformed_key_hint",
            SignatureRejection::UnknownSigningKey { .. } => "unknown_signing_key",
            SignatureRejection::KeyDoesNotVerify => "key_does_not_verify",
        },
        ProvisionError::ManifestInvalid(_) => "manifest_invalid",
        _ => "unclassified_rejection",
    }
}

/// Render the canonical document for `keys`, sorted by key ID.
fn render_keys(keys: &[TrustedKey]) -> String {
    let mut by_id = BTreeMap::new();
    for key in keys {
        by_id.insert(key.id, base64(&key.public_key));
    }

    let mut json = String::with_capacity(48 + by_id.len() * 56);
    json.push_str("{\"schema\":");
    json.push_str(&TRUSTED_KEYS_SCHEMA.to_string());
    json.push_str(",\"keys\":{");
    for (index, (id, public_key)) in by_id.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push_str(&quote(id));
        json.push(':');
        json.push_str(&quote(public_key));
    }
    json.push_str("}}\n");
    json
}

/// Quote a string as JSON; `serde_json` already ships for the manifest, so no
/// second escaping rule is introduced.
fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

/// Standard padded base64 of `bytes` (RFC 4648 §4).
///
/// The helper needs one encoding and adds no dependency for it; this is an
/// encoding, not a signature implementation.
fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied();
        let third = chunk.get(2).copied();
        text.push(char::from(BASE64_ALPHABET[usize::from(first >> 2)]));
        text.push(char::from(
            BASE64_ALPHABET[usize::from(((first & 0x03) << 4) | (second.unwrap_or(0) >> 4))],
        ));
        match second {
            Some(second) => text.push(char::from(
                BASE64_ALPHABET[usize::from(((second & 0x0f) << 2) | (third.unwrap_or(0) >> 6))],
            )),
            None => text.push('='),
        }
        match third {
            Some(third) => text.push(char::from(BASE64_ALPHABET[usize::from(third & 0x3f)])),
            None => text.push('='),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::sample_manifest;
    use crate::signature::test_support;
    use seeky_core::AssetManifest;

    fn manifest_bytes() -> Vec<u8> {
        serde_json::to_vec(&sample_manifest()).expect("the fixture serializes")
    }

    fn signed(manifest: &AssetManifest) -> (Vec<u8>, Vec<u8>) {
        let bytes = serde_json::to_vec(manifest).expect("the fixture serializes");
        let signature = test_support::signature(&bytes);
        (bytes, signature)
    }

    fn key(id: &'static str, byte: u8) -> TrustedKey {
        TrustedKey::new(id, [byte; 32])
    }

    /// Decode standard padded base64 independently of the encoder above, so a
    /// report's key bytes are checked by something other than the code that
    /// wrote them.
    fn decode_base64(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut buffer = 0_u32;
        let mut bits = 0_u32;
        for byte in text.bytes() {
            if byte == b'=' {
                continue;
            }
            let value = u32::try_from(BASE64_ALPHABET.iter().position(|item| *item == byte)?)
                .expect("a base64 value fits u32");
            buffer = (buffer << 6) | value;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(((buffer >> bits) & 0xff) as u8);
                buffer &= (1 << bits) - 1;
            }
        }
        Some(out)
    }

    // SPEC-0015-R17: the report is the compile-time set, key ID to base64
    // public key, with the documented schema and one trailing LF.
    #[test]
    fn compile_time_report_has_the_documented_shape() {
        let report = trusted_keys_json();
        assert!(report.ends_with("}\n"), "one trailing LF: {report:?}");
        assert!(!report.contains("\r"));
        let parsed: serde_json::Value = serde_json::from_str(&report).expect("the report is JSON");
        let object = parsed.as_object().expect("an object");
        let mut fields: Vec<&str> = object.keys().map(String::as_str).collect();
        fields.sort_unstable();
        assert_eq!(fields, ["keys", "schema"]);
        assert_eq!(parsed["schema"], serde_json::json!(1));
        let keys = parsed["keys"].as_object().expect("a key map");
        assert_eq!(keys.len(), TRUSTED_KEYS.len());

        let mut reported: Vec<&str> = keys.keys().map(String::as_str).collect();
        let mut expected: Vec<&str> = TRUSTED_KEYS.iter().map(|item| item.id).collect();
        reported.sort_unstable();
        expected.sort_unstable();
        assert_eq!(reported, expected);
    }

    // SPEC-0015-R17: public keys only — each value decodes to exactly the
    // 32-byte public half the client trusts, and no private material exists to
    // serialize.
    #[test]
    fn keys_report_carries_the_public_half_only() {
        let report = trusted_keys_json();
        let parsed: serde_json::Value = serde_json::from_str(&report).expect("the report is JSON");
        let keys = parsed["keys"].as_object().expect("a key map");
        for trusted in TRUSTED_KEYS {
            let text = keys[trusted.id].as_str().expect("a base64 string");
            assert_eq!(text.len(), 44, "a 32-byte key is 44 base64 characters");
            assert_eq!(
                decode_base64(text).expect("valid base64"),
                trusted.public_key,
                "the report carries the public half of `{}`",
                trusted.id
            );
        }
        // No private seed, encoding, or hex key of any other width.
        assert!(!report.contains("seed"));
        assert!(!report.contains("private"));
        assert!(!report.contains("PRIVATE"));
    }

    // SPEC-0015-R17/R22: two runs emit identical bytes, and the key order is
    // the sorted key ID regardless of the constant's order.
    #[test]
    fn keys_report_is_deterministic_and_sorted() {
        assert_eq!(trusted_keys_json(), trusted_keys_json());
        let first = render_keys(&[key("k9", 0x09), key("k2", 0x02)]);
        let second = render_keys(&[key("k2", 0x02), key("k9", 0x09)]);
        assert_eq!(first, second, "the key ID decides the order");
        assert!(
            first.find("\"k2\"").expect("k2 is listed")
                < first.find("\"k9\"").expect("k9 is listed"),
            "sorted by key ID: {first}"
        );
        assert_eq!(
            first,
            concat!(
                "{\"schema\":1,\"keys\":{",
                "\"k2\":\"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=\",",
                "\"k9\":\"CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=\"}",
                "}\n"
            )
        );
    }

    // SPEC-0015-R17: the encoder is standard padded base64 (§4.2's map is key
    // ID to base64 public key), not a helper-specific alphabet.
    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(&[0_u8; 32]).len(), 44);
        assert_eq!(
            base64(&[0_u8; 32]),
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
        );
        assert_eq!(
            base64(&[0xff_u8; 32]),
            "//////////////////////////////////////////8="
        );
        for byte in 0..=255_u8 {
            let text = base64(&[byte; 32]);
            assert_eq!(
                decode_base64(&text).expect("valid base64"),
                vec![byte; 32],
                "round trip for {byte:#04x}"
            );
        }
    }

    // SPEC-0015 §4.9: the verdict JSON is exactly the documented document.
    #[test]
    fn verdict_json_is_canonical() {
        let accepted = Verdict {
            accepted: true,
            reason: REASON_ACCEPTED,
        };
        assert_eq!(
            accepted.to_json(),
            "{\"verdict\":\"accepted\",\"reason\":\"verified\"}\n"
        );
        let rejected = Verdict {
            accepted: false,
            reason: "unknown_signing_key",
        };
        assert_eq!(
            rejected.to_json(),
            "{\"verdict\":\"rejected\",\"reason\":\"unknown_signing_key\"}\n"
        );
    }

    // SPEC-0015-R29: the same verification the client runs accepts a manifest
    // signed by a key in the verifier's set.
    #[test]
    fn verify_accepts_a_signature_from_a_trusted_key() {
        let (bytes, signature) = signed(&sample_manifest());
        let verdict = verify_with(&test_support::verifier(), &bytes, &signature);
        assert!(verdict.accepted());
        assert_eq!(verdict.reason(), "verified");
    }

    // SPEC-0015-R29: a key ID outside the set is refused before the signature
    // is even parsed, and the reason is the stable code the tool maps to
    // `E_KEY_MISMATCH` / `E_MANIFEST_REJECTED`.
    #[test]
    fn verify_rejects_an_unknown_signing_key() {
        let mut manifest = sample_manifest();
        manifest.signing_key_id = Some("k9".to_owned());
        let (bytes, signature) = signed(&manifest);
        let verdict = verify_with(&test_support::verifier(), &bytes, &signature);
        assert!(!verdict.accepted());
        assert_eq!(verdict.reason(), "unknown_signing_key");
    }

    // SPEC-0015-R29: a signature made with another key does not verify, even
    // when its key ID is trusted.
    #[test]
    fn verify_rejects_a_signature_from_another_key() {
        let bytes = manifest_bytes();
        let signature = test_support::signature_with(&bytes, &[0x24; 32]);
        let verdict = verify_with(&test_support::verifier(), &bytes, &signature);
        assert!(!verdict.accepted());
        assert_eq!(verdict.reason(), "key_does_not_verify");
    }

    // SPEC-0015-R29/R32: malformed input is a typed refusal, never a panic.
    #[test]
    fn verify_rejects_malformed_input_without_panicking() {
        let verifier = test_support::verifier();
        let bytes = manifest_bytes();
        let good_signature = test_support::signature(&bytes);
        let short = vec![b'0'; 127];
        let uppercase = vec![b'Z'; 128];
        let cases: Vec<(&[u8], &[u8], &str)> = vec![
            (&bytes, b"", "missing_signature"),
            (&bytes, b"0", "malformed_signature"),
            (&bytes, short.as_slice(), "malformed_signature"),
            (&bytes, uppercase.as_slice(), "malformed_signature"),
            (b"not json", good_signature.as_slice(), "malformed_key_hint"),
            (
                b"{\"signing_key_id\":7}",
                good_signature.as_slice(),
                "malformed_key_hint",
            ),
        ];
        for (manifest, signature, reason) in cases {
            let verdict = verify_with(&verifier, manifest, signature);
            assert!(!verdict.accepted());
            assert_eq!(verdict.reason(), reason);
        }

        // A valid signature over bytes that are not a v2 manifest still fails
        // the schema check, so no unverified document reaches callers.
        let mut invalid = sample_manifest();
        invalid.schema = 99;
        let (invalid_bytes, invalid_signature) = signed(&invalid);
        let verdict = verify_with(&verifier, &invalid_bytes, &invalid_signature);
        assert!(!verdict.accepted());
        assert_eq!(verdict.reason(), "manifest_invalid");
    }

    // SPEC-0015-R17/R29: the public entry point reads TRUSTED_KEYS, so a
    // signature the compile-time set cannot produce is refused. The
    // placeholder key has no private half, which is the safe direction until
    // the maintainer's ceremony replaces it (SPEC-0013-R3).
    #[test]
    fn production_entry_point_uses_the_compile_time_set() {
        let bytes = manifest_bytes();
        let verdict = verify_manifest(&bytes, &test_support::signature(&bytes));
        assert!(!verdict.accepted());
        assert_eq!(verdict.reason(), "key_does_not_verify");

        let mut unknown = sample_manifest();
        unknown.signing_key_id = Some("k9".to_owned());
        let (unknown_bytes, unknown_signature) = signed(&unknown);
        let verdict = verify_manifest(&unknown_bytes, &unknown_signature);
        assert!(!verdict.accepted());
        assert_eq!(verdict.reason(), "unknown_signing_key");
    }
}
