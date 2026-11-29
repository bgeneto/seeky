# SPEC-0012 — Execution providers and NPU acceleration

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.1 |
| Owner | Maintainer (draft written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 5 — WP-5.1, WP-5.2, WP-5.3, WP-5.4, WP-5.5, WP-5.6, WP-5.7 |
| Crates touched | `seeky-core` (public types), `seeky-infer` (provider layer), `seeky-engine` (event forwarding only); `tools/model-export` and `tools/seeky-bench` report the numbers, never ship |
| Governing docs | vision P1, P2, P4, P8; [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md), [ADR-0019](../adr/0019-single-inference-engine.md), [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md), [ADR-0022](../adr/0022-permissive-license-gate.md); [`architecture/inference-and-models.md`](../architecture/inference-and-models.md) §2–§3, §7; [`architecture/overview.md`](../architecture/overview.md) §4; SPEC-0005 §4.1–§4.4, SPEC-0006 §4.3 |
| Benchmark gates | R3, R6, S5 (methodology §5); NPU vector parity (SPEC-0005 §4.1 thresholds, kill criterion K3); new-engine margin for the native OpenVINO path (methodology §8.6) |

> **Draft.** Written to the [template](_template.md); **not Accepted**. No work
> package may start until an independent acceptance reviewer records its verdict
> in the PR ([ADR-0029](../adr/0029-autonomous-agent-operation.md) §4 step 2).
> Implementation evidence cited here (the WP-0.6 gate report) is *why* the
> default is conservative; it is not a substitute for this spec's gates.

## 1. Problem and goal

SPEC-0005 §4.2 already ships the provider *vocabulary*
(`ProviderKind`, `ProviderPolicy::Auto`, `SessionConfig`,
`ActiveModelDescriptor.provider`) and `seeky-infer` loads ONNX Runtime from an
explicit path. What is missing is the **policy and the lifecycle**: which
provider runs a given model component for a given workload, how that answer is
measured rather than assumed, what happens when hardware, a driver, or an EP
library changes, and how an NPU is reached with parity and fallback without ever
breaking search. Today `Auto` is CPU-only by construction (SPEC-0005 §4.2
comment) and the PoC CUDA path is still the implicit "accelerated" default in
the surrounding documents.

This matters for the principles, not for a percentage: P1 says no GPU may ever
be required, P2 says acceleration is reached through ONNX Runtime execution
providers with CPU parity and fallback, and P4 says every latency claim is
measured. A fixed "GPU → NPU → CPU" ladder would satisfice all three on paper
and violate them in practice — the WP-0.6 gate report shows the Intel NPU
reaching the graph but failing the embedder parity tolerance on the current
driver stack (`docs/benchmarks/results/2026-11-27-ort-gate/summary.md`, K3), and
batch-1 query latency on a discrete GPU is often worse than on CPU. The only
honest policy is the one ADR-0025 states: **the provider is chosen
automatically from local measurements; the model is never chosen
automatically.**

Done, for the user, means search behaves identically before and after an
accelerator appears or vanishes, and the app says which provider is active and
why. Done, for the engine, means a hardware-free test suite proves selection,
parity gating, fallback, buckets, cache invalidation, and privacy, while
`hw-tests`-gated tests and committed reports prove the same code on real NPU
silicon.

## 2. Scope

- **In:** the provider layer in `seeky-infer` (`ProviderKind` → concrete EP
  loading, availability probing, parity-on-load, measured per-workload
  selection, power policy, CPU fallback, compiled-model and measurement caches,
  shape-bucket dispatch); the public provider types and typed provider events in
  `seeky-core`; the shared provider contract that WP-5.3/WP-5.4/WP-5.5/WP-5.6
  instantiate; the WP-5.2 Intel NPU bake-off and the fate of the PoC native
  OpenVINO path; the WP-5.7 freeze of the CUDA path; the R3/R6/S5 accounting of
  an accelerator being active.
- **Out:**
  - the model manifest, its variant/parity schema, and the inference traits —
    SPEC-0005 §4.1–§4.4 own them; this spec *reads* them and adds no field to
    `model.json` v1 (see §5.12 and §7 Q1);
  - session isolation, batching, and governor thread policy — SPEC-0005 §4.3
    and SPEC-0007 own them; `GovernorHint` is consumed, not redefined;
  - index generations, `parity_group` semantics, and vector-space keys —
    SPEC-0006 §4.3 owns them;
  - writing vectors — the single store writer owns that; a provider without a
    `parity_group` still cannot write (SPEC-0006-R32);
  - the GPU **quality tier** models and any GPU asset pack (ADR-0025 item 6,
    post-1.0), and any GPU runtime download (ADR-0016 §3);
  - provider UI (labels, the provider override control, diagnostics) —
    SPEC-0014 / WP-7.6;
  - OS-level power management beyond the `PowerState` input this spec consumes;
  - clean-machine and multi-device validation — WP-6.6 (SPEC-0013) and the
    hardware lanes.

## 3. Requirements (EARS)

Status: `Open` → `Implemented (WP-5.x)` → `Verified` (gate passed, report
linked). No requirement of this spec is implemented by an earlier work package.

### 3.1 WP-5.1 — provider abstraction, detection, selection, fallback

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R1 | The engine shall identify every accelerator by a `ProviderId { kind: ProviderKind, supplier: EpSupplier, device_index: u8 }` in `seeky-core`, where `kind` reuses SPEC-0005 §4.1's `ProviderKind` unchanged, and no type outside `seeky-infer` shall expose an ONNX Runtime type; the manifest's `providers` list shall keep naming only `ProviderKind` values. | unit `provider_id_is_ordered_and_hashable`; inspection `no_ort_type_crosses_seeky_infer`; `cargo tree` check | Open |
| SPEC-0012-R2 | The engine shall load the ONNX Runtime core library and every EP library only from an absolute path inside the app-controlled asset cache (SPEC-0005-R6), and shall never read, set, or mutate `PATH`, `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH`; a candidate library path outside that cache shall be rejected with `InvalidLibraryPath` before any `dlopen`. | unit `ep_library_loads_from_asset_cache_only`; unit `provider_init_never_mutates_process_environment`; unit `library_path_outside_asset_cache_is_rejected` | Open |
| SPEC-0012-R3 | When the engine starts, it shall probe a `HardwareProfile` (OS, architecture, CPU feature flags, each NPU's vendor/device/driver version, each GPU's vendor, and AC-or-battery state) with fixed upper bounds, in-process, without reading a user file and without network I/O; a probe that fails or times out shall yield an `Unknown` field rather than abort startup, and the profile shall contain no user path, host name, serial number, or account identifier. | unit `hardware_probe_failure_is_isolated_per_field`; unit `hardware_probe_has_no_file_or_network_access`; unit `hardware_profile_contains_no_identifiers`; property `hardware_profile_roundtrips` | Open |
| SPEC-0012-R4 | While no measurement record exists for a (model revision, variant, provider, device, driver version) tuple, `ProviderPolicy::Auto` shall behave exactly as CPU-only; when records exist, `Auto` shall select, **per workload** (`Query`, `Indexing`), the eligible provider with the best measured workload metric, where eligible means provisioned, present, parity-validated (§3.1 R6), permitted by the power policy (§3.1 R9), and better than CPU by at least `providers.auto_min_improvement`; selection shall never use a fixed provider order. | unit `auto_is_cpu_only_without_measurements`; property `auto_never_selects_a_slower_provider_than_cpu`; unit `auto_selection_is_per_workload` | Open |
| SPEC-0012-R5 | When a model component is first loaded for a workload, the engine shall measure each candidate provider for that workload, persist one record per tuple (provider identity, device, driver version, workload metric, energy sample or `Unavailable`, timestamp, schema version) in the asset cache, reuse the record on later loads, and invalidate it when any tuple element changes; measuring shall be bounded per candidate (`providers.max_measurement_ms`) and shall never run on the query thread. | unit `measurement_record_is_keyed_by_tuple`; unit `measurement_runs_once_per_tuple`; unit `measurement_invalidated_by_driver_change`; unit `measurement_timeout_marks_candidate_unmeasured`; unit `measurement_never_blocks_query_thread` | Open |
| SPEC-0012-R6 | Before a provider serves any workload for a model component, the engine shall run that component's manifest parity vectors (SPEC-0005 §4.1 `parity`) against the CPU reference and enable the provider only when the measured value meets `load_check_tolerance`; a failure shall disable that provider for that (component, model revision, driver) only, emit `ProviderEvent::ParityRejected` and `InferEvent::ProviderFallback { reason: ParityFailed }`, and leave every other provider and model unaffected. | unit `parity_on_load_rejects_out_of_tolerance_provider`; unit `parity_failure_is_scoped_to_component_and_driver`; unit `parity_vectors_are_read_from_the_verified_manifest`; `hw-tests` `npu_parity_gate_on_real_device` | Open |
| SPEC-0012-R7 | If a provider fails to load, fails parity, or fails at runtime, then the engine shall serve the affected workload on CPU within the same call, deliver all-or-nothing results for that call (a failed micro-batch is redone on CPU, never partially returned), emit exactly one `ProviderFallback` per (component, provider, reason) per process, and never propagate the accelerator failure to the caller as a search error. | unit `load_failure_falls_back_to_cpu`; unit `runtime_failure_mid_batch_is_all_or_nothing`; unit `fallback_event_is_emitted_once_per_tuple`; integration `search_succeeds_when_every_accelerator_fails` | Open |
| SPEC-0012-R8 | When `ProviderPolicy::Explicit(kind)` is set, the engine shall use that provider for every workload, fall back to CPU with a `ProviderFallback` event when it is unavailable or fails, and, for `Explicit(Cpu)`, use no accelerator at all; the shipped default shall remain `Auto`. | unit `explicit_provider_is_honoured`; unit `explicit_unavailable_provider_falls_back_to_cpu`; unit `explicit_cpu_disables_every_accelerator`; unit `default_policy_is_auto` | Open |
| SPEC-0012-R9 | While the governor is in its default mode, provider selection shall never pick a discrete GPU for `Indexing` and, on battery, shall prefer the most energy-efficient eligible provider for that workload; while in `full_speed`, `Indexing` may pick a provisioned discrete GPU on AC power; `Query` selection shall ignore the power policy in every mode, and losing AC power during `full_speed` shall return indexing to the default policy without user action. | unit `default_mode_never_selects_discrete_gpu_for_indexing`; unit `battery_prefers_lower_energy_provider`; unit `full_speed_may_select_discrete_gpu_for_indexing`; unit `query_selection_ignores_power_state`; unit `ac_loss_returns_to_default_policy` | Open |
| SPEC-0012-R10 | Detecting accelerator hardware shall never download an asset, change the active model or variant, start an index build, or change ranked output; at most one dismissible, non-repeating GPU-tier offer may be raised, and its state shall be recorded locally in settings. | unit `hardware_detection_triggers_no_download_or_reindex`; unit `gpu_tier_offer_is_raised_at_most_once`; integration `ranked_output_is_unchanged_by_hardware_presence` | Open |
| SPEC-0012-R11 | The engine shall report provider state only through typed events (`HardwareDetected`, `ProviderSelected`, `ProviderMeasured`, `ProviderFallback`, `ParityRejected`, `CompiledCacheMiss`, `CompiledCacheHit`, `ProviderRefused`), each carrying public identifiers (model ID, revision, component, variant ID, provider, reason) and never a file path, user name, document content, query text, or score; the provider layer shall contain no network client and no telemetry sink. | unit `provider_events_serialize_without_paths_or_content`; unit `provider_event_set_is_closed_and_versioned`; inspection `seeky_infer_has_no_network_dependency` | Open |
| SPEC-0012-R12 | When the provider policy changes, the engine shall apply it to sessions created afterwards without a restart, and shall not change the active model, variant, `parity_group`, `space_key`, index generation, or the ranked output beyond the manifest parity tolerance. | integration `policy_change_applies_to_new_sessions`; integration `provider_change_does_not_change_space_recipe`; integration `provider_change_keeps_ranked_output_within_parity_tolerance` | Open |
| SPEC-0012-R13 | While a provider is loading, compiling, or being measured, the engine shall serve every query on the already-ready provider (CPU at minimum) without waiting for that work to finish, and shall not hold the query session mutex across provider work. | unit `query_during_cold_compile_is_served_by_cpu`; unit `provider_work_never_holds_query_session_mutex` | Open |
| SPEC-0012-R14 | For a fixed hardware profile, measurement table, power state, and policy, provider selection shall be a pure, total, and deterministic function: repeated evaluations shall return the same `ProviderId`, ties shall be broken by lower measured energy and then by CPU, and no input shall produce a panic or an empty selection. | property `selection_is_total_and_deterministic`; property `selection_never_panics_on_arbitrary_tables`; unit `tie_prefers_lower_energy_then_cpu` | Open |

### 3.2 WP-5.2 — Intel NPU through the OpenVINO EP, and the native-OpenVINO comparison

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R15 | Where an Intel NPU with a supported driver is present and the active manifest variant declares `providers: ["openvino"]` with `cacheable_compiled_blob`, the engine shall load the OpenVINO EP from the asset cache, compile the graph off the query thread under a bounded timeout, serve the first calls on CPU until compilation completes, and cache the compiled blob under `cache/ort/<model-revision>/<variant>/<device>/<driver>/` so a later cold start loads the blob instead of recompiling. | unit `openvino_ep_loads_from_asset_cache`; unit `compiled_blob_cache_hit_skips_compilation`; unit `compile_timeout_falls_back_to_cpu_and_retries_later`; `hw-tests` `intel_npu_compiled_blob_survives_restart` | Open |
| SPEC-0012-R16 | When the active variant declares `ShapeMode::StaticBuckets`, the engine shall pad every batch to the smallest declared bucket that fits, never pad into a non-declared shape, never silently truncate tokens, and reject an input that exceeds the largest declared bucket with a typed error rather than a truncated embedding; the bucket choice shall be a pure function. | unit `bucket_choice_is_smallest_fitting`; property `bucket_is_never_smaller_than_the_input`; unit `oversized_input_is_rejected_not_truncated`; unit `padding_never_reaches_the_model_unpadded` | Open |
| SPEC-0012-R17 | A provider variant shall be allowed to embed for an index generation only when it meets the active manifest's parity thresholds (currently `min_mean_cosine` 0.99 and `min_neighbor_recall_at_100` 0.98, SPEC-0005 §4.1) against the CPU reference on the committed parity vectors; the Intel NPU gate result shall be reported per graph and per bucket actually exercised, and a graph that is not exercised shall not be reported as passing. | gate NPU parity (report, §6.2); `hw-tests` `intel_npu_embedder_parity_meets_manifest_tolerance`; unit `unexercised_bucket_is_not_reported_as_passing` | Open |
| SPEC-0012-R18 | If the WP-5.2 report does not show the native OpenVINO API beating the OpenVINO EP by the methodology §8.6 margin on the same graph, device, and driver, then the workspace shall contain no native OpenVINO dependency, no bundled OpenVINO IR asset, and no LFS rule for one; the outcome shall be recorded in an ADR that resolves ADR-0019 decision 5 and plan §13 for the Intel NPU role. | inspection `no_native_openvino_dependency_or_ir`; inspection `no_model_lfs_rule`; committed WP-5.2 report plus ADR | Open |

### 3.3 WP-5.3, WP-5.4, WP-5.5 — QNN, VitisAI, CoreML

WP-5.3–WP-5.5 instantiate the WP-5.1 contract for one vendor each; they add no
new policy. Each adds a presence predicate, a variant predicate, and a
hardware-gated parity test.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R19 | Where the platform is Windows on ARM64 with a Qualcomm Hexagon NPU and a supported driver, the engine shall accept the QNN EP from the asset cache only for variants whose `precision` is a quantized form (`int8_static_qdq` or `int8_dynamic`), and shall apply the same parity-on-load, bucket, compiled-cache, and fallback rules as R6, R7, R15, and R16. | unit `qnn_requires_arm64_and_qualcomm_npu`; unit `qnn_rejects_non_quantized_variant`; `hw-tests` `qnn_parity_on_snapdragon_x` | Open |
| SPEC-0012-R20 | Where the platform has an AMD XDNA NPU (Ryzen AI) with a supported driver, the engine shall accept the VitisAI EP from the asset cache under the same variant, parity, bucket, cache, and fallback contract as R19. | unit `vitisai_requires_amd_xdna_present`; `hw-tests` `vitisai_parity_on_ryzen_ai` | Open |
| SPEC-0012-R21 | Where the platform is macOS on Apple silicon and the active variant declares CoreML, the engine shall accept the CoreML EP from the app bundle under the same parity, bucket, cache, and fallback contract as R19, and shall not use CoreML for a variant that does not declare it. | unit `coreml_requires_macos_arm64`; unit `coreml_is_not_used_for_an_undeclared_variant`; `hw-tests` `coreml_parity_on_apple_silicon` | Open |

### 3.4 WP-5.6 — Windows ML as an EP supplier

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R22 | When an execution provider is supplied by the operating system through Windows ML, the engine shall model it as `EpSupplier::WindowsMl` over the same `ProviderKind`, apply every rule of §3.1 unchanged, keep the manifest free of a supplier value, and record the supplier in diagnostics; choosing a supplier shall not change the model, variant, `parity_group`, `space_key`, or the index generation. | unit `windows_ml_supplier_maps_to_the_same_provider_kind`; unit `supplier_choice_does_not_change_space_recipe`; unit `manifest_has_no_supplier_field`; committed WP-5.6 report plus ADR | Open |

### 3.5 WP-5.7 — CUDA freeze and removal

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R23 | The engine shall never select `ProviderKind::Cuda` under `Auto`, shall never offer it in a provider choice, shall never provision a CUDA runtime, and shall report a variant whose only declared provider is `Cuda` as unusable with `ProviderRefused` instead of loading it. | unit `auto_never_selects_cuda`; unit `cuda_only_variant_is_reported_unusable`; unit `cuda_is_not_provisionable` | Open |
| SPEC-0012-R24 | Any remaining CUDA code path shall be behind a non-default cargo feature that is absent from release builds and from the default workspace feature set, and the removal shall leave the CPU and NPU paths unchanged. | inspection `cuda_code_is_feature_gated_and_not_default`; existing CPU and NPU tests pass unchanged | Open |

### 3.6 Cross-cutting — budgets, energy, privacy

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R25 | While an accelerator is active for indexing, peak RSS on `sdc-m` shall stay within R3 (≤ 1.5 GB) and a provider that cannot meet R3 on its reference device shall not be enabled for `Indexing`; the report shall state peak RSS per provider. | gate R3 (§6.2) | Open |
| SPEC-0012-R26 | Cold start to semantic-capable with a warm compiled-model cache shall stay within R6 (≤ 3 s) for every provider the engine enables, and a provider whose warm start exceeds R6 on its reference device shall not be enabled for `Query`. | gate R6 (§6.2) | Open |
| SPEC-0012-R27 | Enabling an accelerator, and running `full_speed`, shall not push the S5 interference ratio above 1.5; queries shall still preempt indexing (ADR-0025 item 4). | gate S5 (§6.2) | Open |
| SPEC-0012-R28 | The engine shall record an energy sample per workload and provider where the platform exposes a counter, record `Unavailable` where it does not (never an estimate), and every provider report shall state energy per 1 000 passages for indexing and per 1 000 queries for query embedding. | unit `energy_is_unavailable_without_a_counter`; unit `energy_sample_schema_is_versioned`; committed reports (WP-5.2–WP-5.6) | Open |
| SPEC-0012-R29 | Every provider-layer output — events, diagnostics, measurement records, and compiled-cache keys — shall contain no document content, query text, user path, host name, or account identifier, and shall send nothing over the network. | unit `measurement_records_contain_no_user_data`; unit `compiled_cache_key_contains_only_public_identifiers`; inspection `provider_layer_has_no_network_or_telemetry`; traffic capture reviewed in WP-6.6 | Open |

## 4. Interfaces

Shapes are normative; private helper names are not. All public types live in
`seeky-core` (dependency limit unchanged: `std`, `serde`, `thiserror`,
SPEC-0001-R14); implementation lives in `seeky-infer`.

### 4.1 Provider identity and hardware profile (in `seeky-core`)

```rust
/// Reuses SPEC-0005 §4.1 `ProviderKind` unchanged: Cpu, OpenVino, Qnn, VitisAi,
/// CoreMl, Cuda. `Cuda` remains a valid manifest value but is refused (R23).
pub enum EpSupplier { Native, WindowsMl }

pub struct ProviderId {
    pub kind: ProviderKind,
    pub supplier: EpSupplier,
    pub device_index: u8, // 0 for CPU/NPU; distinguishes multiple GPUs/NPUs
}

pub enum CpuIsaLevel { Baseline, Avx2, Avx512, Avx512Vnni, Amx, Neon, NeonDotProd } // informational only

pub enum Os { Windows, MacOs, Linux, Other }
pub enum Arch { X86_64, Aarch64, Other }
pub enum NpuVendor { Intel, Qualcomm, Amd, Apple, Other }
pub enum ProbeField { Cpu, Npu, Gpu, Power }
pub enum ProbeCompleteness { Complete, Partial { missing: Vec<ProbeField> } }

pub struct CpuInfo { pub isa: CpuIsaLevel, pub physical_cores: u16, pub logical_cores: u16 }

pub struct NpuInfo {
    pub vendor: NpuVendor,          // Intel, Qualcomm, Amd, Apple, Other
    pub device_name: String,        // public device name, e.g. "Intel AI Boost"
    pub driver_version: Option<String>,
    pub device_index: u8,
}

pub struct GpuInfo { pub vendor: String, pub is_discrete: bool, pub device_index: u8 }

pub enum PowerState { Ac, Battery, Unknown }

pub struct HardwareProfile {
    pub os: Os, pub arch: Arch,
    pub cpu: CpuInfo,
    pub npus: Vec<NpuInfo>,
    pub gpus: Vec<GpuInfo>,
    pub power: PowerState,
    pub probed: ProbeCompleteness,  // Complete | Partial { missing: Vec<ProbeField> }
}
```

### 4.2 Availability, measurement, and selection

```rust
pub enum ProviderState {
    Detected,      // hardware known, EP library absent
    Provisioned,   // EP library present and hash-verified
    Loaded,        // runtime accepted the library
    ParityChecked, // manifest parity vectors passed for this component
    Measured,      // workload metric and energy recorded
    Eligible,      // every precondition met for a workload
    Refused(ProviderRefusal),
}

/// What the installed asset set and the process can currently offer.
pub struct ProviderAvailability {
    pub id: ProviderId,
    pub state: ProviderState,
    pub driver_version: Option<String>,
    pub library_bytes: u64,
}

pub enum ProviderRefusal {
    NotProvisioned, NotPresent, DriverUnsupported, ParityFailed,
    CudaFrozen, BudgetExceeded, NotFasterThanCpu, PowerPolicy, LoadFailed,
}

pub struct EnergySample { pub microjoules_per_item: Option<u64> } // None = Unavailable

pub enum WorkloadMetric {          // one variant per workload; never compared across them
    QueryLatency { p50_us: u64, p95_us: u64 },
    IndexingThroughput { items_per_second: f64 },
}

pub struct WorkloadMeasurement {
    pub provider: ProviderId,
    pub workload: Workload,          // SPEC-0005 §4.2
    pub model_revision: String,
    pub variant_id: String,
    pub driver_version: Option<String>,
    pub metric: WorkloadMetric,      // Query: p50/p95 batch-1 µs; Indexing: items/s
    pub energy: EnergySample,
    pub measured_at_unix_s: u64,
}

pub struct MeasurementTable { pub schema_version: u16, pub records: Vec<WorkloadMeasurement> }

pub struct SelectionInputs<'a> {
    pub model_revision: &'a str,
    pub variant_id: &'a str,
    pub workload: Workload,
    pub providers: &'a [ProviderAvailability],
    pub measurements: &'a MeasurementTable,
    pub power: PowerState,
    pub governor: GovernorMode,          // SPEC-0007 §4.1 owns the type; consumed here
    pub policy: ProviderPolicy,          // SPEC-0005 §4.2
    pub min_improvement: f64,            // providers.auto_min_improvement
}

pub struct Selection {                      // never empty
    pub chosen: ProviderId,
    pub refused: Vec<(ProviderId, ProviderRefusal)>,
}

/// Pure and total (R14).
pub fn select_provider(inputs: &SelectionInputs<'_>) -> Selection;
```

### 4.3 Provider events (in `seeky-core`)

`InferEvent` (SPEC-0005 §4.4) is unchanged and gains no variant. Provider-layer
observability is a separate type; `seeky-engine` forwards both to the shell
event channel.

```rust
pub enum ProviderEvent {
    HardwareDetected { profile: HardwareProfile },  // public fields only
    ProviderMeasured { measurement: WorkloadMeasurement },
    ProviderSelected { model_id: String, revision: String, component: String,
                       workload: Workload, provider: ProviderId },
    ProviderRefused  { provider: ProviderId, reason: ProviderRefusal },
    ParityRejected   { model_id: String, revision: String, component: String,
                       variant_id: String, provider: ProviderId,
                       measured: f64, required: f64 },
    CompiledCacheHit { provider: ProviderId, variant_id: String },
    CompiledCacheMiss{ provider: ProviderId, variant_id: String },
}
```

### 4.4 Provider runtime surface (inside `seeky-infer`)

```rust
pub struct OrtRuntimeConfig { /* SPEC-0005 §4.3, unchanged */ }

/// One concrete EP loaded from the asset cache. Never public outside the crate.
pub(crate) trait EpLoader: Send + Sync {
    fn id(&self) -> ProviderId;
    fn probe(&self, profile: &HardwareProfile) -> ProviderState;
    fn register(&self, session: &mut SessionBuilder) -> Result<(), ProviderError>;
    fn compiled_cache_dir(&self, key: &CompiledCacheKey) -> Option<PathBuf>;
}

pub(crate) struct CompiledCacheKey {   // public identifiers only (R29)
    pub model_revision: String, pub variant_id: String,
    pub provider: ProviderId, pub driver_version_fingerprint: Option<String>,
}
```

### 4.5 Configuration keys (defaults; each has an owner)

| Key | Default | Owner |
|---|---|---|
| `providers.policy` | `auto` (`cpu` or a provider name to override) | WP-5.1; ADR-0025 |
| `providers.auto_min_improvement` | `0.10` (10 % over CPU, provisional) | WP-5.2 + budgets ADR (§7 Q4) |
| `providers.max_measurement_ms` | `2000` per candidate | WP-5.2 |
| `providers.measure_on_first_use` | `true` | WP-5.1 |
| `providers.compiled_cache_enabled` | `true` | WP-5.2 |
| `providers.energy_reporting` | `true` | WP-5.2; ADR-0025 |

## 5. Behavior details

### 5.1 Provider lifecycle

```text
Detected ──library verified──► Provisioned ──load──► Loaded
   │                                │                  │
   │                                └──► Refused(NotProvisioned)
   │                                                   ▼
   └────────────────────────────────────────► ParityChecked ──fail──► Refused(ParityFailed)
                                                       │
                                                       ▼
                                                   Measured ──worse than CPU──► Refused(NotFasterThanCpu)
                                                       │
                                                       ▼
                                                   Eligible ──► active for a workload
```

State is per (provider, component, model revision, driver version). A refused
state is cached for the process and re-evaluated on the next start or when the
hardware profile changes.

### 5.2 Detection

Detection runs once at engine start and on an explicit diagnostics refresh. Each
probe is independent: an OS call that fails (permission, missing driver query,
timeout) marks that field `Unknown`; it never aborts startup and never downgrades
a provider from `Eligible` to `Refused` on its own. Detection reads device
enumeration APIs only. No `PATH` search, no directory listing of user folders, no
subprocess shell.

### 5.3 Selection

1. Build `ProviderAvailability` from the profile and the installed asset set.
2. Drop providers refused by policy: `Cuda` always (R23); discrete GPU for
   `Indexing` in `Default` mode; on battery, a discrete GPU for `Indexing`.
3. Drop providers without a measurement for this tuple — **this is why `Auto`
   is CPU-only until something has been measured** (R4).
4. Drop providers not better than CPU by `min_improvement`.
5. Choose the minimum by the workload metric; tie → lower energy; tie → CPU.

`Paused` (governor) means indexing does not run at all, so selection is queried
only for `Query`.

### 5.4 Measurement protocol

Warm-up on the first batch, then a fixed number of timed repetitions on synthetic
inputs derived from the manifest (bucket shapes, the manifest's `max_tokens`),
never from user documents. Metrics: `Query` → batch-1 p50/p95 in microseconds;
`Indexing` → items/s at the declared throughput batch. Bounded by
`max_measurement_ms`; timing out yields `Refused` only for that attempt and
leaves the record absent (so CPU remains the choice). Energy is sampled around
the timed window when the platform exposes a counter.

The table is written atomically (temp file + rename) into
`<app-data>/assets/cache/providers/measurements.json` and contains public
identifiers only — no path, no user name, no host name.

### 5.5 Parity on load

Parity runs through the same code path as the bake-off (manifest `parity.jsonl`,
`load_check_tolerance`, `ParityMetric`), compares against the CPU reference
outputs stored in the vectors file, and is scoped to the component. A failure is
sticky for (component, model revision, driver version) so a broken driver does
not cost a full parity run on every session. **A provider never writes vectors
without a `parity_group`** (SPEC-0006-R32), and this spec does not create one.

### 5.6 Fallback

Fallback is a state change, not an exception: the failing workload is re-run on
CPU, the event is emitted once, and subsequent calls go straight to CPU until the
next start or an explicit retry. A search that started before the failure
completes on CPU. Results are all-or-nothing per call.

### 5.7 Buckets and compiled caches

Buckets come from the variant (`batch_sizes`, `seq_lengths`); dispatch picks the
smallest fitting pair. Padding tokens are the tokenizer's `pad_id` with
`attention_mask = 0`; pooling is unaffected. Compiled blobs are content-keyed by
the fields in `CompiledCacheKey`; an unreadable or mismatched blob is deleted and
treated as a miss (never a failure). Cache size is bounded and evicted oldest
first when the bound is hit.

### 5.8 Energy

Where a counter exists (for example a per-process energy API, RAPL, or a battery
drain estimate over a fixed window), one sample is recorded per measurement.
Where it does not, `Unavailable`. No model is invented. ADR-0025's power policy
consumes the same samples for the battery preference.

### 5.9 Error taxonomy

| Condition | Surface |
|---|---|
| EP library absent/outside cache | `ProviderEvent::ProviderRefused { NotProvisioned }`; internal `ProviderError::Library` |
| Library present, load fails | `InferEvent::ProviderFallback { LoadFailed }` |
| Parity below tolerance | `ParityRejected` + `ProviderFallback { ParityFailed }` |
| Runtime failure mid-batch | `ProviderFallback { RuntimeFailed }`, CPU retry |
| Variant/EP mismatch | `InferEvent::NoCompatibleVariant` (SPEC-0005) |
| Input exceeds largest bucket | `InferError::ShapeMismatch` (typed, no truncation) |
| CUDA requested | `ProviderRefused { CudaFrozen }` + CPU |

No provider failure adds a new `InferError` variant; the crate-internal
`ProviderError` is mapped onto the existing ones at the boundary so SPEC-0005's
public error surface is unchanged.

### 5.10 Concurrency

Provider work (load, compile, measure, parity) runs on a dedicated worker, not
on the query pool. The query session mutex is never held across provider work
(R13). Only one provider may be loading per component at a time; a second request
joins the in-flight work.

### 5.11 Privacy

Events carry public identifiers. The measurement table and compiled-cache keys
carry device names, driver versions, and model identifiers — no path (the cache
directory is not part of any key), no user name, no document. The provider layer
has no HTTP client: EP libraries are local files.

### 5.12 What this spec does not change in SPEC-0005

`model.json` v1, `ProviderKind`, `ProviderPolicy`, `SessionConfig`,
`ActiveModelDescriptor`, and `InferEvent` stay exactly as accepted. A supplier or
a manifest `providers` value for Windows ML would be a SPEC-0005 change and is
**not** proposed here (§7 Q1).

## 6. Acceptance

### 6.1 Tests

Written before implementation; hardware-free unless marked `hw-tests`.

| Test | Kind | Verifies |
|---|---|---|
| `provider_id_is_ordered_and_hashable` | unit | R1 |
| `no_ort_type_crosses_seeky_infer` | inspection script | R1 |
| `ep_library_loads_from_asset_cache_only` | unit | R2 |
| `provider_init_never_mutates_process_environment` | unit (env snapshot compare) | R2 |
| `library_path_outside_asset_cache_is_rejected` | unit | R2 |
| `hardware_probe_failure_is_isolated_per_field` | unit (fake probes) | R3 |
| `hardware_probe_has_no_file_or_network_access` | unit (no std::fs/net in module; injected fakes) | R3 |
| `hardware_profile_contains_no_identifiers` | unit | R3 |
| `hardware_profile_roundtrips` | property | R3 |
| `auto_is_cpu_only_without_measurements` | unit | R4 |
| `auto_never_selects_a_slower_provider_than_cpu` | property | R4, R14 |
| `auto_selection_is_per_workload` | unit | R4 |
| `measurement_record_is_keyed_by_tuple` | unit | R5 |
| `measurement_runs_once_per_tuple` | unit | R5 |
| `measurement_invalidated_by_driver_change` | unit | R5 |
| `measurement_timeout_marks_candidate_unmeasured` | unit | R5 |
| `measurement_never_blocks_query_thread` | unit | R5, R13 |
| `parity_on_load_rejects_out_of_tolerance_provider` | unit (fake session) | R6 |
| `parity_failure_is_scoped_to_component_and_driver` | unit | R6 |
| `parity_vectors_are_read_from_the_verified_manifest` | unit | R6 |
| `load_failure_falls_back_to_cpu` | unit | R7 |
| `runtime_failure_mid_batch_is_all_or_nothing` | unit | R7 |
| `fallback_event_is_emitted_once_per_tuple` | unit | R7 |
| `search_succeeds_when_every_accelerator_fails` | integration | R7 |
| `explicit_provider_is_honoured` | unit | R8 |
| `explicit_unavailable_provider_falls_back_to_cpu` | unit | R8 |
| `explicit_cpu_disables_every_accelerator` | unit | R8 |
| `default_policy_is_auto` | unit | R8 |
| `default_mode_never_selects_discrete_gpu_for_indexing` | unit | R9 |
| `battery_prefers_lower_energy_provider` | unit | R9 |
| `full_speed_may_select_discrete_gpu_for_indexing` | unit | R9 |
| `query_selection_ignores_power_state` | unit | R9 |
| `ac_loss_returns_to_default_policy` | unit | R9 |
| `hardware_detection_triggers_no_download_or_reindex` | unit | R10 |
| `gpu_tier_offer_is_raised_at_most_once` | unit | R10 |
| `ranked_output_is_unchanged_by_hardware_presence` | integration | R10 |
| `provider_events_serialize_without_paths_or_content` | unit | R11, R29 |
| `provider_event_set_is_closed_and_versioned` | unit | R11 |
| `seeky_infer_has_no_network_dependency` | inspection | R11 |
| `policy_change_applies_to_new_sessions` | integration | R12 |
| `provider_change_does_not_change_space_recipe` | integration | R12 |
| `provider_change_keeps_ranked_output_within_parity_tolerance` | integration | R12 |
| `query_during_cold_compile_is_served_by_cpu` | unit | R13 |
| `provider_work_never_holds_query_session_mutex` | unit | R13 |
| `selection_is_total_and_deterministic` | property | R14 |
| `selection_never_panics_on_arbitrary_tables` | property | R14 |
| `tie_prefers_lower_energy_then_cpu` | unit | R14 |
| `openvino_ep_loads_from_asset_cache` | unit | R15 |
| `compiled_blob_cache_hit_skips_compilation` | unit | R15 |
| `compile_timeout_falls_back_to_cpu_and_retries_later` | unit | R15 |
| `bucket_choice_is_smallest_fitting` | unit | R16 |
| `bucket_is_never_smaller_than_the_input` | property | R16 |
| `oversized_input_is_rejected_not_truncated` | unit | R16 |
| `padding_never_reaches_the_model_unpadded` | unit (fake session records shapes) | R16 |
| `unexercised_bucket_is_not_reported_as_passing` | unit | R17 |
| `qnn_requires_arm64_and_qualcomm_npu` | unit (profile fixture) | R19 |
| `qnn_rejects_non_quantized_variant` | unit | R19 |
| `vitisai_requires_amd_xdna_present` | unit | R20 |
| `coreml_requires_macos_arm64` | unit | R21 |
| `coreml_is_not_used_for_an_undeclared_variant` | unit | R21 |
| `windows_ml_supplier_maps_to_the_same_provider_kind` | unit | R22 |
| `supplier_choice_does_not_change_space_recipe` | unit | R22 |
| `manifest_has_no_supplier_field` | unit (schema) | R22 |
| `auto_never_selects_cuda` | unit | R23 |
| `cuda_only_variant_is_reported_unusable` | unit | R23 |
| `cuda_is_not_provisionable` | unit | R23 |
| `cuda_code_is_feature_gated_and_not_default` | inspection | R24 |
| `energy_is_unavailable_without_a_counter` | unit | R28 |
| `energy_sample_schema_is_versioned` | unit | R28 |
| `measurement_records_contain_no_user_data` | unit | R29 |
| `compiled_cache_key_contains_only_public_identifiers` | unit | R29 |
| `provider_layer_has_no_network_or_telemetry` | inspection | R29 |
| `intel_npu_compiled_blob_survives_restart` | `hw-tests` | R15, R26 |
| `intel_npu_embedder_parity_meets_manifest_tolerance` | `hw-tests` | R17 |
| `npu_parity_gate_on_real_device` | `hw-tests` | R6, R17 |
| `qnn_parity_on_snapdragon_x` | `hw-tests` | R19 |
| `vitisai_parity_on_ryzen_ai` | `hw-tests` | R20 |
| `coreml_parity_on_apple_silicon` | `hw-tests` | R21 |

`hw-tests` never gate CI (AGENTS §5). Every rule they cover also has a
hardware-free test with a fake `EpLoader` or a recorded `HardwareProfile`
fixture. R25 and R27 are proved by the R3 and S5 gates of §6.2, not by a unit
test.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| R3 (peak RSS, indexing) | `sdc-m`, default governor | T1 CPU; NPU device | ≤ 1.5 GB | B0 / WP-0.6 |
| R6 (cold start to semantic-capable) | `sdc-s` warm, compiled cache present | T1 CPU; NPU device | ≤ 3 s | WP-5.2 report |
| S5 (interference) | `sdc-s` query during indexing, and `full_speed` | T1 CPU; NPU device | ≤ 1.5 | B0 |
| NPU vector parity | committed `parity.jsonl` per graph and bucket | Intel NPU (WP-5.2), QNN/VitisAI/CoreML (their WPs) | manifest `load_check_tolerance`, `min_mean_cosine` ≥ 0.99, `min_neighbor_recall_at_100` ≥ 0.98 | WP-0.6 K3 (currently failing) |
| Auto speed floor | measured table, `sdc-s` query set and indexing stream | every validated provider | `Auto` never picks a provider worse than CPU by < 10 % (i.e. must beat CPU) | WP-5.2 report |
| Native-OpenVINO margin | same graph, device, driver | Intel NPU | methodology §8.6: ≥ 2× throughput at equal quality, or +3.0 nDCG@10 | WP-5.2 report |

Reports live in `docs/benchmarks/results/<date>-npu-<vendor>/`; a gate result is
`Verified` only with the report committed and linked here.

### 6.3 Inspection

- No engine crate depends on `tauri`; no `ort` type appears in a `pub` signature
  outside `seeky-infer` (R1).
- `seeky-infer`'s dependency tree contains no HTTP client, telemetry, or
  analytics crate (R11, R29).
- CUDA code sits behind a non-default feature (R24).
- The workspace has no native OpenVINO dependency, no bundled `.bin`/`.xml` IR,
  and no model LFS rule (R18).
- The provider UI shows the active provider per workload and its refusal reason;
  it states that an accelerator did not help when that is the measured outcome
  (SPEC-0014, WP-7.6).

## 7. Risks and open questions

| ID | Question / risk | Owner, when | Blocking? |
|---|---|---|---|
| Q1 | **Resolved in §4.1:** Windows ML is a *supplier over* a `ProviderKind`, not a new manifest provider value, so SPEC-0005's `ProviderKind` stays unchanged. If WP-5.6 later needs a distinct manifest value, that is a SPEC-0005 change, not a SPEC-0012 one. | WP-5.6 report; decision-log entry | No |
| Q2 | **Document conflict, resolved by precedence.** ADR-0025 §4 lets `full_speed` use "a provisioned discrete GPU", but ADR-0016 §3 ships no GPU runtime by default and this spec freezes CUDA (R23). In 1.0 `GovernorHint::allow_discrete_gpu` exists but no eligible provider satisfies it; a GPU provider can only arrive with the post-1.0 opt-in pack (ADR-0025 item 6). Recorded for the decision log. | ADR-0029 decision-log entry at WP-5.1 | No |
| Q3 | **No locked budget covers hardware-conditional EP libraries.** D2 counts the CPU default download only; an NPU EP adds tens of megabytes on matching hardware. This spec requires per-platform reporting and no default download; a ceiling needs the budgets ADR. | maintainer / budgets ADR | No (report-only until then) |
| Q4 | `providers.auto_min_improvement` = 10 % is a placeholder. Locking it changes what `Auto` does on marginal hardware. | WP-5.2 report + budgets ADR | No |
| Q5 | **K3 currently fires**: the Intel NPU reaches the graph but fails embedder parity on OpenVINO 2025.1 / driver 32.0.100.3717 (`2026-11-27-ort-gate`). This spec keeps `Auto` CPU-only until a later run passes R17; the re-test trigger is a newer ORT OpenVINO EP or NPU driver. If no stack passes, Phase 5 exit evidence ("at least Intel NPU validated") is not met and the plan's Phase 5 exit needs a maintainer decision. | WP-5.2; maintainer if it persists | No (audit row) |
| Q6 | Minimum supported driver/EP versions per vendor are unknown until each WP-5.3–5.5 report. Unvalidated versions are refused, so this is a coverage limit, not a correctness risk. | each hardware WP | No |
| Q7 | Energy counters are not uniformly available (Windows per-process energy, Linux RAPL, macOS). R28 permits `Unavailable`; ADR-0025's battery preference degrades to CPU when nothing is measured. | WP-5.2 | No |
| Q8 | Mutating a driver while the app runs can invalidate an in-memory session. This spec re-evaluates on start and on explicit refresh; live hot-swap is out of scope. | WP-5.1 | No |

Non-blocking questions must still be closed (answered, or moved to a decision
log entry) before this spec is marked `Implemented`.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-11-29 | Initial draft (Lane P13): WP-5.1–WP-5.7, 29 requirements |
