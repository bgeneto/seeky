# SPEC-0012 — Execution providers and NPU acceleration

| Field | Value |
|---|---|
| Status | Accepted (maintainer direction, 2026-11-30, ADR-0029; v0.6 revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md), superseding the v0.5 CUDA revision; v0.7 R46 threshold by [ADR-0057](../adr/0057-webgpu-pack-ships-at-measured-ratio.md), maintainer decision 2026-12-01; v0.4 R1–R14 and R25–R30 base Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.10 R52–R54 Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-03, ADR-0029); v0.9 scoped diagnostics and speed-test revision R47–R51 Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); v0.11 amendment R55–R60 with [ADR-0061](../adr/0061-speed-test-methodology-and-auto-tie-rule.md) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029); v0.13 follows [ADR-0064](../adr/0064-memory-pressure-relief.md) for R25's R3 value, no behavior or test-name change; v0.14 adds R63–R66 and amends R9 per [ADR-0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md) decisions 9 and 10 (fingerprint-matched measurement records, live per-role fallback reporting, `set_provider_policy` keeping the reported backend in sync, a clone-free primary runtime path, and `PowerState::Unknown` behaving as AC for indexing), plan `2026-12-06-performance-auto-storage-and-bench-hardening`, all `Implemented`); v0.15 R62 amendment Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029); v0.16 Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029); v0.17 Linux physical selection and the runtime-owned adapter list Accepted (maintainer direction, 2026-12-11, ADR-0029) |
| Version | 0.22 ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`, step S2.1: R72), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.21 (plan `2026-12-27-economical-and-full-speed-modes`, step S3.1: R56), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.20 ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6: R8, R9, R71, the default of the background switch, §5), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.19 (ADR-0103, plan `2026-12-24-busy-gpu`: R67 to R70, R7, R8, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-24, ADR-0029)); 0.18 (ADR-0100, plan `2026-12-23-idle-gpu-memory-and-code-coverage`: R7, a runtime failure holds for later loads, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)); 0.17 (Cross-platform physical WebGPU selection: Windows LUID and Linux Vulkan UUID); 0.16 (Windows physical WebGPU selection and verified adapter metadata); 0.9 Accepted (WP-5.12, D-0193); 0.10 (WP-5.13, per-workload text sessions); 0.11 Accepted (plan [`2026-12-04-indexing-ocr-and-provider-speed`](../plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md), component workloads, paused selection, speed-test method); 0.12 (plan `2026-12-05-provider-routing-and-gpu-diagnostics`); 0.13 (R3 1.75 GB, ADR-0064); 0.14 (plan `2026-12-06-performance-auto-storage-and-bench-hardening`, ADR-0073: R63-R66 and R9's `PowerState::Unknown` rule); 0.15 (physical adapter identity, R62) |
| Owner | Maintainer (v0.6 revision written by an agent under [ADR-0029](../adr/0029-autonomous-agent-operation.md)) |
| Phase / work packages | Phase 5 — WP-5.1, WP-5.2, WP-5.3, WP-5.4, WP-5.5, WP-5.6, WP-5.7 (superseded by WP-5.10), WP-5.10, WP-5.11, WP-5.12, WP-5.13 |
| Crates touched | `seeky-core` (public types), `seeky-infer` (provider layer and WebGPU EP plugin registration), `seeky-engine` (policy/config forwarding and event forwarding; from v0.9 also event sequence numbers, refusal scoping, `WorkloadSplit` reporting, and the post-speed-test rebuild, R47–R51); `tools/seeky-bench` reports the numbers, never ships |
| Governing docs | vision P1, P2, P4, P8; [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md), [ADR-0019](../adr/0019-single-inference-engine.md), [ADR-0022](../adr/0022-permissive-license-gate.md), [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md), [ADR-0038](../adr/0038-release-1-0-cpu-only-npu-deferred.md), [ADR-0053](../adr/0053-webgpu-replaces-cuda.md); [`architecture/inference-and-models.md`](../architecture/inference-and-models.md) §2–§3, §7; [`architecture/overview.md`](../architecture/overview.md) §4; [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.1–§4.4, [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4.3 |
| Benchmark gates | R3, R6, S5 (methodology §5); NPU vector parity (SPEC-0005 §4.1 thresholds, kill criterion K3); new-engine margin for the native OpenVINO path (methodology §8.6); WebGPU 1.0 pack gate (ADR-0053 decision 10, WP-5.11: embedder parity, ≥ 1.5× T2 CPU indexing throughput (ADR-0057; was 2.0×) with 95 % CI, S5 ≤ 1.5, R6 ≤ 3 s warm cache, peak RSS and peak VRAM reported, per-platform pack sizes) |

> **Accepted (v0.6, maintainer direction, 2026-11-30, ADR-0029).** Written to the
> [template](_template.md). The v0.4 provider-layer baseline (R1–R14, R25–R30)
> remains Accepted; v0.6 supersedes v0.5's R31–R38 (CUDA), amends R9, R10, and
> R30 for the opt-in **WebGPU** pack, and adds R39–R46 (WP-5.10, WP-5.11).
> R23/R24 and R31–R38 stay in §3.5/§3.7 as Superseded history and are never
> reused.

## 1. Problem and goal

SPEC-0005 §4.2 already ships the provider *vocabulary*
(`ProviderKind`, `ProviderPolicy::Auto`, `SessionConfig`,
`ActiveModelDescriptor.provider`) and `seeky-infer` loads ONNX Runtime from an
explicit path. What is missing is the **policy and the lifecycle**: which
provider runs a given model component for a given workload, how that answer is
measured rather than assumed, what happens when hardware, a driver, or an EP
library changes, and how an NPU is reached with parity and fallback without ever
breaking search. Today `Auto` is CPU-only by construction (SPEC-0005 §4.2
comment); CUDA has been removed, and the opt-in WebGPU pack defined here is the
1.0 acceleration path (ADR-0053).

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
  OpenVINO path; the WP-5.10 opt-in native WebGPU execution provider (Windows
  x64 D3D12, Linux x64 Vulkan, macOS arm64 Metal, superseding WP-5.7 and the
  CUDA wave per ADR-0053) and the WP-5.11 WebGPU shipping gate; the R3/R6/S5
  accounting of an accelerator being active.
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
  - the GPU **quality tier** models (larger GPU-only models, ADR-0025 item 6,
    post-1.0);
  - WebGPU pack download, member verification, and atomic pack
    installation/removal — [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)
    v0.8 / WP-6.8 owns them; this spec consumes the installed plugin path;
  - provider UI (labels, the provider override control, WebGPU pack Settings
    row, background-indexing switch, diagnostics) —
    [SPEC-0014](SPEC-0014-desktop-experience.md) / WP-7.6 and WP-7.12;
  - every other GPU API (CUDA, DirectML, ROCm, TensorRT EP, oneAPI) — out of
    1.0; CUDA is removed, not deferred (ADR-0053 decision 2);
  - OS-level power management beyond the `PowerState` input this spec consumes;
  - clean-machine and multi-device validation — WP-6.6 (SPEC-0013) and the
    hardware lanes.

### 2.1 v0.9 scope: scoped provider diagnostics and the speed test (WP-5.12, Accepted v0.9)

v0.9 makes the provider events say what they are about, so the desktop
diagnostics (SPEC-0014 v0.11/v0.12) can stop guessing. Found while
building SPEC-0014 v0.11 (D-0191, D-0192):

- a `ProviderRefused` names no model, component, or workload, and `Auto`
  reports `NotFasterThanCpu` both when an accelerator lost a measurement and
  when it was never measured;
- when `Auto` picks an accelerator for one workload of a component and CPU for
  the other, the engine serves both on CPU (one session configuration per
  component) and reports nothing about why the faster workload stays on CPU;
- the speed test (`Engine::benchmark_providers`, a WP-7.12 addition this spec
  never specified) loads each component on CPU and on WebGPU through the
  serving loaders, so each load emits `ProviderSelected`; it reloads the
  reranker and OCR afterwards but the embedder only lazily, so until the next
  search the latest embedder selection is the test's own load. It also keys
  every record by the component's first variant and does not check that the
  OCR WebGPU session really runs on WebGPU.

- **In:** a `RefusalScope` on `ProviderRefused` and a schema bump to 2; the
  `NotMeasured` and `WorkloadSplit` refusal reasons; measurement-purpose loads
  that emit no selection; record keying and provider checks in the speed test;
  an eager component rebuild after it; the speed test's protocol written down
  (§5.16).
- **Out:** per-workload sessions for one component (§7 Q14), per-provider
  variant lookup in `select_provider` (§7 Q15), any change to how `Auto`
  ranks or to `providers.auto_min_improvement`, and the desktop rendering,
  which is SPEC-0014 v0.12's (the schema bump lands with it in one change).

## 3. Requirements (EARS)

### v0.19 amendment (plan `2026-12-24-busy-gpu`, ADR-0103)

A graphics card that other programs use fully does not fail, it becomes slow. R67 lets the CPU take over during indexing, R68
keeps a model off a card without free memory, R69 puts searches on the CPU when it is not slower, and R70 says when and why the
CPU stands in. None of them runs anything while the engine is idle.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R67 | While the indexing session of the text model serves from an accelerator, the engine shall measure the speed (padded tokens per run time) of each batch with at least 512 padded tokens, leaving out what comes first of the first 3 of a session and its first 10 s of run time. The speed of the accelerator is the median of a window of at least 10 s of run time and at least 3 batches. The window shall survive the end of a session; one without a batch for 5 minutes shall start again, and so shall a full one once it has been judged. A session that has not finished its warm-up shall neither add to the window nor start a comparison. When the window is full and the speed of the CPU is not known for the model, the variant, and the number of threads, the following such batches shall run on a CPU session of their own, in parts of at most 32 passages and 8,192 padded tokens, also over several calls, until one part has warmed it up and three are measured. A part of fewer than 512 padded tokens shall not be measured. The speed of the CPU is the median of the measured parts. When it is at least 1.25 times that of the accelerator, the CPU shall take over as after a failure at runtime (R7), with the reason `SlowerThanCpu`. Otherwise the CPU session shall go, its speed shall be kept for the process, and a new comparison shall start only when a later window is so slow that the same rule would hold against the kept speed, or once for each model, variant, and number of threads, when its first comparison with a result kept the accelerator, no other has had a result since, and 5 minutes of such batches have run on it: another program can make the CPU look slow for a moment. The results of every compared batch shall be used, complete and in order. A CPU session that cannot be created or fails, the loss of the permission to use the accelerator (R9), and the end of the indexing session shall end a comparison without a result; after 3 of these with no result in between there shall be no more comparison for that model, variant, and number of threads until the retry of §5.6. The retry of §5.6 shall forget the windows, the speeds of the CPU, and this count. When a CPU session fails, the accelerator shall serve the batch. Loads of the speed test and sessions that have not passed parity shall not compare. | unit `a_slow_accelerator_gives_way_to_the_cpu`; unit `a_fast_accelerator_is_compared_twice`; unit `a_busy_moment_of_the_cpu_does_not_decide_for_good`; unit `one_very_long_run_does_not_cause_a_change`; unit `a_card_that_becomes_slow_later_is_compared_again`; unit `an_old_window_starts_again`; unit `a_rebuilt_session_keeps_the_measured_time`; unit `a_comparison_goes_on_over_several_calls`; unit `small_batches_never_cause_a_change`; unit `a_close_result_keeps_the_accelerator`; unit `a_failed_comparison_keeps_the_accelerator`; unit `comparisons_without_a_result_are_limited`; unit `a_result_forgets_the_comparisons_without_one`; unit `another_number_of_threads_is_compared_again`; unit `the_cpu_is_timed_on_batches_of_its_own_size`; unit `a_comparison_obeys_memory_pressure`; unit `a_split_batch_keeps_its_rows`; property `the_cpu_takes_over_only_when_it_is_clearly_faster` | Implemented |
| SPEC-0012-R68 | Before the engine creates a session on a graphics card that has at least 3 GiB of its own memory and is known to be a separate card, for a load or for the rebuild of the indexing session, it shall read how much of that memory other programs use. When less than 1.5 GiB is left for Seeky, that load shall use the CPU, with the reason `DeviceMemoryLow`; the provider shall not be refused for later loads, and the next load shall read again. The memory that Seeky itself holds on the card shall not count as used. An NVIDIA or Intel adapter with that much memory of its own is a separate card. An AMD adapter is not checked, because its integrated graphics can report several GiB that are system memory. The card is the one that the user chose, or the only adapter that R61 reports as discrete. When the card or a number is not known, and for a load of the speed test, there shall be no check. On Windows the numbers come from the kernel's segment statistics and from DXGI; other systems have no check. Neither path nor device identifier shall be logged. | unit `a_full_card_is_not_loaded`; unit `the_next_load_checks_the_memory_again`; unit `a_rebuild_on_a_full_card_uses_the_cpu`; unit `own_memory_does_not_count_as_used`; unit `small_and_shared_memory_cards_are_not_checked`; unit `the_speed_test_ignores_the_memory_check` | Implemented |
| SPEC-0012-R69 | When an explicit accelerator is set and valid records (R63) of it and of the CPU exist for the `Query` workload of the text embedder, and the median of the CPU is not slower, the query session of the text embedder shall be on the CPU, and `Indexing` shall stay on the accelerator. Without both records the accelerator shall serve both. The other components follow R8. | unit `explicit_accelerator_searches_on_a_faster_cpu`; unit `explicit_accelerator_without_records_serves_both` | Implemented |
| SPEC-0012-R70 | `Engine::cpu_stand_in` shall name why the CPU replaces an accelerator that could serve again after a restart, in this order: `failed` (a session of any component failed while serving, R7) or `slower` (R67), whichever came first in the process, and otherwise `low_memory` (R68, for the last load or rebuild of the text model only). A provider that fails to load, fails parity, or is not supported gives no value, because a restart would not help. `failed` and `slower` shall end with the retry of §5.6, `low_memory` with the next load of the text model that finds room or uses no accelerator, or with the next rebuild of its session on an accelerator that does. There shall be no value while the policy is `Cpu`, and none of `slower` and `low_memory` when the last decision for the text model asked for no accelerator, as `Auto` may have done. The value shall come from the state that decides, not from the events that R7 reports once. Reading it shall not start the runtime and shall not wait for a load, a search, or a batch. | engine `cpu_stand_in_names_the_reason`; unit `a_second_low_memory_load_is_still_known`; unit `a_failed_load_is_no_stand_in`; unit `a_decision_for_the_cpu_asks_for_no_accelerator` | Implemented |
| | **The speed modes (v0.20, ADR-0125)** | | |
| SPEC-0012-R71 | For the workload `Indexing`, the speed test and the measurement of R5 shall measure the CPU with the thread plan of full speed (SPEC-0007-R77), because `Auto` asks whether an accelerator is faster than the CPU can be. For `Query` they shall keep the threads of a search. The number of threads shall not be part of the key of a record, and a record that exists shall stay valid. The comparison on real batches (R67) shall use the threads of the mode in force. | unit `the_speed_test_measures_the_cpu_at_full_speed`; unit `another_number_of_threads_is_compared_again` (R67) | Implemented (v0.20; plan `2026-12-27-economical-and-full-speed-modes`, S4.1) |
| SPEC-0012-R72 | (v0.22, [ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md)) When an apply of any kind replaced the OCR pack by another one (SPEC-0013-R49), OCR is on, and a measurement record exists for the old OCR model on this device, the engine shall run the OCR part of the speed test for the new model once, with the guard, the lock, and the limits of the whole test (R57, R59, R60), and load the OCR engine again under the configured policy. It shall load no text model and no reranker, and shall keep their records. When the test fails or is cancelled, OCR shall go on with the provider that `Auto` chooses without a record (R4), and the engine shall not repeat the test by itself. When OCR is off, the test shall run when OCR is turned on; when the app ends before the test began, at the next start. Without a record of the old model nothing is measured. | unit `the_ocr_speed_test_loads_no_other_model`; integration `a_new_ocr_model_is_measured_once_when_the_old_one_was`; integration `a_new_ocr_model_is_not_measured_when_the_old_one_was_not`; integration `a_waiting_ocr_measurement_runs_when_ocr_is_turned_on_or_at_the_next_start` | Implemented (plan `2026-12-27-sumoocr-default`, S2.10 and S2.4) |

### v0.14 amendment (plan `2026-12-06-performance-auto-storage-and-bench-hardening`, ADR-0073)

Adds R63–R66 for Wave 4 and Wave 6 of that plan, together with the R9 amendment in §3.1. R63 implements
[ADR-0073](../adr/0073-first-run-webgpu-and-onboarding-calibration.md) decision 9: a stored measurement counts only for the
machine it was taken on, and the newest matching record wins. R64 and R65 implement decision 10: the per-role routing snapshot
reports the provider a role is really running on, and a policy change cannot leave a stale backend in engine status. R66 removes
a per-call input copy from the runtime fallback wrapper; it changes no selection rule and claims no budget by itself.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R63 | The persisted measurement table shall return a record for a component and workload only when the record's `ort_version`, `device_fingerprint`, and `driver_version` equal the current host's, and among matching records the newest shall win; a record that fails that match shall be ignored instead of shadowing a newer one, and a `measurements.json` written before this rule shall still load, so the only user-visible change is one recalibration after an ONNX Runtime or driver update. Manual WebGPU calibration and parity are scoped to the resolved adapter and driver; without a driver version, that scope expires when the process exits. On Linux the driver scope is the runtime's Vulkan driver version; a refreshed `driverUUID` invalidates the calibration but the saved device key is the `deviceUUID` and survives the driver update. Diagnostic events omit the private adapter scope. | unit `measurement_record_matches_current_ort_driver_and_fingerprint`; unit `legacy_measurements_file_without_fingerprint_still_loads`; unit `linux_driver_update_keeps_the_saved_device_and_resets_calibration` | Implemented (v0.17 Linux scope) |
| SPEC-0012-R64 | Each component that fills a role of the routing snapshot (R62) — text embedder, reranker, OCR engine — shall report the provider in force at the moment it is asked, including a fallback that happened after the component loaded, and the routing snapshot shall use that value, so a role that fell back to CPU is reported as CPU rather than as its selected accelerator. The reporting method shall be an additive trait method defaulting to the component's descriptor provider, so an existing implementation, including a test fake, keeps compiling. | unit `component_routing_reports_live_fallback_for_reranker_and_ocr`; `component_routing_reports_disabled_and_not_installed_reranker_and_ocr` stays green | Implemented |
| SPEC-0012-R65 | When `set_provider_policy` returns, the backend the engine reports in its status shall equal the backend in force — the explicit provider when one is set, `cpu` for `Cpu`, and the provider `Auto` currently resolves to — so a status read after the call never shows the previous policy's backend; R12's rule that the new policy applies to sessions created afterwards, without a restart, and the active generation are unchanged. | unit `set_provider_policy_keeps_status_backend_in_sync` | Implemented |
| SPEC-0012-R66 | The runtime fallback wrapper shall pass borrowed input tensors to the primary provider and copy or convert them only on the path that actually executes the CPU fallback, so a successful accelerator call performs no per-input clone; the fallback path shall produce the same results as before and R7's all-or-nothing rule for a failed micro-batch shall be unchanged. | unit `resilient_runner_avoids_input_clone_on_primary_success` (counting tensor source); `absent_reranker_keeps_refined_order` stays green | Implemented |

### v0.12 amendment (plan `2026-12-05-provider-routing-and-gpu-diagnostics`)

Accepted (maintainer direction, 2026-12-05, ADR-0029). Adds R61 (bounded in-process GPU adapter enumeration with public `device_name` and optional `driver_version` on `GpuInfo`) and R62 (complete per-role component routing snapshot and model/GPU metadata on `ProviderBenchmarkReport` and `ProviderDiagnosticsView`). All added fields are optional (`#[serde(default)]`) so legacy payloads stay decodable.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R61 | `GpuInfo` shall carry optional public `device_name` and `driver_version` fields (omitted when absent; legacy JSON without them shall still deserialize). In-process hardware detection (R3) shall enumerate physical GPUs within `ProbeBudget` without network or user-file access: on Windows via DXGI in high-performance preference order skipping software/WARP adapters; on Linux via `/sys/class/drm` sysfs; on macOS via Apple Silicon platform metadata when available. No serial number, path, or host identifier shall be recorded. | unit `gpu_info_deserializes_without_optional_name_and_driver`; unit `dxgi_adapter_filter_skips_software_and_orders_high_performance`; unit `linux_drm_parser_classifies_discrete_and_integrated_gpus` | Implemented (plan S1.2, S1.3) |
| SPEC-0012-R62 | The engine shall expose a path-free per-role routing snapshot for QueryEmbedding, IndexingEmbedding, Reranking and Ocr with status, model and variant when installed, and the effective ProviderId. A WebGPU role may carry an optional physical GpuInfo if the available hardware inventory has a single candidate for default selection or the runtime confirms a physical match. Provider and inventory indices are independent; on Linux the OS inventory and the runtime's Vulkan list are never assumed to share an index. ProviderBenchmarkReport shall carry optional model IDs and post-benchmark routing. It may carry a physical gpu_device only when the test measured WebGPU and this identity rule is met. Report a manual choice by name only after native binding. Legacy reports remain decodable. | unit `benchmark_report_deserializes_legacy_payload_without_routing`; unit `component_routing_reports_disabled_and_not_installed_reranker_and_ocr`; unit `component_routing_keeps_physical_gpu_unknown_when_multiple_are_detected`; unit `benchmark_report_includes_model_ids_gpu_device_and_routing` | Implemented (v0.15, S1.1; v0.17 adds the Linux runtime list) |

