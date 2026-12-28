//! Provisioner tests: atomic install, crash consistency, versioned cache,
//! repair, offline bundles, request privacy, capabilities, and the record.
//!
//! Every test is hermetic: a scripted transport, a fake clock, a recording
//! sleeper, a fixed jitter, a settable free-space probe, and a per-test
//! temporary directory. No test touches the network or a user path.

use std::fs;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use seeky_core::{
    ASSET_MANIFEST_SCHEMA_VERSION, AssetClass, AssetEntry, AssetFile, AssetId, AssetManifest,
    CancelToken, CapabilityKind, CapabilityState, CpuIsaLevel, FileRole, LicenseStatus,
    PlatformArch, PlatformOs,
};

use super::*;
use crate::ProvisionErrorKind;
use crate::WEBGPU_HARDWARE_VENDOR;
use crate::fake::{FakeClock, FakeFreeSpace, FixedJitter, RecordingSleeper, ScriptedTransport};
use crate::fixture::{content_asset, payload, trusted};
use crate::selection::TargetProfile;
use crate::transport::{GetRequest, GetResponse, TransportError};

const BASE: &str = "https://assets.example.invalid/stable";
const APP_VERSION: &str = "0.6.0";
/// A free-space answer that fits every test set.
const PLENTY: u64 = 64 * 1024 * 1024 * 1024;

/// A four-asset manifest whose files carry real content, served by a scripted
/// transport.
struct Harness {
    directory: tempfile::TempDir,
    transport: Arc<ScriptedTransport>,
    clock: Arc<FakeClock>,
    sleeper: Arc<RecordingSleeper>,
    free_space: Arc<FakeFreeSpace>,
    sink: Arc<crate::events::RecordingSink>,
    manifest: AssetManifest,
    bodies: std::collections::HashMap<String, Vec<u8>>,
}

impl Harness {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("temp dir");
        let transport = Arc::new(ScriptedTransport::new());
        let runtime_bytes = payload(4_000, 1);
        let embedder_bytes = payload(6_000, 2);
        let reranker_bytes = payload(5_000, 3);
        let ocr_bytes = payload(3_000, 4);

        let (runtime, runtime_contents) = content_asset(
            "runtime/onnxruntime/1.22.0",
            AssetClass::Runtime,
            "runtimes/onnxruntime/1.22.0/windows-x64",
            &[(
                FileRole::RuntimeLib,
                "onnxruntime.dll",
                runtime_bytes.as_slice(),
            )],
        );
        let (embedder, embedder_contents) = content_asset(
            "embed/example-multilingual/2026.12",
            AssetClass::EmbeddingModel,
            "models/embedding/example/2026.12",
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"example\"}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", embedder_bytes.as_slice()),
            ],
        );
        let (reranker, reranker_contents) = content_asset(
            "rerank/example-rerank/2026.12",
            AssetClass::RerankerModel,
            "models/reranker/example/2026.12",
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"rerank\"}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", reranker_bytes.as_slice()),
            ],
        );
        let (ocr, ocr_contents) = content_asset(
            "ocr/example-ocr/2026.12",
            AssetClass::OcrPack,
            "models/ocr/example/2026.12",
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"ocr\"}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", ocr_bytes.as_slice()),
            ],
        );

        let mut runtime = runtime;
        runtime.platform.isa_min = Some(CpuIsaLevel::Avx2);
        // The shipped runtime asset's version mirrors its ID's last segment.
        runtime.version = "1.22.0".to_owned();

        let manifest = AssetManifest {
            schema: ASSET_MANIFEST_SCHEMA_VERSION,
            channel: "stable".to_owned(),
            manifest_id: "stable-2026.12.01".to_owned(),
            generated_at: "2026-12-01T00:00:00Z".to_owned(),
            minimum_app_version: APP_VERSION.to_owned(),
            signing_key_id: None,
            assets: vec![runtime, embedder, reranker, ocr],
        };

        let mut bodies = std::collections::HashMap::new();
        for contents in [
            runtime_contents,
            embedder_contents,
            reranker_contents,
            ocr_contents,
        ] {
            for (path, bytes) in contents {
                bodies.insert(path, bytes);
            }
        }

        let harness = Self {
            directory,
            transport,
            clock: Arc::new(FakeClock::new(1_764_547_200)),
            sleeper: Arc::new(RecordingSleeper::default()),
            free_space: Arc::new(FakeFreeSpace::new(PLENTY)),
            sink: Arc::new(crate::events::RecordingSink::default()),
            manifest,
            bodies,
        };
        harness.serve_bodies();
        harness
    }

    /// Serve every manifest file at its content-addressed URL.
    fn serve_bodies(&self) {
        for asset in &self.manifest.assets {
            for file in &asset.files {
                let bytes = self
                    .bodies
                    .get(&file.path)
                    .expect("the harness has every file");
                self.transport
                    .insert(crate::download::asset_url(BASE, &file.sha256), bytes);
            }
        }
    }

    /// The bytes the harness serves for one manifest path.
    fn body(&self, path: &str) -> Option<Vec<u8>> {
        self.bodies.get(path).cloned()
    }

    fn verified(&self) -> VerifiedManifest {
        trusted(&self.manifest)
    }

    fn profile(&self) -> TargetProfile {
        TargetProfile::cpu(PlatformOs::Windows, PlatformArch::X86_64, CpuIsaLevel::Avx2)
    }

    fn provisioner(&self) -> Provisioner {
        self.provisioner_with(1)
    }

    fn provisioner_with(&self, concurrency: usize) -> Provisioner {
        self.provisioner_config(concurrency, false)
    }

    fn provisioner_allowing_review(&self) -> Provisioner {
        self.provisioner_config(1, true)
    }

    fn provisioner_config(&self, concurrency: usize, allow_review: bool) -> Provisioner {
        let mut config = ProvisionConfig::new(self.directory.path(), BASE, APP_VERSION, "stable");
        config.tuning.max_concurrency = concurrency;
        config.allow_review_required_license = allow_review;
        Provisioner::open(config, self.transport.clone(), self.clock.clone())
            .expect("the provisioner opens")
            .with_test_manifest(self.verified())
            .with_free_space_probe(self.free_space.clone())
            .with_sleeper(self.sleeper.clone())
            .with_jitter(Arc::new(FixedJitter::new(0)))
            .with_sink(self.sink.clone())
    }

    /// Add a synthetic WebGPU execution-provider pack to the manifest and the
    /// scripted transport (SPEC-0013-R39–R41).
    fn add_webgpu_pack(&mut self) -> AssetEntry {
        let (mut pack, contents) = content_asset(
            "ep/webgpu/0.6.0",
            AssetClass::ExecutionProvider,
            "ep/webgpu/0.6.0",
            &[(
                FileRole::RuntimeLib,
                "onnxruntime_providers_webgpu.dll",
                b"synthetic-webgpu-plugin".as_slice(),
            )],
        );
        pack.provider = "webgpu".to_owned();
        pack.version = "0.6.0".to_owned();
        pack.platform = seeky_core::PlatformReq {
            os: PlatformOs::Windows,
            arch: PlatformArch::X86_64,
            isa_min: None,
        };
        for (path, body) in contents {
            self.bodies.insert(path, body);
        }
        self.manifest.assets.push(pack.clone());
        self.serve_bodies();
        pack
    }

    fn asset(&self, id: &str) -> AssetEntry {
        self.manifest
            .assets
            .iter()
            .find(|asset| asset.id.as_str() == id)
            .expect("the harness has that asset")
            .clone()
    }

    /// Replace the embedder with a new version *and* the matching asset ID, the
    /// way the publisher emits it (`<kind>/<name>/<version>`).
    fn bump_embedder(&mut self, version: &str) -> AssetEntry {
        // Each version has its own bytes, so none is taken from another (R51).
        let bytes = payload(6_100, version.bytes().fold(9, u8::wrapping_add));
        let (asset, contents) = content_asset(
            &format!("embed/example-multilingual/{version}"),
            AssetClass::EmbeddingModel,
            &format!("models/embedding/example/{version}"),
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"example-v2\"}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", bytes.as_slice()),
            ],
        );
        let mut asset = asset;
        asset.version = version.to_owned();
        for (path, body) in contents {
            self.bodies.insert(path, body);
        }
        let position = self
            .manifest
            .assets
            .iter()
            .position(|candidate| candidate.class == AssetClass::EmbeddingModel)
            .expect("embedder position");
        self.manifest.assets[position] = asset.clone();
        for file in &asset.files {
            let body = self.body(&file.path).expect("the new file is served");
            self.transport
                .insert(crate::download::asset_url(BASE, &file.sha256), &body);
        }
        asset
    }

    /// Name another version of the embedder with the same ONNX bytes and another
    /// `model.json`, and return the old entry.
    fn renew_embedder(&mut self, version: &str) -> AssetEntry {
        let onnx = payload(6_000, 2);
        let (mut new, contents) = content_asset(
            &format!("embed/example-multilingual/{version}"),
            AssetClass::EmbeddingModel,
            &format!("models/embedding/example/{version}"),
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"example\",\"range\":1}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", onnx.as_slice()),
            ],
        );
        new.version = version.to_owned();
        self.bodies.extend(contents);
        let position = self
            .manifest
            .assets
            .iter()
            .position(|asset| asset.class == AssetClass::EmbeddingModel)
            .expect("embedder position");
        let old = std::mem::replace(&mut self.manifest.assets[position], new);
        self.serve_bodies();
        old
    }

    fn plan(&self, provisioner: &Provisioner) -> Result<ProvisionPlan, ProvisionError> {
        provisioner.plan(&self.verified(), &self.profile())
    }

    fn destination(&self, asset: &AssetEntry, role: FileRole) -> PathBuf {
        let file = asset
            .files
            .iter()
            .find(|file| file.role == role)
            .expect("role present");
        self.version_dir(asset)
            .join(crate::cache::relative_file_path(asset, file))
    }

    /// The cache layout this harness installs into.
    fn paths(&self) -> crate::AssetPaths {
        crate::AssetPaths::new(self.directory.path())
    }

    /// The version directory of one manifest asset.
    fn version_dir(&self, asset: &AssetEntry) -> PathBuf {
        self.version_dir_of(asset.class, &asset.id, &asset.version)
    }

    /// The version directory of one asset ID and version.
    fn version_dir_of(&self, class: AssetClass, id: &AssetId, version: &str) -> PathBuf {
        self.paths().asset_dir(class, id, version)
    }

    /// Name another OCR pack in the manifest, as an update of the app does, and
    /// return the old entry for the list of replaced packs.
    fn replace_ocr_pack(&mut self) -> AssetEntry {
        let bytes = payload(3_100, 8);
        let (mut new, contents) = content_asset(
            "ocr/example-ocr-2/2027.01",
            AssetClass::OcrPack,
            "models/ocr/example-2/2027.01",
            &[
                (
                    FileRole::ModelJson,
                    "model.json",
                    b"{\"name\":\"ocr-2\"}".as_slice(),
                ),
                (FileRole::Onnx, "text_int8.onnx", bytes.as_slice()),
            ],
        );
        new.version = "2027.01".to_owned();
        self.bodies.extend(contents);
        let position = self
            .manifest
            .assets
            .iter()
            .position(|asset| asset.class == AssetClass::OcrPack)
            .expect("an OCR pack");
        let old = std::mem::replace(&mut self.manifest.assets[position], new);
        self.serve_bodies();
        old
    }

    /// A provisioner of a build that lists `old` as replaced.
    fn provisioner_replacing(&self, old: &AssetEntry) -> Provisioner {
        let provisioner = self.provisioner().with_replaced_packs(vec![old.clone()]);
        provisioner
            .load_manifest()
            .expect("the new manifest is trusted");
        provisioner
    }

    /// Leave `provisioned.json` half written, as a crash does.
    fn tear_metadata(&self) {
        fs::write(
            self.directory.path().join("assets/provisioned.json"),
            b"{\"format\": 1, \"assets\": [",
        )
        .expect("tear the metadata");
    }

    fn requests(&self) -> Vec<crate::fake::RecordedRequest> {
        self.transport.requests()
    }
}

// SPEC-0013-R39–R41
#[test]
fn default_plan_excludes_execution_provider_packs() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let plan = harness.plan(&provisioner).expect("default plan");
    assert!(
        plan.to_download
            .iter()
            .chain(plan.already_valid.iter())
            .all(|asset| asset.id != pack.id),
        "the default first-run plan never installs an opt-in EP pack"
    );
}

// SPEC-0013-R39-R41, ADR-0073 decision 1: the WebGPU pack is a
// hardware-conditional companion of the first-run set, and only a profile that
// reports a supported GPU plans it.
#[test]
fn first_run_plan_includes_webgpu_only_when_supported_gpu_present() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();

    // A CPU-only host plans exactly the CPU set: no execution-provider asset,
    // and the reranker stays opt-in on both hosts.
    let cpu_plan = harness.plan(&provisioner).expect("the CPU first-run plan");
    assert!(
        cpu_plan
            .to_download
            .iter()
            .chain(cpu_plan.already_valid.iter())
            .all(|asset| asset.id != pack.id),
        "a CPU-only profile never plans the WebGPU pack"
    );
    assert!(
        cpu_plan
            .to_download
            .iter()
            .all(|asset| asset.class != AssetClass::RerankerModel),
        "the reranker pack stays opt-in"
    );

    // The same manifest on a host that reports a supported GPU carries the
    // pack as a companion asset, and the plan's own byte accounting covers it.
    let gpu_profile = TargetProfile {
        hardware_vendors: vec![WEBGPU_HARDWARE_VENDOR.to_owned()],
        ..harness.profile()
    };
    let gpu_plan = provisioner
        .plan(&harness.verified(), &gpu_profile)
        .expect("the GPU first-run plan");
    assert!(
        gpu_plan.to_download.iter().any(|asset| asset.id == pack.id),
        "the GPU profile plans the WebGPU pack"
    );
    assert!(
        gpu_plan
            .to_download
            .iter()
            .any(|asset| asset.class == AssetClass::Runtime),
        "the CPU runtime is still planned alongside the pack"
    );
    assert!(
        gpu_plan
            .to_download
            .iter()
            .all(|asset| asset.class != AssetClass::RerankerModel),
        "the GPU companion does not pull in the reranker pack"
    );
    let expected: u64 = gpu_plan
        .to_download
        .iter()
        .map(|asset| asset.total_bytes().expect("no overflow"))
        .sum();
    assert_eq!(gpu_plan.required_bytes, expected);
    assert!(gpu_plan.required_bytes > cpu_plan.required_bytes);

    // The companion is the WebGPU provider only: another accelerator's pack
    // stays opt-in even on a host that reports a supported GPU.
    let mut other = pack.clone();
    other.id = AssetId("ep/example-npu/1.0-windows-x64".to_owned());
    other.provider = "example-npu".to_owned();
    harness.manifest.assets.push(other.clone());
    let gpu_plan = provisioner
        .plan(&harness.verified(), &gpu_profile)
        .expect("the GPU first-run plan");
    assert!(
        gpu_plan
            .to_download
            .iter()
            .all(|asset| asset.id != other.id),
        "a non-WebGPU execution-provider pack is never planned by default"
    );
}

