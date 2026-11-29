//! Dev-only release-trust helper (SPEC-0015 §4.9, R17, R29).
//!
//! The stdlib-Python release tool cannot call a Rust verifier or read a
//! compile-time constant, so it shells out to this example instead of carrying
//! a second Ed25519 implementation. Two modes:
//!
//! ```text
//! cargo run -p seeky-provision --example release_trust -- keys
//! cargo run -p seeky-provision --example release_trust -- verify <manifest.json> <manifest.json.sig>
//! ```
//!
//! `keys` prints the build-emitted `trusted-keys.json`
//! (`{"schema":1,"keys":{...}}`) from the compile-time trusted set the client
//! uses (SPEC-0013-R3) — public keys only, deterministic bytes, one trailing
//! LF — so a shell redirection writes the canonical file. `verify` runs the
//! client's own manifest verification and prints
//! `{"verdict":"accepted"|"rejected","reason":"<code>"}`.
//!
//! Exit codes: `0` accepted (or `keys` emitted), `1` the manifest or its
//! signature was rejected, `2` usage or an input could not be read. A refusal
//! prints its verdict on stdout, so the Python tool maps it to
//! `E_MANIFEST_REJECTED`; a `2` is `E_HELPER_UNAVAILABLE`.
//!
//! This example is compiled by `cargo test`, installed by no bundler, and is
//! internal tooling under ADR-0008: it is not a product CLI, it ships in
//! nothing, and the application never runs it. It contains no key generation
//! and no signature code of its own; both live behind
//! [`seeky_provision::release_tool`].
//!
//! The dispatch below is `pub` so `tests/release_trust.rs` can drive the same
//! code path the binary runs — `cargo test` compiles an example but does not
//! execute its `main`.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::Write;

use seeky_provision::release_tool::{trusted_keys_json, verify_manifest};

fn main() {
    match dispatch(std::env::args().skip(1)) {
        Ok(outcome) => {
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            if lock.write_all(outcome.text().as_bytes()).is_err() || lock.flush().is_err() {
                std::process::exit(2);
            }
            std::process::exit(outcome.code());
        }
        Err(error) => {
            eprintln!("release_trust: {}", error.message());
            eprintln!(
                "usage: release_trust keys | release_trust verify <manifest.json> <manifest.json.sig>"
            );
            std::process::exit(2);
        }
    }
}

/// What one invocation prints on stdout and how it exits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Outcome {
    text: String,
    code: i32,
}

impl Outcome {
    /// The exact bytes to write to stdout, or to redirect into a file.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The process exit code: `0` accepted, `1` rejected.
    #[must_use]
    pub fn code(&self) -> i32 {
        self.code
    }
}

/// Why an invocation produced no verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CliError {
    /// The arguments are not `keys` or `verify <manifest> <signature>`.
    Usage,
    /// The manifest file could not be read.
    UnreadableManifest,
    /// The signature file could not be read.
    UnreadableSignature,
}

impl CliError {
    /// One actionable line, with no host path or user name (SPEC-0015-R32).
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::Usage => "expected `keys` or `verify <manifest.json> <manifest.json.sig>`",
            Self::UnreadableManifest => "could not read the manifest file",
            Self::UnreadableSignature => "could not read the signature file",
        }
    }
}

/// Parse the arguments, read the inputs, and build the output — without
/// printing, so a test can assert both the text and the exit code.
///
/// # Errors
///
/// [`CliError::Usage`] when the arguments do not match a mode,
/// [`CliError::UnreadableManifest`] or [`CliError::UnreadableSignature`] when
/// an input file cannot be read.
pub fn dispatch(args: impl Iterator<Item = String>) -> Result<Outcome, CliError> {
    let mut args = args;
    match args.next().as_deref() {
        Some("keys") => {
            if args.next().is_some() {
                return Err(CliError::Usage);
            }
            Ok(Outcome {
                text: trusted_keys_json(),
                code: 0,
            })
        }
        Some("verify") => {
            let manifest_path = args.next().ok_or(CliError::Usage)?;
            let signature_path = args.next().ok_or(CliError::Usage)?;
            if args.next().is_some() {
                return Err(CliError::Usage);
            }
            let manifest =
                std::fs::read(manifest_path).map_err(|_| CliError::UnreadableManifest)?;
            let signature =
                std::fs::read(signature_path).map_err(|_| CliError::UnreadableSignature)?;
            let verdict = verify_manifest(&manifest, &signature);
            Ok(Outcome {
                text: verdict.to_json(),
                code: if verdict.accepted() { 0 } else { 1 },
            })
        }
        _ => Err(CliError::Usage),
    }
}
