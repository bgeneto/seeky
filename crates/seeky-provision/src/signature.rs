//! Ed25519 detached-signature verification of the asset manifest
//! (SPEC-0013-R2, R3).
//!
//! The client compiles in public keys only. Verification order is fixed:
//! `signing_key_id` (untrusted bytes, key selection only) → signature over the
//! exact bytes of `manifest.json` → schema and field validation. Nothing else
//! from the untrusted document is read before the signature verifies, and the
//! resulting [`VerifiedManifest`] is the only way to reach selection or
//! planning code.
//!
//! There is no runtime key fetch and no key generation here: rotating a key is
//! an application update that extends [`TRUSTED_KEYS`].

use ed25519_dalek::{Signature, VerifyingKey};
use seeky_core::AssetManifest;
use sha2::{Digest, Sha256};

use crate::manifest::{parse_app_version, parse_manifest, version_is_newer};
use crate::{ProvisionError, SignatureRejection};

/// A public key the client trusts, identified by the manifest's
/// `signing_key_id`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TrustedKey {
    /// The key ID named by `signing_key_id`.
    pub id: &'static str,
    /// The raw 32-byte Ed25519 public key.
    pub public_key: [u8; 32],
}

impl TrustedKey {
    /// Build a trusted key in a `const` context.
    #[must_use]
    pub const fn new(id: &'static str, public_key: [u8; 32]) -> Self {
        Self { id, public_key }
    }
}

/// The compiled-in trusted key set (SPEC-0013-R3).
///
/// **This key is a placeholder.** The signing key pair, its custody, and the
/// first real publish are maintainer actions (SPEC-0013-R32, AGENTS §4), so no
/// private key exists in the repository. Until the maintainer's ceremony
/// replaces the placeholder with the published key's public half, every
/// signature is rejected — the safe direction, since no one can sign for it.
pub const TRUSTED_KEYS: &[TrustedKey] = &[TrustedKey::new("k1", [0xa5; 32])];

/// One development-override record kept with a verified manifest
/// (SPEC-0013-R3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DevOverrideRecord;

impl DevOverrideRecord {
    /// The prominent warning the shell must show and the record must carry.
    pub const WARNING: &'static str = "SECURITY: manifest signature verification is disabled by \
         the explicit development override; this build must never be released";

    /// The warning text.
    #[must_use]
    pub fn warning(self) -> &'static str {
        Self::WARNING
    }
}

/// Proof that a caller passed the development override flag explicitly
/// (debug builds only, SPEC-0013-R3).
#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DevUnsigned(());

#[cfg(debug_assertions)]
impl DevUnsigned {
    /// Return the token only when the caller passed the explicit flag; a
    /// missing or defaulted setting therefore cannot enable the override.
    #[must_use]
    pub fn explicit(enabled: bool) -> Option<Self> {
        enabled.then_some(Self(()))
    }
}

/// Verifies manifests against the compiled-in public keys.
#[derive(Debug)]
pub struct Verifier {
    keys: Vec<TrustedKey>,
    dev_unsigned: bool,
}

impl Default for Verifier {
    fn default() -> Self {
        Self::production()
    }
}

impl Verifier {
    /// The production verifier: the compile-time key set, signature mandatory.
    #[must_use]
    pub fn production() -> Self {
        Self {
            keys: TRUSTED_KEYS.to_vec(),
            dev_unsigned: false,
        }
    }

    /// The debug-only override. The API does not exist in a release build.
    #[cfg(debug_assertions)]
    #[must_use]
    pub fn dev_unsigned(_token: DevUnsigned) -> Self {
        tracing::warn!("{}", DevOverrideRecord::WARNING);
        Self {
            keys: TRUSTED_KEYS.to_vec(),
            dev_unsigned: true,
        }
    }

    /// The key set this verifier accepts.
    #[must_use]
    pub fn trusted_keys(&self) -> &[TrustedKey] {
        &self.keys
    }