// SPEC-0013 §5.1, R6, R8-R11, R43: the plan and the install that the first-run
// commands drive (`Engine::plan_first_run`, `Engine::apply_first_run`).
#[test]
fn first_run_plan_with_nothing_installed_lists_the_default_set() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let plan = harness.plan(&provisioner).expect("the first-run plan");

    // Runtime, embedder, and the CPU OCR pack (ADR-0049); reranker and
    // execution-provider packs are opt-in (D-0137, D-0177, ADR-0053).
    assert!(plan.already_valid.is_empty(), "nothing is installed yet");
    let classes: Vec<AssetClass> = plan.to_download.iter().map(|asset| asset.class).collect();
    for class in [
        AssetClass::Runtime,
        AssetClass::EmbeddingModel,
        AssetClass::OcrPack,
    ] {
        assert!(classes.contains(&class), "{class:?} is in the default set");
    }
    assert!(
        plan.to_download.iter().all(|asset| !matches!(
            asset.class,
            AssetClass::ExecutionProvider | AssetClass::RerankerModel
        )),
        "opt-in execution-provider and reranker packs are never in the default set"
    );
    let expected: u64 = plan
        .to_download
        .iter()
        .map(|asset| asset.total_bytes().expect("no overflow"))
        .sum();
    assert_eq!(plan.required_bytes, expected);
    // The asset sizes and licences a plan shows are the manifest's own.
    let runtime = plan
        .to_download
        .iter()
        .find(|asset| asset.class == AssetClass::Runtime)
        .expect("the runtime is planned");
    assert_eq!(runtime.license.spdx, "Apache-2.0");
    assert!(runtime.total_bytes().expect("no overflow") > 0);
}

// SPEC-0013 §5.1 step 4: a partial install is planned as the missing rest.
#[test]
fn first_run_plan_after_a_partial_install_lists_only_the_rest() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let full = harness.plan(&provisioner).expect("the first-run plan");
    let runtime = harness.asset("runtime/onnxruntime/1.22.0");
    let runtime_only = ProvisionPlan {
        to_download: vec![runtime.clone()],
        already_valid: Vec::new(),
        skipped: Vec::new(),
        required_bytes: runtime.total_bytes().expect("no overflow"),
        ..full
    };
    provisioner
        .apply(&runtime_only, harness.sink.as_ref())
        .expect("the runtime installs on its own");

    let plan = harness.plan(&provisioner).expect("the second plan");
    assert_eq!(plan.already_valid.len(), 1);
    assert_eq!(plan.already_valid[0].id, runtime.id);
    assert!(
        plan.to_download.iter().all(|asset| asset.id != runtime.id),
        "an installed asset is not downloaded again"
    );
    assert_eq!(plan.to_download.len(), 2, "embedder and OCR pack");
}

// SPEC-0013-R8: the apply a first-run command requests fetches only what the
// recomputed plan says is missing.
#[test]
fn first_run_apply_fetches_only_what_is_missing() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let full = harness.plan(&provisioner).expect("the first-run plan");
    let runtime = harness.asset("runtime/onnxruntime/1.22.0");
    let runtime_only = ProvisionPlan {
        to_download: vec![runtime.clone()],
        already_valid: Vec::new(),
        skipped: Vec::new(),
        required_bytes: runtime.total_bytes().expect("no overflow"),
        ..full
    };
    provisioner
        .apply(&runtime_only, harness.sink.as_ref())
        .expect("the runtime installs on its own");

    let plan = harness.plan(&provisioner).expect("the second plan");
    let outcome = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("the rest installs");
    assert_eq!(
        outcome.bytes_downloaded, plan.required_bytes,
        "nothing already installed is fetched again"
    );
    assert!(
        outcome
            .installed
            .iter()
            .all(|id| id.as_str() != runtime.id.as_str()),
        "the runtime is left exactly as it was"
    );
    assert_eq!(outcome.installed.len(), 2);
    // The set is complete: a third plan downloads nothing.
    let after = harness.plan(&provisioner).expect("the third plan");
    assert!(after.to_download.is_empty());
    assert_eq!(after.required_bytes, 0);
}

#[test]
fn multifile_download_reports_one_monotonic_asset_total() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let full = harness.plan(&provisioner).expect("plan");
    let asset = harness.asset("embed/example-multilingual/2026.12");
    let total = asset.total_bytes().expect("asset size");
    let plan = ProvisionPlan {
        to_download: vec![asset.clone()],
        already_valid: Vec::new(),
        required_bytes: total,
        ..full
    };
    let onnx = asset
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    let partial = provisioner.paths.tmp_file(&asset, onnx.role);
    fs::create_dir_all(partial.parent().expect("partial parent")).expect("partial directory");
    fs::write(&partial, &harness.body(&onnx.path).expect("body")[..3000]).expect("partial file");
    // The first request is for the model manifest, then the source ignores the
    // ONNX Range and truncates the body. The next request finishes the retry.
    harness.transport.truncate_next(usize::MAX);
    harness.transport.truncate_next(1500);
    harness.transport.ignore_range_once();
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("install");
    let progress: Vec<_> = harness
        .sink
        .named("asset_download_progress")
        .into_iter()
        .filter_map(|event| match event {
            ProvisionEvent::AssetDownloadProgress {
                id,
                received,
                total,
            } if id == asset.id => Some((received, total)),
            _ => None,
        })
        .collect();
    assert_eq!(progress.last(), Some(&(total, total)));
    assert!(
        progress
            .iter()
            .any(|&(received, _)| received == total - onnx.bytes + 3000)
    );
    assert!(progress.iter().all(|&(_, declared)| declared == total));
    assert!(progress.windows(2).all(|pair| pair[0].0 <= pair[1].0));
}

// SPEC-0013-R9, R10, ADR-0018: a first run that cannot verify installs nothing,
// and the app keeps its lexical capabilities.
#[test]
fn failed_first_run_verification_leaves_the_previous_state_usable() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    // Every body now fails its pinned digest.
    for asset in &harness.manifest.assets {
        for file in &asset.files {
            harness.transport.insert(
                crate::download::asset_url(BASE, &file.sha256),
                &vec![0x5a_u8; file.bytes as usize],
            );
        }
    }
    let plan = harness.plan(&provisioner).expect("the first-run plan");
    let error = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect_err("an unverifiable download fails the run");
    assert!(matches!(error, ProvisionError::ChecksumMismatch { .. }));
    assert!(
        provisioner.installed_set().is_empty(),
        "nothing is activated"
    );
    assert_eq!(
        provisioner.capabilities().state(CapabilityKind::Lexical),
        &CapabilityState::Ready,
        "lexical search never waits for an install (ADR-0018)"
    );
    // The failure names the asset and the role, never a path.
    let message = error.to_string();
    assert!(!message.contains(BASE), "{message}");
}

// SPEC-0013-R42: pack bytes stay outside the D2 default-set total and are
// reported on the pack's own plan.
#[test]
fn webgpu_pack_sizes_reported_separately_outside_d2() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let default_plan = harness.plan(&provisioner).expect("default plan");
    assert!(
        default_plan
            .to_download
            .iter()
            .chain(default_plan.already_valid.iter())
            .all(|asset| asset.id != pack.id)
    );
    let pack_plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("the WebGPU pack is available");
    assert_eq!(
        pack_plan.required_bytes,
        pack.total_bytes().expect("no overflow")
    );
    assert_ne!(pack_plan.required_bytes, 0);
}

// SPEC-0013-R40: no matching pack is a typed planning error, not an install.
#[test]
fn webgpu_pack_refuses_unsupported_host() {
    let mut harness = Harness::new();
    harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let arm = TargetProfile::cpu(PlatformOs::Linux, PlatformArch::Aarch64, CpuIsaLevel::Neon);
    assert!(matches!(
        provisioner
            .plan_pack(&harness.verified(), &arm, "webgpu")
            .expect_err("Linux arm64 is unoffered in 1.0"),
        ProvisionError::UnsupportedPlatform { .. }
    ));
}

// SPEC-0013-R41: the pack installs every file before publishing it, and the
// CPU set stays active throughout.
#[test]
fn webgpu_pack_install_is_atomic() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let default_plan = harness.plan(&provisioner).expect("default plan");
    provisioner
        .apply(&default_plan, &())
        .expect("install the default set");

    let pack_plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("the WebGPU pack is available");
    assert_eq!(pack_plan.to_download.len(), 1);
    assert_eq!(pack_plan.to_download[0].id, pack.id);
    assert_eq!(
        pack_plan.to_download[0].class,
        AssetClass::ExecutionProvider
    );
    // SPEC-0013-R42: the pack's bytes are reported on its own plan, outside
    // the D2 default-set total.
    assert_eq!(
        pack_plan.required_bytes,
        pack.total_bytes().expect("no overflow")
    );
    assert!(
        default_plan
            .to_download
            .iter()
            .chain(default_plan.already_valid.iter())
            .all(|asset| asset.id != pack.id)
    );
    provisioner
        .apply(&pack_plan, &())
        .expect("install the pack");
    assert!(harness.destination(&pack, FileRole::RuntimeLib).is_file());
    assert!(provisioner.installed_set().asset(&pack.id).is_some());
    for id in [
        "runtime/onnxruntime/1.22.0",
        "embed/example-multilingual/2026.12",
    ] {
        assert!(
            provisioner
                .installed_set()
                .asset(&AssetId(id.to_owned()))
                .is_some(),
            "{id} stays installed during a pack install"
        );
    }
}

#[cfg(windows)]
#[test]
fn webgpu_upgrade_activates_while_windows_holds_the_old_plugin() {
    use std::os::windows::fs::OpenOptionsExt;

    let mut harness = Harness::new();
    let old_pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("plan the old pack");
    provisioner.apply(&plan, &()).expect("install the old pack");
    let old_plugin_path = harness.destination(&old_pack, FileRole::RuntimeLib);
    let old_plugin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ, with deletion denied as for a loaded DLL.
        .open(&old_plugin_path)
        .expect("hold the old plugin open");

    let mut new_pack = old_pack.clone();
    new_pack.id = AssetId("ep/webgpu/0.6.0-seeky.1".into());
    new_pack.version = "0.6.0-seeky.1".into();
    harness
        .manifest
        .assets
        .retain(|asset| asset.id != old_pack.id);
    harness.manifest.assets.push(new_pack.clone());
    let provisioner = harness.provisioner();
    let plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("plan the new pack");
    provisioner
        .apply(&plan, &())
        .expect("activate the new pack");

    assert!(old_plugin_path.is_file());
    assert!(provisioner.installed_set().asset(&old_pack.id).is_none());
    assert_eq!(
        provisioner.file_path(&new_pack.id, FileRole::RuntimeLib),
        Some(harness.destination(&new_pack, FileRole::RuntimeLib)),
    );
    drop(old_plugin);
}

// SPEC-0013-R41: a crash before the pack's rename leaves the previous set
// untouched.
#[test]
fn partial_webgpu_pack_install_leaves_previous_set_untouched() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let default_plan = harness.plan(&provisioner).expect("default plan");
    provisioner
        .apply(&default_plan, &())
        .expect("install the default set");
    let before = provisioner.installed_set();

    let pack_plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("the WebGPU pack is available");
    provisioner.arm(CrashPoint::BeforeRename);
    let crashed = std::panic::catch_unwind(AssertUnwindSafe(|| {
        provisioner.apply(&pack_plan, harness.sink.as_ref())
    }));
    assert!(crashed.is_err(), "the armed crash point stops the run");

    let reopened = harness.provisioner();
    assert_eq!(reopened.installed_set().assets, before.assets);
    assert!(reopened.installed_set().asset(&pack.id).is_none());
    assert!(!harness.destination(&pack, FileRole::RuntimeLib).exists());
}

// SPEC-0013-R41: removing the pack keeps the CPU runtime and every model, so
// the next start returns to CPU without a reindex.
#[test]
fn webgpu_pack_removal_preserves_cpu_runtime_and_models() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    let default_plan = harness.plan(&provisioner).expect("default plan");
    provisioner
        .apply(&default_plan, &())
        .expect("install the default set");
    let pack_plan = provisioner
        .plan_pack(&harness.verified(), &harness.profile(), "webgpu")
        .expect("the WebGPU pack is available");
    provisioner
        .apply(&pack_plan, &())
        .expect("install the pack");

    provisioner.remove_pack(&pack.id).expect("remove the pack");
    assert!(!harness.destination(&pack, FileRole::RuntimeLib).is_file());
    assert!(provisioner.installed_set().asset(&pack.id).is_none());
    for id in [
        "runtime/onnxruntime/1.22.0",
        "embed/example-multilingual/2026.12",
    ] {
        assert!(
            provisioner
                .installed_set()
                .asset(&AssetId(id.to_owned()))
                .is_some(),
            "{id} must survive pack removal"
        );
    }
}

// WP-4.8 / D-0177: the reranker pack is opt-in, installed via `plan_reranker_pack`
// and removable without touching the default set.
#[test]
fn reranker_pack_is_opt_in_and_installs_and_removes_atomically() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let default_plan = harness.plan(&provisioner).expect("default plan");
    assert!(
        default_plan
            .to_download
            .iter()
            .all(|asset| asset.class != AssetClass::RerankerModel),
        "first-run plan never includes the reranker"
    );
    provisioner
        .apply(&default_plan, &())
        .expect("install the default set");

    let reranker_plan = provisioner
        .plan_reranker_pack(&harness.verified(), &harness.profile())
        .expect("reranker pack is available");
    assert_eq!(reranker_plan.to_download.len(), 1);
    assert_eq!(
        reranker_plan.to_download[0].class,
        AssetClass::RerankerModel
    );
    let reranker_id = reranker_plan.to_download[0].id.clone();

    provisioner
        .apply(&reranker_plan, &())
        .expect("install the reranker pack");
    assert!(provisioner.installed_set().asset(&reranker_id).is_some());

    provisioner
        .remove_pack(&reranker_id)
        .expect("remove the reranker pack");
    assert!(provisioner.installed_set().asset(&reranker_id).is_none());
    assert!(
        provisioner
            .installed_set()
            .asset(&AssetId("embed/example-multilingual/2026.12".to_owned()))
            .is_some(),
        "removing the reranker keeps the embedder"
    );
}

// SPEC-0013-R41 §5.7: removal is serialized by the provisioner lock.
#[test]
fn webgpu_removal_during_install_returns_busy() {
    let mut harness = Harness::new();
    let pack = harness.add_webgpu_pack();
    let provisioner = harness.provisioner();
    fs::write(
        harness.directory.path().join("assets/.provisioning.lock"),
        format!("{}\n", harness.clock.now_unix_s()),
    )
    .expect("hold the lock");
    assert!(matches!(
        provisioner.remove_pack(&pack.id).expect_err("busy"),
        ProvisionError::Busy
    ));
}

/// Flip one byte of a file, keeping its length.
fn corrupt(path: &Path) {
    let mut bytes = fs::read(path).expect("read the file to corrupt");
    assert!(!bytes.is_empty(), "a corrupted file must have content");
    bytes[0] ^= 0xff;
    fs::write(path, bytes).expect("write the corrupted file");
}

fn install_everything(harness: &Harness, provisioner: &Provisioner) -> ProvisionOutcome {
    let manifest = provisioner
        .load_manifest()
        .expect("the harness manifest is trusted");
    let plan = provisioner
        .plan(&manifest, &harness.profile())
        .expect("plan");
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply installs the set")
}

