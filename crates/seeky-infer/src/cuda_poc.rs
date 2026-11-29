//! Developer-only PoC CUDA probe (SPEC-0012-R24).
//!
//! This module is compiled only with the non-default `cuda-poc` feature, which
//! is refused in a release build. It keeps the PoC candidate order available
//! until the code is removed; every default path (candidate selection, EP
//! registration, library resolution, provisioning, and loading) refuses CUDA
//! without this feature (SPEC-0012-R23). Even with the feature, the provider
//! loop skips a frozen candidate before a session exists, so the freeze holds
//! in every build.

use seeky_core::ProviderKind;

/// The PoC candidate order: CUDA first, CPU as the fallback.
///
/// Reached only for `ProviderPolicy::Explicit(Cuda)` in a debug build that
/// enabled the feature; every other build returns the CPU baseline instead.
pub(crate) fn candidates() -> Vec<ProviderKind> {
    vec![ProviderKind::Cuda, ProviderKind::Cpu]
}
