# 0.7.5 qualification evidence (S4.1)

This record covers the adapter-aware **Windows** pack in Seeky 0.7.5. It
does not claim cross-platform device selection: Linux keeps the
system-selected Vulkan adapter in this release (SPEC-0012 R44,
SPEC-0014 R124, ADR-0093).

## Candidate

| Field | Value |
|---|---|
| Candidate | 0.7.5 development installer, commit `a8ddc0b7` plus the qualification edits |
| Manifest | `stable-2026.12.10.2` |
| Windows pack | `ep/webgpu/0.6.0-seeky.2-windows-x64` |
| Plugin SHA-256 | `6d30790e646fd9e0e459d9d8c9b70def7531cb2d93d8c60f3d93fef1066a3a4a` |
| Pack payload | 42,703,550 bytes across seven files |
| Installed app assets | `%APPDATA%\ai.seeky.desktop\assets\execution-provider\ep\webgpu\0.6.0-seeky.2-windows-x64\0.6.0-seeky.2\` |
| Legacy upgrade test | `webgpu_upgrade_activates_while_windows_holds_the_old_plugin` passed with the old DLL held open |

The plugin capability revision is `SeekyD3D12AdapterLuid=2`, and the
plugin reads the stored ORT option
`ep.webgpuexecutionprovider.seekyUseEpAdapter`.

## Selection and restart flow

Both adapters were exercised in separate native app sessions with the
installed candidate. The app's provider cache contains adapter-scoped
records (`windows-x86_64/adapter/v2/…`) for both devices, with their
driver versions, and the saved preference is present in the app's
settings store. The screenshot taken during selection shows the pending
restart alert while the previous device was still in use; the records
below come from the sessions after the restart. Raw LUIDs and the saved
preference value are not reproduced here.

| Adapter | Driver | Indexing | Query embedding p50 | End-to-end query p50 | Speed-test weighted ratio |
|---|---|---|---|---|---|
| NVIDIA GeForce RTX 3090 | 32.0.16.1088 | WebGPU 630.0 items/s, CPU 111.5 items/s (5.65x) | WebGPU 2.208 ms, CPU 0.736 ms | WebGPU 32.511 ms, CPU 173.867 ms (5.35x) | 2.98x (WebGPU wins) |
| Intel(R) Graphics | 32.0.101.9175 | WebGPU 40.1 items/s, CPU 122.4 items/s (0.33x; correctness only) | WebGPU 4.146 ms, CPU 0.743 ms | WebGPU 469.955 ms, CPU 151.867 ms (0.32x) | 0.33x (CPU wins) |

The Intel run is the required correctness check, not a throughput claim.
The selected device is confirmed in each process; the provider reports
the adapter after native LUID verification, and the existing per-process
GPU Engine counter check in [development validation](development-validation.md)
identified the same physical device independently.

## Parity and speed test

`cargo test -p seeky-infer --features hw-tests --test webgpu_hw --
--nocapture` passed all six hardware tests with the corrected pack:
`explicit_webgpu_adapter_runs_on_selected_gpu`,
`webgpu_ocr_engine_loads_on_webgpu`,
`webgpu_default_embedder_matches_cpu_reference`,
`webgpu_reranker_meets_parity_tolerance` (minimum cosine 1.000000000,
tolerance 0.99), `webgpu_default_embedder_meets_parity_tolerance`, and
`webgpu_quick_benchmark_measures_and_persists_all_three_models`.

The selected-adapter speed test measured all three components on both
GPUs, so parity-on-load did not fall back for any of them:

| Component | RTX 3090 CPU / WebGPU | Intel CPU / WebGPU |
|---|---|---|
| Embedder | 230.921 / 62.889 ms (3.67x) | 227.726 / 815.625 ms (0.28x) |
| Reranker | 140.088 / 37.380 ms (3.75x) | 138.970 / 478.533 ms (0.29x) |
| OCR | 873.602 / 984.825 ms (0.89x) | 854.911 / 1,079.088 ms (0.79x) |

## Resource and throughput measurement

`seeky-bench perf` on `sdc-smoke` with `--suite indexing,resources`,
tier T2, one bulk sample, corrected pack installed. This is an
exploratory T2 run (`qualifies_for_budget = false` because T2 never
verifies a budget and the quiet window was not verified); it supports
the performance statement but is not a locked-gate report. VRAM is not
sampled by the harness, so no VRAM figure is claimed; the adapter binding
does not change session memory.

| Arm | Files/s | Passages/s | Peak RSS | Idle RSS |
|---|---|---|---|---|
| CPU | 28.12 | 30.58 | 1,604,960,256 B | 63,254,528 B |
| WebGPU (RTX 3090) | 44.93 | 48.88 | 1,125,474,304 B | 217,083,904 B |

The WebGPU/CPU indexing ratio is 1.598x on this mixed extraction and
embedding pass; the adapter-specific speed-test records above isolate
the embedding gain. R46's 1.5x T2 indexing gate is not re-claimed here:
the locked gate evidence remains the committed benchmark reports, and
this pack changes device binding, not the inference kernels.

## Remaining manual checks

The theme x locale visual check of the picker and restart alert is in
[`../../maintainer-queue.md`](../../maintainer-queue.md). Publication of
the qualified pack and the 0.7.5 installer is a maintainer release
action (AGENTS.md §4.5); the assets and manifest are prepared.

## Limitations

- One native host (Intel + RTX 3090) provided the physical device
  evidence; no second Windows host was available.
- The T2 resource run is exploratory, not budget-eligible.
- VRAM was not sampled.
- The public release has not been published; the draft asset was
  verified by the publisher.