// SPEC-0013-R9/R10/R11: verified files land in the versioned cache and the
// metadata names them.
#[test]
fn apply_installs_verified_assets() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let outcome = install_everything(&harness, &provisioner);

    assert_eq!(outcome.installed.len(), 3);
    assert!(outcome.bytes_downloaded > 0);
    assert_eq!(
        outcome
            .verified_sha256
            .iter()
            .map(|(id, _)| id.as_str().to_owned())
            .collect::<Vec<_>>(),
        vec![
            "embed/example-multilingual/2026.12",
            "ocr/example-ocr/2026.12",
            "runtime/onnxruntime/1.22.0",
        ]
    );

    let set = provisioner.installed_set();
    assert_eq!(set.assets.len(), 3);
    assert_eq!(set.channel, "stable");
    assert_eq!(set.manifest_id, "stable-2026.12.01");
    assert_eq!(set.manifest_sha256, harness.verified().sha256());

    let runtime = harness.asset("runtime/onnxruntime/1.22.0");
    let library = harness.destination(&runtime, FileRole::RuntimeLib);
    assert!(library.is_file());
    assert_eq!(
        fs::metadata(&library).expect("metadata").len(),
        runtime.files[0].bytes
    );
    // The installed path is derived from the IDs, not from the manifest path,
    // and the version appears once as the last directory.
    let version_dir = harness.version_dir(&runtime);
    assert_eq!(library.parent(), Some(version_dir.as_path()));
    assert_eq!(
        version_dir.file_name().and_then(|name| name.to_str()),
        Some("1.22.0")
    );
    assert!(
        !version_dir
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == "1.22.0"),
        "the version must not repeat: {}",
        version_dir.display()
    );
    assert_eq!(
        provisioner
            .file_path(&runtime.id, FileRole::RuntimeLib)
            .as_deref(),
        Some(library.as_path())
    );
    // Semantic is Provisioning until parity runs; lexical is ready throughout.
    let capabilities = provisioner.capabilities();
    assert_eq!(
        capabilities.state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning
    );
    assert!(capabilities.is_ready(CapabilityKind::Lexical));
    assert!(capabilities.is_ready(CapabilityKind::Filename));
    assert!(capabilities.is_ready(CapabilityKind::Ocr));
    // The installed system is idempotent: a second plan has nothing to do.
    assert!(harness.plan(&provisioner).expect("plan").is_empty());
}

// Regression: the shipped model pack also carries `licenses/` outside its
// model directory. A fresh install roots the model files at the version
// directory instead of repeating `models/<kind>/<name>/<revision>/`.
#[test]
fn model_pack_with_licences_installs_at_the_version_root() {
    let mut harness = Harness::new();
    let license_path = "licenses/example/LICENSE.txt";
    let license_body = b"MIT".to_vec();
    let embedder_index = harness
        .manifest
        .assets
        .iter()
        .position(|asset| asset.class == AssetClass::EmbeddingModel)
        .expect("embedder");
    harness.manifest.assets[embedder_index]
        .files
        .push(AssetFile {
            role: FileRole::License,
            path: license_path.to_owned(),
            bytes: license_body.len() as u64,
            sha256: crate::fixture::digest_bytes(&license_body),
        });
    harness.bodies.insert(license_path.to_owned(), license_body);
    harness.serve_bodies();

    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let directory = harness.version_dir(&embedder);
    assert!(directory.join("model.json").is_file());
    assert_eq!(
        provisioner.file_path(&embedder.id, FileRole::ModelJson),
        Some(directory.join("model.json"))
    );
    assert!(directory.join(license_path).is_file());
    assert!(
        !directory.join("models").exists(),
        "the model directory is the version directory"
    );
}

// SPEC-0013-R14: insufficient space fails before any request.
#[test]
fn insufficient_space_fails_before_download() {
    let harness = Harness::new();
    harness.free_space.set(1_000);
    let provisioner = harness.provisioner();
    let error = harness.plan(&provisioner).expect_err("no room");
    match error {
        ProvisionError::InsufficientSpace {
            required_bytes,
            available_bytes,
        } => {
            assert_eq!(available_bytes, 1_000);
            assert!(required_bytes > available_bytes);
            // The margin is part of the requirement.
            assert!(required_bytes > ProvisionTuning::default().free_space_margin_bytes);
        }
        other => panic!("unexpected error {other:?}"),
    }
    assert!(harness.requests().is_empty(), "nothing was downloaded");
}

// SPEC-0013-R14: the check subtracts assets that are already valid.
#[test]
fn space_check_subtracts_already_valid_assets() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let full = harness.plan(&provisioner).expect("plan");
    assert_eq!(full.required_bytes, 0);

    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let onnx = harness.destination(&embedder, FileRole::Onnx);
    let onnx_bytes = fs::metadata(&onnx).expect("metadata").len();
    fs::remove_file(&onnx).expect("remove one installed file");

    harness
        .free_space
        .set(ProvisionTuning::default().free_space_margin_bytes + onnx_bytes);
    let plan = harness.plan(&provisioner).expect("exactly enough room");
    assert_eq!(plan.required_bytes, onnx_bytes);
    assert_eq!(plan.to_download.len(), 1);
    assert_eq!(plan.to_download[0].id, embedder.id);
    assert_eq!(plan.already_valid.len(), 2);

    // One byte less than the margin plus the missing file fails.
    harness
        .free_space
        .set(ProvisionTuning::default().free_space_margin_bytes + onnx_bytes - 1);
    assert!(matches!(
        harness.plan(&provisioner).expect_err("short by one byte"),
        ProvisionError::InsufficientSpace { .. }
    ));
}

// SPEC-0013-R10: a crash before the rename installs nothing.
#[test]
fn crash_before_rename_leaves_no_install() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let plan = harness.plan(&provisioner).expect("plan");
    provisioner.arm(CrashPoint::BeforeRename);

    let crashed = std::panic::catch_unwind(AssertUnwindSafe(|| {
        provisioner.apply(&plan, harness.sink.as_ref())
    }));
    assert!(crashed.is_err(), "the armed crash point stops the run");

    // The active set never named the asset, so it is not installed.
    let reopened = harness.provisioner();
    assert!(reopened.installed_set().assets.is_empty());
    let runtime = harness.asset("runtime/onnxruntime/1.22.0");
    assert!(!harness.destination(&runtime, FileRole::RuntimeLib).exists());
    assert!(reopened.asset_path(&runtime.id).is_none());
    // The lock did not survive the unwind.
    assert!(
        !harness
            .directory
            .path()
            .join("assets/.provisioning.lock")
            .exists()
    );
}

// SPEC-0013-R10: a crash after the rename but before the metadata write is
// recovered by the next run, which reuses the verified bytes.
#[test]
fn crash_after_rename_before_metadata_write_is_recovered() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let plan = harness.plan(&provisioner).expect("plan");
    provisioner.arm(CrashPoint::AfterRename);
    assert!(
        std::panic::catch_unwind(AssertUnwindSafe(|| {
            provisioner.apply(&plan, harness.sink.as_ref())
        }))
        .is_err()
    );

    let reopened = harness.provisioner();
    assert!(reopened.installed_set().assets.is_empty());
    let recovered = install_everything(&harness, &reopened);
    // The asset whose file had already been renamed is now valid without a new
    // download, and every asset is in the active set.
    assert!(recovered.installed.len() <= 2);
    assert_eq!(reopened.installed_set().assets.len(), 3);
    // Every default-set file verifies after recovery.
    for asset in &harness.manifest.assets {
        if asset.class == AssetClass::RerankerModel {
            continue;
        }
        for file in &asset.files {
            let path = harness.destination(asset, file.role);
            assert!(path.is_file(), "{} is installed", file.path);
        }
    }
}

// SPEC-0013-R10/R29: a failed update keeps the previous set fully usable.
#[test]
fn previous_set_survives_failed_update() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let before = provisioner.installed_set();
    let old_embedder = harness.asset("embed/example-multilingual/2026.12");

    // A new embedder version whose bytes the transport cannot deliver
    // correctly: the download never verifies.
    let new_embedder = harness.bump_embedder("2027.01");
    let onnx = new_embedder
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    harness.transport.insert(
        crate::download::asset_url(BASE, &onnx.sha256),
        &vec![0x5a_u8; onnx.bytes as usize],
    );

    let plan = harness.plan(&provisioner).expect("plan");
    assert_eq!(plan.to_download.len(), 1);
    let error = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect_err("the bad download fails the run");
    assert!(matches!(error, ProvisionError::ChecksumMismatch { .. }));

    let after = provisioner.installed_set();
    assert_eq!(after.assets, before.assets, "the active set is unchanged");
    assert_eq!(after.manifest_id, before.manifest_id);
    // The old set still hashes correctly.
    for asset in &harness.manifest.assets {
        if matches!(
            asset.class,
            AssetClass::EmbeddingModel | AssetClass::RerankerModel
        ) {
            continue;
        }
        for file in &asset.files {
            assert!(harness.destination(asset, file.role).is_file());
        }
    }
    assert!(harness.destination(&old_embedder, FileRole::Onnx).is_file());
}

// SPEC-0013-R11: the previous set is reusable, and a failed update leaves no
// dangling rollback target.
#[test]
fn previous_set_is_reusable_after_failed_update() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let set = provisioner.installed_set();
    let installable_manifest = harness.verified();
    assert!(
        set.previous.is_none(),
        "a first install has no previous set"
    );

    let new_embedder = harness.bump_embedder("2027.01");
    let onnx = new_embedder
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    harness.transport.insert(
        crate::download::asset_url(BASE, &onnx.sha256),
        &vec![0x33_u8; onnx.bytes as usize],
    );
    let plan = harness.plan(&provisioner).expect("plan");
    assert!(provisioner.apply(&plan, harness.sink.as_ref()).is_err());

    let reusable = provisioner.installed_set();
    assert_eq!(reusable.assets, set.assets);
    // Nothing that `previous` would name is missing (SPEC-0013-R11).
    if let Some(previous) = &reusable.previous {
        for asset in &previous.assets {
            let directory = harness.version_dir_of(asset.class, &asset.id, &asset.version);
            assert!(directory.is_dir());
        }
    }
    // Planning the manifest that was installed reports nothing to do.
    assert!(
        provisioner
            .plan(&installable_manifest, &harness.profile())
            .expect("plan")
            .is_empty()
    );
}

// SPEC-0013-R11: the write that clears `previous` is the write that permits
// the removal, and nothing is removed before activation.
#[test]
fn previous_is_cleared_in_the_write_that_permits_removal() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let old = harness.asset("embed/example-multilingual/2026.12");
    let old_dir = harness.version_dir(&old);

    let first = harness.bump_embedder("2027.01");
    let plan = harness.plan(&provisioner).expect("plan");
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("activate");

    // After both writes: `previous` is null and the superseded version is gone.
    let metadata = crate::cache::read_metadata(provisioner.paths()).expect("metadata parses");
    assert!(metadata.previous.is_none());
    assert!(!old_dir.exists());
    // A failed update never writes the clearing write, so the active version and
    // its files stay.
    let new = harness.bump_embedder("2028.01");
    let onnx = new
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    harness.transport.insert(
        crate::download::asset_url(BASE, &onnx.sha256),
        &vec![0x11_u8; onnx.bytes as usize],
    );
    let plan = harness.plan(&provisioner).expect("plan");
    assert!(provisioner.apply(&plan, harness.sink.as_ref()).is_err());
    let metadata = crate::cache::read_metadata(provisioner.paths()).expect("metadata parses");
    assert!(metadata.previous.is_none());
    assert!(
        harness.version_dir(&first).exists(),
        "the failed update removed nothing from the active set"
    );
}

// SPEC-0013-R11: a rollback target is a complete installed set or null.
#[test]
fn rollback_target_is_never_a_missing_set() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let new = harness.bump_embedder("2027.01");
    let onnx = new
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    harness.transport.insert(
        crate::download::asset_url(BASE, &onnx.sha256),
        &vec![0x77_u8; onnx.bytes as usize],
    );
    let plan = harness.plan(&provisioner).expect("plan");
    assert!(provisioner.apply(&plan, harness.sink.as_ref()).is_err());

    let metadata = crate::cache::read_metadata(provisioner.paths()).expect("metadata parses");
    if let Some(previous) = &metadata.previous {
        for asset in &previous.assets {
            let directory = harness.version_dir_of(asset.class, &asset.id, &asset.version);
            assert!(directory.is_dir(), "a rollback target must still exist");
        }
    }
    // The active set itself verifies, so the user still has a working install.
    for asset in &metadata.assets {
        for file in &asset.files {
            let path = provisioner.paths().installed_file(asset, file);
            assert!(
                crate::cache::file_matches(&path, file.bytes, &file.sha256),
                "{} must verify",
                file.rel_path
            );
        }
    }
}

// SPEC-0013-R11: a superseded version is removed only after the new set is
// verified and activated, and `previous` is cleared by the write that permits
// the removal.
#[test]
fn superseded_version_removed_only_after_verification() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let old = harness.asset("embed/example-multilingual/2026.12");
    let old_dir = harness.version_dir(&old);
    assert!(old_dir.is_dir());

    let new_embedder = harness.bump_embedder("2027.01");
    let plan = harness.plan(&provisioner).expect("plan");
    let outcome = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("the new set activates");
    assert_eq!(outcome.installed, vec![new_embedder.id.clone()]);

    let set = provisioner.installed_set();
    assert!(
        set.previous.is_none(),
        "previous is cleared with the removal"
    );
    assert!(
        set.assets.iter().any(|asset| asset.version == "2027.01"),
        "the new version is active"
    );
    assert!(!old_dir.exists(), "the superseded version is removed");
    assert!(harness.destination(&new_embedder, FileRole::Onnx).is_file());
}

/// A retention policy that keeps one version alive.
#[derive(Debug)]
struct LiveRetention {
    asset: AssetId,
    version: String,
}

impl AssetRetention for LiveRetention {
    fn is_live(&self, asset: &AssetId, version: &str) -> bool {
        *asset == self.asset && version == self.version
    }
}

// SPEC-0013-R11: a live index generation keeps its version on disk.
#[test]
fn superseded_version_survives_while_a_generation_references_it() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let live = harness.bump_embedder("2027.01");

    let held = harness
        .provisioner()
        .with_retention(Arc::new(LiveRetention {
            asset: live.id.clone(),
            version: "2027.01".to_owned(),
        }));
    let plan = harness.plan(&held).expect("plan");
    held.apply(&plan, harness.sink.as_ref()).expect("apply");
    let kept = harness.version_dir(&live);
    assert!(kept.is_dir(), "a live generation keeps its version");

    // Now a newer version supersedes it, and no retention policy names it, so
    // the next run removes it.
    harness.bump_embedder("2028.01");
    let plain = harness.provisioner();
    let plan = harness.plan(&plain).expect("plan");
    plain.apply(&plan, harness.sink.as_ref()).expect("apply");
    assert!(!kept.exists(), "an unreferenced version is removed");
}

// SPEC-0013-R12: repair re-downloads only the corrupt file.
#[test]
fn repair_redownloads_corrupt_asset() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let onnx = harness.destination(&embedder, FileRole::Onnx);
    corrupt(&onnx);
    harness.transport.reset_requests();
    harness.sink.clear();

    let outcome = provisioner
        .repair(harness.sink.as_ref())
        .expect("repair succeeds");
    assert_eq!(outcome.bytes_downloaded, embedder.files[1].bytes);
    assert_eq!(
        harness.sink.named("download_planned"),
        vec![ProvisionEvent::DownloadPlanned {
            bytes: outcome.bytes_downloaded,
        }]
    );
    assert!(outcome.offer.is_none());
    let repaired = outcome
        .assets
        .iter()
        .find(|(id, _)| id == &embedder.id)
        .map(|(_, repair)| repair.clone())
        .expect("the embedder is reported");
    assert!(matches!(repaired, AssetRepair::Repaired { files: 1, .. }));
    let requests = harness.requests();
    assert_eq!(requests.len(), 1, "only the corrupt file is fetched");
    assert!(
        requests[0]
            .url
            .ends_with(&seeky_core::sha256_hex(&embedder.files[1].sha256))
    );
    // The repaired file verifies again.
    let repaired_file = embedder
        .files
        .iter()
        .find(|file| file.role == FileRole::Onnx)
        .expect("onnx");
    assert!(crate::cache::file_matches(
        &onnx,
        repaired_file.bytes,
        &repaired_file.sha256
    ));
}

// SPEC-0013-R12: repair leaves valid assets alone.
#[test]
fn repair_skips_valid_assets() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    harness.transport.reset_requests();

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");
    assert_eq!(outcome.bytes_downloaded, 0);
    assert!(
        outcome
            .assets
            .iter()
            .all(|(_, repair)| matches!(repair, AssetRepair::Valid))
    );
    assert!(harness.requests().is_empty());
}

