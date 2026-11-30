//! `seeky-publish`: the CI-only asset publisher (SPEC-0013-R5, R32; ADR-0042).
//!
//! This crate is a non-shipping workspace member (`publish = false`) and is
//! never a dependency of the application. It hashes every artifact, uploads
//! each one under its lowercase SHA-256 name to the *draft* GitHub release
//! `assets-<manifest_id>`, re-downloads and re-hashes every upload, and writes
//! the canonical manifest last as `crates/seeky-provision/manifests/<channel>.json`
//! for a pull request.
//!
//! **Hard stops (SPEC-0013-R32).** Publishing the draft release, merging the
//! manifest, and signing the installer are maintainer actions. This crate
//! contains no credential, no signing key, and no key-generation code: the
//! only write credential is the publish job's own `GITHUB_TOKEN`, which `gh`
//! reads from its environment. Tests use a fake store and a fake writer.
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
//! and writes the deterministic notices document.

mod gh;
mod local;
mod manifest;
mod notices;
mod publish;
mod store;

pub use gh::{GhReleaseStore, draft_create_args};
pub use local::LocalDirStore;
pub use manifest::{
    ManifestWriter, PathManifestWriter, RepoManifestWriter, canonical_bytes, release_tag,
};
pub use notices::{
    NoticesDocument, NoticesError, NoticesFormat, NoticesOutcome, NoticesPolicy, generate,
    run_notices,
};
pub use publish::{
    Failure, PublishError, PublishOutcome, PublishPolicy, PublishRequest, publish, run,
};
pub use store::{ReleaseStore, StoreError, is_contained_name};
