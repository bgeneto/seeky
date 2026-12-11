# 0.7.5 qualification evidence (S4.1)

This record covers the adapter-aware **Windows** pack in Seeky 0.7.5. It
does not claim cross-platform device selection: Linux keeps the
system-selected Vulkan adapter in this release (SPEC-0012 R44,
SPEC-0014 R124, ADR-0093). The raw log excerpts and the sanitized provider
records are in [`qualification-evidence.md`](qualification-evidence.md).

## Candidate

| Field | Value |
|---|---|
| Candidate | 0.7.5 release candidate, commit `a8ddc0b7` plus the qualification edits |
| Manifest | `stable-2026.12.10.2` |
| Windows pack | `ep/webgpu/0.6.0-seeky.2-windows-x64` |
| Plugin SHA-256 | `6d30790e646fd9e0e459d9d8c9b70def7531cb2d93d8c60f3d93fef1066a3a4a` |
| Pack payload | 42,703,550 bytes across seven files |
| Installed app assets | `%APPDATA%\ai.seeky.desktop\assets\execution-provider\ep\webgpu\0.6.0-seeky.2-windows-x64\0.6.0-seeky.2\` |
| Legacy upgrade test | `webgpu_upgrade_activates_while_windows_holds_the_old_plugin` passed with the old DLL held open |
| Installer download | 11,265,148 bytes (`Seeky_0.7.5_GPU-picker-fixed_x64-setup.exe`) |
| Installed app directory | 41,069,325 bytes (`%LOCALAPPDATA%\Seeky`, excluding the `%APPDATA%` asset cache) |

The plugin capability revision is `SeekyD3D12AdapterLuid=2`, and the
plugin reads the stored ORT option
`ep.webgpuexecutionprovider.seekyUseEpAdapter`.

## Selection and restart flow

The authoritative selection test is the hardware test run once per
adapter in a fresh process: `SEEKY_TEST_WEBGPU_GPU_NAME` selects the name,
the engine resolves the private preference, and the plugin verifies the
native D3D12 LUID before creating the session. Both runs passed; the raw
output is in the evidence appendix. The installed app's provider cache
independently contains adapter-scoped records (`windows-x86_64/adapter/v2/…`)
for both devices, with their driver versions, and the settings store has
`providers.webgpu_adapter` set to a private hash (masked in the evidence
appendix). The maintainer's native Settings screenshot showed the pending
restart alert while the previous device was still in use; the
adapter-scoped records for both devices are the post-restart native
evidence. Raw LUIDs, PnP keys, and the saved preference value are not
reproduced.

| Adapter | Driver | Indexing | Query embedding p50 / p95 | End-to-end query p50 / p95 | Speed-test weighted ratio |
|---|---|---|---|---|---|
| NVIDIA GeForce RTX 3090 | 32.0.16.1088 | WebGPU 630.0 items/s, CPU 111.5 items/s (5.65x) | WebGPU 2.208 / 2.208 ms, CPU 0.736 / 0.736 ms | WebGPU 32.511 / 32.511 ms, CPU 173.867 / 173.867 ms (5.35x) | 2.98x (WebGPU wins) |
| Intel(R) Graphics | 32.0.101.9175 | WebGPU 40.1 items/s, CPU 122.4 items/s (0.33x; correctness only) | WebGPU 4.146 / 4.146 ms, CPU 0.743 / 0.743 ms | WebGPU 469.955 / 469.955 ms, CPU 151.867 / 151.867 ms (0.32x) | 0.33x (CPU wins) |

The Intel run is the required correctness check, not a throughput claim.
The selected device is confirmed in each process; the provider reports
the adapter after native LUID verification, and the existing per-process
GPU Engine counter check in [development validation](development-validation.md)
identified the same physical device independently. The native end-to-end
search run on the corrected pack measured p50 29.81 ms / p95 32.07 ms
(warm idle, 60 queries x 3 repetitions, 95% CI p95 31.65-32.86 ms).

## Parity and speed test

The six-test hardware run passed, but the explicit-adapter test in that
run was a skip (the GPU-name variable was unset) and reports `ok`; the two
one-test runs above are the explicit evidence. The six tests are
`explicit_webgpu_adapter_runs_on_selected_gpu` (skipped in that run),
`webgpu_ocr_engine_loads_on_webgpu`,
`webgpu_default_embedder_matches_cpu_reference`,
`webgpu_reranker_meets_parity_tolerance`, 
`webgpu_default_embedder_meets_parity_tolerance`, and
`webgpu_quick_benchmark_measures_and_persists_all_three_models`.

Parity results: the reranker reports `max_logit_diff=0.000006` against a
`< 0.05` threshold; the embedder reports minimum cosine `1.000000000`
against the 0.99 tolerance. OCR **text** parity is not implemented by the
current OCR loader (`runtime.rs` records the load and hash verification,
not a CPU/WebGPU text comparison), so this plan does not claim it; the
`webgpu_ocr_engine_loads_on_webgpu` test is a load test, and the speed
test's OCR `webgpu` component is a load/probe measurement. Text-component
parity (embedder and reranker) is qualified. The selected-adapter speed
test measured all three components on both GPUs; the text components did
not fall back:

| Component | RTX 3090 CPU / WebGPU | Intel CPU / WebGPU |
|---|---|---|
| Embedder | 230.921 / 62.889 ms (3.67x) | 227.726 / 815.625 ms (0.28x) |
| Reranker | 140.088 / 37.380 ms (3.75x) | 138.970 / 478.533 ms (0.29x) |
| OCR | 873.602 / 984.825 ms (0.89x) | 854.911 / 1,079.088 ms (0.79x) |

## Resource and throughput measurement

`seeky-bench perf` on `sdc-smoke` with `--suite indexing,resources`,
tier T2, one bulk sample, corrected pack installed. This is an
exploratory T2 run (`qualifies_for_budget = false` because T2 never
verifies a budget and the quiet window was not verified); it supports the
selection and resource statement but is not a locked-gate report.

| Arm | Files/s | Passages/s | Peak RSS | Idle RSS |
|---|---|---|---|---|
| CPU | 28.12 | 30.58 | 1,604,960,256 B | 63,254,528 B |
| WebGPU (RTX 3090) | 44.93 | 48.88 | 1,125,474,304 B | 217,083,904 B |

The WebGPU/CPU indexing ratio is 1.598x on this mixed extraction and
embedding pass; the adapter-specific speed-test records above isolate the
embedding gain. VRAM is not sampled by the harness. R46/S5/R6/VRAM are
**retained** from the committed [U4 gate report](../../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md)
for the unchanged inference path: R46 1.6455x with 95% CI [1.5397, 1.7071]
(ADR-0057 floor 1.5), S5 1.21 (95% CI 1.20-1.23), R6 2.63 s
semantic-capable, peak RSS 0.92 GB, peak VRAM 3,770 MiB. The
`0.6.0-seeky.2` delta is the D3D12 LUID request/verification and the
capability revision; it adds no inference, model, precision or calibration
work when no explicit choice is saved. The new pack's startup suite
measured 4.8-6.6 s semantic-capable with `os_cache: uncontrolled` and
`quiet_window.verified = false`, so those runs are not a valid R6 gate; a
quiet-window R6 rerun is queued. Plan Decision D5 records the S4.1
qualification scope; a full gate rerun remains available before
publication.

The reorder/loss and CPU-fallback requirements are covered by the
hardware-free unit tests (`gpu_preference_resolves_after_inventory_reorder`,
`unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter`); a
physical disable/removal on the host is queued as a manual check. The
Intel run confirms that a non-optimal selected adapter is still bound and
served correctly, without silently switching devices.

## Upgrade and rollback

The legacy DLL upgrade test holds the old plugin open, installs the new
pack, and activates it while the old file remains on disk. The old stock
`0.6.0-windows-x64` asset remains downloadable from its previous asset
release; resetting the picker to Automatic keeps the existing stock pack
usable, and the provisioner never deletes a DLL the process holds open.

## Remaining manual checks

The theme x locale visual check of the picker and restart alert is in the
maintainer queue. The quiet-window R6 rerun on `0.6.0-seeky.2`, the host
reorder/removal/CPU-fallback check, and publication of the qualified pack
and the 0.7.5 installer are proposed in the PR description for the
maintainer queue (AGENTS.md §4.5); they are not edited on this branch. OCR
text parity is a separate product/code follow-up, not a manual check.

## Limitations

- One native host (Intel + RTX 3090) provided the physical device
  evidence; no second Windows host was available.
- The T2 resource/search/startup runs are exploratory, not
  budget-eligible (`quiet_window.verified = false`); R6 is retained from
  U4 for the unchanged automatic path and needs a quiet-window rerun.
- VRAM was not sampled on the new pack; the U4 VRAM figure is retained
  for the unchanged inference path.
- OCR text parity is not implemented by the current OCR loader; the plan
  claims only embedder/reranker parity.
- The public release has not been published; the draft asset was
  verified by the publisher.