// SPEC-0013-R12: repair never touches another version directory.
#[test]
fn repair_never_touches_other_versions() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let embedder = harness.asset("embed/example-multilingual/2026.12");

    // A version directory the active set does not name, as a live generation
    // might leave behind.
    let other = harness.version_dir_of(AssetClass::EmbeddingModel, &embedder.id, "9.9.9");
    fs::create_dir_all(&other).expect("create other version");
    fs::write(other.join("keep.bin"), b"untouched").expect("write marker");

    corrupt(&harness.destination(&embedder, FileRole::Onnx));
    provisioner.repair(harness.sink.as_ref()).expect("repair");

    assert_eq!(
        fs::read(other.join("keep.bin")).expect("marker is readable"),
        b"untouched"
    );
}

// SPEC-0013-R12/R21: lexical search stays available during and after repair.
#[test]
fn search_stays_available_during_repair() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    corrupt(&harness.destination(&embedder, FileRole::Onnx));
    harness.sink.clear();

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");
    assert!(outcome.capabilities.is_ready(CapabilityKind::Lexical));
    assert!(outcome.capabilities.is_ready(CapabilityKind::Filename));
    // No capability transition touched lexical or filename search.
    for event in harness.sink.named("capability_changed") {
        if let ProvisionEvent::CapabilityChanged { kind, .. } = event {
            assert!(
                kind != CapabilityKind::Lexical && kind != CapabilityKind::Filename,
                "{kind:?} must not change during repair"
            );
        }
    }
}

// SPEC-0013-R13: a hash-named bundle installs its verified files.
#[test]
fn offline_bundle_import_installs_verified_assets() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let bundle_path = harness.directory.path().join("bundle.zip");
    let bytes = write_harness_bundle(&harness, &bundle_path);

    let outcome = provisioner
        .import_bundle(&bundle_path)
        .expect("the bundle imports");
    assert_eq!(outcome.bundle.as_str(), "stable-2026.12.01");
    assert_eq!(outcome.installed.len(), 4);
    assert_eq!(outcome.bytes_installed, bytes);
    assert!(outcome.ignored.is_empty());
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    assert!(harness.destination(&embedder, FileRole::Onnx).is_file());
    assert_eq!(provisioner.installed_set().assets.len(), 4);
    // An import needs no network at all.
    assert!(harness.requests().is_empty());
}

/// Write a bundle whose entries are named by SHA-256, optionally only the
/// files of `only`.
fn write_harness_bundle_entries(harness: &Harness, path: &Path, only: Option<AssetClass>) -> u64 {
    let mut total = 0_u64;
    let mut entries = Vec::new();
    for asset in &harness.manifest.assets {
        if only.is_some_and(|class| class != asset.class) {
            continue;
        }
        for file in &asset.files {
            let contents = harness
                .body(&file.path)
                .expect("the harness serves every file");
            total = total.saturating_add(contents.len() as u64);
            entries.push(crate::BundleEntry::new(
                seeky_core::sha256_hex(&file.sha256),
                contents,
            ));
        }
    }
    crate::write_bundle(path, &entries).expect("write the bundle");
    total
}

/// Write a bundle holding every asset file, named by SHA-256.
fn write_harness_bundle(harness: &Harness, path: &Path) -> u64 {
    write_harness_bundle_entries(harness, path, None)
}

// SPEC-0013-R13: an entry named by a pinned digest with other bytes is refused.
#[test]
fn tampered_bundle_is_rejected() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let path = harness.directory.path().join("tampered.zip");
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let mut entries = Vec::new();
    for asset in &harness.manifest.assets {
        for file in &asset.files {
            let mut body = harness.body(&file.path).expect("served");
            if asset.id == embedder.id && file.role == FileRole::Onnx {
                body[0] ^= 0xff;
            }
            entries.push(crate::BundleEntry::new(
                seeky_core::sha256_hex(&file.sha256),
                body,
            ));
        }
    }
    crate::write_bundle(&path, &entries).expect("write the bundle");
    let error = provisioner
        .import_bundle(&path)
        .expect_err("tampered content is refused");
    assert!(matches!(error, ProvisionError::ChecksumMismatch { .. }));
    assert!(provisioner.installed_set().assets.is_empty());
}

// SPEC-0013-R13: an entry the manifest does not pin is ignored, not installed.
#[test]
fn bundle_entry_not_in_the_manifest_is_ignored() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let path = harness.directory.path().join("extra.zip");
    write_harness_bundle(&harness, &path);
    let mut entries = crate::read_bundle(&path).expect("read the bundle");
    let unknown = "ee".repeat(32);
    entries.push(crate::BundleEntry::new(&unknown, b"not pinned".to_vec()));
    entries.push(crate::BundleEntry::new("README.txt", b"read me".to_vec()));
    crate::write_bundle(&path, &entries).expect("rewrite the bundle");

    let outcome = provisioner
        .import_bundle(&path)
        .expect("the pinned entries import");
    assert_eq!(outcome.installed.len(), 4);
    assert!(outcome.ignored.contains(&unknown));
    assert!(outcome.ignored.contains(&"README.txt".to_owned()));
}

// SPEC-0013-R13: removing a bundle keeps what the active set requires.
#[test]
fn bundle_removal_keeps_required_assets() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let full = harness.directory.path().join("full.zip");
    write_harness_bundle(&harness, &full);
    provisioner
        .import_bundle(&full)
        .expect("import the full set");

    // A second bundle carrying only the runtime becomes the active set.
    let runtime = harness.asset("runtime/onnxruntime/1.22.0");
    let small = harness.directory.path().join("runtime.zip");
    write_harness_bundle_entries(&harness, &small, Some(AssetClass::Runtime));
    provisioner
        .import_bundle(&small)
        .expect("import the runtime set");
    assert_eq!(provisioner.installed_set().assets.len(), 1);

    provisioner
        .remove_bundle(&BundleId("stable-2026.12.01".to_owned()))
        .expect("the bundle record is removable");

    // The runtime stays; the assets the active set no longer needs are gone.
    assert!(
        harness
            .destination(&runtime, FileRole::RuntimeLib)
            .is_file()
    );
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let embedder_dir = harness.version_dir(&embedder);
    assert!(
        !embedder_dir.exists(),
        "the unneeded bundle asset is removed"
    );
    // Removing an unknown bundle is a typed failure.
    assert!(matches!(
        provisioner
            .remove_bundle(&BundleId("stable-nope".to_owned()))
            .expect_err("unknown bundle"),
        ProvisionError::BundleRejected {
            reason: crate::BundleRejection::UnknownBundle { .. }
        }
    ));
}

// SPEC-0013-R15: requests carry only a manifest path and the bytes they need.
#[test]
fn requests_contain_only_static_fields() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    let declared: Vec<String> = harness
        .manifest
        .assets
        .iter()
        .flat_map(|asset| {
            asset
                .files
                .iter()
                .map(|file| seeky_core::sha256_hex(&file.sha256))
        })
        .collect();
    let data = harness.directory.path().to_string_lossy().to_string();
    assert!(!harness.requests().is_empty());
    for request in harness.requests() {
        assert!(request.url.starts_with(BASE), "{}", request.url);
        let suffix = request
            .url
            .trim_start_matches(BASE)
            .trim_start_matches('/')
            .to_owned();
        assert_eq!(suffix.len(), 64, "{} is not a digest", request.url);
        assert!(
            suffix
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "{} is not lowercase hex",
            request.url
        );
        assert!(
            declared.contains(&suffix),
            "{} is not a pinned file",
            request.url
        );
        assert!(request.if_none_match.is_none());
        if let Some((first, last)) = request.range {
            assert!(first <= last);
        }
        assert!(!request.url.contains(&data));
        assert!(!request.url.contains("Users"));
        assert!(!request.url.contains('@'));
    }
}

// SPEC-0013-R2: a full install fetches no manifest, key, or signature.
#[test]
fn no_runtime_manifest_key_or_signature_fetch() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    for request in harness.requests() {
        let url = request.url.to_ascii_lowercase();
        assert!(!url.contains("manifest"), "{url}");
        assert!(!url.contains(".sig"), "{url}");
        assert!(!url.contains("key"), "{url}");
        assert!(url.starts_with(BASE));
        assert_eq!(url.len(), BASE.len() + 1 + 64, "{url}");
    }
}

// SPEC-0013-R15/R16: a user path never reaches a request, a log, or an error.
#[test]
fn user_paths_never_reach_requests_or_logs() {
    let harness = Harness::new();
    let data = harness.directory.path().to_string_lossy().to_string();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    // A failure path too: a missing file produces a typed error.
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let onnx = harness.destination(&embedder, FileRole::Onnx);
    corrupt(&onnx);
    harness.transport.insert(
        crate::download::asset_url(BASE, &embedder.files[1].sha256),
        b"bad",
    );
    let error = provisioner
        .repair(harness.sink.as_ref())
        .expect_err("the bad repair fails");
    let texts = [
        error.to_string(),
        format!("{error:?}"),
        serde_json::to_string(&provisioner.build_record()).expect("record"),
    ];
    for text in texts {
        assert!(!text.contains(&data), "leaked the data directory: {text}");
        assert!(!text.contains(".zip"));
        assert!(!text.contains("Users"));
    }
    for request in harness.requests() {
        assert!(!request.url.contains(&data));
    }
}

// SPEC-0013-R17: the capability value survives a restart from the installed set.
#[test]
fn capability_state_survives_restart_from_installed_set() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    drop(provisioner);

    let restarted = harness.provisioner();
    let set = restarted.installed_set();
    assert_eq!(set.assets.len(), 3, "the set is read back from the cache");
    let capabilities = restarted.capabilities();
    assert!(capabilities.is_ready(CapabilityKind::Lexical));
    assert_eq!(
        capabilities.state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning,
        "assets are installed but parity has not run in this process"
    );
    restarted.set_semantic_parity(SemanticParity::Passed);
    assert_eq!(
        restarted.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Ready
    );
}

// SPEC-0013-R18: a capability event carries no path or document content.
#[test]
fn capability_event_contains_no_paths_or_content() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    harness.sink.clear();
    provisioner.set_semantic_parity(SemanticParity::Passed);
    let events = harness.sink.named("capability_changed");
    // Semantic transitions once (reranker is opt-in and not in the default set).
    assert_eq!(events.len(), 1);
    for event in &events {
        let text = format!("{event:?}");
        assert!(!text.contains("assets/"));
        assert!(!text.contains("\\\\"));
        assert!(!text.contains("onnx"));
        assert!(matches!(
            event,
            ProvisionEvent::CapabilityChanged {
                state: CapabilityState::Ready,
                ..
            }
        ));
    }
}

// SPEC-0013-R19: coverage is reported per root and generation from the store's
// exact counts (the arithmetic lives in `seeky-core`; this is the provisioner's
// contract that it never estimates).
#[test]
fn coverage_readings_are_exact_and_per_root() {
    use seeky_core::RootCoverage;
    let first = RootCoverage::new("root-a", Some(4), 1_000, 999);
    let second = RootCoverage::new("root-a", Some(5), 0, 0);
    assert!((first.coverage - 0.999).abs() < 1e-9);
    assert!((second.coverage - 1.0).abs() < f64::EPSILON);
    assert_eq!(first.generation_id, Some(4));
    assert_eq!(second.generation_id, Some(5));
    assert!(!first.is_complete());
}

// SPEC-0013-R29: a newer manifest activates after its hashes verify.
#[test]
fn newer_manifest_activates_after_verification() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let new_embedder = harness.bump_embedder("2027.01");

    // A new process picks up the newer embedded manifest.
    let provisioner = harness.provisioner();
    let manifest = provisioner
        .load_manifest()
        .expect("the newer manifest is trusted");
    assert_eq!(manifest.manifest().manifest_id, "stable-2026.12.01");
    let plan = provisioner
        .plan(&manifest, &harness.profile())
        .expect("plan");
    assert_eq!(plan.to_download.len(), 1);
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("activation");
    assert_eq!(provisioner.installed_set().manifest_id, "stable-2026.12.01");
    assert_eq!(
        provisioner
            .installed_set()
            .asset(&new_embedder.id)
            .map(|asset| asset.version.clone()),
        Some("2027.01".to_owned())
    );
}

// SPEC-0013-R29: a failed activation rolls back to the previous set.
#[test]
fn failed_activation_rolls_back_to_previous_set() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    let before = provisioner.installed_set();
    let old_embedder = harness.asset("embed/example-multilingual/2026.12");

    let new_embedder = harness.bump_embedder("2027.01");
    let target = harness.destination(&new_embedder, FileRole::Onnx);
    // Corrupt the file the moment the asset is reported installed: activation
    // then fails and the run must roll back.
    let corrupting = Arc::new(CorruptOnInstall {
        target: Mutex::new(target),
        id: new_embedder.id.clone(),
    });

    let plan = harness.plan(&provisioner).expect("plan");
    let error = provisioner
        .apply(&plan, corrupting.as_ref())
        .expect_err("activation fails");
    assert!(matches!(error, ProvisionError::ChecksumMismatch { .. }));
    let after = provisioner.installed_set();
    assert_eq!(after.assets, before.assets, "the previous set is restored");
    assert!(harness.destination(&old_embedder, FileRole::Onnx).is_file());
}

/// A sink that corrupts one installed file as soon as its asset reports
/// `AssetInstalled`.
struct CorruptOnInstall {
    target: Mutex<PathBuf>,
    id: AssetId,
}

impl ProvisionEventSink for CorruptOnInstall {
    fn send(&self, event: ProvisionEvent) {
        if let ProvisionEvent::AssetInstalled { id, .. } = &event
            && *id == self.id
        {
            let path = self.target.lock().expect("target lock").clone();
            if path.is_file() {
                corrupt(&path);
            }
        }
    }
}

// Regression: an older build recorded the model directory under the version
// directory. Opening the provisioner compacts the files and the metadata.
#[test]
fn open_compacts_a_duplicated_model_directory() {
    let mut harness = Harness::new();
    let mut model = harness.asset("embed/example-multilingual/2026.12");
    let license_path = "licenses/example/LICENSE.txt";
    let license_body = b"MIT".to_vec();
    model.files.push(AssetFile {
        role: FileRole::License,
        path: license_path.to_owned(),
        bytes: license_body.len() as u64,
        sha256: crate::fixture::digest_bytes(&license_body),
    });
    harness.bodies.insert(license_path.to_owned(), license_body);

    let paths = harness.paths();
    let directory = harness.version_dir(&model);
    let mut files = Vec::new();
    for file in &model.files {
        let body = harness.body(&file.path).expect("the harness serves it");
        let target = directory.join(&file.path);
        fs::create_dir_all(target.parent().expect("file parent")).expect("directories");
        fs::write(&target, &body).expect("write the legacy file");
        files.push(InstalledFile {
            role: file.role,
            rel_path: file.path.clone(),
            bytes: file.bytes,
            sha256: file.sha256,
        });
    }
    let mut metadata = ProvisionedMetadata::empty("stable");
    metadata.assets.push(InstalledAsset {
        id: model.id.clone(),
        class: model.class,
        version: model.version.clone(),
        files,
        installed_at_unix_s: 1,
    });
    crate::cache::write_metadata(&paths, &metadata).expect("write the legacy metadata");

    let _provisioner = harness.provisioner();

    for file in &model.files {
        let relative = crate::cache::relative_file_path(&model, file);
        assert!(
            directory.join(&relative).is_file(),
            "{} did not move to the version root",
            file.role.as_str()
        );
    }
    assert!(
        !directory.join("models").exists(),
        "the repeated model directory is gone"
    );
    let read = crate::cache::read_metadata(&paths).expect("the metadata reads");
    let record = read.asset(&model.id).expect("the asset record");
    for file in &record.files {
        assert!(
            !file.rel_path.starts_with("models/"),
            "the metadata still repeats the model directory: {}",
            file.rel_path
        );
    }
}

