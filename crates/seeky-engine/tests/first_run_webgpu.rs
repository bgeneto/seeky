//! First-run WebGPU provisioning fails open, in the CPU-first direction
//! (ADR-0073 decision 4, SPEC-0013-R47).
//!
//! Hardware-free: a provisioner stand-in plans one default set that includes the
//! `ep/webgpu/*` companion and then refuses to install the companion, exactly as
//! a failed download, checksum, or activation does. The engine must still
//! install, activate, and report the CPU set.
//!
//! The stand-in answers the platform probe, so the test needs no GPU: what is
//! under test is the engine's plan split and its fail-open rule, not the probe.

mod common;

use common::{NoopEvents, TestDir};
use seeky_core::{AssetClass, AssetEntry, AssetId, FileRole};
use seeky_engine::{
    Engine, EngineConfig, ProvisionCapabilities, ProvisionStatusSource, ProvisioningLink,
};
use seeky_provision::{
    ProvisionError, ProvisionEventSink, ProvisionOutcome, ProvisionPlan, SemanticParity,
    TargetProfile,
};
use std::sync::{Arc, Mutex};

/// One asset of a planned default set, path-free.
fn planned_asset(id: &str, class: AssetClass, provider: &str, bytes: u64) -> AssetEntry {
    AssetEntry {
        id: AssetId(id.to_owned()),
        class,
        version: "0.6.0".to_owned(),
        provider: provider.to_owned(),
        platform: seeky_core::PlatformReq {
            os: seeky_core::PlatformOs::Windows,
            arch: seeky_core::PlatformArch::X86_64,
            isa_min: None,
        },
        hardware: None,
        license: seeky_core::AssetLicense {
            spdx: "MIT".to_owned(),
            status: seeky_core::LicenseStatus::Allowed,
            license_file: "licenses/example/LICENSE.txt".to_owned(),
            notice_file: "licenses/example/NOTICE.txt".to_owned(),
            upstream_url: Some("https://example.invalid/upstream".to_owned()),
        },
        files: vec![seeky_core::AssetFile {
            role: FileRole::RuntimeLib,
            path: format!("{id}/file.bin"),
            bytes,
            sha256: [7u8; 32],
        }],
    }
}

fn plan_with(assets: Vec<AssetEntry>) -> ProvisionPlan {
    ProvisionPlan {
        manifest_id: "stable-2026.12.01".to_owned(),
        manifest_sha256: [9u8; 32],
        required_bytes: assets
            .iter()
            .map(|asset| asset.total_bytes().unwrap_or(0))
            .sum(),
        to_download: assets,
        already_valid: Vec::new(),
        skipped: Vec::new(),
    }
}

/// A provisioner stand-in: the default set applies, the pack does not.
struct RefusingWebGpuSource {
    plan: ProvisionPlan,
    /// Asset IDs of each default-set apply the engine asked for.
    applied: Mutex<Vec<Vec<AssetId>>>,
    /// Asset IDs of each pack install the engine asked for.
    installed_packs: Mutex<Vec<Vec<AssetId>>>,
    /// How many times the companion was attempted.
    attempts: Mutex<usize>,
}

impl ProvisionStatusSource for RefusingWebGpuSource {
    fn capabilities(&self) -> ProvisionCapabilities {
        seeky_engine::lexical_first_capabilities()
    }

    fn set_semantic_parity(&self, _parity: SemanticParity) {}

    fn plan_default_set(&self, _profile: &TargetProfile) -> Result<ProvisionPlan, ProvisionError> {
        Ok(self.plan.clone())
    }

    fn apply_default_set(
        &self,
        plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        self.applied.lock().expect("applied lock").push(
            plan.to_download
                .iter()
                .map(|asset| asset.id.clone())
                .collect(),
        );
        Ok(ProvisionOutcome {
            installed: plan
                .to_download
                .iter()
                .map(|asset| asset.id.clone())
                .collect(),
            verified_sha256: Vec::new(),
            bytes_downloaded: plan.required_bytes,
            elapsed_ms: 0,
            capabilities: seeky_engine::lexical_first_capabilities(),
            refused: None,
            unproved: None,
        })
    }

    fn install_pack(
        &self,
        plan: &ProvisionPlan,
        _sink: &dyn ProvisionEventSink,
    ) -> Result<ProvisionOutcome, ProvisionError> {
        *self.attempts.lock().expect("attempts lock") += 1;
        self.installed_packs.lock().expect("packs lock").push(
            plan.to_download
                .iter()
                .map(|asset| asset.id.clone())
                .collect(),
        );
        // The download or its verification failed: no bytes, no activation.
        Err(ProvisionError::ChecksumMismatch {
            asset: AssetId("ep/webgpu/0.6.0-windows-x64".to_owned()),
            role: FileRole::RuntimeLib,
        })
    }
}