### v0.11 amendment (plan `2026-12-04-indexing-ocr-and-provider-speed`)

Accepted with [ADR-0061](../adr/0061-speed-test-methodology-and-auto-tie-rule.md)
(plan step S1.7). R55 supersedes R49: each
component declares the workloads it serves, so OCR, which never runs a
query, is selected for `Indexing` alone and no shipped component reports
`WorkloadSplit` (the wire value stays decodable). R56 supersedes R52's
sentence on paused indexing; the rest of R52 stands. R57–R60 refine the
speed test of R50 and §5.16 and add ADR-0061's tie rule to the comparison
of R4, R43, and R48, whose other conditions are unchanged. They resolve the
field defects in the plan's Context, Group B: OCR could never select WebGPU
under `Auto`, a speed test run while paused kept indexing on CPU until
restart, and back-to-back speed tests disagreed by 2–3×.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R55 | Each component shall declare the workloads it serves: the reranker `QueryOnly`, OCR `IndexingOnly`, the text embedder `QueryAndIndexing` (R52). Under `Auto`, a `QueryOnly` component's selection shall evaluate `Query` only, and an `IndexingOnly` component's selection shall evaluate `Indexing` only, with R9's power and background-indexing rules; neither shall evaluate, report a refusal for, or report `WorkloadSplit` for the workload it does not serve. An `IndexingOnly` component's CPU session shall take its thread count from the governor's indexing hint. A change of `providers.policy`, of `providers.use_gpu_for_background_indexing`, or into or out of full-speed indexing shall reload a loaded OCR session whose provider the new decision changes, without a restart. `WorkloadSplit` is reserved for a future component that serves both workloads with one session; none ships. | unit `ocr_indexing_only_auto_selects_webgpu_when_measured_faster`; unit `ocr_indexing_only_auto_respects_battery_and_background_gpu_policy`; unit `reranker_query_only_auto_never_evaluates_indexing`; unit `ocr_cpu_session_takes_the_governor_indexing_threads`; unit `ocr_reloads_when_the_gpu_policy_changes_its_provider` | Implemented (plan S3.1) |
| SPEC-0012-R56 | While the governor is `Paused`, `Auto` shall still select `Indexing` for every component that serves it (R55), so diagnostics name the measured winner, but shall build no accelerator session for `Indexing`: the text embedder keeps a CPU placeholder for that workload and OCR builds no session until it runs. When the mode changes to `Default` or `FullSpeed`, whoever made the change, or when the power source or the switch of R9 changes, the engine shall run the selection again and, before the next job is claimed or the next window or page of a running one, rebuild every `Indexing` session whose provider differs from the new decision. Searches shall keep the loaded text model meanwhile: when one of its sessions has to move, a second model is loaded beside it, so that both are in memory for the time of the load, and takes its place when it is ready. A load that fails leaves the old one at work until the next change; where R9 refuses its accelerator, the CPU stands in for the indexing (v0.21). | unit `paused_indexing_builds_no_accelerator_session`; unit `paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing`; integration `a_mode_change_keeps_the_search_session`, `a_search_is_served_while_the_model_changes`, `a_failed_model_change_keeps_the_old_model`, `ocr_pass_asks_for_the_engine_again_after_a_change_of_the_governor`, `turning_the_switch_off_moves_a_long_file_off_the_card`, `losing_the_power_moves_ocr_off_the_card`, `the_switch_reaches_an_ocr_engine_that_is_loading`, `the_provider_choice_reaches_an_ocr_engine_that_is_loading`, `a_long_file_leaves_a_dropped_model`, `a_model_that_was_loaded_while_paused_stays_after_the_resume`; unit `lazy_indexing_rebuild_honors_battery_accelerator_policy`, `a_release_holds_the_slot_until_the_engine_is_gone`, `a_release_that_waited_for_a_load_is_announced` | Implemented (plan S3.2; v0.21 by plan 2026-12-27 S3.1) |
| SPEC-0012-R57 | The speed test (§5.16) shall time each (component, workload, provider) with ADR-0061's harness: warmup until at least 3 runs and 250 ms, stopping at 1,500 ms after at least one run; then timed runs until at least 5 samples and 400 ms, stopping at 2,500 ms or 15 samples, whichever comes first, but never with fewer than 3 samples. The metric shall be the median of the samples; each record shall also carry the 25th and 75th percentiles, the sample count, and whether a cap cut it short. The new record fields shall be optional, so a measurement file written by an older build still loads (its records have no spread); a measurement file that cannot be parsed shall mean "not measured" (R4), never a startup or load error. For each component the engine shall log one record with the medians, interquartile ranges, sample counts, and speedup per provider (and, for OCR, the recognized line count): counts and timings only, never probe text, file names, or paths (R29). | unit `measure_median_ms_ignores_single_outlier_spike`; unit `measure_median_ms_honors_warmup_and_budget_caps`; unit `measure_median_ms_keeps_three_samples_when_time_cap_hits_first`; unit `measurement_file_without_spread_still_loads`; unit `unparseable_measurement_file_means_not_measured`; unit `speed_test_log_carries_counts_and_timings_only` | Implemented (plan S3.3, S3.6) |
| SPEC-0012-R58 | Under `Auto`, an accelerator shall be selected for a workload only when, besides R4's and R43's conditions, its measured median beats CPU's by at least `providers.auto_min_improvement` **and** the two interquartile ranges do not overlap. Otherwise the result is a tie: CPU serves and the refusal is `NotFasterThanCpu` (R48). A record without a spread is judged by the threshold alone. The speed-test report shall mark a tie per component and workload, and its en/pt desktop projection (R54) shall show it as "about the same" instead of a percentage winner. | unit `auto_treats_overlapping_iqrs_as_a_cpu_tie`; unit `record_without_spread_is_judged_by_threshold_only`; unit `provider_report_marks_a_tie_per_workload` | Implemented (plan S3.3, S3.6) |
| SPEC-0012-R59 | Each speed-test probe shall exercise the work its workload does in production, on synthetic inputs generated in code (no user content, no files, no new dependency): `Query` at batch 1; text-embedder `Indexing` on a batch of 32 English and Portuguese passages of about 160–220 words; reranker `Query` on 16 passages of about 120–160 words at the production pair-token limit and micro-batch sizes; OCR `Indexing` on a generated 1,200 × 1,600 page of 24 dark text lines drawn from an embedded bitmap font authored for Seeky or verifiably public domain (ADR-0022). If the OCR warmup recognizes fewer than 10 lines, the OCR measurement for that provider shall fail and record nothing. | unit `synthetic_ocr_probe_page_has_high_contrast_text_bands`; unit `ocr_probe_with_too_few_lines_records_nothing`; `hw-tests` `ocr_probe_page_triggers_both_detector_and_recognizer` | Implemented (plan S3.4; `hw-tests` row queued) |
| SPEC-0012-R60 | While the speed test runs, an internal guard shall stop the indexing lanes from claiming jobs; an OCR pass shall stop before its next page as a counted partial (SPEC-0009, ADR-0060) and an embedding job shall yield between windows. The guard shall not be the user's pause: it is never persisted and never reported as paused, and it is released on every exit path. If the lanes have not yielded within 2,000 ms the test shall run anyway and record that it was contended. | unit `benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause`; unit `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken`; unit `speed_test_runs_contended_after_the_wait_bound` | Implemented (plan S3.5) |

### v0.10 amendment (WP-5.13)

R52–R54 supersede R49 for the text embedder and resolve Q14.
The wire `WorkloadSplit` reason remains decodable for older diagnostics. R4,
R6–R9, R12 and R43 continue to govern eligibility, explicit policies, parity,
fallback and power limits. The reranker and OCR retain their existing policies.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R52 | Under `Auto`, the text embedder shall load the eligible measured winner independently for `Query` and `Indexing`, after the existing eligibility and power rules exclude ineligible candidates. When indexing is paused, the selector shall skip that workload and provision a CPU placeholder without affecting the query choice. | `auto_selects_cpu_for_query_and_webgpu_for_indexing_when_measurements_diverge`; `battery_policy_keeps_indexing_on_cpu_without_blocking_query_provider` | Implemented (WP-5.13, hardware-free tests); the paused sentence is superseded by R56 (v0.11) |
| SPEC-0012-R53 | Both sessions shall use the same deployed manifest graph and variant, with one `parity_group` and `space_key` compatible with the active text generation. Each accelerated provider shall pass SPEC-0005-R17 (including the existing model/provider-tuple cache). A workload whose provider cannot use the deployed variant, fails parity, or fails to load or run shall fall back through the typed inference event to CPU for the same variant and space. A successful peer on an unaffected provider shall continue serving. If no CPU session can serve the active space, the existing typed load failure shall apply. | `split_text_sessions_share_one_vector_space`; `split_text_indexing_fallback_preserves_query_session` | Implemented (WP-5.13, hardware-free tests) |
| SPEC-0012-R54 | The speed-test report and its en/pt desktop projection shall identify the measured query and indexing winners separately. Runtime `ProviderSelected` events shall identify the provider that actually loaded per workload after fallback, using the workload-separated diagnostics in SPEC-0014 R93–R97. The existing report and diagnostics fields shall remain decodable. | `provider_report_shows_independent_embedder_workload_winners`; `split_text_sessions_report_actual_workload_providers` | Implemented (WP-5.13, hardware-free tests) |

Status: `Open` → `Implemented (WP-5.x)` → `Verified` (gate passed, report
linked). No requirement of this spec is implemented by an earlier work package.