// SPEC-0013-R10: a torn metadata write is ignored and rebuilt from the cache.
#[test]
fn torn_metadata_is_rebuilt_from_the_cache() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    fs::write(
        harness.directory.path().join("assets/provisioned.json"),
        b"{\"format\": 1, \"assets\": [",
    )
    .expect("tear the metadata");

    let restarted = harness.provisioner();
    assert!(
        restarted.installed_set().assets.is_empty(),
        "nothing is trusted"
    );
    let rebuilt = restarted.rebuild_from_cache().expect("rebuild");
    assert_eq!(rebuilt.assets.len(), 3);
    assert_eq!(
        rebuild_versions(&rebuilt),
        rebuild_versions(&provisioner.installed_set())
    );
}

fn rebuild_versions(set: &InstalledSet) -> Vec<String> {
    set.assets
        .iter()
        .map(|asset| format!("{}@{}", asset.id, asset.version))
        .collect()
}

// SPEC-0013-R30: the record covers the set and carries no path or identifier.
#[test]
fn provisioning_record_is_complete_and_path_free() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    provisioner.set_semantic_parity(SemanticParity::Passed);
    provisioner.write_record().expect("the record is written");

    let path = provisioner.record_path();
    let text = fs::read_to_string(&path).expect("read the record");
    let record: ProvisioningRecord = serde_json::from_str(&text).expect("the record parses");
    assert_eq!(record.channel, "stable");
    assert_eq!(record.manifest_id, "stable-2026.12.01");
    assert_eq!(record.manifest_sha256.len(), 64);
    assert_eq!(record.assets.len(), 3);
    assert!(record.assets.iter().all(|asset| asset.sha256.len() == 64));
    assert!(
        record
            .stages
            .iter()
            .any(|stage| stage.stage.contains("install"))
    );
    assert_eq!(record.capabilities.len(), CapabilityKind::ALL.len());
    assert!(
        record
            .capabilities
            .iter()
            .any(|capability| { capability.kind == "semantic" && capability.state == "ready" })
    );
    assert!(!record.dev_override);
}

// SPEC-0013-R30: the record omits user identifiers and content.
#[test]
fn provisioning_record_omits_user_identifiers() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    provisioner.write_record().expect("the record is written");
    let text = fs::read_to_string(provisioner.record_path()).expect("read the record");

    assert!(!text.contains(&harness.directory.path().to_string_lossy().to_string()));
    assert!(!text.contains("C:\\\\"));
    assert!(!text.contains("/home/"));
    assert!(!text.contains("Users"));
    assert!(!text.contains('@'));
    for name in ["USERNAME", "USER", "COMPUTERNAME", "HOSTNAME"] {
        if let Ok(value) = std::env::var(name)
            && value.len() > 3
        {
            assert!(!text.contains(&value), "the record mentions {name}");
        }
    }
}

// SPEC-0013-R2: the embedded manifest loads with no transport at all.
#[test]
fn embedded_manifest_loads_without_a_network_request() {
    let directory = tempfile::tempdir().expect("temp dir");
    let sink = Arc::new(crate::events::RecordingSink::default());
    let provisioner = Provisioner::open(
        ProvisionConfig::new(directory.path(), BASE, env!("CARGO_PKG_VERSION"), "stable"),
        Arc::new(OfflineTransport),
        Arc::new(FakeClock::new(1_764_547_200)),
    )
    .expect("open offline")
    .with_sink(sink.clone());
    let loaded = provisioner
        .load_manifest()
        .expect("the embedded manifest needs no network");
    let expected: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(
        crate::embedded_manifest_bytes("stable").expect("stable is embedded"),
    )
    .into();
    assert_eq!(loaded.sha256(), expected);
    assert!(loaded.dev_override_record().is_none());
    assert!(sink.events().iter().any(|event| matches!(
        event,
        ProvisionEvent::ManifestFetched {
            from_cache: false,
            ..
        }
    )));
}

// SPEC-0013-R3: the debug override is recorded in the provisioning record.
#[test]
#[cfg(debug_assertions)]
fn dev_manifest_override_is_recorded_in_the_provisioning_record() {
    let harness = Harness::new();
    let path = harness.directory.path().join("dev-manifest.json");
    fs::write(
        &path,
        serde_json::to_vec(&harness.manifest).expect("serialize"),
    )
    .expect("write the override");
    let mut config = ProvisionConfig::new(harness.directory.path(), BASE, APP_VERSION, "stable");
    config.dev_manifest = Some(path);
    let provisioner =
        Provisioner::open(config, harness.transport.clone(), harness.clock.clone()).expect("open");
    let loaded = provisioner.load_manifest().expect("the override loads");
    assert!(loaded.dev_override_record().is_some());
    assert_eq!(loaded.manifest().manifest_id, "stable-2026.12.01");
    assert!(provisioner.build_record().dev_override);
}

/// A transport with no network at all.
struct OfflineTransport;

impl HttpTransport for OfflineTransport {
    fn get(&self, _url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
        Err(TransportError::Offline)
    }
}

// SPEC-0013-R4: no private key, token, or credential lives in the client or
// the publisher sources or the publish workflow.
#[test]
fn no_private_key_material_in_repository() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = crate_root.join("../..");
    let roots = [
        crate_root.clone(),
        repo_root.join("tools/seeky-publish"),
        repo_root.join(".github/workflows"),
    ];
    let mut scanned = 0_usize;
    for root in &roots {
        scan_for_private_key_material(root, &mut scanned);
    }
    assert!(scanned > 10, "the scan saw only {scanned} files");
}

fn scan_for_private_key_material(directory: &Path, scanned: &mut usize) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "target" | ".git" | "node_modules"))
        {
            continue;
        }
        if path.is_dir() {
            scan_for_private_key_material(&path, scanned);
            continue;
        }
        if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(extension, "key" | "pem" | "p12" | "pfx"))
        {
            panic!("private-key material file: {}", path.display());
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.len() > 1_000_000 {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        *scanned += 1;
        // Built at runtime so this test's own source does not contain a
        // marker it would flag.
        let markers = [
            concat!("BEGIN", " PRIVATE KEY"),
            concat!("BEGIN RSA", " PRIVATE KEY"),
            concat!("BEGIN OPENSSH", " PRIVATE KEY"),
            concat!("AGE-SECRET", "-KEY"),
        ];
        for marker in markers {
            assert!(!text.contains(marker), "{marker} in {}", path.display());
        }
    }
}

// SPEC-0013-R4: the client graph has no write-capable storage client and no
// publisher dependency.
#[test]
fn seeky_provision_has_no_publish_credential() {
    let manifest = include_str!("../../Cargo.toml");
    assert!(manifest.contains("publish = false"));
    // Only the dependency tables matter; comments name the publisher crate.
    let dependencies: String = manifest
        .split("[dependencies]")
        .nth(1)
        .and_then(|rest| rest.split("[dev-dependencies]").next())
        .expect("the crate has a dependency table")
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!dependencies.contains("seeky-publish"));
    for forbidden in [
        "aws-sdk",
        "aws-config",
        "rusoto",
        "reqwest",
        "octocrab",
        "github",
        "cloudflare",
        "s3",
    ] {
        assert!(
            !dependencies.to_ascii_lowercase().contains(forbidden),
            "{forbidden} in the provisioner dependencies"
        );
    }
}

// SPEC-0013-R15: no installation identifier is generated or carried.
#[test]
fn no_installation_identifier_is_generated() {
    for source in [
        include_str!("../provision.rs"),
        include_str!("../transport.rs"),
        include_str!("../download.rs"),
        include_str!("../trusted.rs"),
    ] {
        for forbidden in [
            "Uuid",
            "uuid",
            "installation_id",
            "machine_id",
            "hostname",
            "serial_",
        ] {
            assert!(
                !source.contains(forbidden),
                "{forbidden} in the release path"
            );
        }
    }
}

// SPEC-0013-R16: malformed manifests and bundles return typed errors, never a
// panic (the deterministic corpus stands in for a fuzz target).
#[test]
fn provision_parser_never_panics() {
    let valid = serde_json::to_vec(&harness_manifest()).expect("serialize");
    let mut inputs: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"{\"schema\":2}".to_vec(),
        vec![0xff; 64],
    ];
    let mut state = 0x1234_5678_9abc_def0_u64;
    for _ in 0..512 {
        let mut mutated = valid.clone();
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let index = (state as usize) % mutated.len();
        mutated[index] ^= (state >> 32) as u8;
        inputs.push(mutated);
    }
    for input in inputs {
        let _ = crate::parse_manifest(&input);
    }

    // The bundle reader is the other attacker-reachable parser.
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("bundle.zip");
    crate::write_bundle(
        &path,
        &[crate::BundleEntry::new(
            "ab".repeat(32),
            b"payload".to_vec(),
        )],
    )
    .expect("write");
    let valid = fs::read(&path).expect("read");
    for length in (0..valid.len()).step_by(13) {
        let truncated = directory.path().join("truncated.zip");
        fs::write(&truncated, &valid[..length]).expect("write");
        let _ = crate::read_bundle(&truncated);
    }
}

/// A complete manifest for the parser corpus.
fn harness_manifest() -> AssetManifest {
    AssetManifest {
        schema: ASSET_MANIFEST_SCHEMA_VERSION,
        channel: "stable".to_owned(),
        manifest_id: "stable-2026.12.01".to_owned(),
        generated_at: "2026-12-01T00:00:00Z".to_owned(),
        minimum_app_version: APP_VERSION.to_owned(),
        signing_key_id: None,
        assets: Vec::new(),
    }
}

// SPEC-0013 §5.7: one provisioner per data directory.
#[test]
fn busy_when_another_provisioner_holds_the_directory() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    fs::write(
        harness.directory.path().join("assets/.provisioning.lock"),
        format!("{}\n", harness.clock.now_unix_s()),
    )
    .expect("hold the lock");
    let plan = harness.plan(&provisioner).expect("plan");
    assert!(matches!(
        provisioner
            .apply(&plan, harness.sink.as_ref())
            .expect_err("busy"),
        ProvisionError::Busy
    ));
    // An abandoned lock is taken over.
    fs::write(
        harness.directory.path().join("assets/.provisioning.lock"),
        "1\n",
    )
    .expect("stale lock");
    install_everything(&harness, &provisioner);
    assert!(
        !harness
            .directory
            .path()
            .join("assets/.provisioning.lock")
            .exists()
    );
}

// SPEC-0013 §4.8: the default concurrency stays bounded and every asset lands.
#[test]
fn parallel_install_is_bounded_and_complete() {
    let harness = Harness::new();
    assert_eq!(ProvisionTuning::default().max_concurrency, 3);
    let provisioner = harness.provisioner_with(3);
    let outcome = install_everything(&harness, &provisioner);
    assert_eq!(outcome.installed.len(), 3);
    assert_eq!(provisioner.installed_set().assets.len(), 3);
}

// SPEC-0013-R25: an asset whose licence or notice metadata is missing is
// refused before the lock, the first request, or any write.
#[test]
fn asset_without_licence_or_notice_is_refused() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();

    let mut asset = harness.asset("embed/example-multilingual/2026.12");
    asset.license.notice_file.clear();
    // `parse_manifest` would reject this before verification, so the install
    // gate is exercised through the same plan shape `apply` receives.
    let plan = ProvisionPlan {
        manifest_id: "stable-2026.12.01".to_owned(),
        manifest_sha256: [0; 32],
        to_download: vec![asset],
        already_valid: Vec::new(),
        skipped: Vec::new(),
        required_bytes: 1,
    };
    let error = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect_err("the gate refuses an asset with no notice file");
    assert!(matches!(error, ProvisionError::LicenseRefused { .. }));
    assert!(harness.requests().is_empty(), "no request is made");
}

// SPEC-0013-R25: a forbidden SPDX identifier is refused at plan time.
#[test]
fn forbidden_spdx_is_refused() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let mut manifest = harness.manifest.clone();
    manifest.assets[1].license.spdx = "GPL-3.0-only".to_owned();

    let error = provisioner
        .plan(&trusted(&manifest), &harness.profile())
        .expect_err("GPL is forbidden");
    match error {
        ProvisionError::LicenseRefused { asset, reason } => {
            assert_eq!(asset.as_str(), "embed/example-multilingual/2026.12");
            assert!(matches!(
                reason,
                crate::LicenseRefusal::ForbiddenSpdx { .. }
            ));
        }
        other => panic!("expected LicenseRefused, got {other:?}"),
    }

    // The same refusal survives the review flag, and no request was made.
    let allowing = harness.provisioner_allowing_review();
    assert!(
        allowing
            .plan(&trusted(&manifest), &harness.profile())
            .is_err()
    );
    assert!(harness.requests().is_empty());
}

// SPEC-0013-R25: a review_required licence passes only with the explicit flag.
#[test]
fn review_required_asset_needs_explicit_flag() {
    let harness = Harness::new();
    let mut manifest = harness.manifest.clone();
    manifest.assets[1].license.spdx = "CC-BY-4.0".to_owned();
    manifest.assets[1].license.status = LicenseStatus::ReviewRequired;

    let error = harness
        .provisioner()
        .plan(&trusted(&manifest), &harness.profile())
        .expect_err("review required needs the flag");
    assert!(matches!(
        error,
        ProvisionError::LicenseRefused {
            reason: crate::LicenseRefusal::ReviewRequired { .. },
            ..
        }
    ));

    harness
        .provisioner_allowing_review()
        .plan(&trusted(&manifest), &harness.profile())
        .expect("the explicit flag permits it");
}

// SPEC-0013-R26: the provisioner supplies the data the shell renders, covering
// every installed asset and every compiled-in dependency.
#[test]
fn notices_cover_the_installed_set() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    let dependencies = vec![DependencyLicense {
        name: "serde".to_owned(),
        version: "1.0.219".to_owned(),
        spdx: Some("MIT OR Apache-2.0".to_owned()),
        upstream_url: Some("https://example.invalid/serde".to_owned()),
    }];
    let notices = provisioner
        .notices(&dependencies, LicenseGate::new())
        .expect("the installed set has a complete notices document");
    assert_eq!(notices.assets.len(), 3);
    assert_eq!(notices.dependencies.len(), 1);
    assert_eq!(notices.manifest_id, "stable-2026.12.01");
    assert!(notices.is_complete());

    let text = crate::render_markdown(&notices);
    assert!(text.contains("runtime/onnxruntime/1.22.0"));
    assert!(text.contains("serde"));
    assert!(!text.contains(&harness.directory.path().to_string_lossy().to_string()));

    // A forbidden dependency refuses the document.
    let forbidden = vec![DependencyLicense {
        name: "copyleft".to_owned(),
        version: "1".to_owned(),
        spdx: Some("AGPL-3.0-only".to_owned()),
        upstream_url: None,
    }];
    assert!(provisioner.notices(&forbidden, LicenseGate::new()).is_err());
}