    /// Verify `signature_bytes` (the content of `manifest.json.sig`) over the
    /// exact `manifest_bytes`, then parse and validate the manifest.
    ///
    /// # Errors
    ///
    /// `SignatureRejected` for a missing, malformed, unknown-key, or
    /// non-verifying signature; `ManifestInvalid` when the signed bytes are not
    /// a valid v2 manifest.
    pub fn verify_manifest(
        &self,
        manifest_bytes: &[u8],
        signature_bytes: &[u8],
    ) -> Result<VerifiedManifest, ProvisionError> {
        // The only value read from the untrusted document before verification.
        let key_id = signing_key_id(manifest_bytes)?;

        if !self.dev_unsigned {
            let key = self
                .keys
                .iter()
                .find(|key| key.id == key_id)
                .ok_or_else(|| {
                    ProvisionError::signature(SignatureRejection::UnknownSigningKey {
                        key_id: key_id.clone(),
                    })
                })?;
            let signature = parse_signature(signature_bytes)?;
            let verifying_key = VerifyingKey::from_bytes(&key.public_key)
                .map_err(|_| ProvisionError::signature(SignatureRejection::KeyDoesNotVerify))?;
            verifying_key
                .verify_strict(manifest_bytes, &signature)
                .map_err(|_| ProvisionError::signature(SignatureRejection::KeyDoesNotVerify))?;
        }

        let manifest = parse_manifest(manifest_bytes)?;
        if manifest.signing_key_id != key_id {
            // The key hint and the signed document disagree; the schema cannot
            // produce this after a successful serde parse, so treat it as a
            // rejected signature rather than trusting either value.
            return Err(ProvisionError::signature(
                SignatureRejection::KeyDoesNotVerify,
            ));
        }

        Ok(VerifiedManifest {
            sha256: digest(manifest_bytes),
            manifest,
            signing_key_id: key_id,
            dev_override: self.dev_unsigned.then_some(DevOverrideRecord),
        })
    }

    /// Verify the manifest and refuse it as a whole when it requires a newer
    /// application than `running_version` (SPEC-0013-R7).
    ///
    /// # Errors
    ///
    /// Any [`Verifier::verify_manifest`] error, or `VersionMismatch`.
    pub fn load_manifest(
        &self,
        manifest_bytes: &[u8],
        signature_bytes: &[u8],
        running_version: &str,
    ) -> Result<VerifiedManifest, ProvisionError> {
        let verified = self.verify_manifest(manifest_bytes, signature_bytes)?;
        check_app_compatibility(&verified, running_version)?;
        Ok(verified)
    }

    /// Test-only constructor: a verifier over an explicit key set.
    #[cfg(test)]
    fn with_keys(keys: Vec<TrustedKey>) -> Self {
        Self {
            keys,
            dev_unsigned: false,
        }
    }
}

/// A manifest whose signature verified over its exact bytes.
///
/// Construction is private to this module: selection and planning accept this
/// type, so no code path can use an unverified manifest (SPEC-0013-R2).
#[derive(Clone, Debug)]
pub struct VerifiedManifest {
    manifest: AssetManifest,
    sha256: [u8; 32],
    signing_key_id: String,
    dev_override: Option<DevOverrideRecord>,
}

impl VerifiedManifest {
    /// The parsed manifest.
    #[must_use]
    pub fn manifest(&self) -> &AssetManifest {
        &self.manifest
    }

    /// SHA-256 of the exact `manifest.json` bytes that were verified.
    #[must_use]
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }

    /// The key ID whose signature verified.
    #[must_use]
    pub fn signing_key_id(&self) -> &str {
        &self.signing_key_id
    }

    /// The development-override record, when the debug override was in force.
    #[must_use]
    pub fn dev_override_record(&self) -> Option<DevOverrideRecord> {
        self.dev_override
    }
}

/// Refuse a manifest whose `minimum_app_version` is newer than the running
/// application (SPEC-0013-R7).
///
/// # Errors
///
/// `VersionMismatch` when the manifest requires a newer application, or when
/// either version cannot be compared.
pub fn check_app_compatibility(
    manifest: &VerifiedManifest,
    running_version: &str,
) -> Result<(), ProvisionError> {
    let required = &manifest.manifest().minimum_app_version;
    let required_parsed = parse_app_version(required).ok_or(ProvisionError::ManifestInvalid(
        crate::ManifestError::InvalidAppVersion {
            field: "minimum_app_version",
        },
    ))?;
    let running_parsed =
        parse_app_version(running_version).ok_or_else(|| ProvisionError::VersionMismatch {
            required: required.clone(),
            running: running_version.to_owned(),
        })?;
    if version_is_newer(&required_parsed, &running_parsed) {
        return Err(ProvisionError::VersionMismatch {
            required: required.clone(),
            running: running_version.to_owned(),
        });
    }
    Ok(())
}

