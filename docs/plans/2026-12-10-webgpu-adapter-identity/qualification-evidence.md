# Qualification evidence (S4.1)

This appendix holds the raw, sanitized evidence behind
[`qualification.md`](qualification.md). It contains no raw LUID, PnP key,
Vulkan UUID, private preference value, or user path. The adapter
fingerprints below are irreversible SHA-256 scopes already persisted by the
engine; the app settings value is shown only masked.

## Selected-adapter hardware runs

Each command ran in a fresh process against the installed corrected pack
(`0.6.0-seeky.2`, DLL SHA-256 `6d30790e…`) and the app assets. The GPU name
selects the adapter while the engine resolves and verifies the private
identity.

`<temp>/s41-nvidia.log` (excerpt):

```text
confirmed WebGPU adapter: NVIDIA GeForce RTX 3090
selected adapter speed test on NVIDIA GeForce RTX 3090: {"winner":"web_gpu","weighted_speedup":2.9824064987812653,...,"components":[{"component":"embedder",..."webgpu":{"median_ms":62.889,...},"speedup_ratio":3.6718822051551143,...},{"component":"reranker",..."webgpu":{"median_ms":37.38,...},"speedup_ratio":3.7476725521669336,...},{"component":"ocr",..."webgpu":{"median_ms":984.825,...},"speedup_ratio":0.8870631838143832,"winner":"cpu","ocr_lines":24,...}],...}
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 35.46s
```

`<temp>/s41-intel.log` (excerpt):

```text
confirmed WebGPU adapter: Intel(R) Graphics
selected adapter speed test on Intel(R) Graphics: {"winner":"cpu","weighted_speedup":0.32971230150041236,...,"components":[{"component":"embedder",..."webgpu":{"median_ms":815.625,...},"speedup_ratio":0.2792042911877395,...},{"component":"reranker",..."webgpu":{"median_ms":478.533,...},"speedup_ratio":0.2904083939874575,...},{"component":"ocr",..."webgpu":{"median_ms":1079.088,...},"speedup_ratio":0.7922532731343505,"winner":"cpu","ocr_lines":24,...}],...}
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 43.85s
```

The full one-line JSON is in the source logs; the excerpts keep the
component medians and verdicts used in the qualification table. The local
candidate installer is `<temp>/Seeky_0.7.5_GPU-picker-fixed_x64-setup.exe`
(11,265,148 bytes); the installed app directory measurement is
`%LOCALAPPDATA%\Seeky` (41,069,325 bytes, excluding the `%APPDATA%` asset
cache).

## Parity suite

`<temp>/s41-parity.log` (excerpt):

```text
skipped: explicit GPU name or WebGPU test assets are missing
test explicit_webgpu_adapter_runs_on_selected_gpu ... ok
test webgpu_ocr_engine_loads_on_webgpu ... ok
test webgpu_default_embedder_matches_cpu_reference ... ok
webgpu reranker ok: provider=WebGpu max_logit_diff=0.000006 cpu=[3.384974, -5.2131515, -13.237351] gpu=[3.3849752, -5.2131486, -13.237346]
test webgpu_reranker_meets_parity_tolerance ... ok
webgpu parity: min cosine 1.000000000 (tolerance 0.99)
test webgpu_default_embedder_meets_parity_tolerance ... ok
test webgpu_quick_benchmark_measures_and_persists_all_three_models ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 33.14s
```

The explicit-adapter test is skipped in this six-test run because
`SEEKY_TEST_WEBGPU_GPU_NAME` was not set; it reports `ok` as a no-op. The
two one-test runs above are the explicit selection evidence. The reranker
uses `max_logit_diff < 0.05` (observed 0.000006); the embedder uses the
0.99 min-cosine threshold (observed 1.0). OCR text parity is **not**
implemented by the current OCR loader (`runtime.rs` records the load and
hash verification only); the OCR test is a load test and the speed-test
OCR component is a load/probe measurement, not a CPU/WebGPU text
comparison. Only the text components' parity is claimed.

## Installed-app provider records

The installed app's `%APPDATA%\ai.seeky.desktop\cache\providers\measurements.json`
contains adapter-scoped records (`windows-x86_64/adapter/v2/…`) for both
GPUs. The records below are the ones used in the qualification table; the
small `3-5 items/s` rows are the speed test's indexing probes, while the
`111-630 items/s` rows are the bulk measurements. The query records are
single-sample medians from a one-repetition probe, so their `p50` and
`p95` are the same value; the search run below provides the distribution.
The settings store has `providers.webgpu_adapter = 701dbe8e…` (truncated;
the value is the private hash, not a device name, and the full value is not
reproduced).