// SPEC-0013-R27: no provisioning path requests an account, a key, an email, or
// an activation code.
#[test]
fn provisioning_flow_has_no_authentication_call() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    // The request shape itself has no credential field.
    let request = format!("{:?}", crate::transport::GetRequest::whole());
    assert!(request.contains("range"));
    assert!(request.contains("if_none_match"));
    for forbidden in [
        "token",
        "secret",
        "password",
        "authorization",
        "api_key",
        "account",
        "login",
        "email",
    ] {
        assert!(
            !request.to_ascii_lowercase().contains(forbidden),
            "{forbidden} in {request}"
        );
        assert!(
            !format!("{:?}", provisioner.config())
                .to_ascii_lowercase()
                .contains(forbidden),
            "{forbidden} in the provisioning configuration"
        );
    }

    // No request the flow made asks for or carries a credential.
    assert!(!harness.requests().is_empty());
    for request in harness.requests() {
        let url = request.url.to_ascii_lowercase();
        for forbidden in [
            "token",
            "auth",
            "login",
            "account",
            "signin",
            "activation",
            "subscription",
        ] {
            assert!(!url.contains(forbidden), "{forbidden} in {}", request.url);
        }
        assert!(!request.url.contains('?'), "no query in {}", request.url);
        assert!(!request.url.contains('@'), "no identity in {}", request.url);
    }

    // And no error the flow can produce names an account step.
    for kind in [
        ProvisionErrorKind::Offline,
        ProvisionErrorKind::ManifestUnavailable,
        ProvisionErrorKind::ManifestInvalid,
        ProvisionErrorKind::ManifestRejected,
        ProvisionErrorKind::ChecksumMismatch,
        ProvisionErrorKind::UnsupportedPlatform,
        ProvisionErrorKind::LicenseRefused,
        ProvisionErrorKind::InsufficientSpace,
        ProvisionErrorKind::VersionMismatch,
        ProvisionErrorKind::Busy,
        ProvisionErrorKind::Io,
        ProvisionErrorKind::BundleRejected,
    ] {
        let label = kind.as_str();
        for forbidden in ["auth", "account", "key", "login", "activation"] {
            assert!(!label.contains(forbidden), "{forbidden} in {label}");
        }
    }
}

// SPEC-0013-R26: the document never silently drops an installed asset.
#[test]
fn notices_refuse_an_installed_asset_missing_from_the_manifest() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);

    // A later manifest no longer names the OCR pack the cache still holds.
    harness
        .manifest
        .assets
        .retain(|asset| asset.class != AssetClass::OcrPack);
    let provisioner = harness.provisioner();
    provisioner
        .load_manifest()
        .expect("the new manifest is trusted");

    let error = provisioner
        .notices(&[], LicenseGate::new())
        .expect_err("an installed asset the manifest does not name is refused");
    assert!(matches!(
        error,
        crate::NoticesError::UncataloguedAsset { .. }
    ));
}

// SPEC-0013-R48: a replaced pack is in the notices like one of the manifest.
#[test]
fn notices_cover_a_replaced_pack() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let provisioner = harness.provisioner_replacing(&old);

    let notices = provisioner
        .notices(&[], LicenseGate::new())
        .expect("the replaced pack is known");
    assert_eq!(notices.assets.len(), 3);
    let entry = notices
        .assets
        .iter()
        .find(|entry| entry.name == old.id.to_string())
        .expect("the replaced pack is named");
    assert_eq!(entry.version, old.version);
    assert_eq!(entry.spdx, old.license.spdx);
    assert_eq!(entry.upstream_url, old.license.upstream_url);
}

// SPEC-0013-R48: the list of packs shows the installed one, and no second row
// that says OCR is not installed.
#[test]
fn a_replaced_ocr_pack_stands_in_the_list_for_the_new_one() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let new = harness.asset("ocr/example-ocr-2/2027.01");
    let provisioner = harness.provisioner_replacing(&old);

    let replacement = provisioner
        .replaced_by(AssetClass::OcrPack)
        .expect("the installed OCR pack is replaced");
    assert_eq!(replacement.installed, old);
    assert_eq!(replacement.successor, new);
    assert!(
        provisioner
            .replaced_by(AssetClass::EmbeddingModel)
            .is_none()
    );
    let listed: Vec<AssetId> = provisioner
        .listed_assets()
        .into_iter()
        .filter(|asset| asset.class == AssetClass::OcrPack)
        .map(|asset| asset.id)
        .collect();
    assert_eq!(listed, vec![old.id.clone()]);
}

// SPEC-0014-R157: in the plan that is shown, a replaced OCR pack is installed,
// also where the WebGPU companion is still to fetch.
#[test]
fn the_shown_plan_counts_a_replaced_ocr_pack_as_installed() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let companion = harness.add_webgpu_pack();
    let provisioner = harness.provisioner_replacing(&old);
    let manifest = harness.verified();
    let gpu = TargetProfile {
        hardware_vendors: vec![WEBGPU_HARDWARE_VENDOR.to_owned()],
        ..harness.profile()
    };

    let applied = provisioner.plan(&manifest, &gpu).expect("the plan");
    let shown = provisioner.plan_to_show(&manifest, &gpu).expect("the view");

    assert_eq!(applied.to_download.len(), 2);
    let ids: Vec<&AssetId> = shown.to_download.iter().map(|asset| &asset.id).collect();
    assert_eq!(ids, vec![&companion.id]);
    assert_eq!(Some(shown.required_bytes), companion.total_bytes());
    assert_eq!(shown.already_valid.len(), applied.already_valid.len() + 1);
}

// SPEC-0013-R48, R26: an asset that neither list names stays an error.
#[test]
fn an_unknown_asset_without_a_replacement_is_still_refused() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    harness.replace_ocr_pack();
    let provisioner = harness.provisioner();
    provisioner
        .load_manifest()
        .expect("the new manifest is trusted");

    assert!(provisioner.replaced_by(AssetClass::OcrPack).is_none());
    assert!(matches!(
        provisioner.notices(&[], LicenseGate::new()),
        Err(crate::NoticesError::UncataloguedAsset { .. })
    ));
}

// SPEC-0013-R48: the committed files never name one pack twice.
#[test]
fn no_pack_is_in_both_lists() {
    let manifest = crate::parse_manifest(
        crate::embedded_manifest_bytes(crate::DEFAULT_CHANNEL).expect("embedded"),
    )
    .expect("the committed manifest parses");
    let replaced = crate::manifest::parse_replaced(crate::trusted::REPLACED_LIST)
        .expect("the committed list of replaced packs parses");
    for old in &replaced {
        assert!(
            manifest.assets.iter().all(|asset| asset.id != old.id),
            "{} is in both lists",
            old.id
        );
    }
}

// SPEC-0013-R48 and R49: with the committed lists, the update of the app fetches
// the new OCR pack and nothing else.
#[test]
fn an_installation_with_the_old_pack_plans_only_the_new_one() {
    let directory = tempfile::tempdir().expect("temp dir");
    let manifest = crate::parse_manifest(
        crate::embedded_manifest_bytes(crate::DEFAULT_CHANNEL).expect("embedded"),
    )
    .expect("the committed manifest parses");
    let replaced = crate::manifest::parse_replaced(crate::trusted::REPLACED_LIST)
        .expect("the committed list of replaced packs parses");
    // The installation of the build before: every asset of the manifest but its
    // OCR pack, and the pack that it replaces. The record stands for the files.
    let mut assets: Vec<_> = manifest
        .assets
        .iter()
        .filter(|asset| asset.class != AssetClass::OcrPack)
        .chain(&replaced)
        .map(|asset| installed_record(asset, 0))
        .collect();
    assets.sort_by(|left, right| left.id.cmp(&right.id));
    let paths = AssetPaths::new(directory.path());
    paths.ensure_layout().expect("layout");
    cache::write_metadata(
        &paths,
        &ProvisionedMetadata {
            format: ASSET_CACHE_FORMAT,
            channel: "stable".to_owned(),
            manifest_id: "stable-before".to_owned(),
            manifest_sha256: [0; 32],
            assets,
            previous: None,
        },
    )
    .expect("the record of the installation");
    let mut config =
        ProvisionConfig::new(directory.path(), BASE, env!("CARGO_PKG_VERSION"), "stable");
    config.tuning.verify_on_load = false;
    let provisioner = Provisioner::open(
        config,
        Arc::new(ScriptedTransport::new()),
        Arc::new(FakeClock::new(1_000)),
    )
    .expect("the provisioner opens");
    let verified = provisioner.load_manifest().expect("the manifest loads");

    for (os, arch) in [
        (PlatformOs::Windows, PlatformArch::X86_64),
        (PlatformOs::Linux, PlatformArch::X86_64),
        (PlatformOs::MacOs, PlatformArch::Aarch64),
    ] {
        let profile = TargetProfile::cpu(os, arch, CpuIsaLevel::Avx2);
        let plan = provisioner.plan(&verified, &profile).expect("plan");
        let fetched: Vec<_> = plan.to_download.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(fetched, ["ocr/sumoocr-tiny/09471fb1-fp32"], "{os:?}");
        assert!(!plan.already_valid.is_empty());
        assert_eq!(
            provisioner.ocr_update_due(&profile),
            Some(OcrUpdateDue { refused: false })
        );
    }
}

// SPEC-0013-R48, R12: a replaced pack is checked against the installed record.
#[test]
fn repair_checks_a_replaced_pack_by_its_recorded_hashes() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let mut old = harness.replace_ocr_pack();
    // The list has nothing to say about the bytes on disk.
    for file in &mut old.files {
        file.sha256 = [0xee; 32];
    }
    let provisioner = harness.provisioner_replacing(&old);
    harness.transport.reset_requests();

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");
    assert_eq!(outcome.assets.len(), 3);
    assert!(
        outcome
            .assets
            .iter()
            .all(|(_, repair)| matches!(repair, AssetRepair::Valid))
    );
    assert!(outcome.offer.is_none());
    assert!(harness.requests().is_empty());
}

// SPEC-0013-R48: a damaged replaced pack is not fetched; the pack that replaces
// it is offered, and installing that one removes the damaged one.
#[test]
fn a_damaged_replaced_pack_offers_the_new_one() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let new = harness.asset("ocr/example-ocr-2/2027.01");
    corrupt(&harness.destination(&old, FileRole::Onnx));
    let provisioner = harness.provisioner_replacing(&old);
    harness.transport.reset_requests();

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");
    assert!(harness.requests().is_empty());
    assert!(outcome.assets.contains(&(
        old.id.clone(),
        AssetRepair::Failed {
            reason: CapabilityFailure::RepairRequired(old.id.clone()),
        }
    )));
    assert_eq!(
        outcome.offer,
        Some(RepairOffer {
            asset: new.id.clone(),
            failure: CapabilityFailure::RepairRequired(new.id.clone()),
        })
    );

    provisioner.set_ocr_pack_proof(ScriptedProof::answering(Proof::Works));
    let manifest = provisioner.manifest().expect("loaded");
    let plan = provisioner
        .plan_optional_pack(&manifest, &harness.profile(), AssetClass::OcrPack, "cpu")
        .expect("plan the offered pack");
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply");
    let installed = provisioner.installed_set();
    assert!(installed.asset(&new.id).is_some());
    assert!(installed.asset(&old.id).is_none());
    assert!(!harness.version_dir(&old).exists());
}

// SPEC-0013-R48: an installed replaced pack stays when something else is
// installed.
#[test]
fn another_install_keeps_an_installed_replaced_pack() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let provisioner = harness.provisioner_replacing(&old);

    let manifest = provisioner.manifest().expect("loaded");
    let plan = provisioner
        .plan_reranker_pack(&manifest, &harness.profile())
        .expect("plan");
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply");
    assert!(provisioner.installed_set().asset(&old.id).is_some());
    assert!(harness.destination(&old, FileRole::Onnx).is_file());
}

// SPEC-0013-R48, §5.3: a torn record is rebuilt with the replaced pack.
#[test]
fn a_rebuild_finds_a_replaced_pack() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    harness.tear_metadata();

    let rebuilt = harness
        .provisioner_replacing(&old)
        .rebuild_from_cache()
        .expect("rebuild");
    assert_eq!(rebuilt.assets.len(), 3);
    assert!(rebuilt.asset(&old.id).is_some());
}

// SPEC-0013-R48, R49: with both packs complete, the old one is taken, because a
// proved change would have deleted it.
#[test]
fn a_rebuild_takes_the_old_pack_while_the_new_one_is_not_proved() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let new = harness.asset("ocr/example-ocr-2/2027.01");
    for file in &new.files {
        let path = harness.destination(&new, file.role);
        fs::create_dir_all(path.parent().expect("parent")).expect("create");
        fs::write(path, harness.body(&file.path).expect("served")).expect("write");
    }
    harness.tear_metadata();

    let rebuilt = harness
        .provisioner_replacing(&old)
        .rebuild_from_cache()
        .expect("rebuild");
    assert!(rebuilt.asset(&old.id).is_some());
    assert!(rebuilt.asset(&new.id).is_none());
    assert!(harness.destination(&new, FileRole::Onnx).is_file());

    // An old pack that is not complete gives way.
    corrupt(&harness.destination(&old, FileRole::Onnx));
    harness.tear_metadata();
    let rebuilt = harness
        .provisioner_replacing(&old)
        .rebuild_from_cache()
        .expect("rebuild");
    assert!(rebuilt.asset(&new.id).is_some());
    assert!(rebuilt.asset(&old.id).is_none());
}

// SPEC-0013-R48: no request is ever made for a pack of the list.
#[test]
fn a_replaced_pack_is_never_downloaded() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    fs::remove_file(harness.destination(&old, FileRole::Onnx)).expect("lose a file");
    let provisioner = harness.provisioner_replacing(&old);
    // The source still serves the old file, so only the refusal stops a fetch.
    harness.transport.reset_requests();

    provisioner.repair(harness.sink.as_ref()).expect("repair");
    // Not even a plan that a caller put together by hand.
    let manifest = provisioner.manifest().expect("loaded");
    let mut plan = provisioner
        .plan(&manifest, &harness.profile())
        .expect("plan");
    plan.to_download = vec![old.clone()];
    plan.already_valid.clear();
    let error = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect_err("a replaced pack has no source");
    assert_eq!(error.kind(), ProvisionErrorKind::ManifestUnavailable);
    assert!(harness.requests().is_empty());
}

/// A proof that gives one answer and keeps what it was asked.
struct ScriptedProof {
    answer: Mutex<Proof>,
    asked: Mutex<Vec<(PathBuf, PathBuf)>>,
}

impl ScriptedProof {
    fn answering(answer: Proof) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(answer),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn now(&self, answer: Proof) {
        *self.answer.lock().expect("answer") = answer;
    }

    fn asked(&self) -> Vec<(PathBuf, PathBuf)> {
        self.asked.lock().expect("asked").clone()
    }
}

impl OcrPackProof for ScriptedProof {
    fn check(&self, new: &Path, installed: &Path) -> Proof {
        self.asked
            .lock()
            .expect("asked")
            .push((new.to_path_buf(), installed.to_path_buf()));
        *self.answer.lock().expect("answer")
    }
}