### 3.1 WP-5.1 — provider abstraction, detection, selection, fallback

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R1 | The engine shall identify every accelerator by a `ProviderId { kind: ProviderKind, supplier: EpSupplier, device_index: u8 }` in `seeky-core`, where `kind` reuses SPEC-0005 §4.1's `ProviderKind` unchanged, and no type outside `seeky-infer` shall expose an ONNX Runtime type; the manifest's `providers` list shall keep naming only `ProviderKind` values. | unit `provider_id_is_ordered_and_hashable`; inspection `no_ort_type_crosses_seeky_infer`; `cargo tree` check | Implemented (WP-5.1) |
| SPEC-0012-R2 | In a release build, the engine shall load the ONNX Runtime core library and every EP library only from an absolute path inside the app-controlled asset cache, and shall never read, set, or mutate `PATH`, `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH` in any build; a release-build candidate outside that cache shall be refused through the crate-internal `ProviderError::Library`, which maps to the existing `InferError::ProviderUnavailable { provider }` and adds no `InferError` variant; debug builds and `seeky-bench` shall keep the explicit development overrides of SPEC-0005 §5.6 (`SEEKY_ORT_LIB` for the runtime library, `SEEKY_MODEL_DIR` for a model directory, and an equivalent EP-library override) that are read only when explicitly configured and never by scanning an installation. | unit `ep_library_loads_from_asset_cache_in_release`; unit `provider_init_never_mutates_process_environment`; unit `release_build_rejects_library_path_outside_asset_cache`; unit `dev_override_is_read_only_when_configured`; inspection `no_env_var_is_read_on_the_release_asset_path` | Implemented (WP-5.1) |
| SPEC-0012-R3 | When the engine starts, it shall probe a `HardwareProfile` (OS, architecture, CPU feature flags, each NPU's vendor/device/driver version, each GPU's vendor, and AC-or-battery state) in-process, without reading a user file and without network I/O, bounding each probe field at `providers.probe_timeout_ms` (default `250` ms, owner WP-5.1) and the whole profile at twice that sum; a probe that fails or times out shall yield an `Unknown` field rather than abort startup, and the profile shall contain no user path, host name, serial number, or account identifier. | unit `hardware_probe_failure_is_isolated_per_field`; unit `hardware_probe_times_out_at_the_configured_bound`; unit `hardware_probe_has_no_file_or_network_access`; unit `hardware_profile_contains_no_identifiers`; property `hardware_profile_roundtrips` | Implemented (WP-5.1) |
| SPEC-0012-R4 | While no measurement record exists for a (model revision, variant, provider, device, driver version) tuple, `ProviderPolicy::Auto` shall behave exactly as CPU-only; when records exist, `Auto` shall select, **per workload** (`Query`, `Indexing`), the eligible provider with the best measured workload metric, where eligible means provisioned, present, parity-validated (§3.1 R6), permitted by the power policy (§3.1 R9), and better than CPU by at least `providers.auto_min_improvement`; selection shall never use a fixed provider order. | unit `auto_is_cpu_only_without_measurements`; property `auto_never_selects_a_slower_provider_than_cpu`; unit `auto_selection_is_per_workload` | Implemented (WP-5.1); refined by R58 (v0.11): overlapping interquartile ranges are also a CPU tie |
| SPEC-0012-R5 | When a model component is first loaded for a workload, the engine shall measure each candidate provider for that workload, persist one record per tuple (provider identity, ORT version, device fingerprint, driver version, workload metric, peak RSS for `Indexing` runs, energy sample or `Unavailable`, timestamp, and `MEASUREMENT_SCHEMA_VERSION`) in the asset cache, reuse the record on later loads, and invalidate it when any tuple element changes or the record's schema version differs; measuring shall be bounded per candidate (`providers.max_measurement_ms`) and shall never run on the query thread. | unit `measurement_record_is_keyed_by_tuple`; unit `measurement_runs_once_per_tuple`; unit `measurement_invalidated_by_driver_change`; unit `measurement_with_other_schema_version_is_remeasured`; unit `measurement_records_peak_rss_for_indexing`; unit `measurement_timeout_marks_candidate_unmeasured`; unit `measurement_never_blocks_query_thread` | Implemented (WP-5.1) |
| SPEC-0012-R6 | When the provider layer loads a `(model_id, revision, variant_id, provider, ort_version, device_fingerprint)` tuple for the first time, it shall execute SPEC-0005-R17 unchanged: run the component's `parity.jsonl` through that session, cache the verified result against that same tuple, disable only that provider for that model on failure, and fall back to `Cpu`; it shall report through the existing `InferEvent::ParityVerified { passed: false }` and `InferEvent::ProviderFallback { reason: ParityFailed }`, may *additionally* record a per-driver-scoped refusal, and shall not replace, broaden, or restate SPEC-0005-R17's tuple or result as a provider-layer type of its own. | unit `parity_on_load_reuses_spec0005_tuple`; unit `parity_failure_disables_only_that_provider_for_that_model`; unit `parity_vectors_are_read_from_the_verified_manifest`; unit `parity_result_is_reported_through_infer_events_only`; `hw-tests` `npu_parity_gate_on_real_device` | Implemented (WP-5.1) |
| SPEC-0012-R7 | If a provider fails to load, fails parity, or fails at runtime, then the engine shall serve the affected workload on CPU within the same call, deliver all-or-nothing results for that call (a failed micro-batch is redone on CPU, never partially returned), emit exactly one `ProviderFallback` per (component, provider, reason) per process, and never propagate the accelerator failure to the caller as a search error. (v0.18, ADR-0100) After a failure at runtime, no later load of any model in the process shall use the failed provider, until the next start or until the user runs the speed test, which is the explicit retry of §5.6; a failure after that retry shall be reported again. The engine shall not probe a failed provider in the background. The engine shall release the sessions on the failed provider (SPEC-0007-R68). (v0.19, ADR-0103) An accelerator that is clearly slower than the CPU counts as failed at runtime (R67). | unit `load_failure_falls_back_to_cpu`; unit `runtime_failure_mid_batch_is_all_or_nothing`; unit `fallback_event_is_emitted_once_per_tuple`; integration `search_succeeds_when_every_accelerator_fails`; unit `a_runtime_failure_keeps_later_loads_off_the_provider` | Implemented (WP-5.1; v0.19) |
| SPEC-0012-R8 | When `ProviderPolicy::Explicit(kind)` is set, the engine shall use that provider for every workload, except the `Query` of the text embedder when the CPU is measured to be at least as fast (R69, v0.19), and except `Indexing` where R9 refuses a discrete GPU (v0.20; that is a `ProviderRefused` with `PowerPolicy`, never a `ProviderFallback`, and the status bar does not say that the CPU replaces the GPU), fall back to CPU with a `ProviderFallback` event when it is unavailable or fails, and, for `Explicit(Cpu)`, use no accelerator at all; the shipped default shall remain `Auto`. | unit `explicit_provider_is_honoured`; unit `explicit_unavailable_provider_falls_back_to_cpu`; unit `explicit_cpu_disables_every_accelerator`; unit `default_policy_is_auto`; unit `default_mode_leaves_the_dedicated_card_alone` | Implemented (v0.20, plan 2026-12-27 S3.3) |
| SPEC-0012-R9 | Provider selection shall read the implemented `GovernorHint` (SPEC-0005 §4.2) and `providers.use_gpu_for_background_indexing` (default `false`, ADR-0125 decision 4; a stored value stays): with the pack installed, `Indexing` may select the WebGPU discrete GPU in default mode only **on AC power** and only when `providers.use_gpu_for_background_indexing` is `true`, for every component and also under `ProviderPolicy::Explicit` (`PowerState::Unknown` counts as AC, ADR-0073 decision 9, so a host whose power source cannot be read is not permanently refused); while `allow_discrete_gpu` is `false` (default mode) and either the machine is on battery or `providers.use_gpu_for_background_indexing` is `false`, `Indexing` shall not pick a discrete GPU; on battery in default mode, `Indexing` shall rank remaining candidates by measured `EnergySample` (an equal or unmeasured sample falls through to the workload metric, then CPU — §5.3); while `allow_discrete_gpu` is `true` (full-speed indexing, ADR-0025 item 4), a provisioned discrete GPU may serve `Indexing` including on battery (regardless of the background-indexing switch), with the battery state surfaced for the UI to show; `Query` selection shall ignore power state and the background-indexing switch in every mode and always take the fastest eligible provider; and `select_provider` shall be called for `Indexing` only when indexing is actually about to run, so a paused governor simply does not select. | unit `default_mode_never_selects_discrete_gpu_for_indexing`; unit `battery_prefers_lower_energy_provider_for_indexing`; unit `full_speed_may_select_discrete_gpu_for_indexing_on_battery`; unit `query_selection_ignores_power_state`; unit `no_indexing_selection_when_indexing_is_paused`; unit `webgpu_pack_allows_gpu_for_indexing_on_ac_when_enabled`; unit `webgpu_pack_refuses_gpu_for_indexing_on_battery_in_default_mode`; unit `webgpu_pack_refuses_gpu_for_indexing_when_setting_off`; unit `unknown_power_state_permits_discrete_gpu_indexing_in_default_mode`; unit `default_mode_leaves_the_dedicated_card_alone`; unit `a_stored_switch_is_kept` | Implemented (v0.20, plan 2026-12-27 S3.3) |
| SPEC-0012-R10 | Detecting accelerator hardware shall never download an asset, change the active model or variant, start an index build, or change ranked output; where a supported GPU is present on a WebGPU platform and the WebGPU pack is not installed (ADR-0053 decision 8), the engine shall emit at most one `ProviderEvent::GpuTierOffered { provider: ProviderId { kind: WebGpu, .. } }` and persist that the offer was raised, so no further offer is raised until the user resets it; detecting a GPU on an unsupported platform or architecture, or with the pack already installed, shall emit no offer; the dismissible control and its copy are SPEC-0014 / WP-7.12's, not this spec's. | unit `hardware_detection_triggers_no_download_or_reindex`; unit `gpu_tier_offer_is_emitted_at_most_once`; unit `gpu_tier_offer_state_is_persisted_and_resettable`; integration `ranked_output_is_unchanged_by_hardware_presence`; unit `webgpu_offer_requires_supported_platform`; unit `webgpu_offer_is_not_emitted_when_pack_installed` | Open (amended v0.6, ADR-0053; WP-5.1 base implemented) |
| SPEC-0012-R11 | Provider observability shall be the union of the new `ProviderEvent` (§4.3) and the existing `InferEvent::ProviderFallback` / `InferEvent::ParityVerified` (SPEC-0005 §4.4, unchanged); every `ProviderEvent` shall carry public identifiers only (model ID, revision, component, variant ID, provider, reason) and never a file path, user name, document content, query text, or score; the diagnostic surface shall be a `ProviderDiagnostics` envelope carrying `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION`, whose JSON round-trip is golden-tested, and a new event variant shall bump that constant; the provider layer shall contain no network client and no telemetry sink. | unit `provider_events_serialize_without_paths_or_content`; unit `provider_diagnostics_roundtrips_every_variant`; unit `diagnostics_schema_version_covers_every_variant`; inspection `seeky_infer_has_no_network_dependency` | Implemented (WP-5.1) |
| SPEC-0012-R12 | When the provider policy changes, the engine shall apply it to sessions created afterwards without a restart, and shall not change the active model, variant, `parity_group`, `space_key`, index generation, or the ranked output beyond the manifest parity tolerance. | integration `policy_change_applies_to_new_sessions`; integration `provider_change_does_not_change_space_recipe`; integration `provider_change_keeps_ranked_output_within_parity_tolerance` | Implemented (WP-5.1) |
| SPEC-0012-R13 | While a provider is loading, compiling, or being measured, the engine shall serve every query on the already-ready provider (CPU at minimum) without waiting for that work to finish, and shall not hold the query session mutex across provider work. | unit `query_during_cold_compile_is_served_by_cpu`; unit `provider_work_never_holds_query_session_mutex` | Implemented (WP-5.1) |
| SPEC-0012-R14 | For a fixed hardware profile, measurement table, power state, and policy, provider selection shall be a pure, total, and deterministic function: repeated evaluations shall return the same `ProviderId`, ties shall be broken by lower measured energy and then by CPU, and no input shall produce a panic or an empty selection. | property `selection_is_total_and_deterministic`; property `selection_never_panics_on_arbitrary_tables`; unit `tie_prefers_lower_energy_then_cpu` | Implemented (WP-5.1) |

### 3.2 WP-5.2 — Intel NPU through the OpenVINO EP, and the native-OpenVINO comparison

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R15 | Where an Intel NPU with a supported driver is present and the active manifest variant declares `providers: ["openvino"]` with `ep_hints.cacheable_compiled_blob`, the provider layer shall enable ONNX Runtime EP-context caching through SPEC-0005-R18's cache path unchanged (`<cache-dir>/ort/<model-hash>/<variant>/<provider>/`), perform the first compile off the query thread under `providers.compile_timeout_ms` (default `120000` ms, owner WP-5.2), serve every query that arrives during that compile on the ready provider (CPU at minimum), and on timeout or crash keep CPU active, report `ProviderEvent::CompiledCacheMiss`, and retry the compile on the next start rather than in a loop. | unit `openvino_ep_loads_from_asset_cache`; unit `compiled_blob_cache_reuses_spec0005_path`; unit `compile_timeout_falls_back_to_cpu_and_retries_next_start`; `hw-tests` `intel_npu_compiled_blob_survives_restart` | Open |
| SPEC-0012-R16 | The provider layer shall introduce no second truncation or bucket policy: it shall delegate bucket selection, padding, and truncation at `tokenizer.max_tokens` to SPEC-0005-R18 unchanged, and, so that its static variants compose with that policy, manifest inspection shall reject a `StaticBuckets` variant whose largest declared `seq_lengths` is below `tokenizer.max_tokens` with a typed `InferError::ManifestInvalid`, and a runtime shape that no declared bucket can represent shall fail with `InferError::ShapeMismatch` instead of being shortened; this closes audit A11 (silent NPU truncation) together with WP-2.10's chunking limit. | unit `static_bucket_variant_below_max_tokens_is_rejected_at_inspection`; unit `bucket_dispatch_matches_spec0005_r18`; unit `unrepresentable_shape_fails_instead_of_truncating`; property `bucket_is_never_smaller_than_the_input` | Open |
| SPEC-0012-R17 | A provider variant shall be allowed to embed for an index generation only when it meets the active manifest's parity thresholds (currently `min_mean_cosine` 0.99 and `min_neighbor_recall_at_100` 0.98, SPEC-0005 §4.1) against the CPU reference on the committed parity vectors; the Intel NPU gate result shall be reported per graph and per bucket actually exercised, a graph that is not exercised shall not be reported as passing, and the report shall record the EP library's licence and its ADR-0022 status (R30). | gate NPU parity (report, §6.2); `hw-tests` `intel_npu_embedder_parity_meets_manifest_tolerance`; unit `unexercised_bucket_is_not_reported_as_passing`; unit `npu_report_records_ep_licence_status` | Open |
| SPEC-0012-R18 | If the WP-5.2 report does not show the native OpenVINO API beating the OpenVINO EP by the methodology §8.6 margin on the same graph, device, and driver, then the workspace shall contain no native OpenVINO dependency, no bundled OpenVINO IR asset, and no LFS rule for one; the outcome shall be recorded in an ADR that resolves ADR-0019 decision 5 and plan §13 for the Intel NPU role. | inspection `no_native_openvino_dependency_or_ir`; inspection `no_model_lfs_rule`; committed WP-5.2 report plus ADR | Open |

### 3.3 WP-5.3, WP-5.4, WP-5.5 — QNN, VitisAI, CoreML

WP-5.3–WP-5.5 instantiate the WP-5.1 contract for one vendor each; they add no
new policy. Each adds a presence predicate, a variant predicate, and a
hardware-gated parity test.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R19 | Where the platform is Windows on ARM64 with a Qualcomm Hexagon NPU and a supported driver, the engine shall accept the QNN EP from the asset cache only for variants whose `precision` is a quantized form (`int8_static_qdq` or `int8_dynamic`), only when the EP binary has passed the licence gate (R30), and shall apply the same parity-on-load, bucket, compiled-cache, and fallback rules as R6, R7, R15, and R16. | unit `qnn_requires_arm64_and_qualcomm_npu`; unit `qnn_rejects_non_quantized_variant`; unit `qnn_is_refused_without_an_allowed_ep_licence`; `hw-tests` `qnn_parity_on_snapdragon_x` | Open |
| SPEC-0012-R20 | Where the platform has an AMD XDNA NPU (Ryzen AI) with a supported driver, the engine shall accept the VitisAI EP from the asset cache only when its binary has passed the licence gate (R30), under the same variant, parity, bucket, cache, and fallback contract as R19. | unit `vitisai_requires_amd_xdna_present`; unit `vitisai_is_refused_without_an_allowed_ep_licence`; `hw-tests` `vitisai_parity_on_ryzen_ai` | Open |
| SPEC-0012-R21 | Where the platform is macOS on Apple silicon and the active variant declares CoreML, the engine shall accept the CoreML EP from the app bundle only when the bundled framework's licence has passed the licence gate (R30), under the same parity, bucket, cache, and fallback contract as R19, and shall not use CoreML for a variant that does not declare it. | unit `coreml_requires_macos_arm64`; unit `coreml_is_not_used_for_an_undeclared_variant`; `hw-tests` `coreml_parity_on_apple_silicon` | Open |

### 3.4 WP-5.6 — Windows ML as an EP supplier

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R22 | When an execution provider is supplied by the operating system through Windows ML, the engine shall model it as `EpSupplier::WindowsMl` over the same `ProviderKind`, apply every rule of §3.1 unchanged, keep the manifest free of a supplier value, and record the supplier in diagnostics; choosing a supplier shall not change the model, variant, `parity_group`, `space_key`, or the index generation. | unit `windows_ml_supplier_maps_to_the_same_provider_kind`; unit `supplier_choice_does_not_change_space_recipe`; unit `manifest_has_no_supplier_field`; committed WP-5.6 report plus ADR | Open |

### 3.5 WP-5.7 — CUDA freeze and removal (Superseded by ADR-0053)

R23 and R24 are retained for traceability and never reused. [ADR-0053](../adr/0053-webgpu-replaces-cuda.md)
removes the CUDA surface entirely; §3.7 (R39–R46) defines the WebGPU provider.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R23 | The engine shall never select `ProviderKind::Cuda` under `Auto`, shall never offer it in a provider choice, shall never provision a CUDA runtime, and shall report a variant whose only declared provider is `Cuda` as unusable with `ProviderRefused` instead of loading it. | unit `auto_never_selects_cuda`; unit `cuda_only_variant_is_reported_unusable`; unit `cuda_is_not_provisionable` | Superseded (ADR-0053; CUDA removed) |
| SPEC-0012-R24 | Any remaining CUDA code path shall be behind a non-default cargo feature that is absent from release builds and from the default workspace feature set, and the removal shall leave the CPU and NPU paths unchanged. | inspection `cuda_code_is_feature_gated_and_not_default`; existing CPU and NPU tests pass unchanged | Superseded (ADR-0053; CUDA removed) |

### 3.6 Cross-cutting — budgets, energy, privacy

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R25 | While an accelerator is active for indexing, the engine shall keep peak RSS on `sdc-m` within R3 (≤ 1.75 GB, [ADR-0064](../adr/0064-memory-pressure-relief.md)); it shall compare the `peak_rss_bytes` recorded by R5's `Indexing` measurement for that device against the R3 ceiling and refuse that device for `Indexing` on that device only when a recorded value exceeds it, reporting the refusal; a `None` value (no OS counter) shall neither pass nor refuse the device — it stays enabled and the gap is reported — and the benchmark report shall state peak RSS per provider and device. | gate R3 (§6.2); unit `gate_r3_peak_rss_with_accelerator`; unit `device_failing_r3_is_refused_for_indexing`; unit `device_without_peak_rss_stays_enabled_and_reports_gap` | Open |
| SPEC-0012-R26 | Cold start to semantic-capable with a warm compiled-model cache shall stay within R6 (≤ 3 s) for every provider and device the engine enables; a device whose warm start exceeds R6 shall be refused for `Query` on that device only, with the refusal reported. | gate R6 (§6.2); unit `gate_r6_warm_start_with_compiled_cache`; unit `device_failing_r6_is_refused_for_query` | Open |
| SPEC-0012-R27 | Enabling an accelerator, and running `full_speed`, shall not push the S5 interference ratio above 1.5; queries shall still preempt indexing (ADR-0025 item 4). | gate S5 (§6.2); unit `gate_s5_interference_with_accelerator` | Open |
| SPEC-0012-R28 | The engine shall record an energy sample per workload and provider where the platform exposes a counter, record `Unavailable` where it does not (never an estimate), and every provider report shall state energy per 1 000 passages for indexing and per 1 000 queries for query embedding. | unit `energy_is_unavailable_without_a_counter`; unit `energy_sample_schema_is_versioned`; committed reports (WP-5.2–WP-5.6) | Open |
| SPEC-0012-R29 | Every provider-layer output — events, diagnostics, measurement records, and compiled-cache keys — shall contain no document content, query text, user path, host name, or account identifier, and shall send nothing over the network. | unit `measurement_records_contain_no_user_data`; unit `compiled_cache_key_contains_only_public_identifiers`; inspection `provider_layer_has_no_network_or_telemetry`; traffic capture reviewed in WP-6.6 | Open |
| SPEC-0012-R30 | Before a vendor execution-provider binary (OpenVINO, QNN, VitisAI, CoreML, or any Windows ML-supplied EP) is published as an asset or loaded, its redistribution terms and those of its required runtime pieces shall be recorded and pass ADR-0022, and the engine shall refuse a binary whose recorded status is not `allowed` with `ProviderRefused { LicenceRefused }`; a `review_required` EP binary is refused **even when** SPEC-0005's `allow_review_required_license` flag is set, because that flag governs model weights and this rule governs shipped vendor runtimes; where the terms are unclear, the work package shall stop and the item shall go to the maintainer queue rather than ship. The native WebGPU plugin and the ONNX Runtime build are MIT and shall be recorded as `allowed` normal assets; 1.0 uses no `vendor_user_accepted` runtime and no local terms-acceptance record (ADR-0053 decision 9). | unit `ep_binary_licence_must_be_allowed_before_load`; unit `review_required_ep_is_refused_even_with_the_model_licence_flag`; unit `webgpu_plugin_is_mit_and_allowed`; inspection `every_ep_asset_has_an_adr0022_record`; WP-5.2–WP-5.6 reports record licence and status per EP; plan §16 item | Open (amended v0.6, ADR-0053; WP-5.1 base implemented) |

