# WebGPU on the deployed Bekko A8M graph — first validation

- **Date:** 2026-11-30
- **Status:** model-level and smoke validation only; **not** the WP-5.11
  shipping gate
- **Decision:** [ADR-0053](../../adr/0053-webgpu-replaces-cuda.md)
- **Spec:** [SPEC-0012](../../specs/SPEC-0012-execution-providers-and-npu.md) v0.6
  (R39–R46), SPEC-0013 v0.8, SPEC-0014 v0.7
- **Workstation:** Windows 11 x64, AMD/Intel 20-thread CPU, NVIDIA RTX 3090,
  ONNX Runtime 1.32.0, `onnxruntime-ep-webgpu` 0.6.0
- **Model:** Bekko A8M `text_published_mixed.onnx`
  (`sha256 5f9c543b…`), the deployed default embedder graph

## 1. What this report proves

1. The **deployed ONNX graph** runs on ONNX Runtime's native WebGPU provider
   without a model or variant change.
2. Parity-on-load against the committed CPU reference passes by a wide margin
   on both Dawn backends tested (Vulkan and D3D12).
3. Seeky's own `ModelRegistry` path selects `ProviderKind::WebGpu`, registers
   the plugin from an absolute path, and serves the graph on the GPU
   (`hw-tests` `webgpu_default_embedder_matches_cpu_reference`).
4. On a 40-query `sdc-smoke dev` smoke evaluation, the CPU and WebGPU systems
   produced **identical ranking quality**.

This is not a claim that the 2× indexing gate is met. The corpus is too small
for the indexing measurement to be meaningful, and S5 interference, R6 cold
start, peak RSS/VRAM, and Linux/macOS have not been measured. Those belong to
WP-5.11.

## 2. Model-level probe

Method: the same deployed graph, synthetic token batches, 3 warm-up runs and
12 timed runs per shape. CPU used 8 ONNX Runtime intra-op threads. WebGPU used
Dawn's Vulkan or D3D12 backend with `powerPreference = high-performance`.
Full artifacts: `target/webgpu-probe/` in the `codex/bekko-webgpu` worktree
(not committed).

| Check | CPU | WebGPU / Vulkan | WebGPU / D3D12 |
|---|---:|---:|---:|
| Parity min cosine vs committed vectors | 0.999770 | 0.999771 | 0.999770 |
| Parity mean cosine | 0.999867 | 0.999867 | 0.999867 |
| CPU-vs-GPU min cosine | — | 0.999999999998 | 0.999999999998 |
| 64 tokens, batch 1, p95 | 3.31 ms | 2.65 ms | 4.57 ms |
| 256 tokens, batch 1, p95 | 8.31 ms | 3.82 ms | 4.15 ms |
| 512 tokens, batch 1, p95 | 21.83 ms | 4.21 ms | 6.01 ms |
| 256 tokens, batch 8, throughput | 114 passages/s | 962 passages/s | 768 passages/s |
| 512 tokens, batch 8, throughput | 43.5 passages/s | 332 passages/s | 272 passages/s |
| Session init | 174 ms | 323 ms | 541 ms |

The parity threshold is the manifest's `load_check_tolerance = 0.99`.

Node placement on Vulkan (ORT profile): 221 `WebGpuExecutionProvider` node
executions, including all 25 `MatMul`, and 95 CPU node executions. CPU is still
used for shape/control nodes and some Gather/Div work. Parity, not node count,
is the gate; a future graph could move fewer nodes and still pass.

## 3. Product-path check

`crates/seeky-infer/tests/webgpu_hw.rs` (feature `hw-tests`) copies the deployed
model, adds `webgpu` to its variant provider list, initializes
`ModelRegistry` with `SEEKY_ORT_LIB` and `SEEKY_WEBGPU_LIB`, and loads it with
`ProviderPolicy::Explicit(WebGpu)`.

```text
webgpu product path ok: provider=WebGpu dimensions=384 model=bekko-a8m/c721113d
test result: ok. 1 passed; 0 failed
```

The engine selected WebGPU (not a CPU fallback), the parity-on-load gate
passed, and the query vector was finite and 384-dimensional.

## 4. Smoke evaluation (sdc-smoke dev)

Command shape:

```text
seeky-bench index --corpus sdc-smoke --config <cpu|webgpu>.json \
  --data-dir <dir> --output <dir> --fresh
seeky-bench eval  --corpus sdc-smoke --split dev --config <cpu|webgpu>.json \
  --data-dir <dir> --output <dir> --limit 100
```

Model manifest: the deployed Bekko A8M copy with `providers: ["cpu",
"webgpu"]`; otherwise byte-identical to the deployed assets. The two runs used
separate data directories.

| System | nDCG@10 | Recall@100 | MRR@10 | Indexed | Index wall time |
|---|---:|---:|---:|---:|---:|
| CPU | 0.425594 | 0.631755 | 0.492500 | 157 docs / 162 chunks | 10.648 s |
| WebGPU (D3D12) | 0.425594 | 0.631755 | 0.492500 | 157 docs / 162 chunks | 10.880 s |

The ranking metrics are **identical to every printed digit**. The indexing
wall time is not a throughput result for the gate: 162 chunks are dominated by
extraction, database writes, and session setup, not by embedding throughput.
The model-level batch table above is where the GPU win appears, and it is still
not the end-to-end `sdc-s` gate.

## 5. Pack size and licence

| Item | Windows x64 | Linux x64 | macOS arm64 |
|---|---:|---:|---:|
| `onnxruntime-ep-webgpu` 0.6.0 wheel | 18,122,790 B (18.1 MB) | 7,244,584 B (7.2 MB) | 5,069,045 B (5.1 MB) |
| `onnxruntime_providers_webgpu` library | 14,026,040 B | 17,387,560 B | 15,024,432 B |
| DXC (`dxcompiler.dll`) | 17,986,360 B | — | — |
| Agility files (`D3D12Core`, `d3d12SDKLayers`) | 5,814,072 + 5,680,992 B | — | — |
| Licence + notices (upstream + Seeky component notice) | 343,577 B | 337,231 B | 337,231 B |
| **Installed pack** | **43,851,041 B (43.9 MB)** | **17,724,791 B (17.7 MB)** | **15,361,663 B (15.4 MB)** |
| CUDA stack (ADR-0050 estimate, for scale) | 1.5–2.5 GB installed | 1.5–2.5 GB | — |

The pack is a normal MIT `ExecutionProvider` asset in the committed manifest
(`stable-2026.12.01`, canonical SHA-256 `a65cf942…`) and is uploaded to the
draft `assets-stable-2026.12.01` release as 17 content-addressed files (21
manifest files, including the model). The plugin, DXC, and Agility files come
from the same pinned PyPI wheels; the recipes reproduce them byte-for-byte in
CI. Each pack also carries `SEEKY-NOTICE.txt`, which names ONNX Runtime, Dawn,
DXC, and the Agility SDK together with the upstream `ThirdPartyNotices.txt`.
The ONNX Runtime 1.32 runtime asset is not yet in the manifest, so the full
first-run set is a separate WP-6.8 remainder. There is no vendor terms
acceptance.

## 6. Gate status (WP-5.11)

| Gate | Status |
|---|---|
| Default-embedder parity | **Pass** (0.999867 mean, 0.999770 min; threshold 0.99) |
| WebGPU indexing ≥ 2.0× T2 CPU on `sdc-s` | **Not measured** |
| S5 interference ≤ 1.5 with WebGPU indexing | **Not measured** |
| R6 warm-cache cold start ≤ 3 s | **Not measured** |
| Peak RSS / peak VRAM | **Not measured** |
| Pack download/installed bytes per platform | **Measured** for Windows, Linux, and macOS; published to the draft asset release |
| Linux x64 (Vulkan) and macOS arm64 (Metal) | Not run in this report |

The pack must not be described as passing the 1.0 shipping gate until the
WP-5.11 report covers these rows.

## 7. Reproduction notes

- The Windows DLL preloading workaround observed by the Python probe
  (`vulkan-1.dll`) is **not** needed for the D3D12 path used by the product
  test. The Linux product path needs a system `libvulkan.so.1`.
- The Rust binding is `ort` 2.0.0-rc.15 (API-31) against ORT 1.32.0. The C API
  is backward compatible; the `hw-tests` check proves the CPU provider still
  reproduces the reference vectors.
- The probe and smoke runs used a debug build of `seeky-bench`; they are
  diagnostic, not release performance claims.
- No user document, path, or query is stored in this report.