/// An installation with an OCR pack, and a build that names another one: the old
/// entry, the new one, and the provisioner of that build with `proof`.
fn an_update_of_the_ocr_pack(
    harness: &mut Harness,
    proof: &Arc<ScriptedProof>,
) -> (AssetEntry, AssetEntry, Provisioner) {
    install_everything(harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let new = harness.asset("ocr/example-ocr-2/2027.01");
    let provisioner = harness.provisioner_replacing(&old);
    provisioner.set_ocr_pack_proof(proof.clone());
    (old, new, provisioner)
}

fn apply_the_first_run_set(harness: &Harness, provisioner: &Provisioner) -> ProvisionOutcome {
    let plan = harness.plan(provisioner).expect("plan");
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply")
}

/// The OCR pack that `provisioned.json` names.
fn recorded_ocr_pack(harness: &Harness) -> Vec<AssetId> {
    crate::InstalledAssets::read(harness.directory.path())
        .assets()
        .iter()
        .filter(|asset| asset.class == AssetClass::OcrPack)
        .map(|asset| asset.id.clone())
        .collect()
}

// SPEC-0013-R49
#[test]
fn the_old_ocr_pack_stays_until_the_new_one_has_read_a_page() {
    /// What the record names while the proof runs.
    struct Looking {
        data: PathBuf,
        seen: Mutex<Option<(Option<PathBuf>, bool)>>,
    }
    impl OcrPackProof for Looking {
        fn check(&self, new: &Path, installed: &Path) -> Proof {
            let named = crate::InstalledAssets::read(&self.data).ocr_pack_dir();
            let both =
                new.join("text_int8.onnx").is_file() && installed.join("text_int8.onnx").is_file();
            *self.seen.lock().expect("seen") = Some((named, both));
            Proof::Works
        }
    }
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Works);
    let (old, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    let looking = Arc::new(Looking {
        data: harness.directory.path().to_path_buf(),
        seen: Mutex::new(None),
    });
    provisioner.set_ocr_pack_proof(looking.clone());

    let outcome = apply_the_first_run_set(&harness, &provisioner);

    assert_eq!(
        *looking.seen.lock().expect("seen"),
        Some((Some(harness.version_dir(&old)), true))
    );
    assert_eq!(recorded_ocr_pack(&harness), vec![new.id.clone()]);
    assert!(!harness.version_dir(&old).exists());
    assert!(outcome.installed.contains(&new.id));
    assert_eq!((outcome.refused, outcome.unproved), (None, None));
}

// SPEC-0013-R49
#[test]
fn a_new_ocr_pack_that_does_not_load_is_refused_and_the_rest_is_installed() {
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Broken);
    install_everything(&harness, &harness.provisioner());
    let old = harness.replace_ocr_pack();
    let new = harness.asset("ocr/example-ocr-2/2027.01");
    let embedder = harness.bump_embedder("2027.01");
    let provisioner = harness.provisioner_replacing(&old);
    provisioner.set_ocr_pack_proof(proof.clone());

    let outcome = apply_the_first_run_set(&harness, &provisioner);

    assert_eq!(
        proof.asked(),
        vec![(harness.version_dir(&new), harness.version_dir(&old))]
    );
    assert_eq!(recorded_ocr_pack(&harness), vec![old.id.clone()]);
    assert!(harness.destination(&old, FileRole::Onnx).is_file());
    assert!(!harness.version_dir(&new).exists());
    assert!(provisioner.installed_set().asset(&embedder.id).is_some());
    assert_eq!(outcome.installed, vec![embedder.id.clone()]);
    assert!(
        outcome
            .verified_sha256
            .iter()
            .all(|(id, _)| *id == embedder.id)
    );
    assert_eq!(outcome.refused, Some(new.id));
    assert_eq!(outcome.unproved, None);
}

// SPEC-0013-R49
#[test]
fn a_proof_that_cannot_be_made_keeps_both_packs() {
    for attached in [true, false] {
        let mut harness = Harness::new();
        install_everything(&harness, &harness.provisioner());
        let old = harness.replace_ocr_pack();
        let new = harness.asset("ocr/example-ocr-2/2027.01");
        let provisioner = harness.provisioner_replacing(&old);
        if attached {
            provisioner.set_ocr_pack_proof(ScriptedProof::answering(Proof::CannotTell));
        }

        let outcome = apply_the_first_run_set(&harness, &provisioner);

        assert_eq!(recorded_ocr_pack(&harness), vec![old.id.clone()]);
        assert!(harness.destination(&old, FileRole::Onnx).is_file());
        assert!(harness.destination(&new, FileRole::Onnx).is_file());
        assert!(!outcome.installed.contains(&new.id));
        assert_eq!(outcome.refused, None);
        assert_eq!(outcome.unproved, Some(new.id));
    }
}

// SPEC-0013-R49
#[test]
fn files_of_an_interrupted_apply_are_proved_too() {
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::CannotTell);
    let (old, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    apply_the_first_run_set(&harness, &provisioner);
    harness.transport.reset_requests();

    proof.now(Proof::Works);
    let plan = harness.plan(&provisioner).expect("plan");
    assert!(plan.to_download.iter().all(|asset| asset.id != new.id));
    provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply");

    assert_eq!(proof.asked().len(), 2);
    assert!(harness.requests().is_empty(), "the files are there");
    assert_eq!(recorded_ocr_pack(&harness), vec![new.id]);
    assert!(!harness.version_dir(&old).exists());
}

// SPEC-0013-R49
#[test]
fn a_first_ocr_pack_needs_no_proof() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let proof = ScriptedProof::answering(Proof::Broken);
    provisioner.set_ocr_pack_proof(proof.clone());

    // A first installation, and the same pack again.
    install_everything(&harness, &provisioner);
    install_everything(&harness, &provisioner);

    assert!(proof.asked().is_empty());
    assert_eq!(recorded_ocr_pack(&harness).len(), 1);
}

/// The folder of `pack` again, as a removal that Windows refused leaves it.
fn leave_a_folder(harness: &Harness, pack: &AssetEntry) -> PathBuf {
    let folder = harness.version_dir(pack);
    fs::create_dir_all(&folder).expect("the folder");
    fs::write(folder.join("model.json"), b"{}").expect("a file of it");
    folder
}

// SPEC-0013-R49: Windows keeps a file that a program has open.
#[cfg(windows)]
#[test]
fn a_locked_folder_of_a_replaced_ocr_pack_does_not_fail_the_update() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Works);
    let (old, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(harness.destination(&old, FileRole::Onnx))
        .expect("hold a file of the old pack");

    apply_the_first_run_set(&harness, &provisioner);

    assert_eq!(recorded_ocr_pack(&harness), vec![new.id]);
    assert!(harness.destination(&old, FileRole::Onnx).is_file());
    drop(held);
}

// SPEC-0013-R49
#[test]
fn a_left_folder_of_a_replaced_pack_goes_at_a_later_start() {
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Works);
    let (old, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    apply_the_first_run_set(&harness, &provisioner);
    let left = leave_a_folder(&harness, &old);
    // A folder that no list names.
    let unknown = left.with_file_name("2020.01");
    fs::create_dir_all(&unknown).expect("another folder");
    let later = harness.provisioner_replacing(&old);

    let lock = InstanceLock::acquire(&harness.paths(), 0).expect("another installation");
    later.sweep_left_packs(None);
    assert!(left.is_dir(), "another installation is running");
    drop(lock);
    later.sweep_left_packs(None);

    assert!(!left.exists());
    assert!(unknown.is_dir());
    assert!(harness.destination(&new, FileRole::Onnx).is_file());
    assert_eq!(recorded_ocr_pack(&harness), vec![new.id]);
}

// SPEC-0013-R49
#[test]
fn of_the_packs_of_the_manifest_only_a_refused_one_is_swept() {
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Broken);
    let (old, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    apply_the_first_run_set(&harness, &provisioner);
    let left = leave_a_folder(&harness, &new);

    provisioner.sweep_left_packs(None);
    assert!(!left.exists());
    assert!(harness.destination(&old, FileRole::Onnx).is_file());

    // Nothing is known about it now: its files wait for a later run.
    proof.now(Proof::CannotTell);
    apply_the_first_run_set(&harness, &provisioner);
    provisioner.sweep_left_packs(None);
    assert!(harness.destination(&new, FileRole::Onnx).is_file());
}

// SPEC-0013-R49
#[test]
fn an_empty_or_torn_record_never_sweeps_the_only_pack() {
    for torn in [true, false] {
        let mut harness = Harness::new();
        install_everything(&harness, &harness.provisioner());
        let old = harness.replace_ocr_pack();
        if torn {
            harness.tear_metadata();
        } else {
            fs::remove_file(harness.paths().metadata_path()).expect("no record");
        }

        harness.provisioner_replacing(&old).sweep_left_packs(None);

        assert!(harness.destination(&old, FileRole::Onnx).is_file());
    }
}

// SPEC-0013-R49 and R50
#[test]
fn another_version_of_the_app_tries_a_refused_pack_again() {
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Broken);
    let (_, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    assert!(!provisioner.is_refused(&new.id, &new.version));

    apply_the_first_run_set(&harness, &provisioner);

    assert!(provisioner.is_refused(&new.id, &new.version));
    let updated = Provisioner::open(
        ProvisionConfig::new(harness.directory.path(), BASE, "99.0.0", "stable"),
        harness.transport.clone(),
        harness.clock.clone(),
    )
    .expect("the updated app opens");
    assert!(!updated.is_refused(&new.id, &new.version));
    // A note that cannot be read counts as none.
    let note = harness.paths().refused_pack_path();
    let written = fs::read(&note).expect("the note");
    fs::write(&note, b"{").expect("tear the note");
    assert!(!provisioner.is_refused(&new.id, &new.version));
    fs::write(&note, written).expect("the note again");
    // A later success of the same pack removes it.
    proof.now(Proof::Works);
    apply_the_first_run_set(&harness, &provisioner);
    assert!(!note.exists());
}

/// A source that hangs, either before it answers or in the body, until the test
/// drops the other end.
struct Hanging {
    in_body: bool,
    reached: Mutex<std::sync::mpsc::Sender<()>>,
    release: Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
}

struct HangingBody(Arc<Mutex<std::sync::mpsc::Receiver<()>>>);

impl std::io::Read for HangingBody {
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        let _ = self.0.lock().expect("release").recv();
        Ok(0)
    }
}

impl HttpTransport for Hanging {
    fn get(&self, _url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
        self.reached
            .lock()
            .expect("reached")
            .send(())
            .expect("told");
        if !self.in_body {
            let _ = self.release.lock().expect("release").recv();
        }
        let mut response = GetResponse::from_bytes(200, Vec::new());
        response.body = Box::new(HangingBody(Arc::clone(&self.release)));
        Ok(response)
    }
}

/// A provisioner of the harness that asks `transport` and waits with `sleeper`.
fn provisioner_over(
    harness: &Harness,
    transport: Arc<dyn HttpTransport>,
    sleeper: Arc<dyn Sleeper>,
) -> Provisioner {
    let config = ProvisionConfig::new(harness.directory.path(), BASE, APP_VERSION, "stable");
    Provisioner::open(config, transport, harness.clock.clone())
        .expect("the provisioner opens")
        .with_test_manifest(harness.verified())
        .with_free_space_probe(harness.free_space.clone())
        .with_sleeper(sleeper)
}

// SPEC-0013-R50: an action of the user ends a download that runs by itself, also
// while the source hangs.
#[test]
fn a_hanging_download_ends_with_the_token() {
    for in_body in [false, true] {
        let harness = Harness::new();
        let (reached, at_source) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel();
        let provisioner = provisioner_over(
            &harness,
            Arc::new(Hanging {
                in_body,
                reached: Mutex::new(reached),
                release: Arc::new(Mutex::new(held)),
            }),
            harness.sleeper.clone(),
        );
        let plan = harness.plan(&provisioner).expect("plan");
        let cancel = CancelToken::new();
        let (done, ended) = std::sync::mpsc::channel();
        let apply = {
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                let result = provisioner.apply_cancellable(&plan, &(), &cancel);
                done.send(()).expect("told");
                result
            })
        };
        at_source
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the request");

        cancel.cancel();

        ended
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the apply ends while the source hangs");
        drop(release);
        let error = apply.join().expect("apply").expect_err("cancelled");
        assert_eq!(
            error.kind(),
            ProvisionErrorKind::Cancelled,
            "body {in_body}"
        );
    }
}

// SPEC-0013-R50
#[test]
fn a_set_token_allows_no_request() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    let plan = harness.plan(&provisioner).expect("plan");
    let cancel = CancelToken::new();
    cancel.cancel();

    let error = provisioner
        .apply_cancellable(&plan, &(), &cancel)
        .expect_err("cancelled");

    assert_eq!(error.kind(), ProvisionErrorKind::Cancelled);
    assert!(harness.requests().is_empty());
}

// SPEC-0013-R50
#[test]
fn the_token_ends_the_wait_between_two_tries() {
    struct Offline(std::sync::atomic::AtomicUsize);
    impl HttpTransport for Offline {
        fn get(&self, _url: &str, _request: GetRequest) -> Result<GetResponse, TransportError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(TransportError::Offline)
        }
    }
    /// Sets the token in its first wait, and counts the waits.
    struct Cancelling(CancelToken, std::sync::atomic::AtomicUsize);
    impl Sleeper for Cancelling {
        fn sleep(&self, _delay: std::time::Duration) {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.0.cancel();
        }
    }
    let harness = Harness::new();
    let cancel = CancelToken::new();
    let source = Arc::new(Offline(std::sync::atomic::AtomicUsize::new(0)));
    let sleeper = Arc::new(Cancelling(
        cancel.clone(),
        std::sync::atomic::AtomicUsize::new(0),
    ));
    // One download at a time: with more, each of them asks once or not at all.
    let mut config = ProvisionConfig::new(harness.directory.path(), BASE, APP_VERSION, "stable");
    config.tuning.max_concurrency = 1;
    let provisioner = Provisioner::open(config, source.clone(), harness.clock.clone())
        .expect("the provisioner opens")
        .with_test_manifest(harness.verified())
        .with_free_space_probe(harness.free_space.clone())
        .with_sleeper(sleeper.clone());
    let plan = harness.plan(&provisioner).expect("plan");

    let error = provisioner
        .apply_cancellable(&plan, &(), &cancel)
        .expect_err("cancelled");

    assert_eq!(error.kind(), ProvisionErrorKind::Cancelled);
    assert_eq!(source.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(sleeper.1.load(std::sync::atomic::Ordering::SeqCst), 1);
}

// SPEC-0013-R50: once every file is verified, the change is made.
#[test]
fn a_token_that_is_set_during_the_proof_ends_nothing() {
    struct Cancelling(CancelToken);
    impl OcrPackProof for Cancelling {
        fn check(&self, _new: &Path, _installed: &Path) -> Proof {
            self.0.cancel();
            Proof::Works
        }
    }
    let mut harness = Harness::new();
    let proof = ScriptedProof::answering(Proof::Works);
    let (_, new, provisioner) = an_update_of_the_ocr_pack(&mut harness, &proof);
    let cancel = CancelToken::new();
    provisioner.set_ocr_pack_proof(Arc::new(Cancelling(cancel.clone())));
    let plan = harness.plan(&provisioner).expect("plan");

    provisioner
        .apply_cancellable(&plan, &(), &cancel)
        .expect("apply");

    assert!(cancel.is_cancelled());
    assert_eq!(recorded_ocr_pack(&harness), vec![new.id]);
}

#[test]
fn instance_lock_recovers_from_unheld_leftover_file_and_blocks_live_holder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AssetPaths::new(dir.path());
    paths.ensure_layout().expect("layout");
    // Simulate a process crash that left a fresh OS-locked file behind (no live holder).
    fs::write(paths.lock_path(), "9999999999 pid=42\n").expect("write leftover lock");
    let held = InstanceLock::acquire(&paths, 1_000)
        .expect("unheld leftover lock file must not cause a 24h lockout");
    // A second concurrent acquire while `held` is alive must return Busy.
    assert!(matches!(
        InstanceLock::acquire(&paths, 1_000),
        Err(ProvisionError::Busy)
    ));
    drop(held);
    // Once dropped, acquisition succeeds again.
    let _again = InstanceLock::acquire(&paths, 1_000).expect("reacquire after drop");
}

#[test]
fn repair_error_restores_capabilities_instead_of_leaving_provisioning() {
    let harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    provisioner.set_semantic_parity(SemanticParity::Passed);
    assert_eq!(
        provisioner.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Ready
    );
    let embedder = harness.asset("embed/example-multilingual/2026.12");
    let onnx = harness.destination(&embedder, FileRole::Onnx);
    corrupt(&onnx);
    harness.transport.insert(
        crate::download::asset_url(BASE, &embedder.files[1].sha256),
        b"bad",
    );
    let _ = provisioner
        .repair(harness.sink.as_ref())
        .expect_err("corrupt download fails repair");
    assert_ne!(
        provisioner.capabilities().state(CapabilityKind::Semantic),
        &CapabilityState::Provisioning,
        "failed repair must not leave capability stuck in Provisioning"
    );
}

