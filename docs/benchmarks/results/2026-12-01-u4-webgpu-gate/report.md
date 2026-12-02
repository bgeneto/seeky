# 2026-12-01 — providers: WebGPU pack shipping gate (U4)

| Field | Value |
|---|---|
| Work package / spec | WP-5.11 / SPEC-0012 v0.6 (R46), ADR-0053 decision 10 |
| Hypothesis | With the WebGPU pack, `sdc-s` indexing runs at ≥ 2.0× the T2 CPU figure |
| Gate(s) | ADR-0053 decision 10: parity, indexing ratio ≥ 2.0× (95 % CI), S5 ≤ 1.5, R6 ≤ 3 s, sizes/RSS/VRAM reported |
| Decision | Missed ADR-0053's 2.0× (1.65×, 95 % CI 1.54–1.71); **pack ships** under [ADR-0057](../../../adr/0057-webgpu-pack-ships-at-measured-ratio.md) (≥ 1.5× floor) |
| Commit | `5325e73` (bench build; cross-file windows R19 v0.6, claim fix, batch 128) |
| Hardware tier | T2 (full machine): Windows 11 x64, 20-thread CPU, NVIDIA RTX 3090, ORT 1.32.0, `onnxruntime-ep-webgpu` 0.6.0 (D3D12) |

## 1. Setup

- Corpus `sdc-s` (8,110 documents, 8,344 passages); indexing only, no split
  is evaluated, so no `test` data is touched.
- Systems: `b0-poc-cpu.json` (CPU, baseline) and the same config with
  `provider = webgpu`; model Bekko A8M (`text_published_mixed.onnx`,
  `sha256 5f9c543b…`) with `providers: ["cpu", "webgpu"]`.
- Driver: `tools/seeky-bench/scripts/run-u4-webgpu-gate.ps1` — five
  interleaved fresh `seeky-bench index --fresh` runs per backend
  (cpu, webgpu, cpu, webgpu …), `nvidia-smi` VRAM sampling at 250 ms, then
  one `perf --suite all --tier T2` per backend.
- Summary: `summarize-u4-webgpu-gate.ps1` — ratio of means, percentile
  bootstrap (10,000 resamples, seed 20261201). No run excluded.

## 2. Results

### Gate rows

| Gate | Result | Status |
|---|---|---|
| Default-embedder parity (SPEC-0005 §4.1) | 0.999867 mean, 0.999770 min cosine (threshold 0.99), from [2026-11-30-webgpu-bekko](../2026-11-30-webgpu-bekko/summary.md) | **Pass** |
| Indexing ≥ 2.0× T2 CPU on `sdc-s` | **1.6455×**, 95 % CI **[1.5397, 1.7071]** | **Miss** |
| S5 interference ≤ 1.5 with WebGPU indexing | **1.21** (95 % CI 1.20–1.23); CPU 1.42 | **Pass** |
| R6 warm-cache cold start ≤ 3 s | **2.63 s** semantic-capable (OS cache uncontrolled); CPU 1.66 s | **Pass** |
| Peak RSS | 0.92 GB (idle 0.66 GB); CPU 1.29 GB (idle 0.55 GB) | Reported |
| Peak VRAM | 3,770 MiB (baseline 1,712 MiB, so ≈ 2.0 GiB for Seeky) | Reported |
| Pack size | Windows x64 43.9 MB installed / 18.1 MB archive; Linux x64 17.7 / 7.2 MB; macOS arm64 15.4 / 5.1 MB | Reported |

### Indexing throughput (passages/s, `sdc-s`, fresh)

| Run | CPU | WebGPU |
|---:|---:|---:|
| 1 | 95.22 | 139.14 |
| 2 | 97.05 | 163.18 |
| 3 | 97.11 | 164.92 |
| 4 | 96.70 | 164.60 |
| 5 | 97.05 | 163.13 |
| **Mean** | **96.63** | **159.00** |

Raw rows: `indexing-runs.json`; summary: `throughput-summary.json`.

### Pack bytes (SPEC-0013-R45)

Exact bytes of the pinned `onnxruntime-ep-webgpu` 0.6.0 pack as published on
the draft `assets-stable-2026.12.01` release (measured in
[2026-11-30-webgpu-bekko](../2026-11-30-webgpu-bekko/summary.md) §5; the
WebGPU pack is reported apart from D2 per ADR-0053 decision 9):