### 3.7 WP-5.10 & WP-5.11 — Opt-in WebGPU execution provider (ADR-0053)

R31–R38 were the v0.5 CUDA requirements. They are **Superseded by
[ADR-0053](../adr/0053-webgpu-replaces-cuda.md)** and were never implemented;
the IDs stay in the record and are never reused. The WebGPU requirements are
R39–R46.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R31 | (Superseded) When the CUDA acceleration pack is installed and its `vendor_user_accepted` terms acceptance is verified, the engine loads the CUDA-enabled ONNX Runtime core library for the process; absent or unaccepted, it loads the CPU build. | — | Superseded (ADR-0053) |
| SPEC-0012-R32 | (Superseded) Before registering the CUDA execution provider, `seeky-infer` preloads each required NVIDIA shared library by absolute path in topological order inside the asset cache, without touching `PATH` or `LD_LIBRARY_PATH`. | — | Superseded (ADR-0053) |
| SPEC-0012-R33 | (Superseded) Every component loaded on `ProviderKind::Cuda` executes parity-on-load unchanged; a failure disables CUDA for that component only. | — | Superseded (ADR-0053) |
| SPEC-0012-R34 | (Superseded) `Auto` selects `Cuda` only when installed, present, parity-validated, power-permitted, and measured faster; `Explicit(Cuda)`/`Backend::Cuda` target it with CPU fallback. | — | Superseded (ADR-0053) |
| SPEC-0012-R35 | (Superseded) `Cuda` is refused with `NotPresent` or `DriverUnsupported` on unsupported hardware and the engine serves CPU. | — | Superseded (ADR-0053) |
| SPEC-0012-R36 | (Superseded) CUDA sessions use deterministic, bounded EP options (heuristic cuDNN, same-as-requested arena, memory ceiling, default-stream copy). | — | Superseded (ADR-0053) |
| SPEC-0012-R37 | (Superseded) WP-5.8 deletes the `cuda-poc` feature, `cuda_poc.rs`, the release guard, `ProviderKind::frozen_refusal`, and `ProviderRefusal::CudaFrozen`. | — | Superseded (ADR-0053) |
| SPEC-0012-R38 | (Superseded) The WP-5.9 CUDA gate report decides whether the CUDA pack is offered in 1.0. | — | Superseded (ADR-0053) |
| SPEC-0012-R39 | Where the opt-in WebGPU pack is installed, the engine shall register the plugin library from its absolute path inside the asset cache when the first WebGPU session is created, using ONNX Runtime 1.32.x and the EP-plugin API (`Environment::register_ep_library` plus `SessionBuilder::with_devices`); it shall attach the discovered WebGPU EP device with the platform's Dawn backend, keep the CPU execution provider available for graph nodes the WebGPU kernels do not cover, and leave every CPU-only session unchanged; installing the pack shall take effect in the running process — its plugin path is handed to the live provider registry and registered on the first WebGPU session, as for a pack present at start — and removing it shall take effect at the next application start, while `ProviderPolicy` changes shall continue to apply to new sessions without a restart (R12); no `PATH`, `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH` shall be read or mutated (R2 unchanged). | unit `webgpu_default_embedder_matches_cpu_reference`; unit `webgpu_pack_absent_leaves_cpu_sessions_unchanged`; unit `webgpu_init_never_mutates_process_environment`; `hw-tests` `webgpu_cpu_provider_matches_cpu_reference` | Hardware-free rows done in WP-5.10; the `hw-tests` row is WP-5.11's, so this is not Implemented yet |
| SPEC-0012-R40 | The WebGPU provider shall be offered on Windows x64 through Direct3D 12, Linux x64 through Vulkan, and macOS arm64 through Metal; on any other OS/architecture it shall be refused with `ProviderRefusal::NotPresent` before a library is loaded, and a machine with no GPU shall be refused the same way. Windows arm64 and Linux arm64 shall not be offered in 1.0 even though the plugin supports them, until the WP-5.11 gate is run there and the platform matrix is updated. | unit `webgpu_is_supported_on_the_shipped_platforms`; unit `webgpu_is_supported_on_the_shipped_platforms`; unit `webgpu_refuses_a_machine_without_a_gpu`; unit `webgpu_is_supported_on_the_shipped_platforms` | Implemented (WP-5.10) |
| SPEC-0012-R41 | When the pack is not installed, the engine shall report `ProviderState::Refused(ProviderRefusal::NotProvisioned)` and count no library bytes; when the plugin is present but fails to register or exposes no GPU device, the engine shall fall back to CPU with `InferEvent::ProviderFallback { reason: LoadFailed }` and `ProviderEvent::ProviderRefused`, never a panic or a search error. | unit `webgpu_reports_not_provisioned_until_the_plugin_is_configured`; unit `webgpu_registration_failure_falls_back_to_cpu`; unit `webgpu_no_device_falls_back_to_cpu` | Implemented (WP-5.10) |
| SPEC-0012-R42 | Every model component loaded on `ProviderKind::WebGpu` (text embedder, reranker when enabled, OCR models) shall execute SPEC-0005-R17 parity-on-load unchanged against its committed CPU reference vectors, keyed by the existing `(model_id, revision, variant_id, provider, ort_version, device_fingerprint)` tuple; a component that fails parity shall disable WebGPU for that component only and serve it on CPU, without changing the model, variant, `space_key`, index generation, or parity tolerance. ONNX Runtime may leave unsupported graph nodes on CPU; the parity verdict, not node placement, decides whether the component may serve. | unit `webgpu_parity_failure_disables_only_failing_component`; unit `webgpu_parity_reuses_spec0005_tuple_and_tolerance`; `hw-tests` `webgpu_default_embedder_meets_parity_tolerance` | Implemented (WP-5.10 hardware-free rows; WP-5.11 `hw-tests` row, min cosine 1.000000000 vs tolerance 0.99 on the RTX 3090) |
| SPEC-0012-R43 | `ProviderPolicy::Auto` shall select `WebGpu` for a workload (`Query` or `Indexing`) only when the pack is installed, a supported GPU is present, parity has passed for that component (R42), the power and background-indexing policy permits it (R9), and its measured workload metric beats CPU by at least `providers.auto_min_improvement`; there shall be no fixed GPU-first order. `ProviderPolicy::Explicit(WebGpu)` (and `Backend::WebGpu` in the engine selector) shall target `WebGpu` for every workload when eligible and fall back to CPU with `ProviderFallback` on any unavailability, load, parity, or runtime failure (R7, R8). | unit `auto_selects_webgpu_only_when_measured_faster_than_cpu`; unit `auto_keeps_cpu_for_query_when_webgpu_is_slower_on_batch1`; unit `explicit_webgpu_and_backend_webgpu_resolve_to_webgpu_with_cpu_fallback` | Implemented (WP-5.10); refined by R58 (v0.11): overlapping interquartile ranges are also a CPU tie |
| SPEC-0012-R44 | When registering the WebGPU execution provider on a session, `seeky-infer` shall set the platform Dawn backend (`D3D12` on Windows, `Vulkan` on Linux, `Metal` on macOS) and a high-performance power preference, and shall attach one ORT EP device as the session anchor. On Windows it shall select that device by its live LUID; on Linux it shall attach one WebGPU EP device and bind the physical Vulkan adapter by the saved `deviceUUID`/`driverUUID`, as the provider-level verification below requires. It shall not enable exhaustive autotuning, shall not force a CPU-only graph, and shall not set a device option that changes the model, precision, or parity tolerance. Automatic keeps the platform backend and power preference. An explicit choice requires an adapter-aware WebGPU pack and a unique physical identity, never an OS inventory ordinal. On Windows, a unique ORT device carries the live LUID; the pack binds it through Dawn's D3D12 request and verifies the native device. On Linux, the adapter-aware pack enumerates the runtime's Vulkan adapters; a selectable adapter has nonzero `deviceUUID` and `driverUUID`, the engine binds it with the current `deviceUUID` plus `driverUUID`, and the pack verifies the created adapter's `AdapterPropertiesVulkanUUIDs` before inference. ORT's Linux EP device is the attach slot, not the identity: its `pci_bus_id` metadata is not compared with the runtime list, and the active name comes from the verified runtime choice. An unavailable, zero-UUID, duplicate-UUID, ambiguous or failed explicit choice shall fall back to CPU without selecting another GPU (ADR-0093 as amended by ADR-0094). | unit `ep_options_use_the_platform_backend_and_high_performance`; unit `webgpu_ep_options_do_not_change_precision_or_parity`; unit `linux_adapter_choices_use_the_runtime_export_identity`; unit `linux_adapter_key_ignores_driver_uuid_changes`; unit `linux_zero_uuid_adapter_is_not_selectable`; unit `linux_zero_driver_uuid_adapter_is_not_selectable`; unit `linux_duplicate_device_uuid_is_not_selectable`; unit `linux_software_adapter_is_not_selectable`; unit `explicit_adapter_passes_platform_binding_options`; unit `linux_adapter_binding_requires_device_and_driver_uuid` | Implemented (WP-5.10; v0.17 adds the Linux binding) |
| SPEC-0012-R45 | The workspace shall contain no CUDA implementation or 1.0 CUDA surface: no `ProviderKind::Cuda`, `Backend::Cuda`, `cuda-poc` feature, `cuda_poc.rs`, `ProviderRefusal::CudaFrozen`, CUDA pack, CUDA offer, CUDA Settings row, NVIDIA origin, or `vendor_user_accepted` runtime; historical ADR-0050, R23/R24, and R31–R38 remain as Superseded records only. | inspection `no_cuda_implementation_or_1_0_surface`; unit `provider_kind_serializes_webgpu_and_has_no_cuda`; unit `backend_parse_accepts_webgpu_and_rejects_cuda` | Implemented (WP-5.10) |
| SPEC-0012-R46 | Before the WebGPU pack is offered in Release 1.0, a committed WP-5.11 report on the maintainer workstation's GPU (measured separately from every T1 CPU locked budget) shall report per-component parity (mean cosine and Recall@100 against the CPU reference), indexing passages/s on `sdc-s` with 95 % CI for T2 CPU and WebGPU, batch-1 query p50/p95, S5 interference with WebGPU indexing active, R6 warm-cache cold start with the pack installed, peak RSS, peak VRAM, and per-platform pack download and installed sizes; shipping the pack requires embedder parity passing SPEC-0005 §4.1 thresholds, WebGPU indexing throughput ≥ 1.5× T2 CPU (ADR-0057), S5 ≤ 1.5, and R6 ≤ 3 s. If the gate fails, the pack is not offered in 1.0 through a superseding ADR, never silently. | gate WebGPU 1.0 pack (WP-5.11 report, §6.2); unit `webgpu_gate_verdict_checks_all_decision10_criteria`; unit `webgpu_gate_ships_the_measured_wp_5_11_report` | Implemented (WP-5.11, [U4 report](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md): 1.65×, CI 1.54–1.71) |

### 3.8 WP-5.12 — Scoped provider diagnostics and the speed test (Accepted v0.9)