/// A provisioner that keeps the folder of `old`, so a test can read it after an
/// apply.
fn keeping(harness: &Harness, old: &AssetEntry) -> Provisioner {
    harness
        .provisioner()
        .with_retention(Arc::new(LiveRetention {
            asset: old.id.clone(),
            version: old.version.clone(),
        }))
}

fn requested_since(harness: &Harness, before: usize) -> Vec<String> {
    let mut urls: Vec<String> = harness.requests()[before..]
        .iter()
        .map(|request| request.url.clone())
        .collect();
    urls.sort();
    urls
}

fn url_of(asset: &AssetEntry, role: FileRole) -> String {
    let file = asset.files.iter().find(|file| file.role == role);
    crate::download::asset_url(BASE, &file.expect("role present").sha256)
}

fn size_of(asset: &AssetEntry, role: FileRole) -> u64 {
    let file = asset.files.iter().find(|file| file.role == role);
    file.expect("role present").bytes
}

// SPEC-0013-R51
#[test]
fn an_unchanged_file_is_taken_from_the_installed_pack() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.renew_embedder("2027.01");
    let new = harness.asset("embed/example-multilingual/2027.01");
    let provisioner = keeping(&harness, &old);
    let plan = harness.plan(&provisioner).expect("plan");
    let before = harness.requests().len();
    harness.sink.clear();

    let outcome = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply");

    assert_eq!(
        requested_since(&harness, before),
        vec![url_of(&new, FileRole::ModelJson)]
    );
    let downloaded = size_of(&new, FileRole::ModelJson);
    assert_eq!(outcome.bytes_downloaded, downloaded);
    assert_eq!(
        harness.sink.named("asset_download_started"),
        vec![ProvisionEvent::AssetDownloadStarted {
            id: new.id.clone(),
            bytes: downloaded,
        }]
    );
    assert_eq!(
        harness.sink.named("asset_download_progress").last(),
        Some(&ProvisionEvent::AssetDownloadProgress {
            id: new.id.clone(),
            received: downloaded,
            total: downloaded,
        })
    );
    for file in &new.files {
        let path = harness.destination(&new, file.role);
        assert!(crate::cache::file_matches(&path, file.bytes, &file.sha256));
    }
    assert_eq!(
        fs::read(harness.destination(&old, FileRole::Onnx)).expect("the old file stays"),
        payload(6_000, 2)
    );
    let scratch = harness.paths().tmp_file(&new, FileRole::Onnx);
    assert!(!scratch.with_extension("taken").exists());
}

// SPEC-0013-R51
#[test]
fn a_damaged_unchanged_file_is_downloaded() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.renew_embedder("2027.01");
    let new = harness.asset("embed/example-multilingual/2027.01");
    let installed = harness.destination(&old, FileRole::Onnx);
    corrupt(&installed);
    let damaged = fs::read(&installed).expect("the damaged file");
    let provisioner = keeping(&harness, &old);
    let plan = harness.plan(&provisioner).expect("plan");
    let before = harness.requests().len();

    let outcome = provisioner
        .apply(&plan, harness.sink.as_ref())
        .expect("apply");

    let mut expected = vec![
        url_of(&new, FileRole::ModelJson),
        url_of(&new, FileRole::Onnx),
    ];
    expected.sort();
    assert_eq!(requested_since(&harness, before), expected);
    assert_eq!(
        outcome.bytes_downloaded,
        size_of(&new, FileRole::ModelJson) + size_of(&new, FileRole::Onnx)
    );
    for file in &new.files {
        let path = harness.destination(&new, file.role);
        assert!(crate::cache::file_matches(&path, file.bytes, &file.sha256));
    }
    assert_eq!(
        fs::read(&installed).expect("the old file stays"),
        damaged,
        "the installed file was not written to"
    );
    let scratch = harness.paths().tmp_file(&new, FileRole::Onnx);
    assert!(!scratch.with_extension("taken").exists());
}

// SPEC-0013-R51
#[test]
fn the_plan_counts_only_what_has_to_be_downloaded() {
    let mut harness = Harness::new();
    let provisioner = harness.provisioner();
    install_everything(&harness, &provisioner);
    // The damaged file of a pack is no source for itself.
    let current = harness.asset("embed/example-multilingual/2026.12");
    let onnx = harness.destination(&current, FileRole::Onnx);
    corrupt(&onnx);
    assert_eq!(
        harness.plan(&provisioner).expect("plan").required_bytes,
        size_of(&current, FileRole::Onnx)
    );
    // Whole again: this turns the same bytes.
    corrupt(&onnx);

    harness.renew_embedder("2027.01");
    let new = harness.asset("embed/example-multilingual/2027.01");
    let rest = size_of(&new, FileRole::ModelJson);
    harness
        .free_space
        .set(ProvisionTuning::default().free_space_margin_bytes + rest);
    let provisioner = harness.provisioner();

    let plan = harness.plan(&provisioner).expect("room for the rest");
    assert_eq!(plan.required_bytes, rest);
    assert_eq!(plan.to_download, vec![new]);
    let optional = provisioner
        .plan_optional_pack(
            &harness.verified(),
            &harness.profile(),
            AssetClass::EmbeddingModel,
            "cpu",
        )
        .expect("room for the rest");
    assert_eq!(optional.required_bytes, rest);
}

/// An installation of the harness's set whose text pack the next build replaces
/// by one with the same model: the old entry, the new one, and that build.
fn an_old_text_pack(harness: &mut Harness) -> (AssetEntry, AssetEntry, Provisioner) {
    install_everything(harness, &harness.provisioner());
    let old = harness.renew_embedder("2027.01");
    let new = harness.asset("embed/example-multilingual/2027.01");
    let provisioner = harness.provisioner_replacing(&old);
    (old, new, provisioner)
}

fn renew(harness: &Harness, provisioner: &Provisioner) -> Result<ProvisionOutcome, ProvisionError> {
    provisioner.renew_text_pack(&harness.profile(), &CancelToken::new())
}

fn shown_plan(harness: &Harness, provisioner: &Provisioner) -> ProvisionPlan {
    provisioner
        .plan_to_show(&harness.verified(), &harness.profile())
        .expect("the plan to show")
}

fn planned_ids(assets: &[AssetEntry]) -> Vec<AssetId> {
    let mut ids: Vec<AssetId> = assets.iter().map(|asset| asset.id.clone()).collect();
    ids.sort();
    ids
}

// SPEC-0013-R52
#[test]
fn the_shown_plan_counts_a_replaced_text_pack_as_installed() {
    let mut harness = Harness::new();
    let (_, new, provisioner) = an_old_text_pack(&mut harness);
    harness.free_space.set(0);

    let shown = shown_plan(&harness, &provisioner);

    assert!(shown.to_download.is_empty());
    assert!(planned_ids(&shown.already_valid).contains(&new.id));
    assert_eq!(shown.required_bytes, 0);
    // The plan to apply still has it.
    harness.free_space.set(PLENTY);
    let plan = harness.plan(&provisioner).expect("plan");
    assert_eq!(planned_ids(&plan.to_download), vec![new.id]);
}

// SPEC-0013-R52
#[test]
fn two_replaced_packs_show_no_card() {
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old_text = harness.renew_embedder("2027.01");
    let old_ocr = harness.replace_ocr_pack();
    let provisioner = harness
        .provisioner()
        .with_replaced_packs(vec![old_text, old_ocr]);
    provisioner.load_manifest().expect("trusted");

    let shown = shown_plan(&harness, &provisioner);

    assert!(shown.to_download.is_empty(), "{:?}", shown.to_download);
    assert_eq!(shown.already_valid.len(), 3);
}

// SPEC-0013-R52
#[test]
fn a_replaced_text_pack_with_a_missing_file_is_offered_again() {
    for gone in [true, false] {
        let mut harness = Harness::new();
        let (old, new, provisioner) = an_old_text_pack(&mut harness);
        let onnx = harness.destination(&old, FileRole::Onnx);
        if gone {
            fs::remove_file(&onnx).expect("lose the file");
        } else {
            fs::write(&onnx, b"short").expect("another size");
        }

        let shown = shown_plan(&harness, &provisioner);

        assert_eq!(planned_ids(&shown.to_download), vec![new.id]);
    }
}

// SPEC-0013-R52
#[test]
fn the_folder_of_a_replaced_text_pack_stays_until_the_next_start() {
    let mut harness = Harness::new();
    let (old, new, provisioner) = an_old_text_pack(&mut harness);
    let before = harness.requests().len();
    harness.sink.clear();

    let outcome = renew(&harness, &provisioner).expect("renewed");

    assert_eq!(outcome.installed, vec![new.id.clone()]);
    assert_eq!(
        requested_since(&harness, before),
        vec![url_of(&new, FileRole::ModelJson)]
    );
    assert!(harness.sink.events().is_empty(), "nothing is shown");
    let installed = provisioner.installed_set();
    assert!(installed.asset(&new.id).is_some());
    assert!(installed.asset(&old.id).is_none());
    assert!(harness.destination(&old, FileRole::Onnx).is_file());
    assert!(harness.destination(&old, FileRole::ModelJson).is_file());

    let opened = harness.version_dir(&new);
    harness
        .provisioner_replacing(&old)
        .sweep_left_packs(Some(&opened));

    assert!(!harness.version_dir(&old).exists());
    for file in &new.files {
        let path = harness.destination(&new, file.role);
        assert!(crate::cache::file_matches(&path, file.bytes, &file.sha256));
    }
}

// SPEC-0013-R52
#[test]
fn a_late_sweep_keeps_the_text_folder_in_use() {
    let mut harness = Harness::new();
    let (old, new, provisioner) = an_old_text_pack(&mut harness);
    renew(&harness, &provisioner).expect("renewed");
    let opened = harness.version_dir(&old);

    harness
        .provisioner_replacing(&old)
        .sweep_left_packs(Some(&opened));
    assert!(harness.destination(&old, FileRole::Onnx).is_file());

    // A record that names no text pack removes none.
    harness.tear_metadata();
    harness.provisioner_replacing(&old).sweep_left_packs(None);
    assert!(harness.destination(&old, FileRole::Onnx).is_file());
    assert!(harness.destination(&new, FileRole::Onnx).is_file());
}

// SPEC-0013-R52
#[test]
fn repair_fetches_the_files_that_the_manifest_still_names() {
    let mut harness = Harness::new();
    let (old, new, provisioner) = an_old_text_pack(&mut harness);
    let onnx = harness.destination(&old, FileRole::Onnx);
    let model_json = harness.destination(&old, FileRole::ModelJson);
    corrupt(&onnx);
    corrupt(&model_json);
    let onnx_bytes = size_of(&old, FileRole::Onnx);
    let before = harness.requests().len();
    harness.sink.clear();

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");

    assert_eq!(
        requested_since(&harness, before),
        vec![url_of(&new, FileRole::Onnx)]
    );
    assert_eq!(
        harness.sink.named("download_planned"),
        vec![ProvisionEvent::DownloadPlanned { bytes: onnx_bytes }]
    );
    assert_eq!(outcome.bytes_downloaded, onnx_bytes);
    assert_eq!(fs::read(&onnx).expect("mended"), payload(6_000, 2));
    assert!(outcome.assets.contains(&(
        old.id.clone(),
        AssetRepair::Failed {
            reason: CapabilityFailure::RepairRequired(old.id.clone()),
        }
    )));
    assert_eq!(
        outcome.offer,
        Some(RepairOffer {
            asset: new.id.clone(),
            failure: CapabilityFailure::RepairRequired(new.id.clone()),
        })
    );

    // Only a file that the manifest names is damaged now.
    let entry = old
        .files
        .iter()
        .find(|file| file.role == FileRole::ModelJson);
    let body = harness
        .body(&entry.expect("model.json").path)
        .expect("old bytes");
    fs::write(&model_json, body).expect("put it back");
    corrupt(&onnx);

    let outcome = provisioner.repair(harness.sink.as_ref()).expect("repair");

    assert!(outcome.assets.contains(&(
        old.id.clone(),
        AssetRepair::Repaired {
            files: 1,
            bytes: onnx_bytes,
        }
    )));
    assert!(outcome.offer.is_none());
    assert_eq!(fs::read(&onnx).expect("mended"), payload(6_000, 2));
    assert!(provisioner.installed_set().asset(&old.id).is_some());
    assert!(!harness.version_dir(&new).exists());
}

// SPEC-0013-R52
#[test]
fn a_renewal_is_due_only_for_the_same_model() {
    let mut harness = Harness::new();
    let (_, _, provisioner) = an_old_text_pack(&mut harness);
    assert!(provisioner.text_renewal_due());

    // The build does not list the installed pack as replaced.
    let unlisted = harness.provisioner();
    unlisted.load_manifest().expect("trusted");
    assert!(!unlisted.text_renewal_due());

    // Another ONNX file is another model.
    let mut harness = Harness::new();
    install_everything(&harness, &harness.provisioner());
    let old = harness.asset("embed/example-multilingual/2026.12");
    let new = harness.bump_embedder("2027.01");
    let other = harness.provisioner_replacing(&old);
    assert!(!other.text_renewal_due());
    let requests = harness.requests().len();
    let outcome = renew(&harness, &other).expect("nothing to do");
    assert!(outcome.installed.is_empty());
    assert_eq!(harness.requests().len(), requests);
    assert!(other.installed_set().asset(&old.id).is_some());
    assert_eq!(
        planned_ids(&shown_plan(&harness, &other).to_download),
        vec![new.id]
    );

    // No text pack is installed.
    let mut harness = Harness::new();
    let old = harness.renew_embedder("2027.01");
    let empty = harness.provisioner_replacing(&old);
    assert!(!empty.text_renewal_due());
    assert!(
        renew(&harness, &empty)
            .expect("nothing")
            .installed
            .is_empty()
    );
    assert!(harness.requests().is_empty());
}

// SPEC-0013-R52
#[test]
fn a_damaged_text_pack_is_not_renewed() {
    for gone in [false, true] {
        let mut harness = Harness::new();
        let (old, new, provisioner) = an_old_text_pack(&mut harness);
        let onnx = harness.destination(&old, FileRole::Onnx);
        if gone {
            fs::remove_file(&onnx).expect("lose the file");
        } else {
            corrupt(&onnx);
        }
        let damaged = fs::read(&onnx).ok();
        let record = provisioner.installed_set();
        let requests = harness.requests().len();

        let error = renew(&harness, &provisioner).expect_err("not renewed");

        assert!(
            matches!(
                &error,
                ProvisionError::ChecksumMismatch { asset, role }
                    if *asset == new.id && *role == FileRole::Onnx
            ),
            "{error:?}"
        );
        assert_eq!(harness.requests().len(), requests, "no request");
        assert_eq!(provisioner.installed_set(), record);
        assert_eq!(fs::read(&onnx).ok(), damaged);
        assert!(harness.destination(&old, FileRole::ModelJson).is_file());
    }
}

// SPEC-0013-R52, R48: a torn record is rebuilt with a text pack, with both
// folders on disk and with the old one only, and nothing is downloaded.
#[test]
fn a_rebuild_finds_a_text_pack() {
    for both in [true, false] {
        let mut harness = Harness::new();
        let (old, new, provisioner) = an_old_text_pack(&mut harness);
        if both {
            renew(&harness, &provisioner).expect("renewed");
        }
        harness.tear_metadata();
        let requests = harness.requests().len();
        let restarted = harness.provisioner_replacing(&old);

        let rebuilt = restarted.rebuild_from_cache().expect("rebuild");

        assert!(rebuilt.asset(&old.id).is_some());
        assert!(rebuilt.asset(&new.id).is_none());
        assert!(restarted.text_renewal_due());
        if both {
            renew(&harness, &restarted).expect("recorded again");
            assert!(restarted.installed_set().asset(&new.id).is_some());
        }
        assert_eq!(harness.requests().len(), requests, "no request");
    }
}