/// Read only `signing_key_id` from the untrusted bytes.
///
/// The helper struct deliberately ignores every other field, so the verifier
/// never reads manifest content before the signature is checked.
fn signing_key_id(manifest_bytes: &[u8]) -> Result<String, ProvisionError> {
    #[derive(serde::Deserialize)]
    struct KeyHint {
        signing_key_id: String,
    }

    let hint: KeyHint = serde_json::from_slice(manifest_bytes)
        .map_err(|_| ProvisionError::signature(SignatureRejection::MalformedKeyHint))?;
    Ok(hint.signing_key_id)
}

/// Decode a signature file: exactly 128 lowercase hex characters, nothing else.
fn parse_signature(signature_bytes: &[u8]) -> Result<Signature, ProvisionError> {
    if signature_bytes.is_empty() {
        return Err(ProvisionError::signature(
            SignatureRejection::MissingSignature,
        ));
    }
    if signature_bytes.len() != 128
        || !signature_bytes
            .iter()
            .all(|byte| matches!(*byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ProvisionError::signature(
            SignatureRejection::MalformedSignature,
        ));
    }
    let mut raw = [0_u8; 64];
    for (index, pair) in signature_bytes.as_chunks::<2>().0.iter().enumerate() {
        let high = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| ProvisionError::signature(SignatureRejection::MalformedSignature))?;
        let low = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| ProvisionError::signature(SignatureRejection::MalformedSignature))?;
        raw[index] = ((high as u8) << 4) | low as u8;
    }
    Ok(Signature::from_bytes(&raw))
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Deterministic in-test key material shared by the crate's unit tests.
///
/// This is the *only* key generation anywhere in the crate, it is compiled
/// under `cfg(test)`, and its public half is never added to [`TRUSTED_KEYS`],
/// so no test key can ever verify a shipped manifest.
#[cfg(test)]
pub(crate) mod test_support {
    use super::{TRUSTED_KEYS, TrustedKey, VerifiedManifest, Verifier};
    use ed25519_dalek::{Signer, SigningKey};
    use seeky_core::AssetManifest;

    /// Seed of the default test key pair.
    pub(crate) const TEST_ONLY_SEED: [u8; 32] = [0x42; 32];

    /// A signing key derived from `seed` (tests only).
    pub(crate) fn signing_key(seed: &[u8; 32]) -> SigningKey {
        SigningKey::from_bytes(seed)
    }

    /// The trusted-key table a test verifier accepts.
    pub(crate) fn keys() -> Vec<TrustedKey> {
        vec![TrustedKey {
            id: "k1",
            public_key: signing_key(&TEST_ONLY_SEED).verifying_key().to_bytes(),
        }]
    }

    /// A verifier over the test key set.
    pub(crate) fn verifier() -> Verifier {
        Verifier::with_keys(keys())
    }