R47–R51 are additive; R4's choice (CPU serves an unmeasured or slower
accelerator) and R11's rules are unchanged. R47 bumps
`PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` to 2 as R11 requires for a changed event
shape.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0012-R47 | Every `ProviderEvent::ProviderRefused` that results from a selection for a component about to load (every emitter today, including the reranker's, whose refusals v0.8 computed but never reported) shall carry `scope: Some(RefusalScope { model_id, revision, component, workload })` naming that component (the §5.16 selection key) and the workload the selection was for; `scope: None` is reserved for a future refusal not tied to one component and is omitted from the JSON when absent. The engine shall report a load decision's refusals with every load decision (startup, policy change, pack install, speed-test rebuild) rather than once per process, so a changed reason and an evicted event are both reported again. `ProviderDiagnostics` shall carry `first_seq: u64`, the process-monotonic sequence number of its first event (each later event is `first_seq + index`; a channel envelope carries its one event's number), so a consumer can drop overlap by sequence and never by content. `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` shall be 2, and the JSON golden of R11 shall cover a scoped and an unscoped refusal and `first_seq`. | unit `refusal_from_selection_names_component_and_workload`; unit `unscoped_refusal_omits_scope_in_json`; unit `refusals_are_reported_with_every_load_decision`; unit `diagnostics_events_carry_monotonic_sequence_numbers`; unit `channel_envelope_carries_the_engine_sequence_number`; unit `provider_diagnostics_roundtrips_every_variant`; unit `diagnostics_schema_version_covers_every_variant` | Implemented (WP-5.12) |
| SPEC-0012-R48 | Under `Auto`, an accelerator with no measurement record for the selection's tuple, or whose tuple has no CPU baseline record, shall be refused with `ProviderRefusal::NotMeasured`; `NotFasterThanCpu` shall be used only when both records exist and the accelerator's improvement over CPU is below `providers.auto_min_improvement` (or is not finite). CPU serves in both cases (R4 unchanged). | unit `unmeasured_accelerator_is_refused_as_not_measured`; unit `missing_cpu_baseline_is_refused_as_not_measured`; unit `slower_measured_accelerator_is_refused_as_not_faster`; unit `auto_is_cpu_only_without_measurements` | Implemented (WP-5.12); refined by R58 (v0.11): an interquartile-range tie is also `NotFasterThanCpu` |
| SPEC-0012-R49 | When a load decision selected both workloads of a shared-session component — the engine selects `Indexing` only while the governor is not `Paused`, and never for the reranker, whose loads select `Query` only — and `Auto` chose an accelerator for one workload and another provider for the other, so the engine serves the component on CPU, it shall report `ProviderRefused { reason: WorkloadSplit }` for that accelerator, scoped (R47) to the workload it won. Text embedding is governed by R52–R54. Selections that agree, and decisions that selected one workload only, shall report no `WorkloadSplit`. | unit `split_selection_reports_workload_split_for_the_winning_workload`; unit `agreeing_selections_report_no_workload_split`; unit `paused_indexing_reports_no_workload_split` | Superseded by R55 (v0.11); was Implemented (WP-5.12; OCR was the shared-session component that selected both workloads) |
| SPEC-0012-R50 | The speed test (`ModelRegistry::benchmark_providers`) shall load components with a measurement-purpose session configuration that emits no `ProviderEvent::ProviderSelected`. It shall key every record by the component's selection key — the (revision, variant id) the engine's selection looks up for that component (§5.16), computed by one shared function on both sides — and, for every component it measures (text embedder, reranker, OCR), shall persist an accelerator record only when the measured session reports the requested provider and ran the variant of that key; a session whose descriptor is absent (an OCR engine may have none) or differs records nothing for the accelerator. | unit `measurement_loads_emit_no_provider_selected`; unit `speed_test_keeps_only_records_of_the_requested_provider`; unit `speed_test_skips_a_session_without_a_descriptor`; unit `speed_test_keys_records_by_the_selection_key` | Implemented (WP-5.12) |
| SPEC-0012-R51 | After the speed test persists its records, `Engine::benchmark_providers` shall run one post-measurement rebuild step that loads the text embedder under the configured policy before it returns (the reranker and OCR are already reloaded), so the next `ProviderSelected` for each component reflects that policy and the new measurements. The step is the same load a search would make next, with the same lock, cost (bounded by R6's 3 s warm start), parity check, and capability reporting (SPEC-0013-R17): it adds no new failure state, and a failure leaves the returned report intact and is retried by the next search or indexing job. The rebuild step shall be a separate engine function testable with a fake embedder; the full speed-test path is `hw-tests`. | unit `post_measurement_rebuild_loads_the_embedder_under_the_policy`; unit `speed_test_report_survives_a_failed_rebuild`; `hw-tests` `speed_test_leaves_the_embedder_loaded_under_the_configured_policy` | Implemented (WP-5.12; `hw-tests` row run on the RTX 3090 workstation) |

## 4. Interfaces

Shapes are normative; private helper names are not. All public types live in
`seeky-core` (dependency limit unchanged: `std`, `serde`, `thiserror`,
SPEC-0001-R14); implementation lives in `seeky-infer`.

### 4.1 Provider identity and hardware profile (in `seeky-core`)

```rust
/// Reuses SPEC-0005 §4.1 `ProviderKind` unchanged: Cpu, OpenVino, Qnn, VitisAi,
/// CoreMl, WebGpu. `WebGpu` is enabled when the opt-in pack is installed and
/// parity-validated (R39–R46, ADR-0053); CUDA is not a provider kind.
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
pub enum GpuVendor { Intel, Nvidia, Amd, Apple, Qualcomm, Other }
pub enum ProbeField { Cpu, Npu, Gpu, Power }
pub enum ProbeCompleteness { Complete, Partial { missing: Vec<ProbeField> } }

pub struct CpuInfo { pub isa: CpuIsaLevel, pub physical_cores: u16, pub logical_cores: u16 }

pub struct NpuInfo {
    pub vendor: NpuVendor,          // Intel, Qualcomm, Amd, Apple, Other
    pub device_name: String,        // public device name, e.g. "Intel AI Boost"
    pub driver_version: Option<String>,
    pub device_index: u8,
}

pub struct GpuInfo {
    pub vendor: GpuVendor,
    pub is_discrete: bool,
    pub device_index: u8,
}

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

**Text session policy (v0.10).** `SessionConfig.indexing_provider_policy` is an
optional text-only override. `None` preserves the current same-policy behavior.
It is an in-process load option, with no persisted setting. `provider_policy`
continues to configure the query workload and single-session components.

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
    BudgetExceeded, NotFasterThanCpu, PowerPolicy, LoadFailed,
    LicenceRefused,   // ADR-0022 status is not `allowed` (R30)
}
// Note: `CudaFrozen` (v0.4) was removed with the CUDA surface (ADR-0053).
// `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` remains 1 because `ProviderEvent`
// gains no variant and the pre-1.0 freeze refusal is retired.
// v0.9 (§4.6) adds `NotMeasured` and `WorkloadSplit` and bumps it to 2.

pub struct EnergySample { pub microjoules_per_item: Option<u64> } // None = Unavailable

pub enum WorkloadMetric {          // one variant per workload; never compared across them
    QueryLatency { p50_us: u64, p95_us: u64 },
    IndexingThroughput { items_per_second: f64 },
}

pub struct WorkloadMeasurement {
    pub schema_version: u16,         // = MEASUREMENT_SCHEMA_VERSION, bumped on any field change
    pub provider: ProviderId,
    pub workload: Workload,          // SPEC-0005 §4.2
    pub model_revision: String,
    pub variant_id: String,
    pub ort_version: String,         // part of the cache key (SPEC-0005-R17)
    pub device_fingerprint: String,  // public identifiers only (R29)
    pub driver_version: Option<String>,
    pub metric: WorkloadMetric,      // Query: p50/p95 batch-1 µs; Indexing: items/s
    /// Peak resident bytes observed over the timed `Indexing` window on this
    /// device; `None` for `Query` records and when the OS cannot report it.
    /// This is the value R25 compares with R3 — `Auto` never needs the
    /// committed gate report at runtime.
    pub peak_rss_bytes: Option<u64>,
    pub energy: EnergySample,
    pub measured_at_unix_s: u64,
}

pub const MEASUREMENT_SCHEMA_VERSION: u16 = 1;

pub struct MeasurementTable { pub schema_version: u16, pub records: Vec<WorkloadMeasurement> }

pub struct SelectionInputs<'a> {
    pub model_revision: &'a str,
    pub variant_id: &'a str,
    pub workload: Workload,
    pub providers: &'a [ProviderAvailability],
    pub measurements: &'a MeasurementTable,
    pub power: PowerState,
    pub governor: GovernorHint,          // SPEC-0005 §4.2, implemented; consumed here
    pub policy: ProviderPolicy,          // SPEC-0005 §4.2
    pub min_improvement: f64,            // providers.auto_min_improvement
    pub use_gpu_for_background_indexing: bool, // providers.use_gpu_for_background_indexing (R9, ADR-0050)
}

pub struct Selection {                      // never empty
    pub chosen: ProviderId,
    pub refused: Vec<(ProviderId, ProviderRefusal)>,
}

/// Pure and total (R14).
pub fn select_provider(inputs: &SelectionInputs<'_>) -> Selection;
```

### 4.3 Provider events (in `seeky-core`)

`InferEvent` (SPEC-0005 §4.4) is unchanged and gains no variant.
`ProviderEvent` is provider diagnostics delivered below; it is not a v1 Tauri
event.

```rust
pub const PROVIDER_DIAGNOSTICS_SCHEMA_VERSION: u16 = 1; // 2 from v0.9 (§4.6, R47)

/// The versioned diagnostic surface: one value a consumer may persist or show.
pub struct ProviderDiagnostics {
    pub schema_version: u16,
    pub events: Vec<ProviderEvent>,
}

pub enum ProviderEvent {
    HardwareDetected { profile: HardwareProfile },  // public fields only
    ProviderMeasured { measurement: WorkloadMeasurement },
    ProviderSelected { model_id: String, revision: String, component: String,
                       workload: Workload, provider: ProviderId },
    ProviderRefused  { provider: ProviderId, reason: ProviderRefusal }, // + scope, v0.9 §4.6
    GpuTierOffered   { provider: ProviderId },       // state persists in settings (R10)
    CompiledCacheHit { provider: ProviderId, variant_id: String },
    CompiledCacheMiss{ provider: ProviderId, variant_id: String },
}

/// Push surface for the provider diagnostics. Additive to SPEC-0005's
/// `InferEventSink` (its `init` signature is unchanged); the shell installs one
/// implementation, and a caller that cannot subscribe polls
/// `ModelRegistry::provider_diagnostics()`.
pub trait ProviderEventSink: Send + Sync {
    fn on_provider_event(&self, event: &ProviderEvent);
}

impl ModelRegistry {   // SPEC-0005 §4.3; additive, `init` unchanged
    pub fn set_provider_event_sink(&self, sink: Arc<dyn ProviderEventSink>);
    pub fn provider_diagnostics(&self) -> ProviderDiagnostics;
}
```

A parity result is **not** a `ProviderEvent`: it stays
`InferEvent::ParityVerified` / `ProviderFallback` (SPEC-0005 §4.4, R6). Adding a
variant to `ProviderEvent` bumps `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` (R11).

**Forwarding surface.** `seeky-infer` retains the events in
`ProviderDiagnostics` and delivers them to an optional `ProviderEventSink`
installed with `ModelRegistry::set_provider_event_sink` (additive; SPEC-0005's
`init` is untouched). `seeky-engine` forwards them to the shell's
`apps/desktop/src-tauri` implementation for the settings/diagnostics screen
(SPEC-0014 / WP-7.6). This is not a v1 Tauri event: `EngineEvents`
(SPEC-0002 §4.1) gains no variant and no v1 payload changes in this spec; if a
later change wants provider events on that channel, it belongs to SPEC-0002 v2
(WP-4.3, not yet written) — SPEC-0002 §9 is the v1.1 evaluation extension and
carries no provider events.

### 4.4 Provider runtime surface (inside `seeky-infer`)

```rust
pub struct OrtRuntimeConfig { /* SPEC-0005 §4.3, unchanged */ }

/// One concrete EP loaded from the asset cache. Never public outside the crate.
pub(crate) trait EpLoader: Send + Sync {
    fn id(&self) -> ProviderId;
    fn probe(&self, profile: &HardwareProfile) -> ProviderState;
    fn register(&self, session: &mut SessionBuilder) -> Result<(), ProviderError>;
    /// Returns SPEC-0005-R18's cache path unchanged; None when the variant is
    /// not `cacheable_compiled_blob` or the cache is disabled.
    fn compiled_cache_dir(&self, key: &CompiledCacheKey) -> Option<PathBuf>;
}

/// The accepted cache-path elements of SPEC-0005-R18:
/// `<cache-dir>/ort/<model-hash>/<variant>/<provider>/`. No supplier, driver,
/// device, or path element is added (R29); the supplier changes only which
/// process loads the library, never where ORT writes.
pub(crate) struct CompiledCacheKey {
    pub model_hash: String,        // manifest variant digest used by SPEC-0005-R18
    pub variant_id: String,
    pub provider: ProviderKind,    // ProviderKind, lowercase, as R18 specifies
}
```

### 4.5 Configuration keys (defaults; each has an owner)

| Key | Default | Owner |
|---|---|---|
| `providers.policy` | `auto` (`cpu` or a provider name to override) | WP-5.1; ADR-0025 |
| `providers.auto_min_improvement` | `0.10` (10 % over CPU, provisional) | WP-5.2 + budgets ADR (§7 Q4) |
| `providers.max_measurement_ms` | `2000` per candidate | WP-5.2 |
| `providers.measure_on_first_use` | `true` | WP-5.1 |
| `providers.probe_timeout_ms` | `250` per probe field | WP-5.1 |
| `providers.compile_timeout_ms` | `120000` per EP-context compile | WP-5.2 |
| `providers.compiled_cache_enabled` | `true` | WP-5.2 |
| `providers.energy_reporting` | `true` | WP-5.2; ADR-0025 |
| `providers.use_gpu_for_background_indexing` | `false` (matters only when the WebGPU pack is installed); a stored value stays | ADR-0125 decision 4 |

### 4.6 v0.9 interface changes (WP-5.12, R47–R50)

These amend the §4.2 and §4.3 blocks; where they differ, this section wins.

```rust
pub enum ProviderRefusal {
    NotProvisioned, NotPresent, DriverUnsupported, ParityFailed,
    BudgetExceeded, NotFasterThanCpu, PowerPolicy, LoadFailed,
    LicenceRefused,
    NotMeasured,    // no record for the tuple, or no CPU baseline (R48)
    WorkloadSplit,  // legacy wire value and shared-session components (R49)
}

pub struct RefusalScope {
    pub model_id: String,
    pub revision: String,
    pub component: String,
    pub workload: Workload,
}

pub enum ProviderEvent {
    // … unchanged variants …
    ProviderRefused { provider: ProviderId, reason: ProviderRefusal,
                      #[serde(default, skip_serializing_if = "Option::is_none")]
                      scope: Option<RefusalScope> },   // R47
}

pub struct ProviderDiagnostics {
    pub schema_version: u16,
    pub first_seq: u64,          // sequence number of events[0] (R47)
    pub events: Vec<ProviderEvent>,
}

pub const PROVIDER_DIAGNOSTICS_SCHEMA_VERSION: u16 = 2;   // was 1 (R47)
```

`Selection.refused` keeps its shape; the engine attaches the scope when it
reports a selection's refusals, because only it knows the component being
loaded.

**Sequence numbers.** The numbers consumers see are assigned by the engine's
retained store (`seeky-engine`'s `ProviderEvents`), the only store
`Engine::provider_diagnostics()` returns and the one the engine's own
refusals are emitted into: `emit` assigns the next number under the same lock
that guards retention, starting at 0 each process, never persisted (the
diagnostics are in memory only). Events forwarded from `seeky-infer` through
the existing `ProviderEventSink` are numbered when the engine retains them;
`seeky-infer`'s own registry envelope numbers its events independently and is
not a consumer surface. The engine forwards to the shell through a new
seeky-core trait, so the channel envelope carries the same number as the
command read:

```rust
/// Engine -> shell edge (R47). `ProviderEventSink` (seeky-infer -> engine) is
/// unchanged.
pub trait SequencedProviderEventSink: Send + Sync {
    fn on_provider_event(&self, seq: u64, event: &ProviderEvent);
}
// Engine::set_provider_event_sink takes Arc<dyn SequencedProviderEventSink>;
// the shell builds the channel envelope { schema_version: 2, first_seq: seq,
// events: [event] }.
```

`emit` numbers an event before it forwards it and forwards in sequence order,
so a push never carries a number lower than one a command read has already
returned. A measurement-purpose load (R50) is a `seeky-infer` session-config
flag, not a new public policy: `ProviderPolicy` is unchanged, and a serving
load never sets the flag. `MEASUREMENT_SCHEMA_VERSION` stays 1; the record's
fields do not change, only which variant id the speed test writes.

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

State is a roll-up **for the variant in use**: (provider, component, model
revision, `variant_id`, ORT version, device fingerprint, driver version).
`ParityChecked` is not a second parity cache — it mirrors SPEC-0005-R17's verdict
for that exact tuple; the other transitions are this layer's own. A refused state
is cached for the process and re-evaluated on the next start or when the
hardware profile changes.

### 5.2 Detection

Detection runs once at engine start and on an explicit diagnostics refresh. Each
probe is independent: an OS call that fails (permission, missing driver query,
timeout) marks that field `Unknown`; it never aborts startup and never downgrades
a provider from `Eligible` to `Refused` on its own. Detection reads device
enumeration APIs only. No `PATH` search, no directory listing of user folders, no
subprocess shell.

### 5.3 Selection

**Text workload dispatch (v0.10).** Permit different providers for the same deployed
graph while preserving ADR-0053's variant constraint. Both sessions retain their
separate pools and existing all-or-nothing runtime fallback. Full Speed and the
background-indexing setting keep their existing power-policy authority.

1. Build `ProviderAvailability` from the profile and the installed asset set.
2. Drop providers refused by policy or preconditions:
   - `WebGpu` when the pack is not installed (`NotProvisioned`), no supported
     GPU is present or the platform/architecture is not one of Windows x64,
     Linux x64, or macOS arm64 (`NotPresent`, R40), or the plugin or its device
     cannot be registered (`LoadFailed`, R41);
   - a discrete GPU for `Indexing` when `GovernorHint::allow_discrete_gpu` is
     `false` (default mode) **unless** the opt-in WebGPU pack is installed,
     `power == Ac`, and `providers.use_gpu_for_background_indexing` is `true`
     (off by default, ADR-0125 decision 4, R9). On battery in default mode, or
     when `use_gpu_for_background_indexing` is `false`, a discrete GPU is refused
     for `Indexing` with `PowerPolicy`, also when the policy is `Explicit`; `PowerState::Unknown` is treated as AC
     (ADR-0073 decision 9), so a Linux discrete GPU is not refused for want of
     a readable power source. When
     `GovernorHint::allow_discrete_gpu` is `true` (full-speed indexing), a
     provisioned discrete GPU is eligible for `Indexing` even on battery; the
     battery state is surfaced so SPEC-0014 can show it.
3. Drop providers without a measurement for this tuple — **this is why `Auto`
   is CPU-only until something has been measured** (R4); from v0.9 the
   refusal reason is `NotMeasured` (R48).
4. Drop providers not better than CPU by `min_improvement` (`NotFasterThanCpu`);
   from v0.11 (R58), also those whose interquartile range overlaps CPU's.
5. Order the survivors for this request:
   - if `workload == Indexing`, `power == Battery` and
     `GovernorHint::allow_discrete_gpu` is false (default mode), **energy first**:
     ascending measured `EnergySample` (a provider with `Unavailable` energy
     sorts after any measured one and is never preferred over CPU on that
     basis), then the workload metric, then CPU (ADR-0025 item 3);
   - otherwise the workload metric (ascending latency or descending
     throughput), then lower energy, then CPU.
6. Choose the first candidate in that order.

`GovernorHint` is SPEC-0005 §4.2's implemented type; this spec adds no governor
type and no dependency on SPEC-0007. A paused governor does not run indexing, so
`select_provider` is simply not called for `Indexing` (from v0.11, R56: it is
called, and only the accelerator session is not built while paused); `Query` selection never
reads the hint's indexing fields and never applies the battery ordering.

An explicit accelerator skips these steps. From v0.19 the query session of the text
embedder still compares the two `Query` records (R69).

### 5.4 Measurement protocol

Warm-up on the first batch, then a fixed number of timed repetitions on synthetic
inputs derived from the manifest (bucket shapes, the manifest's `max_tokens`),
never from user documents. Metrics: `Query` → batch-1 p50/p95 in microseconds;
`Indexing` → items/s at the declared throughput batch. Bounded by
`max_measurement_ms`; timing out yields `Refused` only for that attempt and
leaves the record absent (so CPU remains the choice). Energy is sampled around
the timed window when the platform exposes a counter.

For an `Indexing` measurement on a device not measured yet, the same timed window
is wrapped in a peak-working-set observation recorded in `peak_rss_bytes`; a
`Query` measurement leaves it `None`. Where the OS exposes no such counter the
field is `None`, and R25 then reports the gap instead of inventing a pass or a
refusal. Because the window uses synthetic inputs of the manifest's own shapes,
the value is comparable across providers on one device and is the runtime input
R25 refuses on.

The table is written atomically (temp file + rename) into
`<app-data>/assets/cache/providers/measurements.json` and contains public
identifiers only — no path, no user name, no host name. Each record carries
`MEASUREMENT_SCHEMA_VERSION`; a record with a different version is discarded and
re-measured, never reinterpreted.

### 5.5 Parity on load

The mechanism, tolerance, tuple, and fallback are **SPEC-0005-R17's** and are
implemented (WP-2.1); this spec owns only the provider-layer wrapping: call it
before a provider is marked `Eligible`, reuse its cached verification, and never
create a second cache or a second key. It is not re-run by this spec's
measurement pass, and a provider that fails it stays refused for that model
until the tuple changes.

### 5.6 Fallback

Fallback is a state change, not an exception: the failing workload is re-run on
CPU, the event is emitted once, and subsequent calls go straight to CPU until the
next start or an explicit retry (the speed test). All sessions on a provider share
its device, so a failure of one holds for every model that loads later (ADR-0100). A search that started before the failure
completes on CPU. Results are all-or-nothing per call.

From v0.19 (ADR-0103) there are two more reasons. `SlowerThanCpu` comes from the
comparison of R67 and has the same consequences as a failure at runtime.
`DeviceMemoryLow` comes from the check of R68 and holds for one load only.

### 5.7 Buckets and compiled caches

Bucket selection, padding, and truncation at `tokenizer.max_tokens` are
**SPEC-0005-R18's** (implemented) and are not restated here. This spec adds two
composition rules: manifest inspection rejects a `StaticBuckets` variant whose
largest declared `seq_lengths` is below `tokenizer.max_tokens` (otherwise
`max_tokens` truncation could still overflow the largest bucket and force a
silent second truncation — the A11 failure), and a runtime shape no declared
bucket can represent fails with `InferError::ShapeMismatch` instead of being
shortened.

The EP-context / graph-optimization cache uses SPEC-0005-R18's path verbatim
(`<cache-dir>/ort/<model-hash>/<variant>/<provider>/`); this spec adds no path
element, so a provider switch never splits or orphans a cache. An unreadable or
mismatched blob is deleted and treated as a miss (never a failure). Cache size is
bounded and evicted oldest first when the bound is hit.

### 5.8 Energy

Where a counter exists (for example a per-process energy API, RAPL, or a battery
drain estimate over a fixed window), one sample is recorded per measurement.
Where it does not, `Unavailable`. No model is invented. ADR-0025's power policy
consumes the same samples for the battery preference.

### 5.9 Error taxonomy

| Condition | Surface |
|---|---|
| EP library absent, or outside the cache in a release build | `ProviderEvent::ProviderRefused { NotProvisioned }`; internal `ProviderError::Library` → `InferError::ProviderUnavailable { provider }` |
| Library present, load fails | `InferEvent::ProviderFallback { LoadFailed }` |
| Parity below tolerance | `InferEvent::ParityVerified { passed: false }` + `ProviderFallback { ParityFailed }` (SPEC-0005-R17) |
| EP binary licence not `allowed` or `review_required` | `ProviderEvent::ProviderRefused { LicenceRefused }` (R30) |
| Runtime failure mid-batch | `ProviderFallback { RuntimeFailed }`, CPU retry |
| Variant/EP mismatch | `InferEvent::NoCompatibleVariant` (SPEC-0005) |
| Input exceeds the representable buckets | `InferError::ShapeMismatch` (typed, no truncation) |
| WebGPU requested without a supported GPU or on unsupported OS/arch | `ProviderRefused { NotPresent }` + CPU (R40) |
| WebGPU plugin absent | `ProviderRefused { NotProvisioned }` + CPU (R41) |
| WebGPU plugin or device registration fails | `ProviderFallback { LoadFailed }` + CPU (R41) |

No provider failure adds an `InferError` variant: the crate-internal
`ProviderError` (`Library`, `Compile`, `Measure`, `Licence`) is mapped onto the
existing SPEC-0005 §4.4 variants at the boundary, so the public error surface is
unchanged (R2, R6).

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

### 5.12 Relationship to SPEC-0005-R16, R17, and R18

| SPEC-0005 | Owner of the contract | What SPEC-0012 adds | What it never changes |
|---|---|---|---|
| R16 (`ProviderKind`, `Auto` resolves to CPU, fallback, `apply_governor_hint`) | SPEC-0005 (implemented) | measured per-workload choice *instead of* CPU-only, still inside `Auto`; `ProviderId` adds supplier/device identity | the enum, the policy type, the hint type, the event type |
| R17 (parity-on-load, tuple, tolerance, fallback) | SPEC-0005 (implemented) | calls it before `Eligible`; records the NPU gate per graph and bucket | the tuple, tolerance, cache, or result type |
| R18 (buckets, padding, truncation, cache path) | SPEC-0005 (implemented) | rejects a variant whose buckets cannot hold `max_tokens`; enables EP-context caching on R18's path | the path, the truncation rule, the padding rule |

If a future change needs a different tuple, cache path, or truncation rule, that
is a SPEC-0005 change with its own version bump — not an edit here.

R16's inspection rule also tightens the set of manifests SPEC-0005-R1 accepts: a
`StaticBuckets` variant whose largest `seq_lengths` is below `tokenizer.max_tokens`
is now rejected at inspection. That is deliberate, but the accepted-manifest set
is SPEC-0005's, so it is recorded as a **proposed SPEC-0005 v1.1 row** (§7 Q11)
and must land there before WP-5.2 ships the rule, so two binding documents never
disagree.

### 5.13 Development overrides

`SEEKY_ORT_LIB`, `SEEKY_MODEL_DIR`, and the EP-library equivalent are
SPEC-0005 §5.6's explicit overrides. They are read only when configured, only by
`EngineConfig` / `seeky-bench` / debug builds, never by scanning an installation,
and never on the release asset path (R2). This is the same shape SPEC-0013-R22
uses for every other provisioned asset, so one rule covers both specs.

### 5.14 What this spec does not change in SPEC-0005

`model.json` v1, `ProviderKind`, `ProviderPolicy`, `SessionConfig`,
`ActiveModelDescriptor`, `InferError`, and `InferEvent` stay exactly as accepted.
A supplier or a manifest `providers` value for Windows ML would be a SPEC-0005
change and is **not** proposed here (§7 Q1).

### 5.15 WebGPU plugin registration and EP options (R39, R40, R44)

**Problem.** ONNX Runtime's native WebGPU provider is a separate EP plugin
library (`onnxruntime_providers_webgpu` on Windows, `libonnxruntime_providers_webgpu`
on Linux/macOS) that ORT loads only after an explicit registration call. The
plugin uses Dawn, which needs a platform graphics backend and, on Windows, the
DXC shader compiler and optionally the Agility SDK files that ship beside it.
SPEC-0012-R2 forbids reading or mutating `PATH`, `ORT_DYLIB_PATH`,
`LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH`.

**Resolution.** The plugin is installed inside the app-controlled asset cache
(SPEC-0013 v0.8) and registered by its **exact absolute path** through the
ONNX Runtime environment:

1. `Environment::register_ep_library("webgpu", <absolute plugin path>)` once per
   process, on the first WebGPU session. The call is behind a `OnceLock`; a
   failure is cached and reported as `LoadFailed`, never retried per session.
2. `Environment::devices()` discovers the `OrtEpDevice` whose EP name is
   `WebGpuExecutionProvider` and whose hardware device type is GPU.
3. `SessionBuilder::with_devices([device], options)` attaches that device to the
   session. ORT keeps the CPU execution provider available for graph nodes the
   WebGPU kernels do not implement, so a WebGPU session is never a CPU-only
   graph and never all-or-nothing at the graph level.
4. The session is created from the same `.onnx` file as CPU; no model, variant,
   precision, or `space_key` changes. Parity-on-load (SPEC-0005-R17) decides
   whether its output may serve.

**Platform backend and options (R44).** Every WebGPU session sets:

| Option | Value | Why |
|---|---|---|
| `WebGpuExecutionProvider.dawnBackendType` | `D3D12` on Windows, `Vulkan` on Linux, `Metal` on macOS | The platform's supported Dawn backend; no runtime probing needed |
| `WebGpuExecutionProvider.powerPreference` | `high-performance` | Dawn orders adapters for a discrete GPU; the user opted in |
| `WebGpuExecutionProvider.adapterIndex` | omitted for the default adapter; `n` only for a future multi-GPU override | The first adapter is the 1.0 default; `deviceId` is an ORT context id, not a physical adapter selector |

No exhaustive autotuning, `validationMode`, graph-capture, or memory-ceiling
option is set in 1.0: they either add first-run variance that risks R6/parity or
have no measured benefit on the deployed graphs. A future option needs its own
measured justification and a spec change, never a silent default.

**Runtime version (R39).** ONNX Runtime 1.32.x is the single shipped runtime for
CPU and WebGPU; installing the pack adds the plugin, it does not replace the
core runtime. Installing or removing the pack takes effect at the next
application start because the plugin stays loaded once registered; switching
`ProviderPolicy` between `Auto`, `Cpu`, and `WebGpu` continues to apply to new
sessions without a restart (R12). The Rust binding is `ort` 2.0.0-rc.15
(API-31); a `hw-tests` build check proves the 1.32 CPU provider reproduces the
previous CPU reference vectors before the upgrade ships.

**Platform prerequisites.** On Linux the system Vulkan loader
(`libvulkan.so.1`) must be installed; the app reports a typed `NotPresent` /
`LoadFailed` refusal and serves CPU when it is absent. On Windows the pack
carries DXC and, when needed, the Agility SDK files next to the plugin; Dawn
falls back to the system D3D12 runtime when Agility is unavailable (the probe
observed this on a machine without Developer Mode). On macOS arm64, Metal is a
system framework. No package manager, subprocess, or driver install is invoked
by Seeky.

**Containment.** In a release build the plugin path must start with the asset
cache root; a path outside it is refused before `register_ep_library` is called
(R2). The plugin is never copied into the application directory, loaded from a
user-chosen path, or discovered by scanning an installation.

### 5.16 Speed test (R50, R51)

`Engine::benchmark_providers` runs only on the user's request (SPEC-0014 R43
"Test speed"), and its OCR part once more after a new OCR model (R72); it needs the default embedder and the WebGPU pack installed.

**Selection key.** For each component kind the engine selects with one
(revision, variant id) and one component name, and the speed test records
under the same key: the text embedder uses its text component, and the
reranker and OCR use the manifest's first component (for OCR that is the
first of its two sessions, while `ProviderSelected` names the recognition
component, as today). In each, the variant is the one `select_variant`
picks for CPU, else the component's first variant: the deployed graph that
WebGPU also runs (ADR-0053), which equals the first variant for every
shipped single-variant manifest (D-0208). One shared function
(`seeky_infer::selection_key`) computes the key for the engine and the speed
test, so a record can never be stored where the lookup misses it.

1. For the text embedder, then the reranker and OCR when installed, load the
   component with a measurement-purpose `Explicit(Cpu)` session, time the
   query and/or indexing probe on synthetic inputs (one warm-up, then the mean
   of a fixed small number of repetitions; never user content; from v0.11 the
   R57 harness, R59 probes, and R60 guard), and record
   the result; then do the same with `Explicit(WebGpu)`.
2. Record an accelerator result only if the loaded session's descriptor says
   `WebGpu`; a session that fell back to CPU records nothing for WebGPU.
   Each record carries the variant id of the session measured.
3. Persist the records (§5.4 storage), summarise them in the returned report,
   then drop cached sessions and rebuild every loaded component, the embedder
   included, under the configured policy. That rebuild is an ordinary load:
   it runs selection (and so reports scoped refusals) and emits
   `ProviderSelected`.

The speed test's timings are a runtime input to `Auto`, not a benchmark claim;
they never replace a `seeky-bench` report.

## 6. Acceptance

### 6.1 Tests

Written before implementation; hardware-free unless marked `hw-tests`.

| Test | Kind | Verifies |
|---|---|---|
| `provider_id_is_ordered_and_hashable` | unit | R1 |
| `no_ort_type_crosses_seeky_infer` | inspection script | R1 |
| `ep_library_loads_from_asset_cache_in_release` | unit | R2 |
| `provider_init_never_mutates_process_environment` | unit (env snapshot compare) | R2 |
| `release_build_rejects_library_path_outside_asset_cache` | unit (release-feature build) | R2 |
| `dev_override_is_read_only_when_configured` | unit | R2, §5.13 |
| `hardware_probe_failure_is_isolated_per_field` | unit (fake probes) | R3 |
| `hardware_probe_has_no_file_or_network_access` | unit (no std::fs/net in module; injected fakes) | R3 |
| `hardware_profile_contains_no_identifiers` | unit | R3 |
| `hardware_profile_roundtrips` | property | R3 |
| `auto_is_cpu_only_without_measurements` | unit | R4 |
| `auto_never_selects_a_slower_provider_than_cpu` | property | R4, R14 |
| `auto_selection_is_per_workload` | unit | R4 |
| `auto_selects_cpu_for_query_and_webgpu_for_indexing_when_measurements_diverge` | unit (measured selections) | R52 (v0.10) |
| `battery_policy_keeps_indexing_on_cpu_without_blocking_query_provider` | unit (measured selections) | R52 (v0.10) |
| `split_text_sessions_share_one_vector_space` | unit (fake sessions) | R53 (v0.10) |
| `split_text_indexing_fallback_preserves_query_session` | unit (fake sessions) | R53 (v0.10) |
| `provider_report_shows_independent_embedder_workload_winners` | desktop unit (rendered report) | R54 (v0.10) |
| `split_text_sessions_report_actual_workload_providers` | unit (fake sessions) | R54 (v0.10) |
| `ocr_indexing_only_auto_selects_webgpu_when_measured_faster` | unit (measured selections) | R55 (v0.11) |
| `ocr_indexing_only_auto_respects_battery_and_background_gpu_policy` | unit (measured selections) | R55 (v0.11) |
| `reranker_query_only_auto_never_evaluates_indexing` | unit (measured selections) | R55 (v0.11) |
| `ocr_cpu_session_takes_the_governor_indexing_threads` | unit (fake session config) | R55 (v0.11) |
| `ocr_reloads_when_the_gpu_policy_changes_its_provider` | unit (fake OCR loader) | R55 (v0.11) |
| `paused_indexing_builds_no_accelerator_session` | unit (fake sessions) | R56 (v0.11) |
| `paused_speed_test_followed_by_resume_uses_measured_webgpu_for_indexing` | unit (fake sessions) | R56 (v0.11) |
| `measure_median_ms_ignores_single_outlier_spike` | unit (fake clock) | R57 (v0.11) |
| `measure_median_ms_honors_warmup_and_budget_caps` | unit (fake clock) | R57 (v0.11) |
| `measure_median_ms_keeps_three_samples_when_time_cap_hits_first` | unit (fake clock) | R57 (v0.11) |
| `measurement_file_without_spread_still_loads` | unit (v1 fixture) | R57 (v0.11) |
| `unparseable_measurement_file_means_not_measured` | unit | R57 (v0.11) |
| `speed_test_log_carries_counts_and_timings_only` | unit (captured tracing) | R57 (v0.11) |
| `auto_treats_overlapping_iqrs_as_a_cpu_tie` | unit | R58 (v0.11) |
| `record_without_spread_is_judged_by_threshold_only` | unit | R58 (v0.11) |
| `provider_report_marks_a_tie_per_workload` | unit | R58 (v0.11) |
| `synthetic_ocr_probe_page_has_high_contrast_text_bands` | unit | R59 (v0.11) |
| `ocr_probe_with_too_few_lines_records_nothing` | unit (fake OCR engine) | R59 (v0.11) |
| `ocr_probe_page_triggers_both_detector_and_recognizer` | `hw-tests` | R59 (v0.11) |
| `benchmark_providers_quiesces_and_restores_scheduler_without_persisting_user_pause` | unit (fake scheduler) | R60 (v0.11) |
| `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken` | unit (fake OCR pass) | R60 (v0.11) |
| `speed_test_runs_contended_after_the_wait_bound` | unit (fake clock) | R60 (v0.11) |
| `measurement_record_is_keyed_by_tuple` | unit | R5 |
| `measurement_runs_once_per_tuple` | unit | R5 |
| `measurement_invalidated_by_driver_change` | unit | R5 |
| `measurement_with_other_schema_version_is_remeasured` | unit | R5 |
| `measurement_records_peak_rss_for_indexing` | unit | R5 |
| `measurement_timeout_marks_candidate_unmeasured` | unit | R5 |
| `measurement_never_blocks_query_thread` | unit | R5, R13 |
| `hardware_probe_times_out_at_the_configured_bound` | unit (fake slow probe) | R3 |
| `parity_on_load_reuses_spec0005_tuple` | unit (fake session) | R6 |
| `parity_failure_disables_only_that_provider_for_that_model` | unit | R6 |
| `parity_vectors_are_read_from_the_verified_manifest` | unit | R6 |
| `parity_result_is_reported_through_infer_events_only` | unit | R6 |
| `load_failure_falls_back_to_cpu` | unit | R7 |
| `runtime_failure_mid_batch_is_all_or_nothing` | unit | R7 |
| `fallback_event_is_emitted_once_per_tuple` | unit | R7 |
| `search_succeeds_when_every_accelerator_fails` | integration | R7 |
| `explicit_provider_is_honoured` | unit | R8 |
| `explicit_unavailable_provider_falls_back_to_cpu` | unit | R8 |
| `explicit_cpu_disables_every_accelerator` | unit | R8 |
| `default_policy_is_auto` | unit | R8 |
| `default_mode_leaves_the_dedicated_card_alone` | unit | R8, R9 |
| `a_stored_switch_is_kept` | unit | R9 |
| `the_speed_test_measures_the_cpu_at_full_speed` | unit | R71 |
| `the_ocr_speed_test_loads_no_other_model` | unit | R72 |
| `a_new_ocr_model_is_measured_once_when_the_old_one_was`, `a_new_ocr_model_is_not_measured_when_the_old_one_was_not`, `a_waiting_ocr_measurement_runs_when_ocr_is_turned_on_or_at_the_next_start` | integration | R72 |
| `default_mode_never_selects_discrete_gpu_for_indexing` | unit | R9 |
| `battery_prefers_lower_energy_provider_for_indexing` | unit | R9 |
| `full_speed_may_select_discrete_gpu_for_indexing_on_battery` | unit | R9 |
| `query_selection_ignores_power_state` | unit | R9 |
| `no_indexing_selection_when_indexing_is_paused` | unit | R9 |
| `hardware_detection_triggers_no_download_or_reindex` | unit | R10 |
| `gpu_tier_offer_is_emitted_at_most_once` | unit | R10 |
| `gpu_tier_offer_state_is_persisted_and_resettable` | unit | R10 |
| `ranked_output_is_unchanged_by_hardware_presence` | integration | R10 |
| `provider_events_serialize_without_paths_or_content` | unit | R11, R29 |
| `provider_diagnostics_roundtrips_every_variant` | unit (golden JSON) | R11 |
| `diagnostics_schema_version_covers_every_variant` | unit | R11 |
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
| `compiled_blob_cache_reuses_spec0005_path` | unit | R15 |
| `compile_timeout_falls_back_to_cpu_and_retries_next_start` | unit | R15 |
| `static_bucket_variant_below_max_tokens_is_rejected_at_inspection` | unit | R16 |
| `bucket_dispatch_matches_spec0005_r18` | unit | R16 |
| `unrepresentable_shape_fails_instead_of_truncating` | unit | R16 |
| `bucket_is_never_smaller_than_the_input` | property | R16 |
| `unexercised_bucket_is_not_reported_as_passing` | unit | R17 |
| `npu_report_records_ep_licence_status` | unit | R17, R30 |
| `qnn_requires_arm64_and_qualcomm_npu` | unit (profile fixture) | R19 |
| `qnn_rejects_non_quantized_variant` | unit | R19 |
| `qnn_is_refused_without_an_allowed_ep_licence` | unit | R19, R30 |
| `vitisai_requires_amd_xdna_present` | unit | R20 |
| `vitisai_is_refused_without_an_allowed_ep_licence` | unit | R20, R30 |
| `coreml_requires_macos_arm64` | unit | R21 |
| `coreml_is_not_used_for_an_undeclared_variant` | unit | R21 |
| `windows_ml_supplier_maps_to_the_same_provider_kind` | unit | R22 |
| `supplier_choice_does_not_change_space_recipe` | unit | R22 |
| `manifest_has_no_supplier_field` | unit (schema) | R22 |
| `auto_never_selects_cuda` | unit | R23 — retired with ADR-0053 |
| `cuda_only_variant_is_reported_unusable` | unit | R23 — retired with ADR-0053 |
| `cuda_is_not_provisionable` | unit | R23 — retired with ADR-0053 |
| `cuda_code_is_feature_gated_and_not_default` | inspection | R24 — retired with ADR-0053 |
| `no_native_openvino_dependency_or_ir` | inspection | R18 |
| `no_model_lfs_rule` | inspection | R18 |
| `gate_r3_peak_rss_with_accelerator` | gate (R3, §6.2) | R25 |
| `device_failing_r3_is_refused_for_indexing` | unit | R25 |
| `device_without_peak_rss_stays_enabled_and_reports_gap` | unit | R25 |
| `gate_r6_warm_start_with_compiled_cache` | gate (R6, §6.2) | R26 |
| `device_failing_r6_is_refused_for_query` | unit | R26 |
| `gate_s5_interference_with_accelerator` | gate (S5, §6.2) | R27 |
| `energy_is_unavailable_without_a_counter` | unit | R28 |
| `energy_sample_schema_is_versioned` | unit | R28 |
| `measurement_records_contain_no_user_data` | unit | R29 |
| `compiled_cache_key_contains_only_public_identifiers` | unit | R29 |
| `provider_layer_has_no_network_or_telemetry` | inspection | R29 |
| `ep_binary_licence_must_be_allowed_before_load` | unit | R30 |
| `review_required_ep_is_refused_even_with_the_model_licence_flag` | unit | R30 |
| `every_ep_asset_has_an_adr0022_record` | inspection | R30 |
| `intel_npu_compiled_blob_survives_restart` | `hw-tests` | R15, R26 |
| `intel_npu_embedder_parity_meets_manifest_tolerance` | `hw-tests` | R17 |
| `npu_parity_gate_on_real_device` | `hw-tests` | R6, R17 |
| `qnn_parity_on_snapdragon_x` | `hw-tests` | R19 |
| `vitisai_parity_on_ryzen_ai` | `hw-tests` | R20 |
| `coreml_parity_on_apple_silicon` | `hw-tests` | R21 |
| `webgpu_pack_allows_gpu_for_indexing_on_ac_when_enabled` | unit | R9 |
| `webgpu_pack_refuses_gpu_for_indexing_on_battery_in_default_mode` | unit | R9 |
| `webgpu_pack_refuses_gpu_for_indexing_when_setting_off` | unit | R9 |
| `unknown_power_state_permits_discrete_gpu_indexing_in_default_mode` | unit | R9 (v0.14, ADR-0073) |
| `webgpu_offer_requires_supported_platform` | unit | R10 |
| `webgpu_offer_is_not_emitted_when_pack_installed` | unit | R10 |
| `webgpu_default_embedder_matches_cpu_reference` | unit | R39 |
| `webgpu_pack_absent_leaves_cpu_sessions_unchanged` | unit | R39 |
| `webgpu_init_never_mutates_process_environment` | unit (env snapshot compare) | R39, R2 |
| `webgpu_cpu_provider_matches_cpu_reference` | `hw-tests` | R39 |
| `webgpu_is_supported_on_the_shipped_platforms` | unit | R40 |
| `webgpu_is_supported_on_the_shipped_platforms` | unit | R40 |
| `webgpu_refuses_a_machine_without_a_gpu` | unit | R40 |
| `webgpu_is_supported_on_the_shipped_platforms` | unit | R40 |
| `webgpu_reports_not_provisioned_until_the_plugin_is_configured` | unit | R41 |
| `webgpu_registration_failure_falls_back_to_cpu` | unit | R41 |
| `webgpu_no_device_falls_back_to_cpu` | unit | R41 |
| `webgpu_parity_failure_disables_only_failing_component` | unit (fake session) | R42, R6 |
| `webgpu_parity_reuses_spec0005_tuple_and_tolerance` | unit | R42, R6 |
| `webgpu_default_embedder_meets_parity_tolerance` | `hw-tests` | R42, R46 |
| `auto_selects_webgpu_only_when_measured_faster_than_cpu` | unit | R43, R4 |
| `auto_keeps_cpu_for_query_when_webgpu_is_slower_on_batch1` | unit | R43, R4 |
| `explicit_webgpu_and_backend_webgpu_resolve_to_webgpu_with_cpu_fallback` | unit | R43, R7, R8 |
| `ep_options_use_the_platform_backend_and_high_performance` | unit | R44 |
| `webgpu_ep_options_do_not_change_precision_or_parity` | unit | R44 |
| `webgpu_session_attaches_one_ep_device_on_a_multi_gpu_host` | unit | R44 |
| `no_cuda_implementation_or_1_0_surface` | inspection | R45 |
| `provider_kind_serializes_webgpu_and_has_no_cuda` | unit | R45 |
| `backend_parse_accepts_webgpu_and_rejects_cuda` | unit | R45 |
| `webgpu_gate_verdict_checks_all_decision10_criteria` | unit | R46 |
| `webgpu_gate_ships_the_measured_wp_5_11_report` | unit | R46 |
| `refusal_from_selection_names_component_and_workload` | unit | R47 |
| `unscoped_refusal_omits_scope_in_json` | unit | R47 |
| `refusals_are_reported_with_every_load_decision` | unit | R47 |
| `diagnostics_events_carry_monotonic_sequence_numbers` | unit | R47 |
| `channel_envelope_carries_the_engine_sequence_number` | unit (shell projection) | R47 |
| `unmeasured_accelerator_is_refused_as_not_measured` | unit | R48 |
| `missing_cpu_baseline_is_refused_as_not_measured` | unit | R48 |
| `slower_measured_accelerator_is_refused_as_not_faster` | unit | R48 |
| `split_selection_reports_workload_split_for_the_winning_workload` | unit | R49 |
| `agreeing_selections_report_no_workload_split` | unit | R49 |
| `paused_indexing_reports_no_workload_split` | unit | R49 |
| `measurement_loads_emit_no_provider_selected` | unit (fake runtime) | R50 |
| `speed_test_keeps_only_records_of_the_requested_provider` | unit (pure helper) | R50 |
| `speed_test_skips_a_session_without_a_descriptor` | unit (pure helper) | R50 |
| `speed_test_keys_records_by_the_selection_key` | unit | R50 |
| `post_measurement_rebuild_loads_the_embedder_under_the_policy` | unit (fake embedder) | R51 |
| `speed_test_leaves_the_embedder_loaded_under_the_configured_policy` | `hw-tests` | R51 |
| `speed_test_report_survives_a_failed_rebuild` | unit | R51 |
| `benchmark_report_deserializes_legacy_payload_without_routing` | unit | R62 |
| `component_routing_reports_disabled_and_not_installed_reranker_and_ocr` | unit | R62 |
| `component_routing_keeps_physical_gpu_unknown_when_multiple_are_detected` | unit | R62 |
| `benchmark_report_includes_model_ids_gpu_device_and_routing` | unit | R62 |
| `measurement_record_matches_current_ort_driver_and_fingerprint` | unit | R63 (v0.14, ADR-0073) |
| `legacy_measurements_file_without_fingerprint_still_loads` | unit | R63 (v0.14) |
| `component_routing_reports_live_fallback_for_reranker_and_ocr` | unit | R64 (v0.14, ADR-0073) |
| `set_provider_policy_keeps_status_backend_in_sync` | unit | R65 (v0.14, ADR-0073) |
| `resilient_runner_avoids_input_clone_on_primary_success` | unit (counting tensor source) | R66 (v0.14) |
| `a_slow_accelerator_gives_way_to_the_cpu`, `a_fast_accelerator_is_compared_twice`, `a_busy_moment_of_the_cpu_does_not_decide_for_good`, `one_very_long_run_does_not_cause_a_change`, `a_card_that_becomes_slow_later_is_compared_again`, `an_old_window_starts_again`, `comparisons_without_a_result_are_limited`, `a_result_forgets_the_comparisons_without_one`, `another_number_of_threads_is_compared_again`, `the_cpu_is_timed_on_batches_of_its_own_size`, `a_comparison_obeys_memory_pressure`, `a_rebuilt_session_keeps_the_measured_time`, `a_comparison_goes_on_over_several_calls`, `small_batches_never_cause_a_change`, `a_close_result_keeps_the_accelerator`, `a_failed_comparison_keeps_the_accelerator`, `a_split_batch_keeps_its_rows`, `the_cpu_takes_over_only_when_it_is_clearly_faster` | unit / property | R67 (v0.19, ADR-0103) |
| `a_full_card_is_not_loaded`, `the_next_load_checks_the_memory_again`, `a_rebuild_on_a_full_card_uses_the_cpu`, `own_memory_does_not_count_as_used`, `small_and_shared_memory_cards_are_not_checked`, `the_speed_test_ignores_the_memory_check` | unit | R68 (v0.19, ADR-0103) |
| `explicit_accelerator_searches_on_a_faster_cpu`, `explicit_accelerator_without_records_serves_both` | unit | R69 (v0.19, ADR-0103) |
| `cpu_stand_in_names_the_reason`, `a_second_low_memory_load_is_still_known`, `a_failed_load_is_no_stand_in`, `a_decision_for_the_cpu_asks_for_no_accelerator` | engine / unit | R70 (v0.19, ADR-0103) |
`hw-tests` never gate CI (AGENTS §5). Every rule they cover also has a
hardware-free test with a fake `EpLoader` or a recorded `HardwareProfile`
fixture. The three `gate_*` rows are executed by `seeky-bench` and recorded in the
committed report, not by `cargo test`; they are listed here so every requirement
has an explicit verification row. R18 is inspection-only, which the
[specs README](README.md) rule 4 allows.

#### Physical GPU preference verification

| Test | Kind | Requirement |
|---|---|---|
| `explicit_gpu_device_match_is_independent_of_ort_enumeration_order` | unit | R44 |
| `explicit_webgpu_adapter_runs_on_selected_gpu` | `hw-tests` | R44 |
| `gpu_preference_resolves_after_inventory_reorder` | unit | R44 |
| `unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter` | unit | R44 |
| `provider_settings_legacy_file_defaults_to_automatic_gpu` | unit | R44 |
| `explicit_adapter_passes_platform_binding_options` | unit | R44 |
| `linux_adapter_choices_use_the_runtime_export_identity` | unit | R44 |
| `linux_adapter_key_ignores_driver_uuid_changes` | unit | R44 |
| `linux_zero_uuid_adapter_is_not_selectable` | unit | R44 |
| `linux_zero_driver_uuid_adapter_is_not_selectable` | unit | R44 |
| `linux_duplicate_device_uuid_is_not_selectable` | unit | R44 |
| `linux_software_adapter_is_not_selectable` | unit | R44 |
| `linux_adapter_binding_requires_device_and_driver_uuid` | unit | R44 |
| `linux_driver_update_keeps_the_saved_device_and_resets_calibration` | unit | R63 |
| `gpu_picker_ipc_and_diagnostics_omit_private_adapter_identity` | unit | R62, R63 |
| `adapter_calibration_does_not_cross_gpu_or_driver` | unit | R63 |
| `adapter_measurement_events_expose_only_the_public_fingerprint` | unit | R62, R63 |

### 6.2 Benchmark gates

**WP-5.13 (v0.10).** The six named tests above are hardware-free,
using measured selection fixtures, fake sessions and a rendered diagnostics
test. The workstation gate is an interleaved `sdc-s` dev comparison of CPU,
WebGPU, and hybrid using the same deployed assets, with query p50/p95 no worse
than CPU within measurement uncertainty, indexing speedup ≥ 1.5× CPU with 95%
CI lower bound, S5 ≤ 1.5, and R6 ≤ 3 s with a warm cache. Record peak RSS
and peak VRAM. No locked budget changes. The speed-test panel shows the
measured winners. SPEC-0014-R94's measured-speed table remains unchanged.

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| R3 (peak RSS, indexing) | `sdc-m`, default governor | T1 CPU; NPU device | ≤ 1.75 GB (ADR-0064) | B0 / WP-0.6 |
| R6 (cold start to semantic-capable) | `sdc-s` warm, compiled cache present | T1 CPU; NPU device | ≤ 3 s | WP-5.2 report |
| S5 (interference) | `sdc-s` query during indexing, and `full_speed` | T1 CPU; NPU device | ≤ 1.5 | B0 |
| NPU vector parity | committed `parity.jsonl` per graph and bucket | Intel NPU (WP-5.2), QNN/VitisAI/CoreML (their WPs) | manifest `load_check_tolerance`, `min_mean_cosine` ≥ 0.99, `min_neighbor_recall_at_100` ≥ 0.98 | WP-0.6 K3 (currently failing) |
| Auto speed floor | measured table, `sdc-s` query set and indexing stream | every validated provider | `Auto` selects an accelerator for a workload only when it beats CPU by ≥ `providers.auto_min_improvement` (default 10 %) on that workload's measurement; otherwise CPU is selected | WP-5.2 report |
| Native-OpenVINO margin | same graph, device, driver | Intel NPU | methodology §8.6: ≥ 2× throughput at equal quality, or +3.0 nDCG@10 | WP-5.2 report |
| WebGPU 1.0 pack gate (ADR-0053 decision 10) | `sdc-s` indexing & query, committed `parity.jsonl` per component, `sdc-v2 dev` quality check | Maintainer workstation GPU (measured separately from T1 CPU budgets) | Default embedder passes SPEC-0005 §4.1 parity (reranker and OCR reported per component); WebGPU indexing passages/s ≥ 2.0× T2 CPU (95 % CI); S5 ≤ 1.5 with WebGPU indexing active; R6 ≤ 3 s warm cache; peak RSS, peak VRAM, and per-platform pack download/installed sizes reported | WP-5.11 report |

Reports live in `docs/benchmarks/results/<date>-npu-<vendor>/` (NPU) and
`docs/benchmarks/results/<date>-webgpu-gate/` (WP-5.11); a gate result is
`Verified` only with the report committed and linked here.

### 6.3 Inspection

- No engine crate depends on `tauri`; no `ort` type appears in a `pub` signature
  outside `seeky-infer` (R1).
- `seeky-infer`'s dependency tree contains no HTTP client, telemetry, or
  analytics crate (R11, R29).
- No environment variable is read on the release asset path, and the
  SPEC-0005 §5.6 overrides remain debug/bench-only (R2, §5.13).
- Parity-on-load and the EP-context cache path still match SPEC-0005-R17/R18;
  no second parity cache and no second cache layout exist (§5.5, §5.7).
- The `cuda-poc` feature, `cuda_poc.rs`, `ProviderKind::Cuda`,
  `Backend::Cuda`, `ProviderKind::frozen_refusal`, and
  `ProviderRefusal::CudaFrozen` are absent from the workspace (R45).
- The WebGPU plugin is registered only from an absolute path inside the asset
  cache, through the audited `seeky-infer/src/webgpu.rs` module, and never
  mutates `PATH` or `LD_LIBRARY_PATH` (R2, R39).
- The workspace has no native OpenVINO dependency, no bundled `.bin`/`.xml` IR,
  and no model LFS rule (R18).
- Every redistributed EP binary asset carries an ADR-0022 record with an
  `allowed` status; the WebGPU plugin and ORT are MIT (R30).
- The provider UI shows the active provider per workload and its refusal reason,
  states that an accelerator did not help when that is the measured outcome, and
  renders the GPU-tier offer (SPEC-0014, WP-7.6); none of that is part of
  WP-5.1's definition of done.
- Audit **A11** (silent NPU truncation) can be closed by the WP-5.2 record once
  R16's inspection rule and WP-2.10's chunking limit both hold.

## 7. Risks and open questions

| ID | Question / risk | Owner, when | Blocking? |
|---|---|---|---|
| Q1 | **Resolved in §4.1:** Windows ML is a *supplier over* a `ProviderKind`, not a new manifest provider value, so SPEC-0005's `ProviderKind` stays unchanged. If WP-5.6 later needs a distinct manifest value, that is a SPEC-0005 change, not a SPEC-0012 one. | WP-5.6 report; decision-log entry | No |
| Q2 | **Resolved by [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) (v0.6).** Release 1.0 ships an opt-in native WebGPU acceleration pack (same models, Windows x64/Linux x64/macOS arm64); installing the pack counts as the ADR-0025 item 3 GPU opt-in, so R9 permits background indexing on AC power when `providers.use_gpu_for_background_indexing` is true and full-speed indexing may use the discrete GPU on battery. The GPU *quality tier* (larger GPU-only models, ADR-0025 item 6) remains post-1.0. | ADR-0053 | No |
| Q3 | **No locked budget covers hardware-conditional EP libraries.** D2 counts the CPU default download only; an NPU EP adds tens of megabytes on matching hardware. This spec requires per-platform reporting and no default download; a ceiling needs the budgets ADR. Added to plan §16 now. | maintainer / budgets ADR | No (report-only until then) |
| Q4 | `providers.auto_min_improvement` = 10 % is a placeholder. Locking it changes what `Auto` does on marginal hardware. | WP-5.2 report + budgets ADR | No |
| Q5 | **K3 currently fires**: the Intel NPU reaches the graph but fails embedder parity on OpenVINO 2025.1 / driver 32.0.100.3717 (`2026-11-27-ort-gate`). This spec keeps `Auto` CPU-only until a later run passes R17; the re-test trigger is a newer ORT OpenVINO EP or NPU driver. If no stack passes, Phase 5 exit evidence ("at least Intel NPU validated") is not met and the plan's Phase 5 exit needs a maintainer decision. Proposed for plan §16 (Q10). | WP-5.2; maintainer if it persists | No (audit row) |
| Q6 | Minimum supported driver/EP versions per vendor are unknown until each WP-5.3–WP-5.5 report. Unvalidated versions are refused, so this is a coverage limit, not a correctness risk. | each hardware WP | No |
| Q7 | Energy counters are not uniformly available (Windows per-process energy, Linux RAPL, macOS). R28 permits `Unavailable`; ADR-0025's battery preference degrades to CPU when nothing is measured. | WP-5.2 | No |
| Q8 | Mutating a driver while the app runs can invalidate an in-memory session. This spec re-evaluates on start and on explicit refresh; live hot-swap is out of scope. | WP-5.1 | No |
| Q9 | **Vendor EP redistribution terms are not established** (Qualcomm's QNN SDK in particular). R30 gates it: unclear terms stop the WP and go to the maintainer queue; nothing ships on an assumption. The gate report must record the licence and status per EP. | maintainer (hard stop, AGENTS §4) + WP-5.2–5.5 | No, but WP-5.3/5.4 cannot complete without it |
| Q10 | Plan §16 maintainer-queue items **proposed**, not applied: (a) K3 re-test and the Phase 5 exit decision if no stack passes; (b) no locked budget covers hardware-conditional EP libraries. The orchestrator adds them together with the acceptance records. | orchestrator, with the acceptance records | No |
| Q11 | **Proposed SPEC-0005 v1.1 row**, needed before WP-5.2: R16 rejects a `StaticBuckets` variant whose largest `seq_lengths` is below `tokenizer.max_tokens`, which narrows the set SPEC-0005-R1 accepts. The tightening belongs in SPEC-0005's manifest validity, recorded here so it is not an undeclared amendment. | WP-5.2 author + SPEC-0005 owner | No (must land before the rule ships) |
| Q12 | **Windows install tree and Vulkan loader.** The plugin archive is 18.1 MB on Windows x64, but the installed tree also contains DXC (~18 MB) and the optional Agility files; WP-6.8 measures the installed bytes and decides which files the pack must carry. On Linux, `libvulkan.so.1` is a system prerequisite; WP-6.8 records the supported distributions and the typed refusal when it is absent. | WP-6.8 + WP-5.11 | No |
| Q13 | **Linux and macOS gate coverage.** The probe covered Windows x64 (D3D12 and Vulkan). The WP-5.11 gate must run on Linux x64 (Vulkan) and macOS arm64 (Metal) before the pack is offered there; until then those platforms report the pack as unvalidated rather than claiming parity. | WP-5.11 (hardware lanes) | No |
| Q14 | Independent measured providers for the text workload sessions. | Resolved by WP-5.13 (R52–R54, D-0199). Workstation and locked-budget measurements are tracked in the performance plan. | No |
| Q15 | **Variant per provider.** `select_provider` takes one `variant_id`, and the engine passes the component's first variant, while a provider may load another variant. Every shipped manifest has one variant per component today, so the records and the lookup agree; R50 writes the measured session's variant so a second variant cannot be mislabelled, and the lookup change waits until a manifest ships two. | WP-5.12, decision log | No |

Non-blocking questions must still be closed (answered, or moved to a decision
log entry) before this spec is marked `Implemented`.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.22 | 2026-12-27 | R72: a new OCR model is measured once, alone, when the old one had a measurement ([ADR-0131](../adr/0131-an-ocr-pack-in-use-is-replaced-by-itself.md), plan `2026-12-27-sumoocr-default`). Open until the steps S2.10 and S2.4 |
| 0.21 | 2026-12-27 | R56: searches keep the loaded text model while a change of mode moves the indexing to another provider, and the selection runs again for every change of the mode, of the power source, and of the switch, also when full speed ends by itself (plan `2026-12-27-economical-and-full-speed-modes`, step S3.1, D7). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.20 | 2026-12-27 | **The default mode leaves a dedicated card alone ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6).** R9: `providers.use_gpu_for_background_indexing` is off unless the user turned it on. R8: an explicit accelerator follows the same rule for indexing. Adds R71: for indexing, the speed test measures the CPU with the thread plan of full speed; stored records stay valid. All three are Open until their tests exist. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.19 | 2026-12-24 | **A busy graphics card (ADR-0103, plan `2026-12-24-busy-gpu`).** Adds R67 (the CPU takes over from an accelerator that is clearly slower), R68 (no load on a card without free memory), R69 (searches of an explicit accelerator on a CPU that is not slower), and R70 (`Engine::cpu_stand_in`). Amends R7, R8, §5.3, and §5.6. The confirming comparison of R67 was added and accepted before landing (delegated review by llm:claude-opus-5-6@revision-unavailable, 2026-12-24; plan decisions D4 to D6). |
| 0.18 | 2026-12-23 | **A lost accelerator stays lost (ADR-0100, plan `2026-12-23-idle-gpu-memory-and-code-coverage`).** Amends R7: later loads use CPU until the next start or the speed test, and the sessions on the failed provider are released. |
| 0.17 | 2026-12-11 | Cross-platform physical WebGPU selection. R44 adds the runtime-owned Vulkan adapter list, the nonzero `deviceUUID` + `driverUUID` requirement, duplicate-UUID refusal, the `deviceUUID` + `driverUUID` binding and `AdapterPropertiesVulkanUUIDs` verification; the Linux ORT EP device is the attach slot, not the identity. R62 notes the independent Linux inventory; R63 scopes Linux calibration to the Vulkan driver UUID while the saved device UUID survives a driver update. [ADR-0094](../adr/0094-cross-platform-webgpu-adapter-selection.md), [plan](../plans/2026-12-11-cross-platform-webgpu-adapter-selection/plan.md). Accepted (maintainer direction, 2026-12-11, ADR-0029). |
| 0.16 | 2026-12-10 | Windows physical WebGPU selection and verified adapter metadata. [2026-12-10-webgpu-adapter-identity](../plans/2026-12-10-webgpu-adapter-identity/plan.md), ADR-0093. |
| 0.15 | 2026-12-10 | R62 conditions physical adapter metadata on a WebGPU measurement and unambiguous identity. Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029). Plan [2026-12-10-webgpu-adapter-identity](../plans/2026-12-10-webgpu-adapter-identity/plan.md), S1.1. |
| 0.14 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 (ADR-0073 decisions 9 and 10).** Adds R63 (a measurement counts only on a matching `(ort_version, device_fingerprint, driver_version)`, newest match wins, legacy files still load), R64 (`active_provider()` reporting and the routing snapshot following a runtime fallback per role), R65 (`set_provider_policy` keeps the reported backend in sync), and R66 (no input clone on the primary path of the runtime fallback wrapper). Amends R9: `PowerState::Unknown` counts as AC for indexing, so a Linux discrete GPU is not permanently refused, and §5.3 matches. Additive and `Open`; R1–R8 and R10–R62 are unchanged. |
| 0.13 | 2026-12-05 | R25's R3 value follows [ADR-0064](../adr/0064-memory-pressure-relief.md): 1.5 → 1.75 GB. No behavior or test-name change; the existing `gate_r3_peak_rss_with_accelerator` family still verifies it. |
| 0.12 | 2026-12-05 | **Accepted (maintainer direction, 2026-12-05, ADR-0029)**, plan `2026-12-05-provider-routing-and-gpu-diagnostics` step S1.1. Adds R61 (`GpuInfo.device_name`/`driver_version` and bounded platform GPU enumeration) and R62 (per-role `ComponentRoutingEntry` snapshot and model/GPU metadata on `ProviderBenchmarkReport`). R61–R62 stay Open until implemented. |
| 0.11 | 2026-12-04 | Status only (plan steps S3.1-S3.6): R55–R60 Implemented. Components declare their workloads; `Auto` selects `Indexing` while paused but builds no accelerator session; the speed test uses a time-bounded warmup, median and IQR tie rule, production-sized probes, and a lane quiesce guard; the report marks a tie per component and workload. R49 stays superseded by R55. No requirement text changed. |
| 0.11 | 2026-12-04 | **Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029)**, plan step S1.7 ([review-2](../plans/2026-12-04-indexing-ocr-and-provider-speed/review-2.md)). Fixed at acceptance: the status cells of R4, R43, and R48 note R58's IQR condition, since R48 said `NotFasterThanCpu` is used *only* below the threshold. R55–R60 stay Open; R49 reads Superseded. |
| 0.11 | 2026-12-04 | **Proposed amendment** (plan `2026-12-04-indexing-ocr-and-provider-speed`, step S1.3; with ADR-0061). Adds R55 (components declare their workloads: reranker `QueryOnly`, OCR `IndexingOnly`, text embedder `QueryAndIndexing`; OCR's CPU session takes the governor's indexing threads and reloads on a GPU-policy change; supersedes R49), R56 (`Indexing` is selected while paused but no accelerator session is built; leaving `Paused` or a full-speed change rebuilds a differing session; supersedes R52's paused sentence), R57 (ADR-0061 warmup and median harness, spread fields, measurement-file compatibility, privacy-safe log), R58 (IQR-overlap tie keeps CPU; ties shown as "about the same"), R59 (representative synthetic probes; an OCR probe with fewer than 10 lines records nothing), and R60 (speed-test lane guard, not the user's pause). §5.3 and §5.16 note the changes and §6.1 lists the tests. Accepted in S1.7 (row above). |
| 0.10 | 2026-12-03 | **WP-5.12 implemented (D-0208).** R47–R51 read Implemented. Refusals carry a `RefusalScope` and are reported with every load decision; the engine numbers events and the shell envelope carries `first_seq`; `NotMeasured` separates unmeasured from slower; OCR reports `WorkloadSplit`; speed-test loads set `SessionConfig::measurement` and emit no `ProviderSelected`; records are keyed by `seeky_infer::selection_key` and kept only for the requested provider and variant; the post-measurement rebuild is `rebuild_after_measurement`. §5.16 names the key's variant as the CPU-selected one (D-0208). |
| 0.10 | 2026-12-03 | R52–R54: independent measured text sessions, shared deployed variant, workload-local fallback and en/pt speed-test winners. R49 applies to shared-session components. D-0199 and WP-5.13 track acceptance, implementation and gates. |
| 0.9 | 2026-12-02 | **Accepted v0.9 (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029; D-0197).** Accepted on the third pass. The last pass moved sequence numbering into the engine's store with a `SequencedProviderEventSink` to the shell (`c5de97b`); at acceptance the §4.6 code fence was closed and a note on numbering before forwarding added, no requirement text changed. R47–R51 stay Open for WP-5.12. |
| 0.9 | 2026-12-02 | **Draft revised after a returned review (D-0193 follow-up in the acceptance entry).** R47: `scope: None` is reserved (every emitter today is a selection, the reranker's refusals are now reported), refusals are reported with every load decision instead of once per process, and the envelope gains `first_seq` so consumers drop overlap by sequence (numbered by the engine's store and passed to the shell through a new `SequencedProviderEventSink`, §4.6); R49 states when both workloads are selected (not while paused, never for the reranker); R50 keys records by one shared selection key (OCR: first component, first variant) and records nothing for a session with no or a different descriptor; R51 names a separately testable rebuild step, its R6 bound, and that it adds no failure state; the header's crate row and the §6.1 table are fixed. |
| 0.9 | 2026-12-02 | **Draft revision for WP-5.12 (D-0193).** Adds §2.1, §3.8 (R47–R51), §4.6, §5.16, §6.1 rows, and §7 Q14–Q15. `ProviderRefused` gains a `RefusalScope` (model, revision, component, workload) and `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` becomes 2; `NotMeasured` separates "never measured" from `NotFasterThanCpu`; `WorkloadSplit` reports an accelerator that won one workload of a component served on CPU; the speed test's loads emit no `ProviderSelected`, keep only records whose session ran on the requested provider and name the measured variant, and the engine rebuilds the embedder under the configured policy afterwards. `Auto`'s choices are unchanged. The desktop half is SPEC-0014 v0.12, in the same change. R1–R46 are unchanged. Not Accepted. |
| 0.8 | 2026-12-02 | **R39 amended at the maintainer's direction (D-0188).** Installing the WebGPU pack takes effect without a restart: the plugin path is attached to the running provider registry and registered lazily on the first WebGPU session (still once per process). Removal still takes effect at the next start. The WebGPU loader refuses with `NotPresent` only when the GPU probe answered with no GPU; an `Unknown` GPU field (the default probe has no GPU query) defers to the EP's adapter enumeration at session creation, which fails closed to CPU (R7). |
| 0.7 | 2026-12-01 | **R46 threshold by [ADR-0057](../adr/0057-webgpu-pack-ships-at-measured-ratio.md) (maintainer decision).** The WP-5.11 report measured 1.65× (95 % CI 1.54–1.71) against the 2.0× gate; the maintainer chose to ship the pack, and the throughput criterion becomes a ≥ 1.5× floor. R46 is Implemented with the report and the new unit `webgpu_gate_ships_the_measured_wp_5_11_report`; R42 is Implemented with the new `hw-tests` `webgpu_default_embedder_meets_parity_tolerance` (CPU vs WebGPU query vectors, en and pt). R39 waits for `webgpu_cpu_provider_matches_cpu_reference`. No other requirement text changed. |
| 0.6 | 2026-12-01 | Records only, no requirement text changed: §3 statuses. R40, R41, R43, R44 and R45 read Implemented with the tests their §6.1 rows name; the eight names the 2026-12-01 audit listed as missing now exist hardware-free with fakes (`webgpu_pack_absent_leaves_cpu_sessions_unchanged`, `webgpu_init_never_mutates_process_environment`, `webgpu_registration_failure_falls_back_to_cpu`, `webgpu_no_device_falls_back_to_cpu`, `webgpu_parity_reuses_spec0005_tuple_and_tolerance`, `webgpu_parity_failure_disables_only_failing_component`, `webgpu_ep_options_do_not_change_precision_or_parity`, `webgpu_gate_verdict_checks_all_decision10_criteria`). R39 and R42 keep every hardware-free row and are not Implemented while their `hw-tests` rows (`webgpu_cpu_provider_matches_cpu_reference`, `webgpu_default_embedder_meets_parity_tolerance`) belong to WP-5.11 (D-0174). R46 stays Open. |
| 0.6 | 2026-11-30 | **Revision for [ADR-0053](../adr/0053-webgpu-replaces-cuda.md) (maintainer direction).** Supersedes the v0.5 CUDA revision: R31–R38 are marked Superseded and R23/R24 stay historical; amends R9 (WebGPU background-indexing rule), R10 (one-time WebGPU offer on the supported platforms), R30 (WebGPU/ORT are MIT `allowed` assets; no `vendor_user_accepted` runtime), and adds §3.7 R39–R46 for WP-5.10/WP-5.11 (EP-plugin registration with ORT 1.32.x and `ort` 2.0.0-rc.15, platform backends D3D12/Vulkan/Metal, typed refusals, unchanged parity, measured `Auto` and `Explicit(WebGpu)`, EP options, complete CUDA removal, and the WP-5.11 gate); replaces §5.15 with plugin registration/options, updates §4.1/§4.5/§5.3/§5.9/§6.1–§6.3 and Q2/Q12/Q13. |
| 0.5 | 2026-11-30 | **Draft v0.5 revision for [ADR-0050](../adr/0050-opt-in-cuda-acceleration-pack-in-1-0.md) (Lane CU1).** Supersedes R23 and R24 (CUDA freeze; IDs retained, never reused); amends R9 (AC-power background indexing with `providers.use_gpu_for_background_indexing`), R10 (one-time CUDA pack offer on Windows/Linux x64 with sufficient driver), and R30 (`vendor_user_accepted` local acceptance gate before loading any NVIDIA library); adds §3.7 (R31–R38) for WP-5.8/WP-5.9 (process-wide CUDA ORT selection with restart-on-pack-change, topological asset-cache-only NVIDIA preloading without `PATH`/`LD_LIBRARY_PATH` in an audited `unsafe` module per D-0144, per-component parity-on-load via SPEC-0005-R17, measured `Auto` and `Explicit(Cuda)`/`Backend::Cuda`, typed `NotPresent`/`DriverUnsupported` refusals, deterministic bounded CUDA EP options, deletion of `cuda-poc` and `CudaFrozen`, and WP-5.9 shipping gate); adds `driver_version` to `GpuInfo`, `use_gpu_for_background_indexing` to `SelectionInputs`, §4.5 keys, §5.15, §6.1 tests, §6.2 WP-5.9 gate, and §7 Q12–Q13. |
| 0.4 | 2026-11-29 | Delegated acceptance (ADR-0029) after the third review of v0.4: status set to `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)`; no requirement text changed. Decision log D-0023, D-0028. |
| 0.4 | 2026-11-29 | Third-review corrections: §4.3 keeps exactly one forwarding rule (ProviderEvent is provider diagnostics, delivered to an optional ProviderEventSink and retained in ProviderDiagnostics; it is not a v1 Tauri event and EngineEvents gains no variant), names the sink and the ModelRegistry accessors, and cites SPEC-0002 v2 (WP-4.3) instead of the v1.1 §9; R9's battery rule now uses §5.3's measured-energy order with the metric and CPU as fall-through, so CPU may beat an NPU whose energy is unmeasured. |
| 0.3 | 2026-11-29 | Second-review corrections: R9 and §5.3 gain ADR-0025's battery rule for background indexing (energy first, NPU then CPU) with the test renamed to `..._for_indexing`, while query selection stays fastest; R5's record carries `peak_rss_bytes` and R25 refuses a device only on a recorded value (a missing counter reports the gap, never a pass or a refusal); `ProviderRefusal::LicenceRefused` replaces the `NotProvisioned` code and a `review_required` EP is deliberately refused even with the model licence flag; §5.1 states the state key as a roll-up for the variant in use; §4.3 names the forwarding surface and keeps `EngineEvents` unchanged; R16's manifest tightening is recorded as proposed SPEC-0005 v1.1 work (Q11); the UI bullet is out of WP-5.1's definition of done. |
| 0.2 | 2026-11-29 | First-review corrections: R2 scoped to release builds with the SPEC-0005 §5.6 dev overrides and no new `InferError`; R6/R15/R16 now implement/extend SPEC-0005-R17/R18 (accepted tuple and cache path) instead of restating them; R9 uses the implemented `GovernorHint` and ADR-0025's full-speed/battery rule; R10 splits engine eligibility from the SPEC-0014 control; R11 defines the versioned diagnostics surface and the event union; R5's record carries `schema_version`; the inverted Auto gate is fixed; R25–R27 have explicit verification rows; R30 adds the ADR-0022 gate for vendor EP binaries; A11 cited. |
| 0.1 | 2026-11-29 | Initial draft (Lane P13): WP-5.1–WP-5.7, 29 requirements |
