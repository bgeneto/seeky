//! `seeky-publish`: the CI-only asset publisher (SPEC-0013-R5, R32).
//!
//! This crate is a non-shipping workspace member (`publish = false`) and is
//! never a dependency of the application. It hashes every artifact, refuses to
//! overwrite a differing immutable key, re-downloads and re-hashes every asset
//! before signing, and publishes `manifest.json.sig` before `manifest.json`
//! last.
//!
//! **Hard stops (SPEC-0013-R32).** Key generation and custody, bucket
//! provisioning, CI secrets, and the first real publish are maintainer
//! actions. This crate contains no key-generation code, no credential, and no
//! object-storage client: signing takes an explicit key, and every store is a
//! [`ObjectStore`] implementation. Tests use a fake store and a deterministic
//! in-test key; `LocalDirStore` exists only so the binary can be exercised
//! against a directory on the maintainer's machine.
//!
//! **Why it has no `seeky-core`/`seeky-provision` dependency.** The manifest
//! schema is owned by `seeky-provision` (SPEC-0013 §4.1) and the client is the
//! only strict reader. The publisher needs the publish contract, not the client
//! types: it re-emits the input document as canonical JSON, so it can neither
//! drop nor rename a field, and it reads only the fields this contract names.
//! Keeping the tool free of internal crates also keeps the publishing path out
//! of the client's dependency graph (SPEC-0013-R4).
//!
//! **Third-party notices (SPEC-0013-R26, WP-6.5).** The same crate carries the
//! non-shipping `seeky-notices` binary, which validates a published manifest and
//! the JSON `cargo metadata --format-version 1` emits under the ADR-0022 gate
//! and writes the deterministic notices document:
//!
//! ```text
//! cargo metadata --format-version 1 --all-features > metadata.json
//! cargo run -p seeky-publish --bin seeky-notices -- \
//!     --manifest manifest.json --metadata metadata.json \
//!     --output third-party-notices.md
//! ```
//!
//! It refuses a forbidden, missing, or (without `--allow-review-required`)
//! review-required licence, writes no timestamp or filesystem path, and is
//! byte-identical for the same inputs.

mod local;
mod manifest;
mod notices;
mod publish;
mod store;

pub use local::LocalDirStore;
pub use manifest::canonical_bytes;
pub use notices::{
    NoticesDocument, NoticesError, NoticesFormat, NoticesOutcome, NoticesPolicy, generate,
    run_notices,
};
pub use publish::{
    Failure, PublishError, PublishOutcome, PublishPolicy, PublishRequest, publish, run,
};
pub use store::{ObjectStore, StoreError};