    /// `manifest.json.sig` content for `bytes`, signed with `seed`.
    pub(crate) fn signature_with(bytes: &[u8], seed: &[u8; 32]) -> Vec<u8> {
        let signature = signing_key(seed).sign(bytes);
        let mut text = String::with_capacity(128);
        for byte in signature.to_bytes() {
            text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            text.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0f)]));
        }
        text.into_bytes()
    }

    /// `manifest.json.sig` content signed with the default test key.
    pub(crate) fn signature(bytes: &[u8]) -> Vec<u8> {
        signature_with(bytes, &TEST_ONLY_SEED)
    }

    /// Sign and verify `manifest`, returning the `VerifiedManifest` selection
    /// takes.
    pub(crate) fn verified(manifest: &AssetManifest) -> VerifiedManifest {
        let bytes = serde_json::to_vec(manifest).expect("fixture serializes");
        verifier()
            .verify_manifest(&bytes, &signature(&bytes))
            .expect("the fixture signature verifies")
    }

    /// The production key table, so a test can assert it does not contain the
    /// test key.
    pub(crate) fn production_keys() -> &'static [TrustedKey] {
        TRUSTED_KEYS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::sample_manifest;

    fn manifest_bytes() -> Vec<u8> {
        serde_json::to_vec(&sample_manifest()).expect("serialize")
    }

    fn signed(bytes: &[u8]) -> Vec<u8> {
        test_support::signature(bytes)
    }

    // SPEC-0013-R2
    #[test]
    fn signature_valid_manifest_is_accepted() {
        let bytes = manifest_bytes();
        let verifier = test_support::verifier();
        let verified = verifier
            .verify_manifest(&bytes, &signed(&bytes))
            .expect("a valid signature is accepted");
        assert_eq!(verified.manifest().manifest_id, "stable-2026.12.01");
        assert_eq!(verified.signing_key_id(), "k1");
        assert_eq!(verified.sha256(), digest(&bytes));
        assert!(verified.dev_override_record().is_none());
    }

    // SPEC-0013-R2
    #[test]
    fn tampered_manifest_is_rejected() {
        let bytes = manifest_bytes();
        let signature = signed(&bytes);
        // Change one character of the manifest ID: the JSON stays valid and the
        // key hint is untouched, so only the signature can reject it.
        let mut tampered = bytes.clone();
        let marker = b"stable-2026.12.01";
        let position = tampered
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("fixture contains the manifest ID");
        tampered[position + marker.len() - 1] = b'2';
        let verifier = test_support::verifier();
        assert!(matches!(
            verifier.verify_manifest(&tampered, &signature),
            Err(ProvisionError::SignatureRejected {
                reason: SignatureRejection::KeyDoesNotVerify
            })
        ));
    }

    // SPEC-0013-R2
    #[test]
    fn wrong_key_is_rejected() {
        let bytes = manifest_bytes();
        let signature = test_support::signature_with(&bytes, &[0x24; 32]);
        let verifier = test_support::verifier();
        assert!(matches!(
            verifier.verify_manifest(&bytes, &signature),
            Err(ProvisionError::SignatureRejected {
                reason: SignatureRejection::KeyDoesNotVerify
            })
        ));
    }

    // SPEC-0013-R2
    #[test]
    fn unknown_signing_key_id_is_signature_rejected() {
        let mut manifest = sample_manifest();
        manifest.signing_key_id = "k9".to_owned();
        let bytes = serde_json::to_vec(&manifest).expect("serialize");
        let verifier = test_support::verifier();
        assert!(matches!(
            verifier.verify_manifest(&bytes, &signed(&bytes)),
            Err(ProvisionError::SignatureRejected {
                reason: SignatureRejection::UnknownSigningKey { key_id }
            }) if key_id == "k9"
        ));
    }

    // SPEC-0013-R2
    #[test]
    fn malformed_signature_file_is_rejected() {
        let bytes = manifest_bytes();
        let good = signed(&bytes);
        let text = String::from_utf8(good.clone()).expect("hex is UTF-8");
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            text.as_bytes()[..127].to_vec(),
            format!("{text}0").into_bytes(),
            text.to_uppercase().into_bytes(),
            format!("{text}\n").into_bytes(),
            "z".repeat(128).into_bytes(),
            text.as_bytes()[..64].to_vec(),
        ];
        let verifier = test_support::verifier();
        for case in cases {
            assert!(
                matches!(
                    verifier.verify_manifest(&bytes, &case),
                    Err(ProvisionError::SignatureRejected { .. })
                ),
                "signature {:?} must be rejected",
                String::from_utf8_lossy(&case)
            );
        }

        // An unparseable document cannot even yield a key ID.
        assert!(matches!(
            verifier.verify_manifest(b"not json", &good),
            Err(ProvisionError::SignatureRejected {
                reason: SignatureRejection::MalformedKeyHint
            })
        ));
    }

    // SPEC-0013-R2
    #[test]
    fn verification_precedes_any_use() {
        let bytes = manifest_bytes();
        let signature = signed(&bytes);
        let mut tampered = bytes.clone();
        tampered.push(b' ');
        let verifier = test_support::verifier();
        let refused = verifier.verify_manifest(&tampered, &signature);
        assert!(refused.is_err());

        // Only a `VerifiedManifest` reaches selection, and it carries the
        // digest of the bytes that were actually verified.
        let verified = verifier
            .verify_manifest(&bytes, &signature)
            .expect("untampered bytes verify");
        assert_eq!(verified.sha256(), digest(&bytes));

        // A manifest whose schema is invalid never becomes verified even when
        // the signature is authentic.
        let mut invalid = sample_manifest();
        invalid.schema = 99;
        let invalid_bytes = serde_json::to_vec(&invalid).expect("serialize");
        assert!(matches!(
            verifier.verify_manifest(&invalid_bytes, &signed(&invalid_bytes)),
            Err(ProvisionError::ManifestInvalid(_))
        ));
    }

    // SPEC-0013-R3: the set is a compile-time constant of public keys only.
    // `TRUSTED_KEYS` is usable in a `const` context and every entry is a raw
    // 32-byte public key; no private key type is reachable from the API.
    #[test]
    fn trusted_keys_are_compile_time_and_public_only() {
        const KEY_COUNT: usize = TRUSTED_KEYS.len();
        const FIRST_LEN: usize = TRUSTED_KEYS[0].public_key.len();
        assert_eq!(KEY_COUNT, 1);
        assert_eq!(FIRST_LEN, 32);
        assert_eq!(TRUSTED_KEYS[0].id, "k1");
        let mut ids = std::collections::HashSet::new();
        assert!(TRUSTED_KEYS.iter().all(|key| ids.insert(key.id)));
        // The test key never enters the production set.
        let test_public = test_support::keys()[0].public_key;
        assert!(
            test_support::production_keys()
                .iter()
                .all(|key| key.public_key != test_public)
        );
        // The placeholder key must reject any signature: no private key for it
        // exists, which is the safe direction until the maintainer's ceremony.
        let bytes = manifest_bytes();
        let verifier = Verifier::production();
        assert!(matches!(
            verifier.verify_manifest(&bytes, &signed(&bytes)),
            Err(ProvisionError::SignatureRejected { .. })
        ));
    }

    // SPEC-0013-R3: the override is compiled out of a release build and, in a
    // debug build, exists only behind an explicit flag.
    #[test]
    #[cfg(debug_assertions)]
    fn dev_override_is_absent_in_release_build() {
        assert!(DevUnsigned::explicit(false).is_none());
        assert!(DevUnsigned::explicit(true).is_some());
        // `Verifier::dev_unsigned` has no release counterpart: there is no
        // `#[cfg(not(debug_assertions))]` definition, so a release build cannot
        // name the constructor at all.
    }

    // SPEC-0013-R3
    #[test]
    #[cfg(debug_assertions)]
    fn dev_override_warns_and_is_recorded() {
        let token = DevUnsigned::explicit(true).expect("explicit flag");
        let verifier = Verifier::dev_unsigned(token);
        let bytes = manifest_bytes();
        // No signature is needed under the override, only valid manifest bytes.
        let verified = verifier
            .verify_manifest(&bytes, b"")
            .expect("dev override skips verification");
        assert_eq!(verified.dev_override_record(), Some(DevOverrideRecord));
        assert!(DevOverrideRecord::WARNING.contains("must never be released"));
        assert!(
            verified
                .dev_override_record()
                .expect("record")
                .warning()
                .contains("SECURITY")
        );
    }

    #[test]
    fn load_manifest_refuses_a_newer_minimum_app_version() {
        let bytes = manifest_bytes();
        let verifier = test_support::verifier();
        let refused = verifier.load_manifest(&bytes, &signed(&bytes), "0.5.9");
        assert!(matches!(
            refused,
            Err(ProvisionError::VersionMismatch { required, running })
                if required == "0.6.0" && running == "0.5.9"
        ));
        assert!(
            verifier
                .load_manifest(&bytes, &signed(&bytes), "0.6.0")
                .is_ok()
        );
        assert!(
            verifier
                .load_manifest(&bytes, &signed(&bytes), "0.10.0")
                .is_ok()
        );
    }
}