// SPEC-0013-R47, ADR-0073 decision 4: a WebGPU download failure never fails
// first-run, and the CPU set is what the call reports.
#[test]
fn first_run_apply_fails_open_to_cpu_when_webgpu_download_fails() -> common::TestResult {
    let test_dir = TestDir::new("first-run-webgpu-fail-open")?;
    let plan = plan_with(vec![
        planned_asset(
            "runtime/onnxruntime/1.32.0-windows-x64",
            AssetClass::Runtime,
            "cpu",
            1_000,
        ),
        planned_asset(
            "model/bekko-a8m/1.0.0-windows-x64",
            AssetClass::EmbeddingModel,
            "cpu",
            2_000,
        ),
        planned_asset(
            "ep/webgpu/0.6.0-windows-x64",
            AssetClass::ExecutionProvider,
            "webgpu",
            3_000,
        ),
    ]);
    let source = Arc::new(RefusingWebGpuSource {
        plan,
        applied: Mutex::new(Vec::new()),
        installed_packs: Mutex::new(Vec::new()),
        attempts: Mutex::new(0),
    });
    let link = Arc::new(ProvisioningLink::new(Arc::new(())));
    link.attach(Arc::clone(&source) as Arc<dyn ProvisionStatusSource>);
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )?;
    engine.attach_provisioning(link);

    let outcome = engine
        .apply_first_run()
        .expect("a WebGPU failure must not fail the default set");
    let cpu_ids: Vec<String> = outcome
        .installed
        .iter()
        .map(|asset| asset.0.clone())
        .collect();
    assert_eq!(
        cpu_ids,
        [
            "runtime/onnxruntime/1.32.0-windows-x64".to_owned(),
            "model/bekko-a8m/1.0.0-windows-x64".to_owned(),
        ],
        "the call reports the CPU set it installed"
    );
    assert_eq!(
        outcome.bytes_downloaded, 3_000,
        "the reported bytes are the CPU set's, not the pack's"
    );

    let applied = source.applied.lock().expect("applied lock").clone();
    assert_eq!(
        applied.len(),
        1,
        "the CPU set is one apply, separate from the companion"
    );
    assert_eq!(
        applied[0]
            .iter()
            .map(|asset| asset.0.as_str())
            .collect::<Vec<_>>(),
        [
            "runtime/onnxruntime/1.32.0-windows-x64",
            "model/bekko-a8m/1.0.0-windows-x64",
        ],
        "the CPU apply never carries the failed companion"
    );

    let packs = source.installed_packs.lock().expect("packs lock").clone();
    assert_eq!(
        packs.len(),
        1,
        "the companion is attempted once, never in a retry loop"
    );
    assert_eq!(
        packs[0]
            .iter()
            .map(|asset| asset.0.as_str())
            .collect::<Vec<_>>(),
        ["ep/webgpu/0.6.0-windows-x64"],
        "the second apply names only the pack"
    );
    assert_eq!(*source.attempts.lock().expect("attempts lock"), 1);
    assert!(
        engine
            .capabilities()
            .is_ready(seeky_core::CapabilityKind::Lexical),
        "lexical search stays ready throughout"
    );

    engine.shutdown()?;
    Ok(())
}

// SPEC-0013-R46, ADR-0073 decisions 1 and 4: a plan without the companion is
// applied exactly as before, in one call and with one apply.
#[test]
fn first_run_apply_without_a_companion_applies_the_plan_once() -> common::TestResult {
    let test_dir = TestDir::new("first-run-no-companion")?;
    let plan = plan_with(vec![planned_asset(
        "runtime/onnxruntime/1.32.0-windows-x64",
        AssetClass::Runtime,
        "cpu",
        1_000,
    )]);
    let source = Arc::new(RefusingWebGpuSource {
        plan,
        applied: Mutex::new(Vec::new()),
        installed_packs: Mutex::new(Vec::new()),
        attempts: Mutex::new(0),
    });
    let link = Arc::new(ProvisioningLink::new(Arc::new(())));
    link.attach(Arc::clone(&source) as Arc<dyn ProvisionStatusSource>);
    let engine = Engine::open_lexical(
        EngineConfig {
            data_dir: test_dir.join("data"),
            resource_dir: None,
        },
        Arc::new(NoopEvents),
    )?;
    engine.attach_provisioning(link);

    let outcome = engine.apply_first_run()?;
    assert_eq!(outcome.installed.len(), 1);
    assert_eq!(
        source.applied.lock().expect("applied lock").len(),
        1,
        "one apply for a CPU-only plan"
    );
    assert_eq!(
        *source.attempts.lock().expect("attempts lock"),
        0,
        "no pack is attempted when the plan carries none"
    );
    engine.shutdown()?;
    Ok(())
}