| Adapter fingerprint | Provider | Workload | Driver | Metric | Unix time |
|---|---|---|---|---|---|
| `4d3aaeef097c470b…` | cpu | indexing | — | 122.37 items/s | 1796957558 |
| `4d3aaeef097c470b…` | cpu | query | — | p50 743 us / p95 743 us | 1796957558 |
| `4d3aaeef097c470b…` | webgpu | indexing | 32.0.101.9175 | 40.12 items/s | 1796957564 |
| `4d3aaeef097c470b…` | webgpu | query | 32.0.101.9175 | p50 4146 us / p95 4146 us | 1796957564 |
| `4d3aaeef097c470b…` | cpu | query (end-to-end) | — | p50 151867 us / p95 151867 us | 1796957567 |
| `4d3aaeef097c470b…` | webgpu | query (end-to-end) | 32.0.101.9175 | p50 469955 us / p95 469955 us | 1796957572 |
| `4d3aaeef097c470b…` | cpu | indexing probe | — | 4.07 items/s | 1796957574 |
| `4d3aaeef097c470b…` | webgpu | indexing probe | 32.0.101.9175 | 2.24 items/s | 1796957578 |
| `5b173bc4bb2d6d0b…` | cpu | indexing | — | 111.54 items/s | 1796957732 |
| `5b173bc4bb2d6d0b…` | cpu | query | — | p50 736 us / p95 736 us | 1796957732 |
| `5b173bc4bb2d6d0b…` | webgpu | indexing | 32.0.16.1088 | 630.00 items/s | 1796957734 |
| `5b173bc4bb2d6d0b…` | webgpu | query | 32.0.16.1088 | p50 2208 us / p95 2208 us | 1796957734 |
| `5b173bc4bb2d6d0b…` | cpu | query (end-to-end) | — | p50 173867 us / p95 173867 us | 1796957737 |
| `5b173bc4bb2d6d0b…` | webgpu | query (end-to-end) | 32.0.16.1088 | p50 32511 us / p95 32511 us | 1796957739 |
| `5b173bc4bb2d6d0b…` | cpu | indexing probe | — | 3.96 items/s | 1796957741 |
| `5b173bc4bb2d6d0b…` | webgpu | indexing probe | 32.0.16.1088 | 4.71 items/s | 1796957743 |

The driver versions identify the Intel (`32.0.101.9175`) and NVIDIA
(`32.0.16.1088`) adapters independently of the names in the speed-test
logs. The adapter-scoped records for both devices are the post-restart
evidence. The maintainer's native Settings screenshot showed the pending
restart alert while the previous device was in use; the screenshot is a
session observation and the visual check remains queued.

## Indexing and resource runs

`<temp>/s41-bench-cpu/results.json` and
`<temp>/s41-bench-webgpu/results.json`, `sdc-smoke`, T2,
one bulk sample, corrected pack installed (exploratory:
`qualifies_for_budget = false`):

| Arm | Files/s | Passages/s | Peak RSS | Idle RSS |
|---|---|---|---|---|
| CPU | 28.12 | 30.58 | 1,604,960,256 B | 63,254,528 B |
| WebGPU (RTX 3090) | 44.93 | 48.88 | 1,125,474,304 B | 217,083,904 B |

`<temp>/s41-bench-webgpu-search/results.json`, `sdc-smoke`,
warm-idle search, 20 queries x 3 repetitions (60 executions): p50 29.81 ms,
p95 32.07 ms, p99 33.08 ms (CI95 p95 31.65-32.86 ms). Startup runs:
instant-capable 0.7-1.5 s; semantic-capable 4.8-6.6 s with
`os_cache: uncontrolled` and `quiet_window.verified = false` (the OpenCode
node/cargo processes were present). Observed in `<temp>/s41-startup-1`
(5.06 s), `<temp>/s41-startup-2` (5.27 s), `<temp>/s41-bench-webgpu-search`
(6.62 s) and `<temp>/s41-startup-quiet` (4.82 s; the quiet window still
reported cargo/node). These startup runs are not the R6 gate; the U4
2.63 s warm-cache figure is retained for the unchanged automatic path, and
a quiet-window rerun is queued.

## Retained U4 gate

The locked R46/S5/R6/VRAM gate for the unchanged inference path is
[`2026-12-01-u4-webgpu-gate`](../../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md):

| Gate | U4 result |
|---|---|
| R46 indexing, T2 `sdc-s` | 1.6455x, 95% CI [1.5397, 1.7071] (ADR-0057 floor 1.5) |
| S5 interference | 1.21 (95% CI 1.20-1.23); CPU 1.42 |
| R6 warm-cache cold start | 2.63 s semantic-capable; CPU 1.66 s |
| Peak RSS / VRAM | 0.92 GB RSS (idle 0.66); 3,770 MiB VRAM (baseline 1,712) |
| Default-embedder parity | 0.999770 min cosine (threshold 0.99) |

The `0.6.0-seeky.2` delta is the D3D12 LUID request/verification and the
capability revision; it adds no inference work, model, precision, or
calibration change when no explicit choice is saved. The new pack's own
qualification above confirms the selected device, text-component parity,
and the T2 indexing/RSS behavior. The OCR text-parity gap predates the
pack and is queued separately; the R6 startup gate needs a quiet-window
rerun. This mapping is recorded as plan Decision D4 and the qualification
scope as D5; publication and the queued gate reruns remain maintainer
actions.