| Platform | Archive (download) | Installed |
|---|---:|---:|
| windows-x64 | 18,122,790 B | 43,851,041 B |
| linux-x64 | 7,244,584 B | 17,724,791 B |
| macos-arm64 | 5,069,045 B | 15,361,663 B |

### Attempt 1 (kept for history)

The first attempt on the same day (`indexing-runs-attempt1.json`,
`throughput-summary-attempt1.json`) measured CPU 32.9 and WebGPU 28.8
passages/s (0.88×). It was invalidated by two engine defects found while
investigating it and fixed before this run: one-file pipeline windows of about
one passage (fixed by cross-file windows, SPEC-0007-R19 v0.6, ADR-0056) and a
full coverage count on every job claim that made indexing quadratic in the
corpus. See [2026-12-01-batch-sweep](../2026-12-01-batch-sweep/report.md).

## 3. Analysis

- The lexical-only floor (no embedder) on the same corpus is 17.7 s
  ([batch sweep](../2026-12-01-batch-sweep/report.md)). Subtracting it, the
  embedding share is ≈ 68 s on CPU and ≈ 33 s on WebGPU: the GPU halves the
  embedding time, and the fixed extraction/lexical/write cost caps the
  end-to-end ratio. Even an infinitely fast GPU would reach at most
  86.4 / 17.7 ≈ 4.9×.
- The GPU embedding rate inside indexing (≈ 250 passages/s) is far below the
  model-level probe (962 passages/s at batch 8 × 256 tokens). The semantic
  lane embeds one micro-batch at a time (32 inputs / 8,192 tokens, the
  `BatchCaps` default with no production `apply_governor_hint` caller) and
  commits synchronously between windows, so the GPU idles during commits.
  Per-provider micro-batch caps and overlapping commit with the next embed
  are the obvious levers; neither is in 1.0 scope.
- Run 1 on WebGPU is slower (139 vs ≈ 164): first-session shader compilation.
  Excluding it would still give ≈ 1.69×, a miss.
- The `perf` indexing suite (one bulk pass, warm data dir, 10 repetitions of
  the search suites) measured 195.1 (CPU) and 339.4 (WebGPU) passages/s, a
  1.74× ratio from one sample each; the gate uses the five fresh interleaved
  runs above.
- WebGPU search while indexing (S2 under load p95 60.9 ms) and query
  embedding (p95 3.2 ms) stay on the CPU path's order of magnitude; the GPU
  frees CPU for queries, which is why S5 improves (1.42 → 1.21).
- Threats to validity: one machine, one GPU, D3D12 only; Linux (Vulkan) and
  macOS (Metal) not run. The `perf` quiet-window check recorded a `node`
  process (another agent's tooling), so `qualifies_for_budget = false` for
  the perf rows; the indexing runs were interleaved, so any background load
  hit both backends alike.

## 4. Decision and follow-ups

The indexing criterion of ADR-0053 decision 10 is **missed**: the upper CI
bound (1.71) is below 2.0. The maintainer decided to ship the pack anyway;
[ADR-0057](../../../adr/0057-webgpu-pack-ships-at-measured-ratio.md)
supersedes that criterion with a ≥ 1.5× floor (below the measured lower
bound, 1.54), and every other gate row passes or is reported, so the pack is
offered in 1.0 (D-0185). No speedup above the measured 1.65× may be claimed.

Follow-ups (post-1.0, each with its own report): per-provider micro-batch caps
through the missing `apply_governor_hint` call (D-0184), commits overlapped
with the next embed, and the Linux (Vulkan) and macOS (Metal) gate rows
(SPEC-0012 Q13). `hw-tests` `webgpu_default_embedder_meets_parity_tolerance` (R42) passes on this GPU with min cosine 1.000000000 between CPU and WebGPU query vectors; R39's `webgpu_cpu_provider_matches_cpu_reference` remains WP-5.11's.

## 5. Reproduction

```text
pwsh tools/seeky-bench/scripts/run-u4-webgpu-gate.ps1 -BenchExe <seeky-bench.exe> `
  -WorkDir <scratch> -Output docs/benchmarks/results/2026-12-01-u4-webgpu-gate `
  -CpuConfig <cpu.json> -GpuConfig <webgpu.json>
pwsh tools/seeky-bench/scripts/summarize-u4-webgpu-gate.ps1 -Runs <indexing-runs.json>
```

Environment: `SEEKY_MODEL_DIR`, `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB` point at
the staged assets under `%LOCALAPPDATA%\seeky-dev`. Scratch data dirs and
VRAM CSVs are not committed. No user document, path, or query is stored here.
